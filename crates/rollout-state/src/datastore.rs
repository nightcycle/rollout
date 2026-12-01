use std::sync::Arc;

use rollout_client::{CallBody, CallOptions, Client, ClientError};
use rollout_http::{Clock, Transport};
use serde_json::{Map, Value, json};

use crate::format::{State, StateError};
use crate::store::{LockRecord, Revision, StateStore, StoreError, Versioned};

const OP_GET_ENTRY: &str =
    "GET apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}";
const OP_CREATE_ENTRY: &str =
    "POST apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries";
const OP_UPDATE_ENTRY: &str =
    "PATCH apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}";
const OP_DELETE_ENTRY: &str =
    "DELETE apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}";
const OP_LIST_REVISIONS: &str = "GET apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}:listRevisions";

/// Operations used by this backend, including locking and history. Consumers can
/// look up their authentication requirements in the same spec as the client.
pub const DATA_STORE_OPERATIONS: [&str; 5] = [
    OP_GET_ENTRY,
    OP_CREATE_ENTRY,
    OP_UPDATE_ENTRY,
    OP_DELETE_ENTRY,
    OP_LIST_REVISIONS,
];

const MAX_HISTORY_PAGES: usize = 20;

/// What a non-success response to a write means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteFailure {
    Conflict,
    NotFound,
    Other,
}

/// Classify a non-success HTTP response to a data store create or update.
///
/// These rules are assumptions based on Roblox's OpenAPI documentation and are
/// awaiting a live check against the Open Cloud v2 data store endpoints.
pub(crate) fn classify_write_failure(
    status: u16,
    code: Option<&str>,
    message: &str,
) -> WriteFailure {
    match status {
        409 | 412 => WriteFailure::Conflict,
        404 => WriteFailure::NotFound,
        400 if code.is_some_and(is_conflict_text) || is_conflict_text(message) => {
            WriteFailure::Conflict
        }
        _ => WriteFailure::Other,
    }
}

fn is_conflict_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("already_exists")
        || lower.contains("aborted")
        || lower.contains("already exists")
}

/// Names of the Roblox data store and entries used to store state and its lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataStoreNames {
    pub data_store: String,
    pub state_entry: String,
    pub lock_entry: String,
}

impl Default for DataStoreNames {
    fn default() -> Self {
        Self {
            data_store: "rollout".to_owned(),
            state_entry: "state".to_owned(),
            lock_entry: "lock".to_owned(),
        }
    }
}

/// State kept in a data store of the experience it describes.
#[derive(Debug)]
pub struct DataStoreBackend<T: Transport, C: Clock> {
    client: Arc<Client<T, C>>,
    universe: String,
    names: DataStoreNames,
}

impl<T: Transport, C: Clock> Clone for DataStoreBackend<T, C> {
    fn clone(&self) -> Self {
        Self {
            client: Arc::clone(&self.client),
            universe: self.universe.clone(),
            names: self.names.clone(),
        }
    }
}

impl<T: Transport, C: Clock> DataStoreBackend<T, C> {
    /// Create a backend storing state in `universe`'s data store using `names`.
    pub fn new(
        client: Arc<Client<T, C>>,
        universe: impl Into<String>,
        names: DataStoreNames,
    ) -> Self {
        Self {
            client,
            universe: universe.into(),
            names,
        }
    }

    fn base_params(&self) -> Map<String, Value> {
        let mut params = Map::new();
        params.insert(
            "universe_id".to_owned(),
            Value::String(self.universe.clone()),
        );
        params.insert(
            "data_store_id".to_owned(),
            Value::String(self.names.data_store.clone()),
        );
        params
    }

    fn entry_params(&self, entry_id: &str) -> Map<String, Value> {
        let mut params = self.base_params();
        params.insert("entry_id".to_owned(), Value::String(entry_id.to_owned()));
        params
    }

    fn create_params(&self, entry_id: &str) -> Map<String, Value> {
        let mut params = self.base_params();
        params.insert("id".to_owned(), Value::String(entry_id.to_owned()));
        params
    }

    /// The lock entry: the lock it holds (`None` for a released one) and its version (`None` if the
    /// response had none, which only a caller that updates the entry minds). `None` when there is
    /// no entry.
    async fn read_lock_entry(
        &self,
    ) -> Result<Option<(Option<LockRecord>, Option<String>)>, StoreError> {
        let params = self.entry_params(&self.names.lock_entry);
        let outcome = match self
            .client
            .call(
                OP_GET_ENTRY,
                &params,
                CallBody::None,
                &CallOptions {
                    bookkeeping: true,
                    ..CallOptions::default()
                },
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(ClientError::Http { status: 404, .. }) => return Ok(None),
            Err(err) => return Err(StoreError::Io(err.to_string())),
        };

        let obj = response_object(outcome.json, "lock entry")?;
        let Some(value) = obj.get("value") else {
            return Err(StoreError::LockDamaged(
                "the lock entry has no `value`".to_owned(),
            ));
        };
        let etag = extract_etag(&obj).ok();
        if is_released(value) {
            return Ok(Some((None, etag)));
        }
        let lock = parse_lock_value(value)?;
        Ok(Some((Some(lock), etag)))
    }

    /// Update the lock entry to `value` if its version is still `etag`. `false` when it is not.
    async fn update_lock_entry(&self, etag: &str, value: Value) -> Result<bool, StoreError> {
        let params = self.entry_params(&self.names.lock_entry);
        let body = CallBody::Json(json!({ "etag": etag, "value": value }));
        match self
            .client
            .call(
                OP_UPDATE_ENTRY,
                &params,
                body,
                &CallOptions {
                    bookkeeping: true,
                    ..CallOptions::default()
                },
            )
            .await
        {
            Ok(_) => Ok(true),
            Err(err) => {
                if let ClientError::Http {
                    status,
                    code,
                    message,
                    ..
                } = &err
                    && matches!(
                        classify_write_failure(*status, code.as_deref(), message),
                        WriteFailure::Conflict | WriteFailure::NotFound
                    )
                {
                    return Ok(false);
                }
                Err(StoreError::Io(err.to_string()))
            }
        }
    }

    async fn fetch_current_etag(&self) -> Option<String> {
        let params = self.entry_params(&self.names.state_entry);
        let outcome = self
            .client
            .call(
                OP_GET_ENTRY,
                &params,
                CallBody::None,
                &CallOptions {
                    bookkeeping: true,
                    ..CallOptions::default()
                },
            )
            .await
            .ok()?;
        let obj = outcome.json.as_ref()?.as_object()?;
        extract_etag(obj).ok()
    }
}

impl<T: Transport, C: Clock> StateStore for DataStoreBackend<T, C> {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        let params = self.entry_params(&self.names.state_entry);
        let outcome = match self
            .client
            .call(
                OP_GET_ENTRY,
                &params,
                CallBody::None,
                &CallOptions {
                    bookkeeping: true,
                    ..CallOptions::default()
                },
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(ClientError::Http { status: 404, .. }) => return Ok(None),
            Err(err) => return Err(StoreError::Io(err.to_string())),
        };

        let mut obj = response_object(outcome.json, "data store entry")?;
        let version = extract_etag(&obj)?;
        let value = extract_state_value(&mut obj)?;
        Ok(Some(Versioned { value, version }))
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let state_value = state.to_value();

        match expected {
            None => {
                let params = self.create_params(&self.names.state_entry);
                let body = CallBody::Json(json!({ "value": state_value }));
                let outcome = match self
                    .client
                    .call(
                        OP_CREATE_ENTRY,
                        &params,
                        body,
                        &CallOptions {
                            bookkeeping: true,
                            ..CallOptions::default()
                        },
                    )
                    .await
                {
                    Ok(outcome) => outcome,
                    Err(err) => {
                        if let ClientError::Http {
                            status,
                            code,
                            message,
                            ..
                        } = &err
                            && classify_write_failure(*status, code.as_deref(), message)
                                == WriteFailure::Conflict
                        {
                            let found = self.fetch_current_etag().await;
                            return Err(StoreError::Conflict {
                                expected: None,
                                found,
                            });
                        }
                        return Err(StoreError::Io(err.to_string()));
                    }
                };
                let obj = response_object(outcome.json, "data store entry")?;
                extract_etag(&obj)
            }
            Some(etag) => {
                let params = self.entry_params(&self.names.state_entry);
                let body = CallBody::Json(json!({ "etag": etag, "value": state_value }));
                let outcome = match self
                    .client
                    .call(
                        OP_UPDATE_ENTRY,
                        &params,
                        body,
                        &CallOptions {
                            bookkeeping: true,
                            ..CallOptions::default()
                        },
                    )
                    .await
                {
                    Ok(outcome) => outcome,
                    Err(err) => {
                        if let ClientError::Http {
                            status,
                            code,
                            message,
                            ..
                        } = &err
                        {
                            match classify_write_failure(*status, code.as_deref(), message) {
                                WriteFailure::Conflict => {
                                    let found = self.fetch_current_etag().await;
                                    return Err(StoreError::Conflict {
                                        expected: Some(etag.to_owned()),
                                        found,
                                    });
                                }
                                WriteFailure::NotFound => {
                                    return Err(StoreError::Conflict {
                                        expected: Some(etag.to_owned()),
                                        found: None,
                                    });
                                }
                                WriteFailure::Other => {}
                            }
                        }
                        return Err(StoreError::Io(err.to_string()));
                    }
                };
                let obj = response_object(outcome.json, "data store entry")?;
                extract_etag(&obj)
            }
        }
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        Ok(self.read_lock_entry().await?.and_then(|(lock, _)| lock))
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        let params = self.create_params(&self.names.lock_entry);
        let body = CallBody::Json(json!({ "value": lock_to_value(lock) }));
        match self
            .client
            .call(
                OP_CREATE_ENTRY,
                &params,
                body,
                &CallOptions {
                    bookkeeping: true,
                    ..CallOptions::default()
                },
            )
            .await
        {
            Ok(_) => Ok(true),
            Err(err) => {
                if let ClientError::Http {
                    status,
                    code,
                    message,
                    ..
                } = &err
                    && classify_write_failure(*status, code.as_deref(), message)
                        == WriteFailure::Conflict
                {
                    // The entry exists. If what it holds is a released lock, there is no lock,
                    // and this one is made by updating that entry on the version just read.
                    return match self.read_lock_entry().await? {
                        Some((None, Some(etag))) => {
                            self.update_lock_entry(&etag, lock_to_value(lock)).await
                        }
                        Some((None, None)) => Err(no_lock_etag()),
                        _ => Ok(false),
                    };
                }
                Err(StoreError::Io(err.to_string()))
            }
        }
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        let Some((Some(stored), etag)) = self.read_lock_entry().await? else {
            return Ok(false);
        };
        if stored != *expected {
            return Ok(false);
        }
        let etag = etag.ok_or_else(no_lock_etag)?;
        // The update is conditional on the version just read, so a lock that changed in between
        // is not overwritten.
        self.update_lock_entry(&etag, lock_to_value(lock)).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        let Some((Some(stored), etag)) = self.read_lock_entry().await? else {
            return Ok(false);
        };
        if stored != *expected {
            return Ok(false);
        }
        let etag = etag.ok_or_else(no_lock_etag)?;
        // Roblox's delete takes no condition, so a lock is not deleted: it is overwritten, on the
        // version just read, with a record that says it was released. A lock that changed in
        // between is not touched. Reading that record gives no lock, and creating a lock takes
        // the entry over the same way.
        self.update_lock_entry(&etag, released_lock_value()).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        let params = self.entry_params(&self.names.lock_entry);
        match self
            .client
            .call(
                OP_DELETE_ENTRY,
                &params,
                CallBody::None,
                &CallOptions {
                    bookkeeping: true,
                    ..CallOptions::default()
                },
            )
            .await
        {
            Ok(_) | Err(ClientError::Http { status: 404, .. }) => Ok(()),
            Err(err) => Err(StoreError::Io(err.to_string())),
        }
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        let mut revisions = Vec::new();
        let mut page_token: Option<String> = None;

        for _ in 0..MAX_HISTORY_PAGES {
            let mut params = self.entry_params(&self.names.state_entry);
            if let Some(token) = &page_token {
                params.insert("pageToken".to_owned(), Value::String(token.clone()));
            }

            let outcome = match self
                .client
                .call(
                    OP_LIST_REVISIONS,
                    &params,
                    CallBody::None,
                    &CallOptions {
                        bookkeeping: true,
                        ..CallOptions::default()
                    },
                )
                .await
            {
                Ok(outcome) => outcome,
                Err(ClientError::Http { status: 404, .. }) if page_token.is_none() => {
                    return Ok(Vec::new());
                }
                Err(err) => return Err(StoreError::Io(err.to_string())),
            };

            let obj = response_object(outcome.json, "revision list")?;

            if let Some(entries_val) = obj.get("dataStoreEntries")
                && !entries_val.is_null()
            {
                let Some(entries) = entries_val.as_array() else {
                    return Err(StoreError::Corrupt(
                        "revision list `dataStoreEntries` must be an array".to_owned(),
                    ));
                };
                for entry in entries {
                    let Some(entry_obj) = entry.as_object() else {
                        return Err(StoreError::Corrupt(
                            "revision list entry must be a JSON object".to_owned(),
                        ));
                    };
                    let Some(revision_id) = entry_obj
                        .get("revisionId")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                    else {
                        return Err(StoreError::Corrupt(
                            "revision list entry is missing a usable `revisionId`".to_owned(),
                        ));
                    };
                    let written_at = entry_obj
                        .get("revisionCreateTime")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    revisions.push(Revision {
                        version: revision_id.to_owned(),
                        serial: None,
                        written_at,
                        written_by: String::new(),
                    });
                }
            }

            match obj
                .get("nextPageToken")
                .and_then(Value::as_str)
                .filter(|token| !token.is_empty())
            {
                Some(token) => page_token = Some(token.to_owned()),
                None => break,
            }
        }

        Ok(revisions)
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        let entry_id = format!("{}@{version}", self.names.state_entry);
        let params = self.entry_params(&entry_id);
        let outcome = match self
            .client
            .call(
                OP_GET_ENTRY,
                &params,
                CallBody::None,
                &CallOptions {
                    bookkeeping: true,
                    ..CallOptions::default()
                },
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(ClientError::Http { status: 404, .. }) => return Ok(None),
            Err(err) => return Err(StoreError::Io(err.to_string())),
        };

        let mut obj = response_object(outcome.json, "data store entry")?;
        extract_state_value(&mut obj).map(Some)
    }
}

fn response_object(json: Option<Value>, context: &str) -> Result<Map<String, Value>, StoreError> {
    match json {
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(StoreError::Corrupt(format!(
            "{context} response is not a JSON object"
        ))),
        None => Err(StoreError::Corrupt(format!(
            "{context} response did not contain a JSON body"
        ))),
    }
}

fn extract_etag(obj: &Map<String, Value>) -> Result<String, StoreError> {
    obj.get("etag")
        .and_then(Value::as_str)
        .filter(|etag| !etag.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            StoreError::Corrupt("data store entry response is missing a usable etag".to_owned())
        })
}

fn extract_state_value(obj: &mut Map<String, Value>) -> Result<State, StoreError> {
    let Some(value) = obj.remove("value") else {
        return Err(StoreError::Corrupt(
            "data store entry response is missing `value`".to_owned(),
        ));
    };
    if !value.is_object() {
        return Err(StoreError::Corrupt(
            "data store entry `value` must be a JSON object".to_owned(),
        ));
    }
    match State::from_value(value) {
        Ok((state, _warnings)) => Ok(state),
        Err(err @ StateError::NewerFormat { .. }) => Err(StoreError::State(err)),
        Err(err) => Err(StoreError::Corrupt(err.to_string())),
    }
}

fn parse_lock_value(value: &Value) -> Result<LockRecord, StoreError> {
    let Some(obj) = value.as_object() else {
        return Err(StoreError::LockDamaged(
            "lock entry `value` must be a JSON object".to_owned(),
        ));
    };

    let Some(owner) = obj.get("owner").and_then(Value::as_str) else {
        return Err(StoreError::LockDamaged(
            "lock entry `value` is missing a string `owner`".to_owned(),
        ));
    };

    let Some(acquired_at) = obj.get("acquiredAt").and_then(Value::as_u64) else {
        return Err(StoreError::LockDamaged(
            "lock entry `value` is missing an integer `acquiredAt`".to_owned(),
        ));
    };

    let Some(expires_at) = obj.get("expiresAt").and_then(Value::as_u64) else {
        return Err(StoreError::LockDamaged(
            "lock entry `value` is missing an integer `expiresAt`".to_owned(),
        ));
    };

    let note = match obj.get("note") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => {
            return Err(StoreError::LockDamaged(
                "lock entry `value.note` must be a string or null".to_owned(),
            ));
        }
    };

    Ok(LockRecord {
        owner: owner.to_owned(),
        acquired_at,
        expires_at,
        note,
    })
}

fn no_lock_etag() -> StoreError {
    StoreError::Corrupt("lock entry response is missing a usable etag".to_owned())
}

/// What the lock entry holds once its lock was released.
fn released_lock_value() -> Value {
    json!({ "released": true, "owner": "", "acquiredAt": 0, "expiresAt": 0 })
}

fn is_released(value: &Value) -> bool {
    value.get("released").and_then(Value::as_bool) == Some(true)
}

fn lock_to_value(lock: &LockRecord) -> Value {
    let mut map = Map::new();
    map.insert("owner".to_owned(), Value::String(lock.owner.clone()));
    map.insert("acquiredAt".to_owned(), Value::from(lock.acquired_at));
    map.insert("expiresAt".to_owned(), Value::from(lock.expires_at));
    if let Some(note) = &lock.note {
        map.insert("note".to_owned(), Value::String(note.clone()));
    }
    Value::Object(map)
}
