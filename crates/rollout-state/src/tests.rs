use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::{
    FORMAT, FileBinding, FileStore, LockRecord, MemoryStore, ResourceState, Revision, State,
    StateError, StateStore, StoreError, Versioned, acquire_lock, release_lock, renew_lock,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rollout-state-test-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn example_format_loads_and_saves_cleanly() {
    let example = r#"{
  "format": 1,
  "serial": 42,
  "writtenBy": "rollout 0.1.0",
  "writtenAt": "2026-12-01T10:00:00Z",
  "resources": {
    "places.start": {
      "id": "508693446",
      "files": { "file": { "sha256": "9f2c...", "remoteId": "57" } }
    },
    "passes.vip": {
      "id": "123456",
      "files": { "icon": { "sha256": "41ab...", "remoteId": "987654", "lossy": false } }
    }
  }
}"#;

    let (state, warnings) = State::from_json_str(example).unwrap();
    assert!(warnings.is_empty());
    // A format 1 state is read as it is and is written as the current format.
    assert_eq!(state.format, FORMAT);
    assert_eq!(state.serial, 42);
    assert_eq!(state.written_by, "rollout 0.1.0");
    assert_eq!(state.written_at, "2026-12-01T10:00:00Z");

    let start = state.resource("places.start").unwrap();
    assert_eq!(start.id, "508693446");
    assert_eq!(
        start.files.get("file"),
        Some(&FileBinding::new("9f2c...", "57", false))
    );

    let vip = state.resource("passes.vip").unwrap();
    assert_eq!(vip.id, "123456");
    assert_eq!(
        vip.files.get("icon"),
        Some(&FileBinding::new("41ab...", "987654", false))
    );

    // `lossy: false` is omitted when saving; everything else matches the example.
    let saved_value = state.to_value();
    let expected = json!({
        "format": 2,
        "serial": 42,
        "writtenBy": "rollout 0.1.0",
        "writtenAt": "2026-12-01T10:00:00Z",
        "resources": {
            "passes.vip": {
                "id": "123456",
                "files": { "icon": { "sha256": "41ab...", "remoteId": "987654" } }
            },
            "places.start": {
                "id": "508693446",
                "files": { "file": { "sha256": "9f2c...", "remoteId": "57" } }
            }
        }
    });
    assert_eq!(saved_value, expected);

    // Reloading the saved text produces an identical State and identical JSON output.
    let saved_text = state.to_json_string();
    assert!(saved_text.ends_with('\n'));
    let (reloaded, reloaded_warnings) = State::from_json_str(&saved_text).unwrap();
    assert!(reloaded_warnings.is_empty());
    assert_eq!(reloaded, state);
    assert_eq!(reloaded.to_value(), saved_value);
    assert_eq!(reloaded.to_json_string(), saved_text);
}

#[test]
fn omits_lossy_false_and_empty_files() {
    let mut state = State::new();
    state.bind("passes.empty", "10");
    state.bind("passes.lossless", "20");
    assert!(state.bind_file(
        "passes.lossless",
        "icon",
        FileBinding::new("aaa", "100", false)
    ));
    state.bind("passes.lossy", "30");
    assert!(state.bind_file("passes.lossy", "icon", FileBinding::new("bbb", "200", true)));

    let value = state.to_value();
    let resources = value.get("resources").and_then(Value::as_object).unwrap();

    let empty_obj = resources
        .get("passes.empty")
        .and_then(Value::as_object)
        .unwrap();
    assert!(!empty_obj.contains_key("files"));

    let lossless_icon = resources
        .get("passes.lossless")
        .and_then(|r| r.get("files"))
        .and_then(|f| f.get("icon"))
        .and_then(Value::as_object)
        .unwrap();
    assert!(!lossless_icon.contains_key("lossy"));

    let lossy_icon = resources
        .get("passes.lossy")
        .and_then(|r| r.get("files"))
        .and_then(|f| f.get("icon"))
        .and_then(Value::as_object)
        .unwrap();
    assert_eq!(lossy_icon.get("lossy"), Some(&Value::Bool(true)));
}

#[test]
fn key_order_is_stable() {
    let mut state_a = State::new();
    state_a.bind("places.z", "3");
    state_a.bind("badges.a", "1");
    state_a.bind("passes.m", "2");
    state_a.bind_file("passes.m", "z_icon", FileBinding::new("h2", "22", false));
    state_a.bind_file("passes.m", "a_icon", FileBinding::new("h1", "11", false));

    let mut state_b = State::new();
    state_b.bind("badges.a", "1");
    state_b.bind("passes.m", "2");
    state_b.bind("places.z", "3");
    state_b.bind_file("passes.m", "a_icon", FileBinding::new("h1", "11", false));
    state_b.bind_file("passes.m", "z_icon", FileBinding::new("h2", "22", false));

    assert_eq!(state_a.to_json_string(), state_b.to_json_string());

    let value = state_a.to_value();
    let resource_keys: Vec<&str> = value
        .get("resources")
        .and_then(Value::as_object)
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(resource_keys, vec!["badges.a", "passes.m", "places.z"]);

    let file_keys: Vec<&str> = value
        .get("resources")
        .and_then(|r| r.get("passes.m"))
        .and_then(|r| r.get("files"))
        .and_then(Value::as_object)
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(file_keys, vec!["a_icon", "z_icon"]);
}

#[test]
fn unknown_keys_survive_at_all_three_levels() {
    let input = json!({
        "format": 2,
        "serial": 7,
        "writtenBy": "rollout 0.2.0",
        "writtenAt": "2026-12-01T12:00:00Z",
        "futureTopLevel": { "enabled": true },
        "resources": {
            "passes.vip": {
                "id": "123456",
                "futureResourceField": [1, 2, 3],
                "files": {
                    "icon": {
                        "sha256": "abcd",
                        "remoteId": "999",
                        "futureFileField": "keep-me"
                    }
                }
            }
        }
    });

    let (state, warnings) = State::from_value(input.clone()).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(state.to_value(), input);
}

#[test]
fn numeric_ids_are_read_as_text() {
    let input = json!({
        "format": 1,
        "resources": {
            "places.start": {
                "id": 508693446,
                "files": {
                    "file": { "sha256": "9f2c", "remoteId": 57 }
                }
            }
        }
    });

    let (state, warnings) = State::from_value(input).unwrap();
    assert!(warnings.is_empty());

    let start = state.resource("places.start").unwrap();
    assert_eq!(start.id, "508693446");
    let binding = start.files.get("file").unwrap();
    assert_eq!(binding.remote_id, "57");

    let saved = state.to_value();
    assert_eq!(
        saved["resources"]["places.start"]["id"],
        Value::String("508693446".to_owned())
    );
    assert_eq!(
        saved["resources"]["places.start"]["files"]["file"]["remoteId"],
        Value::String("57".to_owned())
    );
}

#[test]
fn defaults_for_missing_fields() {
    let (state, warnings) = State::from_value(json!({})).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(state.format, FORMAT);
    assert_eq!(state.serial, 0);
    assert_eq!(state.written_by, "");
    assert_eq!(state.written_at, "");
    assert!(state.resources.is_empty());
}

#[test]
fn rejects_newer_format_with_both_numbers() {
    let err = State::from_value(json!({ "format": 99 })).unwrap_err();
    assert_eq!(
        err,
        StateError::NewerFormat {
            found: 99,
            supported: FORMAT,
        }
    );
    let message = err.to_string();
    assert!(message.contains("99"));
    assert!(message.contains(&FORMAT.to_string()));
}

#[test]
fn rejects_non_object_input() {
    for value in [
        json!([]),
        json!("hello"),
        json!(42),
        json!(null),
        json!(true),
    ] {
        assert_eq!(State::from_value(value), Err(StateError::NotAnObject));
    }
}

#[test]
fn rejects_invalid_json_text() {
    let err = State::from_json_str("{not valid json").unwrap_err();
    assert!(matches!(err, StateError::InvalidJson(_)));
}

#[test]
fn bad_resource_and_bad_file_binding_warn_and_are_preserved() {
    let bad_resource_non_obj = json!("unexpected-string");
    let bad_resource_no_id = json!({ "extra": 123 });
    let bad_file_entry = json!({ "sha256": "only-hash-no-remote-id", "note": "raw" });

    let input = json!({
        "format": 2,
        "serial": 3,
        "writtenBy": "rollout 0.1.0",
        "writtenAt": "2026-12-01T10:00:00Z",
        "resources": {
            "bad.non_object": bad_resource_non_obj,
            "bad.missing_id": bad_resource_no_id,
            "passes.vip": {
                "id": "123456",
                "files": {
                    "bad_icon": bad_file_entry,
                    "good_icon": { "sha256": "abc", "remoteId": "789" }
                }
            },
            "places.start": {
                "id": "555"
            }
        }
    });

    let (state, warnings) = State::from_value(input.clone()).unwrap();
    assert_eq!(warnings.len(), 3);
    assert!(
        warnings
            .iter()
            .any(|w| w.path == "resources.bad.non_object")
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.path == "resources.bad.missing_id")
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.path == "resources.passes.vip.files.bad_icon")
    );

    // Good neighbours and good sibling file bindings are unaffected.
    assert!(state.resource("bad.non_object").is_none());
    assert!(state.resource("bad.missing_id").is_none());
    assert_eq!(state.resource("places.start").unwrap().id, "555");
    let vip = state.resource("passes.vip").unwrap();
    assert_eq!(vip.id, "123456");
    assert_eq!(vip.files.len(), 1);
    assert_eq!(
        vip.files.get("good_icon"),
        Some(&FileBinding::new("abc", "789", false))
    );

    // Bad entries are written back unchanged on save.
    assert_eq!(state.to_value(), input);
}

#[test]
fn bind_keeps_or_clears_file_bindings() {
    let mut state = State::new();
    state.bind("passes.vip", "100");
    assert!(state.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new("hash1", "900", false)
    ));

    // Rebinding with the same ID preserves existing file bindings.
    state.bind("passes.vip", "100");
    assert_eq!(
        state.resource("passes.vip").unwrap().files.get("icon"),
        Some(&FileBinding::new("hash1", "900", false))
    );

    // Rebinding with a different ID clears file bindings.
    state.bind("passes.vip", "200");
    let vip = state.resource("passes.vip").unwrap();
    assert_eq!(vip.id, "200");
    assert!(vip.files.is_empty());
}

#[test]
fn bind_file_on_unbound_label_returns_false() {
    let mut state = State::new();
    assert!(!state.bind_file(
        "passes.missing",
        "icon",
        FileBinding::new("hash1", "900", false)
    ));
    assert!(state.resource("passes.missing").is_none());
}

#[test]
fn unbind_removes_resource() {
    let mut state = State::new();
    state.bind("passes.vip", "123");
    let removed = state.unbind("passes.vip");
    assert_eq!(removed, Some(ResourceState::new("123")));
    assert!(state.resource("passes.vip").is_none());
    assert_eq!(state.unbind("passes.vip"), None);
}

#[test]
fn stamp_increments_serial_and_sets_metadata() {
    let mut state = State::new();
    assert_eq!(state.serial, 0);

    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    assert_eq!(state.serial, 1);
    assert_eq!(state.written_by, "rollout 0.1.0");
    assert_eq!(state.written_at, "2026-12-01T10:00:00Z");

    state.stamp("rollout 0.1.1", "2026-12-01T11:00:00Z");
    assert_eq!(state.serial, 2);
    assert_eq!(state.written_by, "rollout 0.1.1");
    assert_eq!(state.written_at, "2026-12-01T11:00:00Z");
}

async fn run_store_contract<S: StateStore>(store: &S) {
    // Empty store reads as None and has no history or lock.
    assert_eq!(store.read().await.unwrap(), None);
    assert!(store.history().await.unwrap().is_empty());
    assert_eq!(store.read_lock().await.unwrap(), None);

    // Writing with an expected version when nothing is stored fails with Conflict.
    let mut s1 = State::new();
    s1.bind("places.start", "100");
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    assert_eq!(
        store.write(&s1, Some("v0")).await,
        Err(StoreError::Conflict {
            expected: Some("v0".to_owned()),
            found: None,
        })
    );

    // First write with None succeeds.
    let v1 = store.write(&s1, None).await.unwrap();
    assert_eq!(
        store.read().await.unwrap(),
        Some(Versioned {
            value: s1.clone(),
            version: v1.clone(),
        })
    );

    // Writing with None when something is stored fails with Conflict.
    let mut s2 = s1.clone();
    s2.bind("passes.vip", "200");
    s2.stamp("rollout 0.1.0", "2026-12-01T10:05:00Z");
    assert_eq!(
        store.write(&s2, None).await,
        Err(StoreError::Conflict {
            expected: None,
            found: Some(v1.clone()),
        })
    );

    // Writing with the wrong expected version fails with Conflict reporting both versions.
    assert_eq!(
        store.write(&s2, Some("stale-version")).await,
        Err(StoreError::Conflict {
            expected: Some("stale-version".to_owned()),
            found: Some(v1.clone()),
        })
    );

    // Writing with the right version succeeds.
    let v2 = store.write(&s2, Some(&v1)).await.unwrap();
    assert_ne!(v2, v1);

    let mut s3 = s2.clone();
    s3.bind_file("passes.vip", "icon", FileBinding::new("h1", "999", true));
    s3.stamp("rollout 0.2.0", "2026-12-01T10:10:00Z");
    let v3 = store.write(&s3, Some(&v2)).await.unwrap();
    assert_eq!(
        store.read().await.unwrap(),
        Some(Versioned {
            value: s3.clone(),
            version: v3.clone(),
        })
    );

    // History lists every write newest first.
    let history = store.history().await.unwrap();
    assert_eq!(
        history,
        vec![
            Revision {
                version: v3.clone(),
                serial: Some(3),
                written_at: "2026-12-01T10:10:00Z".to_owned(),
                written_by: "rollout 0.2.0".to_owned(),
            },
            Revision {
                version: v2.clone(),
                serial: Some(2),
                written_at: "2026-12-01T10:05:00Z".to_owned(),
                written_by: "rollout 0.1.0".to_owned(),
            },
            Revision {
                version: v1.clone(),
                serial: Some(1),
                written_at: "2026-12-01T10:00:00Z".to_owned(),
                written_by: "rollout 0.1.0".to_owned(),
            },
        ]
    );

    // read_version returns each past snapshot, and None for unknown versions.
    assert_eq!(store.read_version(&v1).await.unwrap(), Some(s1));
    assert_eq!(store.read_version(&v2).await.unwrap(), Some(s2));
    assert_eq!(store.read_version(&v3).await.unwrap(), Some(s3));
    assert_eq!(store.read_version("does-not-exist").await.unwrap(), None);

    // Lock primitives: create twice, read, delete twice.
    let lock_a = LockRecord {
        owner: "alice".to_owned(),
        acquired_at: 1000,
        expires_at: 1300,
        note: Some("deploy".to_owned()),
    };
    let lock_b = LockRecord {
        owner: "bob".to_owned(),
        acquired_at: 1010,
        expires_at: 1310,
        note: None,
    };

    assert!(store.create_lock(&lock_a).await.unwrap());
    assert_eq!(store.read_lock().await.unwrap(), Some(lock_a.clone()));
    assert!(!store.create_lock(&lock_b).await.unwrap());
    assert_eq!(store.read_lock().await.unwrap(), Some(lock_a));

    store.delete_lock().await.unwrap();
    assert_eq!(store.read_lock().await.unwrap(), None);
    // Deleting a non-existent lock is not an error.
    store.delete_lock().await.unwrap();
}

#[tokio::test]
async fn memory_store_satisfies_contract() {
    let store = MemoryStore::new();
    run_store_contract(&store).await;
}

#[tokio::test]
async fn file_store_satisfies_contract() {
    let temp = TempDir::new("contract");
    let store = FileStore::new(temp.path());
    run_store_contract(&store).await;
}

#[tokio::test]
async fn acquire_lock_creates_when_unlocked() {
    let store = MemoryStore::new();
    let lock = acquire_lock(&store, "alice", 100, 60, Some("ci"))
        .await
        .unwrap();
    assert_eq!(
        lock,
        LockRecord {
            owner: "alice".to_owned(),
            acquired_at: 100,
            expires_at: 160,
            note: Some("ci".to_owned()),
        }
    );
    assert_eq!(store.read_lock().await.unwrap(), Some(lock));
}

#[tokio::test]
async fn acquire_lock_same_owner_extends_expiry() {
    let store = MemoryStore::new();
    acquire_lock(&store, "alice", 100, 60, Some("first"))
        .await
        .unwrap();
    let extended = acquire_lock(&store, "alice", 120, 90, Some("second"))
        .await
        .unwrap();
    assert_eq!(
        extended,
        LockRecord {
            owner: "alice".to_owned(),
            acquired_at: 120,
            expires_at: 210,
            note: Some("second".to_owned()),
        }
    );
    assert_eq!(store.read_lock().await.unwrap(), Some(extended));
}

#[tokio::test]
async fn acquire_lock_takes_over_expired_and_boundary_locks() {
    let store = MemoryStore::new();
    let first = acquire_lock(&store, "alice", 100, 60, None).await.unwrap();

    // Round 9: a lock counts as expired only once the grace (60 seconds) has passed since its
    // expiry. One second short of it (160 + 60 - 1) the lock is still held.
    let err = acquire_lock(&store, "bob", 219, 30, None)
        .await
        .unwrap_err();
    assert_eq!(err, StoreError::Locked { holder: first });

    // Boundary: now == expires_at + the grace (160 + 60 == 220) can be taken over.
    let taken_boundary = acquire_lock(&store, "bob", 220, 30, Some("boundary"))
        .await
        .unwrap();
    assert_eq!(taken_boundary.owner, "bob");
    assert_eq!(taken_boundary.expires_at, 250);

    // Strictly past the grace: 250 + 60 < 311 can be taken over.
    let taken_past = acquire_lock(&store, "carol", 311, 45, None).await.unwrap();
    assert_eq!(taken_past.owner, "carol");
    assert_eq!(taken_past.expires_at, 356);
    assert_eq!(store.read_lock().await.unwrap(), Some(taken_past));
}

#[tokio::test]
async fn acquire_lock_fails_for_live_lock_held_by_another_owner() {
    let store = MemoryStore::new();
    let holder = acquire_lock(&store, "alice", 100, 60, Some("busy"))
        .await
        .unwrap();

    let err = acquire_lock(&store, "bob", 159, 60, None)
        .await
        .unwrap_err();
    assert_eq!(
        err,
        StoreError::Locked {
            holder: holder.clone()
        }
    );
    assert_eq!(store.read_lock().await.unwrap(), Some(holder));
}

struct RacingLockStore {
    inner: MemoryStore,
    winner: LockRecord,
    raced: AtomicBool,
}

impl StateStore for RacingLockStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        self.inner.write(state, expected).await
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        if !self.raced.swap(true, Ordering::SeqCst) {
            self.inner.create_lock(&self.winner).await?;
            return Ok(false);
        }
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.inner.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

#[tokio::test]
async fn acquire_lock_reports_race_winner() {
    let winner = LockRecord {
        owner: "winner".to_owned(),
        acquired_at: 100,
        expires_at: 200,
        note: Some("won race".to_owned()),
    };
    let store = RacingLockStore {
        inner: MemoryStore::new(),
        winner: winner.clone(),
        raced: AtomicBool::new(false),
    };

    let err = acquire_lock(&store, "loser", 100, 60, None)
        .await
        .unwrap_err();
    assert_eq!(err, StoreError::Locked { holder: winner });
}

#[tokio::test]
async fn release_lock_behaves_for_holder_other_and_unlocked() {
    let store = MemoryStore::new();

    // No lock present.
    assert!(!release_lock(&store, "alice").await.unwrap());

    // Lock held by alice: bob cannot release it.
    let lock = acquire_lock(&store, "alice", 100, 60, None).await.unwrap();
    assert!(!release_lock(&store, "bob").await.unwrap());
    assert_eq!(store.read_lock().await.unwrap(), Some(lock));

    // alice can release it.
    assert!(release_lock(&store, "alice").await.unwrap());
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn renew_lock_extends_a_lock_it_owns() {
    let store = MemoryStore::new();
    acquire_lock(&store, "alice", 100, 60, Some("note"))
        .await
        .unwrap();
    assert!(renew_lock(&store, "alice", 130, 60).await.unwrap());
    let held = store.read_lock().await.unwrap().unwrap();
    assert_eq!(held.owner, "alice");
    assert_eq!(held.acquired_at, 100);
    assert_eq!(held.expires_at, 190);
    assert_eq!(held.note.as_deref(), Some("note"));
}

#[tokio::test]
async fn renew_lock_refuses_another_owners_lock_and_no_lock() {
    let store = MemoryStore::new();
    assert!(!renew_lock(&store, "alice", 100, 60).await.unwrap());
    assert_eq!(store.read_lock().await.unwrap(), None);

    let lock = acquire_lock(&store, "bob", 100, 60, None).await.unwrap();
    assert!(!renew_lock(&store, "alice", 130, 60).await.unwrap());
    assert_eq!(store.read_lock().await.unwrap(), Some(lock));
}

fn lock_for(owner: &str, expires_at: u64) -> LockRecord {
    LockRecord {
        owner: owner.to_owned(),
        acquired_at: 100,
        expires_at,
        note: Some("note".to_owned()),
    }
}

async fn run_replace_lock_contract<S: StateStore>(store: &S) {
    // No lock: nothing is stored, and the answer is false.
    assert!(
        !store
            .replace_lock(&lock_for("alice", 200), &lock_for("alice", 160))
            .await
            .unwrap()
    );
    assert_eq!(store.read_lock().await.unwrap(), None);

    // The lock is the record that was read: it is replaced, and its expiry moves.
    assert!(store.create_lock(&lock_for("alice", 160)).await.unwrap());
    assert!(
        store
            .replace_lock(&lock_for("alice", 250), &lock_for("alice", 160))
            .await
            .unwrap()
    );
    assert_eq!(
        store.read_lock().await.unwrap(),
        Some(lock_for("alice", 250))
    );

    // A record that is not the one stored, though its owner is: the lock moved on since it was
    // read, so it is left alone.
    assert!(
        !store
            .replace_lock(&lock_for("alice", 999), &lock_for("alice", 160))
            .await
            .unwrap()
    );
    assert_eq!(
        store.read_lock().await.unwrap(),
        Some(lock_for("alice", 250))
    );

    // A lock owned by someone else is left alone.
    store.delete_lock().await.unwrap();
    assert!(store.create_lock(&lock_for("bob", 300)).await.unwrap());
    assert!(
        !store
            .replace_lock(&lock_for("alice", 999), &lock_for("alice", 250))
            .await
            .unwrap()
    );
    assert_eq!(store.read_lock().await.unwrap(), Some(lock_for("bob", 300)));
}

async fn run_remove_lock_contract<S: StateStore>(store: &S) {
    // No lock: false.
    assert!(!store.remove_lock(&lock_for("alice", 160)).await.unwrap());

    // Not the record stored (another expiry, another owner): left alone.
    assert!(store.create_lock(&lock_for("alice", 160)).await.unwrap());
    assert!(!store.remove_lock(&lock_for("alice", 250)).await.unwrap());
    assert!(!store.remove_lock(&lock_for("bob", 160)).await.unwrap());
    assert_eq!(
        store.read_lock().await.unwrap(),
        Some(lock_for("alice", 160))
    );

    // The record stored: removed, so there is no lock and one can be made.
    assert!(store.remove_lock(&lock_for("alice", 160)).await.unwrap());
    assert_eq!(store.read_lock().await.unwrap(), None);
    assert!(!store.remove_lock(&lock_for("alice", 160)).await.unwrap());
    assert!(store.create_lock(&lock_for("bob", 300)).await.unwrap());
    assert_eq!(store.read_lock().await.unwrap(), Some(lock_for("bob", 300)));
}

#[tokio::test]
async fn memory_store_removes_a_lock_only_if_it_is_the_record_given() {
    run_remove_lock_contract(&MemoryStore::new()).await;
}

#[tokio::test]
async fn file_store_removes_a_lock_only_if_it_is_the_record_given() {
    let temp = TempDir::new("remove-lock");
    run_remove_lock_contract(&FileStore::new(temp.path())).await;
}

#[tokio::test]
async fn memory_store_replaces_a_lock_only_if_it_is_the_record_given() {
    run_replace_lock_contract(&MemoryStore::new()).await;
}

#[tokio::test]
async fn file_store_replaces_a_lock_only_if_it_is_the_record_given() {
    let temp = TempDir::new("replace-lock");
    run_replace_lock_contract(&FileStore::new(temp.path())).await;
    // The temporary file used for the rename is not left behind.
    let leftovers: Vec<_> = std::fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// A store that fails the test if the lock is ever deleted.
struct NoDeleteStore {
    inner: MemoryStore,
    deletes: AtomicU64,
}

impl StateStore for NoDeleteStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        self.inner.write(state, expected).await
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.inner.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.deletes.fetch_add(1, Ordering::Relaxed);
        Err(StoreError::Io(
            "the lock was deleted during a renewal".to_owned(),
        ))
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

#[tokio::test]
async fn renewing_a_lock_never_leaves_a_moment_with_no_lock() {
    let store = NoDeleteStore {
        inner: MemoryStore::new(),
        deletes: AtomicU64::new(0),
    };
    assert!(
        store
            .inner
            .create_lock(&lock_for("alice", 160))
            .await
            .unwrap()
    );
    assert!(renew_lock(&store, "alice", 130, 60).await.unwrap());
    assert_eq!(store.deletes.load(Ordering::Relaxed), 0);
    let held = store.read_lock().await.unwrap().unwrap();
    assert_eq!(held.expires_at, 190);
    assert_eq!(held.acquired_at, 100);
}

#[tokio::test]
async fn file_store_renewal_extends_the_expiry_in_place() {
    let temp = TempDir::new("renew-file");
    let store = FileStore::new(temp.path());
    acquire_lock(&store, "alice", 100, 60, None).await.unwrap();
    assert!(renew_lock(&store, "alice", 130, 60).await.unwrap());
    assert_eq!(store.read_lock().await.unwrap().unwrap().expires_at, 190);
    assert!(!renew_lock(&store, "bob", 130, 60).await.unwrap());
}

#[tokio::test]
async fn file_store_reports_corrupt_state_json() {
    let temp = TempDir::new("corrupt");
    std::fs::create_dir_all(temp.path()).unwrap();
    std::fs::write(temp.path().join("state.json"), "{broken json").unwrap();

    let store = FileStore::new(temp.path());
    let err = store.read().await.unwrap_err();
    match err {
        StoreError::Corrupt(message) => {
            assert!(
                message.contains("state.json"),
                "expected state.json in message: {message}"
            );
        }
        other => panic!("expected StoreError::Corrupt, got {other:?}"),
    }

    // Non-object JSON is also Corrupt with the file name in the message.
    std::fs::write(temp.path().join("state.json"), "[1, 2, 3]").unwrap();
    let err = store.read().await.unwrap_err();
    match err {
        StoreError::Corrupt(message) => {
            assert!(
                message.contains("state.json"),
                "expected state.json in message: {message}"
            );
        }
        other => panic!("expected StoreError::Corrupt, got {other:?}"),
    }
}

#[tokio::test]
async fn file_store_refuses_non_increasing_serial() {
    let temp = TempDir::new("serial");
    let store = FileStore::new(temp.path());

    let mut state = State::new();
    state.serial = 5;
    let v5 = store.write(&state, None).await.unwrap();
    assert_eq!(v5, "0000000005");

    // Equal serial is refused with Corrupt.
    let err_equal = store.write(&state, Some(&v5)).await.unwrap_err();
    assert!(matches!(err_equal, StoreError::Corrupt(_)));

    // Smaller serial is also refused with Corrupt.
    let mut older = State::new();
    older.serial = 4;
    let err_smaller = store.write(&older, Some(&v5)).await.unwrap_err();
    assert!(matches!(err_smaller, StoreError::Corrupt(_)));
}

#[tokio::test]
async fn file_store_files_land_where_documented() {
    let temp = TempDir::new("layout");
    let store = FileStore::new(temp.path());

    // Directory is not created until the first write.
    assert!(!temp.path().exists());
    assert_eq!(store.read().await.unwrap(), None);
    assert!(!temp.path().exists());

    let mut state = State::new();
    state.bind("places.start", "508693446");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = store.write(&state, None).await.unwrap();
    assert_eq!(v1, "0000000001");

    assert!(temp.path().join("state.json").is_file());
    assert!(
        temp.path()
            .join("history")
            .join("0000000001.json")
            .is_file()
    );

    let lock = LockRecord {
        owner: "alice".to_owned(),
        acquired_at: 100,
        expires_at: 200,
        note: None,
    };
    assert!(store.create_lock(&lock).await.unwrap());
    assert!(temp.path().join("lock.json").is_file());

    store.delete_lock().await.unwrap();
    assert!(!temp.path().join("lock.json").exists());
}

#[tokio::test]
async fn memory_store_clones_share_storage() {
    let store_a = MemoryStore::new();
    let store_b = store_a.clone();

    let mut state = State::new();
    state.bind("passes.vip", "42");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");

    let version = store_a.write(&state, None).await.unwrap();
    assert_eq!(version, "1");

    let read_from_b = store_b.read().await.unwrap().unwrap();
    assert_eq!(read_from_b.version, "1");
    assert_eq!(read_from_b.value, state);

    let lock = acquire_lock(&store_b, "bob", 10, 30, None).await.unwrap();
    assert_eq!(store_a.read_lock().await.unwrap(), Some(lock));
}

#[test]
fn a_format_1_state_reads_and_is_written_back_as_format_2() {
    let (state, warnings) = State::from_value(json!({
        "format": 1,
        "serial": 4,
        "resources": {"passes.vip": {"id": "7"}}
    }))
    .unwrap();
    assert!(warnings.is_empty());
    assert_eq!(FORMAT, 2);
    assert_eq!(state.format, 2);
    assert_eq!(state.to_value()["format"], json!(2));
    assert_eq!(state.serial, 4);
}

#[test]
fn a_state_is_always_written_at_the_current_format() {
    let mut state = State::new();
    state.format = 1;
    assert_eq!(state.to_value()["format"], json!(2));
}

#[test]
fn a_format_2_state_with_every_new_key_round_trips() {
    let text = json!({
        "format": 2,
        "serial": 9,
        "writtenBy": "rollout test",
        "writtenAt": "2026-12-04T00:00:00Z",
        "resources": {
            "homepageThumbnails.hero": {
                "id": "t-new",
                "files": {"image": {"sha256": "ab12", "remoteId": "9002", "lossy": true}}
            },
            "homepageThumbnails.hero~t-old": {
                "id": "t-old",
                "files": {"image": {"sha256": "cd34", "remoteId": "unread"}}
            }
        },
        "pendingCreates": {
            "homepageThumbnails.hero": {
                "at": "2026-12-04T00:00:00Z",
                "files": {"image": "ef56"},
                "replaces": "t-old"
            }
        }
    });
    let (state, warnings) = State::from_value(text.clone()).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(state.format, 2);
    let pending = state.pending.get("homepageThumbnails.hero").unwrap();
    assert_eq!(pending.replaces.as_deref(), Some("t-old"));
    assert_eq!(pending.files.get("image").map(String::as_str), Some("ef56"));
    assert_eq!(state.to_value(), text);
}

#[test]
fn a_format_3_state_is_refused_with_the_newer_format_message() {
    let err = State::from_value(json!({"format": 3, "resources": {}})).unwrap_err();
    assert_eq!(
        err,
        StateError::NewerFormat {
            found: 3,
            supported: 2
        }
    );
    assert_eq!(
        err.to_string(),
        "state format 3 is newer than supported format 2"
    );
}
