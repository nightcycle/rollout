use std::sync::{Arc, Mutex};

use rbx_web::client::{CallBody, CallOptions, Client, ClientError};
use rbx_web::http::{Clock, Transport};
use serde_json::{Map, Value, json};

use crate::format::{State, StateError};
use crate::store::{LockRecord, Revision, SendLimit, StateStore, StoreError, Versioned};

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

/// The options of every call this backend makes: its own bookkeeping, not a change to the
/// experience, held to `limit`. A call whose limit is past is not sent, and a retry that could not
/// be sent before it is not waited for.
fn bookkeeping(limit: &SendLimit) -> CallOptions {
    CallOptions {
        bookkeeping: true,
        dispatch_by: limit.monotonic,
        dispatch_by_wall: limit.wall,
        ..CallOptions::default()
    }
}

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
    /// What the backend did that whoever runs the command should hear of. Shared by the clones.
    notes: Arc<Mutex<Vec<String>>>,
}

impl<T: Transport, C: Clock> Clone for DataStoreBackend<T, C> {
    fn clone(&self) -> Self {
        Self {
            client: Arc::clone(&self.client),
            universe: self.universe.clone(),
            names: self.names.clone(),
            notes: Arc::clone(&self.notes),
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
            notes: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// What the backend did that a person running the command should hear of, in the order it
    /// happened, and then forgets: a save that Roblox carried out and answered with a failure,
    /// and that was found to have been made after its retry was refused as stale. The clones of a
    /// backend share one list.
    pub fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *self.notes.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn note(&self, text: String) {
        self.notes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(text);
    }

    /// What a failed call that wrote the state comes to. The request may have been carried out
    /// before it failed, which is what [`ClientError::may_have_been_carried_out`] says (the sender
    /// sends a PATCH again after a server error or a lost answer, and the answer to a retry is a
    /// refusal by the version the first attempt made). Only a failure that nothing could have
    /// carried out is an [`StoreError::Io`] or a [`StoreError::Conflict`], which say that nothing
    /// was saved. A conflict that follows an attempt that may have been carried out reads the entry
    /// and compares it with what was sent: if it is that, the save was made, and the call
    /// succeeds. Everything else is [`StoreError::SaveUnknown`].
    async fn failed_save(
        &self,
        err: ClientError,
        sent: &Value,
        expected: Option<&str>,
        limit: &SendLimit,
    ) -> Result<String, StoreError> {
        if let ClientError::Http {
            status,
            code,
            message,
            earlier_attempt_may_have_been_carried_out: earlier,
            ..
        } = &err
        {
            match (
                classify_write_failure(*status, code.as_deref(), message),
                expected,
            ) {
                // The version is not the one expected. If an attempt of this very request may have
                // been carried out before the one that was refused, the conflict may be with that
                // attempt, which only the entry can say.
                (WriteFailure::Conflict, _) if *earlier => {
                    return self.settle_after_retry(&err, sent, limit).await;
                }
                (WriteFailure::Conflict, _) => {
                    let found = self.fetch_current_etag(limit).await;
                    return Err(StoreError::Conflict {
                        expected: expected.map(str::to_owned),
                        found,
                    });
                }
                (WriteFailure::NotFound, Some(etag)) if !*earlier => {
                    return Err(StoreError::Conflict {
                        expected: Some(etag.to_owned()),
                        found: None,
                    });
                }
                _ => {}
            }
        }
        Err(if err.may_have_been_carried_out() {
            let mut reason = err.to_string();
            if matches!(
                err,
                ClientError::Http {
                    earlier_attempt_may_have_been_carried_out: true,
                    ..
                }
            ) {
                reason.push_str("; an earlier attempt of the request may have been carried out");
            }
            StoreError::SaveUnknown {
                reason,
                another_state_stored: false,
            }
        } else {
            StoreError::Io(err.to_string())
        })
    }

    /// A save was refused as a conflict after an attempt of it that may have been carried out: read
    /// the entry. If it holds the state that was sent, the first attempt made it and the retry met
    /// the version it made, so the save was made, and the version is the one the entry has now.
    /// Otherwise (another state, no entry, an entry that cannot be read) nobody can say whether it
    /// was made.
    async fn settle_after_retry(
        &self,
        refusal: &ClientError,
        sent: &Value,
        limit: &SendLimit,
    ) -> Result<String, StoreError> {
        let unknown = |what: String, another_state_stored: bool| StoreError::SaveUnknown {
            reason: format!(
                "{refusal}; an earlier attempt of the request may have been carried out, and {what}"
            ),
            another_state_stored,
        };
        match self.read_state_entry(limit).await {
            Ok(Some((stored, version))) if stored == *sent => {
                self.note(
                    "the save of the state was sent more than once: an attempt of it was carried out although its answer was a failure or never came, and the retry was refused because that attempt had moved the version. The state stored is the one this run sent, so the save was made."
                        .to_owned(),
                );
                Ok(version)
            }
            Ok(Some(_)) => Err(unknown(
                "the state now stored is not the one this save sent".to_owned(),
                true,
            )),
            Ok(None) => Err(unknown("no state is stored".to_owned(), false)),
            Err(read) => Err(unknown(
                format!("the state stored could not be read to tell: {read}"),
                false,
            )),
        }
    }

    /// The state entry as it is stored: its `value` exactly as Roblox returns it, and its version.
    /// `None` when there is no entry.
    async fn read_state_entry(
        &self,
        limit: &SendLimit,
    ) -> Result<Option<(Value, String)>, StoreError> {
        let params = self.entry_params(&self.names.state_entry);
        let outcome = match self
            .client
            .call(OP_GET_ENTRY, &params, CallBody::None, &bookkeeping(limit))
            .await
        {
            Ok(outcome) => outcome,
            Err(ClientError::Http { status: 404, .. }) => return Ok(None),
            Err(err) => return Err(StoreError::Io(err.to_string())),
        };
        let mut obj = response_object(outcome.json, "data store entry")?;
        let version = extract_etag(&obj)?;
        let Some(value) = obj.remove("value") else {
            return Err(StoreError::Corrupt(
                "data store entry response is missing `value`".to_owned(),
            ));
        };
        Ok(Some((value, version)))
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

    /// The lock entry as it is stored: its `value` exactly as Roblox returns it, and its version
    /// (`None` if the response had none, which only a caller that updates the entry minds). `None`
    /// when there is no entry.
    async fn read_lock_raw(
        &self,
        limit: &SendLimit,
    ) -> Result<Option<(Value, Option<String>)>, StoreError> {
        let params = self.entry_params(&self.names.lock_entry);
        let outcome = match self
            .client
            .call(OP_GET_ENTRY, &params, CallBody::None, &bookkeeping(limit))
            .await
        {
            Ok(outcome) => outcome,
            Err(ClientError::Http { status: 404, .. }) => return Ok(None),
            Err(err) => return Err(StoreError::Io(err.to_string())),
        };

        let mut obj = response_object(outcome.json, "lock entry")?;
        let etag = extract_etag(&obj).ok();
        let Some(value) = obj.remove("value") else {
            return Err(StoreError::LockDamaged(
                "the lock entry has no `value`".to_owned(),
            ));
        };
        Ok(Some((value, etag)))
    }

    /// The lock entry: the lock it holds (`None` for a released one) and its version (`None` if the
    /// response had none, which only a caller that updates the entry minds). `None` when there is
    /// no entry.
    async fn read_lock_entry(
        &self,
        limit: &SendLimit,
    ) -> Result<Option<(Option<LockRecord>, Option<String>)>, StoreError> {
        let Some((value, etag)) = self.read_lock_raw(limit).await? else {
            return Ok(None);
        };
        if is_released(&value) {
            return Ok(Some((None, etag)));
        }
        let lock = parse_lock_value(&value)?;
        Ok(Some((Some(lock), etag)))
    }

    /// Update the lock entry to `value` if its version is still `etag`. `false` when it is not.
    ///
    /// A refusal for the version is another run's change only when no attempt of this very request
    /// may have been carried out. The sender sends a PATCH again after a transport error or a 5xx,
    /// and Roblox may have carried the first attempt out before it failed: the retry then carries
    /// the version from before that attempt, which that attempt made stale. So a conflict that
    /// follows such an attempt reads the entry and compares it with `value`, as a save of state
    /// does ([`Self::settle_after_retry`]): when the entry holds what was sent, the update was made.
    async fn update_lock_entry(
        &self,
        etag: &str,
        value: Value,
        limit: &SendLimit,
    ) -> Result<bool, StoreError> {
        let params = self.entry_params(&self.names.lock_entry);
        let body = CallBody::Json(json!({ "etag": etag, "value": value }));
        match self
            .client
            .call(OP_UPDATE_ENTRY, &params, body, &bookkeeping(limit))
            .await
        {
            Ok(_) => Ok(true),
            Err(err) => {
                if let ClientError::Http {
                    status,
                    code,
                    message,
                    earlier_attempt_may_have_been_carried_out: earlier,
                    ..
                } = &err
                {
                    match classify_write_failure(*status, code.as_deref(), message) {
                        WriteFailure::Conflict if *earlier => {
                            return self.settle_lock_after_retry(&err, &value, limit).await;
                        }
                        WriteFailure::Conflict | WriteFailure::NotFound => return Ok(false),
                        WriteFailure::Other => {}
                    }
                }
                Err(StoreError::Io(err.to_string()))
            }
        }
    }

    /// An update of the lock entry was refused as a conflict after an attempt of it that may have
    /// been carried out: read the entry. If it holds the record that was sent, the first attempt
    /// made the update and the retry met the version it made, so the update was made. If it holds
    /// anything else (another run's lock, the old record, a released lock, no entry), it was not
    /// made, and the lock is not what this call set out to leave it as. An entry that cannot be read
    /// leaves nobody able to say, and is an error, not a lost lock.
    async fn settle_lock_after_retry(
        &self,
        refusal: &ClientError,
        sent: &Value,
        limit: &SendLimit,
    ) -> Result<bool, StoreError> {
        match self.read_lock_raw(limit).await {
            Ok(Some((stored, _))) => Ok(same_lock_value(&stored, sent)),
            Ok(None) => Ok(false),
            Err(read) => Err(StoreError::Io(format!(
                "{refusal}; an earlier attempt of the request may have been carried out, and the lock entry could not be read to tell whether it was: {read}"
            ))),
        }
    }

    async fn fetch_current_etag(&self, limit: &SendLimit) -> Option<String> {
        let params = self.entry_params(&self.names.state_entry);
        let outcome = self
            .client
            .call(OP_GET_ENTRY, &params, CallBody::None, &bookkeeping(limit))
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
                &bookkeeping(&SendLimit::default()),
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
        self.write_by(state, expected, &SendLimit::default()).await
    }

    async fn write_by(
        &self,
        state: &State,
        expected: Option<&str>,
        limit: &SendLimit,
    ) -> Result<String, StoreError> {
        let state_value = state.to_value();
        // A create makes the entry; an update is conditional on the version that was read.
        let (operation, params, body) = match expected {
            None => (
                OP_CREATE_ENTRY,
                self.create_params(&self.names.state_entry),
                CallBody::Json(json!({ "value": state_value })),
            ),
            Some(etag) => (
                OP_UPDATE_ENTRY,
                self.entry_params(&self.names.state_entry),
                CallBody::Json(json!({ "etag": etag, "value": state_value })),
            ),
        };
        let outcome = match self
            .client
            .call(operation, &params, body, &bookkeeping(limit))
            .await
        {
            Ok(outcome) => outcome,
            Err(err) => return self.failed_save(err, &state_value, expected, limit).await,
        };
        let obj = response_object(outcome.json, "data store entry")?;
        extract_etag(&obj)
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.read_lock_by(&SendLimit::default()).await
    }

    async fn read_lock_by(&self, limit: &SendLimit) -> Result<Option<LockRecord>, StoreError> {
        Ok(self
            .read_lock_entry(limit)
            .await?
            .and_then(|(lock, _)| lock))
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        let params = self.create_params(&self.names.lock_entry);
        let body = CallBody::Json(json!({ "value": lock_to_value(lock) }));
        let limit = SendLimit::default();
        match self
            .client
            .call(OP_CREATE_ENTRY, &params, body, &bookkeeping(&limit))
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
                    return match self.read_lock_entry(&limit).await? {
                        Some((None, Some(etag))) => {
                            self.update_lock_entry(&etag, lock_to_value(lock), &limit)
                                .await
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
        self.replace_lock_by(lock, expected, &SendLimit::default())
            .await
    }

    async fn replace_lock_by(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
        limit: &SendLimit,
    ) -> Result<bool, StoreError> {
        let Some((Some(stored), etag)) = self.read_lock_entry(limit).await? else {
            return Ok(false);
        };
        if stored != *expected {
            return Ok(false);
        }
        let etag = etag.ok_or_else(no_lock_etag)?;
        // The update is conditional on the version just read, so a lock that changed in between
        // is not overwritten.
        self.update_lock_entry(&etag, lock_to_value(lock), limit)
            .await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        let limit = SendLimit::default();
        let Some((Some(stored), etag)) = self.read_lock_entry(&limit).await? else {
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
        self.update_lock_entry(&etag, released_lock_value(), &limit)
            .await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        let params = self.entry_params(&self.names.lock_entry);
        match self
            .client
            .call(
                OP_DELETE_ENTRY,
                &params,
                CallBody::None,
                &bookkeeping(&SendLimit::default()),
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
                    &bookkeeping(&SendLimit::default()),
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
                &bookkeeping(&SendLimit::default()),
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

/// Whether the lock entry holds what an update of it sent: the same record, or, for a release, a
/// record that says the lock was released. Records are compared by what they say (a `note` that is
/// null is no note), and a value that is not a lock is not the one sent.
fn same_lock_value(stored: &Value, sent: &Value) -> bool {
    if stored == sent {
        return true;
    }
    if is_released(stored) || is_released(sent) {
        return is_released(stored) && is_released(sent);
    }
    matches!(
        (parse_lock_value(stored), parse_lock_value(sent)),
        (Ok(stored), Ok(sent)) if stored == sent
    )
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
