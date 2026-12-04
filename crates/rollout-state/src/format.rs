use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Map, Value};

/// Current state format version: the one this crate writes, and the newest it reads. It reads
/// format 1 as well and writes it back as format 2 (a newer rollout migrates an older format on
/// read). An older rollout refuses a state of a newer format, so rollout 0.3.0 refuses format 2.
///
/// Format 2 adds what rollout 0.3.0 would misread: a started create's `files` and `replaces`, the
/// file identity `unread`, and records whose address holds a `~`.
pub const FORMAT: u64 = 2;

/// Non-fatal problem found while loading a [`State`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadWarning {
    /// Dot-separated path to the problem, e.g. `"resources.passes.vip.files.icon"`.
    pub path: String,
    pub message: String,
}

impl fmt::Display for LoadWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

/// Error returned when state JSON cannot be loaded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StateError {
    #[error("invalid state JSON: {0}")]
    InvalidJson(String),
    #[error("state JSON must be an object")]
    NotAnObject,
    #[error("state format {found} is newer than supported format {supported}")]
    NewerFormat { found: u64, supported: u64 },
    /// A key rollout relies on for safety is there and is not what it must be. The state is not
    /// read at all: using it would lose what the key records.
    #[error(
        "`{key}` in the state must be {expected}, and it is {found}. The state must be repaired by hand, or rolled back to an earlier revision by hand, before rollout will read it"
    )]
    Malformed {
        key: String,
        expected: String,
        found: String,
    },
}

/// The keys of a state that rollout reads and writes itself. A kept copy of an unknown key is
/// never written over one of these.
const KNOWN_KEYS: [&str; 6] = [
    "format",
    "serial",
    "writtenBy",
    "writtenAt",
    "resources",
    "pendingCreates",
];

/// Recorded hash and remote ID for one uploaded file.
#[derive(Debug, Clone, PartialEq)]
pub struct FileBinding {
    pub sha256: String,
    pub remote_id: String,
    pub lossy: bool,
    extra: BTreeMap<String, Value>,
}

impl FileBinding {
    /// Construct a file binding with no extra unknown fields.
    pub fn new(sha256: &str, remote_id: &str, lossy: bool) -> Self {
        Self {
            sha256: sha256.to_owned(),
            remote_id: remote_id.to_owned(),
            lossy,
            extra: BTreeMap::new(),
        }
    }

    fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("sha256".to_owned(), Value::String(self.sha256.clone()));
        map.insert("remoteId".to_owned(), Value::String(self.remote_id.clone()));
        if self.lossy {
            map.insert("lossy".to_owned(), Value::Bool(true));
        }
        for (key, value) in &self.extra {
            map.insert(key.clone(), value.clone());
        }
        Value::Object(map)
    }
}

/// Recorded Roblox ID and uploaded file bindings for one project resource.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceState {
    pub id: String,
    pub files: BTreeMap<String, FileBinding>,
    extra: BTreeMap<String, Value>,
    unparsed_files: BTreeMap<String, Value>,
}

impl ResourceState {
    /// Construct a resource state with the given Roblox ID and no file bindings.
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            files: BTreeMap::new(),
            extra: BTreeMap::new(),
            unparsed_files: BTreeMap::new(),
        }
    }

    fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("id".to_owned(), Value::String(self.id.clone()));

        if !self.files.is_empty() || !self.unparsed_files.is_empty() {
            let mut merged: BTreeMap<&str, Value> = BTreeMap::new();
            for (key, value) in &self.unparsed_files {
                merged.insert(key.as_str(), value.clone());
            }
            for (key, binding) in &self.files {
                merged.insert(key.as_str(), binding.to_value());
            }

            let mut files_map = Map::new();
            for (key, value) in merged {
                files_map.insert(key.to_owned(), value);
            }
            map.insert("files".to_owned(), Value::Object(files_map));
        }

        for (key, value) in &self.extra {
            map.insert(key.clone(), value.clone());
        }
        Value::Object(map)
    }
}

/// A create that was started and whose outcome no saved state records.
///
/// An apply writes one of these for every item it is about to create, and saves, before it sends
/// the first create. The entry goes when the item's ID is bound, or when the create is known to
/// have made nothing. An entry that is still there says a run died, or a call's outcome is
/// unknown, so the item may exist on Roblox: a plan does not create that address again until a
/// person has looked (`rollout state bind` or `rollout state unbind`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCreate {
    /// When the entry was recorded, as the `writtenAt` of the save that recorded it.
    pub at: String,
    /// The file properties the create sends, each with the SHA-256 of the file as the plan read it
    /// (`files`). Binding the address to the item the create made carries them over as file records,
    /// so that the next plan does not upload the same file a second time. Empty for a create with
    /// no file, and for an entry an older run wrote.
    pub files: BTreeMap<String, String>,
    /// For a replacement of a kind that keeps the old item until the new one is approved
    /// (`replace-after-listed`), the ID of the item being replaced (`replaces`). Binding the address
    /// to the new item records the old one for removal, as a replacement that finished would have.
    pub replaces: Option<String>,
}

/// The identity of a file record that `rollout state bind` made from a started create: the item was
/// not read, so the record has the hash of the file that was sent and no identity. A plan takes the
/// file as the item's, whatever identity Roblox reads for it.
pub const UNREAD_FILE_IDENTITY: &str = "unread";

/// rollout's persisted state for one experience.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub format: u64,
    pub serial: u64,
    pub written_by: String,
    pub written_at: String,
    pub resources: BTreeMap<String, ResourceState>,
    /// The creates that were started and not recorded, by address. Stored as `pendingCreates`.
    /// A state without that key has none.
    pub pending: BTreeMap<String, PendingCreate>,
    extra: BTreeMap<String, Value>,
    unparsed_resources: BTreeMap<String, Value>,
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

impl State {
    /// Construct an empty state at [`FORMAT`] with `serial` 0.
    pub fn new() -> Self {
        Self {
            format: FORMAT,
            serial: 0,
            written_by: String::new(),
            written_at: String::new(),
            resources: BTreeMap::new(),
            pending: BTreeMap::new(),
            extra: BTreeMap::new(),
            unparsed_resources: BTreeMap::new(),
        }
    }

    /// Load state from a parsed JSON value, preserving unknown keys and bad entries.
    pub fn from_value(value: Value) -> Result<(State, Vec<LoadWarning>), StateError> {
        let Value::Object(map) = value else {
            return Err(StateError::NotAnObject);
        };

        let format = FORMAT;
        let mut serial = 0u64;
        let mut written_by = String::new();
        let mut written_at = String::new();
        let mut resources = BTreeMap::new();
        let mut pending = BTreeMap::new();
        let mut extra = BTreeMap::new();
        let mut unparsed_resources = BTreeMap::new();
        let mut warnings = Vec::new();

        // Check `format` before anything else so newer formats fail immediately.
        if let Some(raw_format) = map.get("format") {
            if let Some(found) = raw_format.as_u64() {
                if found > FORMAT {
                    return Err(StateError::NewerFormat {
                        found,
                        supported: FORMAT,
                    });
                }
                // A state of an older format is read as it is and written as the current one.
            } else {
                warnings.push(LoadWarning {
                    path: "format".to_owned(),
                    message: format!(
                        "expected non-negative integer, found {}",
                        kind_of(raw_format)
                    ),
                });
            }
        }

        for (key, val) in map {
            match key.as_str() {
                "format" => {}
                "serial" => {
                    if let Some(n) = val.as_u64() {
                        serial = n;
                    } else {
                        warnings.push(LoadWarning {
                            path: "serial".to_owned(),
                            message: format!(
                                "expected non-negative integer, found {}",
                                kind_of(&val)
                            ),
                        });
                    }
                }
                "writtenBy" => {
                    if let Some(s) = val.as_str() {
                        written_by = s.to_owned();
                    } else {
                        warnings.push(LoadWarning {
                            path: "writtenBy".to_owned(),
                            message: format!("expected string, found {}", kind_of(&val)),
                        });
                    }
                }
                "writtenAt" => {
                    if let Some(s) = val.as_str() {
                        written_at = s.to_owned();
                    } else {
                        warnings.push(LoadWarning {
                            path: "writtenAt".to_owned(),
                            message: format!("expected string, found {}", kind_of(&val)),
                        });
                    }
                }
                "resources" => match val {
                    Value::Object(res_map) => {
                        for (label, entry) in res_map {
                            match parse_resource(&label, entry, &mut warnings) {
                                Ok(resource) => {
                                    resources.insert(label, resource);
                                }
                                Err(raw) => {
                                    unparsed_resources.insert(label, raw);
                                }
                            }
                        }
                    }
                    other => {
                        warnings.push(LoadWarning {
                            path: "resources".to_owned(),
                            message: format!("expected object, found {}", kind_of(&other)),
                        });
                    }
                },
                "pendingCreates" => match val {
                    Value::Object(entries) => {
                        for (address, entry) in entries {
                            // An entry that cannot be read still stands: dropping it would let
                            // the item be created again.
                            let at = match entry.get("at").and_then(Value::as_str) {
                                Some(at) => at.to_owned(),
                                None => {
                                    warnings.push(LoadWarning {
                                        path: format!("pendingCreates.{address}"),
                                        message: "expected an object with a string `at`".to_owned(),
                                    });
                                    String::new()
                                }
                            };
                            // What an older run did not write is none: nothing is carried over.
                            let files = entry
                                .get("files")
                                .and_then(Value::as_object)
                                .map(|files| {
                                    files
                                        .iter()
                                        .filter_map(|(name, hash)| {
                                            Some((name.clone(), hash.as_str()?.to_owned()))
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            let replaces = entry
                                .get("replaces")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            pending.insert(
                                address,
                                PendingCreate {
                                    at,
                                    files,
                                    replaces,
                                },
                            );
                        }
                    }
                    // The record that stops a create from being sent twice: if it cannot be read,
                    // nothing can be said of what was started, and writing anything would hide it.
                    other => {
                        return Err(StateError::Malformed {
                            key: "pendingCreates".to_owned(),
                            expected: "an object of the creates that were started, by address"
                                .to_owned(),
                            found: kind_of(&other).to_owned(),
                        });
                    }
                },
                _ => {
                    extra.insert(key, val);
                }
            }
        }

        Ok((
            State {
                format,
                serial,
                written_by,
                written_at,
                resources,
                pending,
                extra,
                unparsed_resources,
            },
            warnings,
        ))
    }

    /// Parse JSON text and load state from it.
    pub fn from_json_str(text: &str) -> Result<(State, Vec<LoadWarning>), StateError> {
        let value: Value =
            serde_json::from_str(text).map_err(|err| StateError::InvalidJson(err.to_string()))?;
        Self::from_value(value)
    }

    /// Read a file that must be a state, for a person who hands one over (`push --from`). Unlike
    /// [`State::from_json_str`] it takes nothing it had to repair: the file must be a JSON object
    /// with a whole-number `format` that rollout supports, an object `resources`, and every
    /// binding and pending create well formed. The reason is in the error text.
    pub fn from_json_str_strict(text: &str) -> Result<State, String> {
        let value: Value = serde_json::from_str(text).map_err(|err| format!("not JSON ({err})"))?;
        let Value::Object(map) = &value else {
            return Err("it is not a JSON object".to_owned());
        };
        match map.get("format") {
            None => return Err("it has no `format`".to_owned()),
            Some(found) => match found.as_u64() {
                Some(n) if (1..=FORMAT).contains(&n) => {}
                Some(n) => {
                    return Err(format!(
                        "`format` is {n}, and this rollout reads format {FORMAT}"
                    ));
                }
                None => {
                    return Err(format!(
                        "`format` must be a whole number, and it is {}",
                        kind_of(found)
                    ));
                }
            },
        }
        if !map.get("resources").is_some_and(Value::is_object) {
            return Err("it has no `resources` object".to_owned());
        }
        if let Some(Value::Object(resources)) = map.get("resources") {
            for (label, entry) in resources {
                let id = entry.get("id");
                if !entry.is_object() || id.is_none_or(|id| id.as_str().is_none_or(str::is_empty)) {
                    return Err(format!(
                        "resources.{label}: a binding is an object with a text `id`"
                    ));
                }
            }
        }
        let (state, warnings) = State::from_value(value).map_err(|error| error.to_string())?;
        if let Some(first) = warnings.first() {
            return Err(first.to_string());
        }
        if let Some(label) = state.unparsed_resources.keys().next() {
            return Err(format!("resources.{label}: not a well-formed binding"));
        }
        Ok(state)
    }

    /// Convert this state into a JSON value with stable key ordering.
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        // Always the current format, whatever format the state was read at.
        map.insert("format".to_owned(), Value::from(FORMAT));
        map.insert("serial".to_owned(), Value::from(self.serial));
        map.insert(
            "writtenBy".to_owned(),
            Value::String(self.written_by.clone()),
        );
        map.insert(
            "writtenAt".to_owned(),
            Value::String(self.written_at.clone()),
        );

        let mut merged: BTreeMap<&str, Value> = BTreeMap::new();
        for (label, raw) in &self.unparsed_resources {
            merged.insert(label.as_str(), raw.clone());
        }
        for (label, resource) in &self.resources {
            merged.insert(label.as_str(), resource.to_value());
        }

        let mut resources_map = Map::new();
        for (label, value) in merged {
            resources_map.insert(label.to_owned(), value);
        }
        map.insert("resources".to_owned(), Value::Object(resources_map));

        if !self.pending.is_empty() {
            let mut pending_map = Map::new();
            for (address, entry) in &self.pending {
                let mut item = Map::new();
                item.insert("at".to_owned(), Value::String(entry.at.clone()));
                if !entry.files.is_empty() {
                    let files = entry
                        .files
                        .iter()
                        .map(|(name, hash)| (name.clone(), Value::String(hash.clone())))
                        .collect::<Map<String, Value>>();
                    item.insert("files".to_owned(), Value::Object(files));
                }
                if let Some(old) = &entry.replaces {
                    item.insert("replaces".to_owned(), Value::String(old.clone()));
                }
                pending_map.insert(address.clone(), Value::Object(item));
            }
            map.insert("pendingCreates".to_owned(), Value::Object(pending_map));
        }

        for (key, value) in &self.extra {
            // What was kept is for keys rollout does not know: never a copy of one it writes.
            if !KNOWN_KEYS.contains(&key.as_str()) {
                map.insert(key.clone(), value.clone());
            }
        }

        Value::Object(map)
    }

    /// Serialize this state to pretty-printed JSON with a trailing newline.
    pub fn to_json_string(&self) -> String {
        let mut text =
            serde_json::to_string_pretty(&self.to_value()).unwrap_or_else(|_| "{}".to_owned());
        text.push('\n');
        text
    }

    /// Look up a bound resource by label.
    pub fn resource(&self, label: &str) -> Option<&ResourceState> {
        self.resources.get(label)
    }

    /// Record that `label` is the Roblox resource `id`. Keeps existing file bindings if the ID is
    /// unchanged; clears them if it changed.
    ///
    /// Binding an address to an ID it did not have (it was not bound, or it was bound to another
    /// ID) ends its pending create: the new item's ID is recorded now. Binding it to the ID it
    /// already has does not: a pending create of an address that is bound is a replacement that
    /// was started, and it says the fate of the **new** item is unknown, which seeing the old one
    /// again does not change. Whoever settles it by hand (`rollout state bind`, `unbind`) calls
    /// [`State::clear_pending`] too.
    pub fn bind(&mut self, label: &str, id: &str) {
        self.unparsed_resources.remove(label);
        if let Some(existing) = self.resources.get_mut(label) {
            if existing.id != id {
                self.pending.remove(label);
                existing.id = id.to_owned();
                existing.files.clear();
                existing.unparsed_files.clear();
            }
        } else {
            self.pending.remove(label);
            self.resources
                .insert(label.to_owned(), ResourceState::new(id));
        }
    }

    /// Attach or replace a file binding on `label`. Returns `false` if `label` is not bound.
    pub fn bind_file(&mut self, label: &str, file: &str, binding: FileBinding) -> bool {
        let Some(resource) = self.resources.get_mut(label) else {
            return false;
        };
        resource.unparsed_files.remove(file);
        resource.files.insert(file.to_owned(), binding);
        true
    }

    /// Record that a create for `address` is about to be sent and its outcome is not saved yet.
    pub fn add_pending(&mut self, address: &str, at: &str) {
        self.add_pending_for(address, at, BTreeMap::new(), None);
    }

    /// As [`State::add_pending`], with what settling the create by hand carries over: the hash of
    /// each file the create sends, and the item a replacement keeps until the new one is approved.
    pub fn add_pending_for(
        &mut self,
        address: &str,
        at: &str,
        files: BTreeMap<String, String>,
        replaces: Option<String>,
    ) {
        self.pending.insert(
            address.to_owned(),
            PendingCreate {
                at: at.to_owned(),
                files,
                replaces,
            },
        );
    }

    /// The address that records the old item of the replacement of `address` that made the item
    /// `new_id`, for a kind that keeps the old item until the new one is approved: `~old=<new ID>`
    /// after the address, or `~old2=<new ID>` and so on when that one is taken. It is the address
    /// the engine's own record has (`docs/13`, "A replacement left half done").
    pub fn kept_old_address(&self, address: &str, new_id: &str) -> String {
        let mut candidate = format!("{address}~old={new_id}");
        let mut number = 2;
        while self.resources.contains_key(&candidate) {
            candidate = format!("{address}~old{number}={new_id}");
            number += 1;
        }
        candidate
    }

    /// The addresses that record the old item of a replacement of `address`, each with the ID of the item the
    /// replacement made: `~old=<new ID>` after the address, or `~old2=<new ID>` and so on
    /// ([`State::kept_old_address`]).
    pub fn kept_old_records(&self, address: &str) -> Vec<(String, String)> {
        self.resources
            .keys()
            .filter_map(|key| {
                let tail = key.strip_prefix(address)?.strip_prefix("~old")?;
                let (number, new_id) = tail.split_once('=')?;
                (number.chars().all(|c| c.is_ascii_digit()) && !new_id.is_empty())
                    .then(|| (key.clone(), new_id.to_owned()))
            })
            .collect()
    }

    /// The address that records the item the label of `address` was bound to when it was bound back to the old item of
    /// a replacement: `~dropped=<ID>` after the address, or `~dropped2=<ID>` when that one is taken. The next plan
    /// removes it as it removes any item the project does not have.
    pub fn dropped_address(&self, address: &str, id: &str) -> String {
        let mut candidate = format!("{address}~dropped={id}");
        let mut number = 2;
        while self.resources.contains_key(&candidate) {
            candidate = format!("{address}~dropped{number}={id}");
            number += 1;
        }
        candidate
    }

    /// The records of an item a label was bound back from (`~dropped`) that hold `id`, in the section of `address`:
    /// each is an address, `s.hero~dropped=<ID>` or `s.hero~dropped2=<ID>`, bound to `id`.
    pub fn dropped_records(&self, address: &str, id: &str) -> Vec<String> {
        let section = address
            .split_once('.')
            .map_or(address, |(section, _)| section);
        self.resources
            .iter()
            .filter(|(record, bound)| {
                bound.id == id
                    && record.split_once('.').map(|(s, _)| s) == Some(section)
                    && is_dropped_record(record)
            })
            .map(|(record, _)| record.clone())
            .collect()
    }

    /// Forget the pending create of `address`. Returns whether there was one.
    pub fn clear_pending(&mut self, address: &str) -> bool {
        self.pending.remove(address).is_some()
    }

    /// Whether a create for `address` was started and its outcome not recorded.
    pub fn is_pending(&self, address: &str) -> bool {
        self.pending.contains_key(address)
    }

    /// Remove the binding for `label`, returning it if it existed.
    pub fn unbind(&mut self, label: &str) -> Option<ResourceState> {
        self.resources.remove(label)
    }

    /// Move the binding of `from` to the label `to`, with its ID, file bindings and anything else
    /// recorded for it. Returns `false`, and changes nothing, if `from` is not bound or `to` is,
    /// or if either address has a pending create: the entry stays at its address, so moving the
    /// binding would separate the two.
    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        if self.resources.contains_key(to) || self.is_pending(from) || self.is_pending(to) {
            return false;
        }
        let Some(resource) = self.resources.remove(from) else {
            return false;
        };
        self.unparsed_resources.remove(to);
        self.resources.insert(to.to_owned(), resource);
        true
    }

    /// Called just before saving: adds one to `serial` and sets `written_by` and `written_at`.
    pub fn stamp(&mut self, written_by: &str, written_at: &str) {
        self.serial = self.serial.saturating_add(1);
        self.written_by = written_by.to_owned();
        self.written_at = written_at.to_owned();
    }
}

fn parse_resource(
    label: &str,
    entry: Value,
    warnings: &mut Vec<LoadWarning>,
) -> Result<ResourceState, Value> {
    let path = format!("resources.{label}");
    let Some(obj_ref) = entry.as_object() else {
        warnings.push(LoadWarning {
            path,
            message: format!("expected object, found {}", kind_of(&entry)),
        });
        return Err(entry);
    };

    let Some(id) = obj_ref.get("id").and_then(parse_id) else {
        warnings.push(LoadWarning {
            path,
            message: "missing or unusable resource id".to_owned(),
        });
        return Err(entry);
    };

    let Value::Object(obj) = entry else {
        return Err(entry);
    };

    let mut files = BTreeMap::new();
    let mut extra = BTreeMap::new();
    let mut unparsed_files = BTreeMap::new();

    for (key, val) in obj {
        match key.as_str() {
            "id" => {}
            "files" => match val {
                Value::Object(files_map) => {
                    for (file_key, file_val) in files_map {
                        match parse_file_binding(label, &file_key, file_val, warnings) {
                            Ok(binding) => {
                                files.insert(file_key, binding);
                            }
                            Err(raw) => {
                                unparsed_files.insert(file_key, raw);
                            }
                        }
                    }
                }
                other => {
                    warnings.push(LoadWarning {
                        path: format!("{path}.files"),
                        message: format!("expected object, found {}", kind_of(&other)),
                    });
                }
            },
            _ => {
                extra.insert(key, val);
            }
        }
    }

    Ok(ResourceState {
        id,
        files,
        extra,
        unparsed_files,
    })
}

fn parse_file_binding(
    label: &str,
    file_key: &str,
    entry: Value,
    warnings: &mut Vec<LoadWarning>,
) -> Result<FileBinding, Value> {
    let path = format!("resources.{label}.files.{file_key}");
    let Some(obj_ref) = entry.as_object() else {
        warnings.push(LoadWarning {
            path,
            message: format!("expected object, found {}", kind_of(&entry)),
        });
        return Err(entry);
    };

    let sha256 = obj_ref
        .get("sha256")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let remote_id = obj_ref.get("remoteId").and_then(parse_id);

    let (Some(sha256), Some(remote_id)) = (sha256, remote_id) else {
        warnings.push(LoadWarning {
            path,
            message: "file binding must have usable sha256 and remoteId".to_owned(),
        });
        return Err(entry);
    };

    let Value::Object(obj) = entry else {
        return Err(entry);
    };

    let mut lossy = false;
    let mut extra = BTreeMap::new();

    for (key, val) in obj {
        match key.as_str() {
            "sha256" | "remoteId" => {}
            "lossy" => {
                if let Some(flag) = val.as_bool() {
                    lossy = flag;
                } else {
                    warnings.push(LoadWarning {
                        path: format!("{path}.lossy"),
                        message: format!("expected boolean, found {}", kind_of(&val)),
                    });
                }
            }
            _ => {
                extra.insert(key, val);
            }
        }
    }

    Ok(FileBinding {
        sha256,
        remote_id,
        lossy,
        extra,
    })
}

fn parse_id(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) if n.is_u64() || n.is_i64() => Some(n.to_string()),
        _ => None,
    }
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// The character no label of the project may hold: it starts the address of a record, which rollout keeps in
/// state for an item no label stands for (the old item of a replacement left half done, an item a label was
/// bound back from).
const RECORD_MARK: char = '~';

/// Whether `address` is a record and not a label: what follows its section's dot holds [`RECORD_MARK`]. Every
/// kind of record, and any a later version adds, has it, so this is the one test of whether an address is a
/// record.
pub fn is_record_address(address: &str) -> bool {
    address
        .split_once('.')
        .is_some_and(|(_, label)| label.contains(RECORD_MARK))
}

/// Whether `address` is `<label>~dropped=<ID>` or `<label>~dropped2=<ID>` ([`State::dropped_address`]).
fn is_dropped_record(address: &str) -> bool {
    let Some((_, label)) = address.split_once('.') else {
        return false;
    };
    let Some((base, rest)) = label.split_once(RECORD_MARK) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix("dropped") else {
        return false;
    };
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    !base.is_empty() && rest.strip_prefix('=').is_some_and(|id| !id.is_empty())
}
