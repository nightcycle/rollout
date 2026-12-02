use std::sync::Mutex;

use serde_json::json;

use crate::{
    FileBinding, LockRecord, MemoryStore, Revision, RollbackError, RollbackOptions, State,
    StateStore, StoreError, Versioned, acquire_lock, rollback,
};

fn default_options() -> RollbackOptions<'static> {
    RollbackOptions {
        lock_owner: "alice",
        now: 2_000,
        lock_seconds: 300,
        written_by: "rollout 0.2.0",
        written_at: "2026-12-01T12:00:00Z",
    }
}

#[tokio::test]
async fn rollback_restores_first_of_three_saves_and_preserves_history() {
    let store = MemoryStore::new();

    let mut s1 = State::new();
    s1.bind("places.start", "100");
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = store.write(&s1, None).await.unwrap();

    let mut s2 = s1.clone();
    s2.bind("passes.vip", "200");
    s2.stamp("rollout 0.1.0", "2026-12-01T10:05:00Z");
    let v2 = store.write(&s2, Some(&v1)).await.unwrap();

    let mut s3 = s2.clone();
    s3.bind("passes.vip", "300");
    s3.bind("badges.first", "400");
    s3.stamp("rollout 0.1.1", "2026-12-01T10:10:00Z");
    let v3 = store.write(&s3, Some(&v2)).await.unwrap();

    let options = default_options();
    let rolled = rollback(&store, &v1, &options).await.unwrap();

    assert_eq!(rolled.replaced, Some(v3.clone()));
    assert_eq!(rolled.restored, v1);
    assert_ne!(rolled.version, v3);
    assert_ne!(rolled.version, v2);
    assert_ne!(rolled.version, v1);
    assert_eq!(rolled.state.resources, s1.resources);
    assert_eq!(rolled.state.serial, 4);
    assert_eq!(rolled.state.written_by, options.written_by);
    assert_eq!(rolled.state.written_at, options.written_at);

    let current = store.read().await.unwrap().unwrap();
    assert_eq!(
        current,
        Versioned {
            value: rolled.state.clone(),
            version: rolled.version.clone(),
        }
    );

    let history = store.history().await.unwrap();
    assert_eq!(
        history,
        vec![
            Revision {
                version: rolled.version.clone(),
                serial: Some(4),
                written_at: options.written_at.to_owned(),
                written_by: options.written_by.to_owned(),
            },
            Revision {
                version: v3.clone(),
                serial: Some(3),
                written_at: "2026-12-01T10:10:00Z".to_owned(),
                written_by: "rollout 0.1.1".to_owned(),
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

    assert_eq!(store.read_version(&v1).await.unwrap(), Some(s1));
    assert_eq!(store.read_version(&v2).await.unwrap(), Some(s2));
    assert_eq!(store.read_version(&v3).await.unwrap(), Some(s3));
    assert_eq!(
        store.read_version(&rolled.version).await.unwrap(),
        Some(rolled.state)
    );
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn rollback_of_rollback_restores_previous_state() {
    let store = MemoryStore::new();

    let mut s1 = State::new();
    s1.bind("places.start", "100");
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = store.write(&s1, None).await.unwrap();

    let mut s2 = s1.clone();
    s2.bind("passes.vip", "200");
    s2.stamp("rollout 0.1.0", "2026-12-01T10:05:00Z");
    let v2 = store.write(&s2, Some(&v1)).await.unwrap();

    let first = rollback(&store, &v1, &default_options()).await.unwrap();
    assert_eq!(first.state.resources, s1.resources);
    assert_eq!(first.state.serial, 3);
    assert_eq!(store.read_lock().await.unwrap(), None);

    let second_options = RollbackOptions {
        written_at: "2026-12-01T12:05:00Z",
        ..default_options()
    };
    let second = rollback(&store, &v2, &second_options).await.unwrap();
    assert_eq!(second.replaced, Some(first.version.clone()));
    assert_eq!(second.restored, v2);
    assert_eq!(second.state.resources, s2.resources);
    assert_eq!(second.state.serial, 4);
    assert_eq!(
        store.read().await.unwrap(),
        Some(Versioned {
            value: second.state,
            version: second.version.clone(),
        })
    );

    // The first rollback is itself a revision that can be rolled back to.
    let third_options = RollbackOptions {
        written_at: "2026-12-01T12:10:00Z",
        ..default_options()
    };
    let third = rollback(&store, &first.version, &third_options)
        .await
        .unwrap();
    assert_eq!(third.replaced, Some(second.version));
    assert_eq!(third.restored, first.version);
    assert_eq!(third.state.resources, s1.resources);
    assert_eq!(third.state.serial, 5);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn rollback_restores_file_bindings_and_lossy_flag() {
    let store = MemoryStore::new();

    let mut s1 = State::new();
    s1.bind("places.start", "100");
    assert!(s1.bind_file(
        "places.start",
        "file",
        FileBinding::new("sha-place-1", "57", false)
    ));
    s1.bind("passes.vip", "200");
    assert!(s1.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new("sha-icon-1", "987654", true)
    ));
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = store.write(&s1, None).await.unwrap();

    let mut s2 = s1.clone();
    s2.bind("places.start", "101");
    assert!(s2.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new("sha-icon-2", "999999", false)
    ));
    s2.stamp("rollout 0.1.0", "2026-12-01T10:05:00Z");
    let _v2 = store.write(&s2, Some(&v1)).await.unwrap();

    let rolled = rollback(&store, &v1, &default_options()).await.unwrap();
    assert_eq!(rolled.state.resources, s1.resources);

    let place_file = rolled
        .state
        .resource("places.start")
        .unwrap()
        .files
        .get("file")
        .unwrap();
    assert_eq!(place_file, &FileBinding::new("sha-place-1", "57", false));
    assert!(!place_file.lossy);

    let pass_icon = rolled
        .state
        .resource("passes.vip")
        .unwrap()
        .files
        .get("icon")
        .unwrap();
    assert_eq!(pass_icon, &FileBinding::new("sha-icon-1", "987654", true));
    assert!(pass_icon.lossy);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn rollback_preserves_unknown_fields_from_restored_revision() {
    let store = MemoryStore::new();

    let (mut s1, warnings) = State::from_value(json!({
        "format": 1,
        "serial": 0,
        "writtenBy": "",
        "writtenAt": "",
        "futureTopLevel": { "enabled": true },
        "resources": {
            "bad.entry": "keep-raw",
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
    }))
    .unwrap();
    assert_eq!(warnings.len(), 1);
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = store.write(&s1, None).await.unwrap();

    let mut s2 = State::new();
    s2.bind("places.start", "508693446");
    s2.serial = 1;
    s2.stamp("rollout 0.1.0", "2026-12-01T10:05:00Z");
    let _v2 = store.write(&s2, Some(&v1)).await.unwrap();

    let options = default_options();
    let rolled = rollback(&store, &v1, &options).await.unwrap();

    assert_eq!(
        rolled.state.to_value(),
        json!({
            "format": 1,
            "serial": 3,
            "writtenBy": options.written_by,
            "writtenAt": options.written_at,
            "futureTopLevel": { "enabled": true },
            "resources": {
                "bad.entry": "keep-raw",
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
        })
    );
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn rollback_unknown_revision_returns_no_such_revision_and_releases_lock() {
    let store = MemoryStore::new();

    let mut s1 = State::new();
    s1.bind("places.start", "100");
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = store.write(&s1, None).await.unwrap();

    let err = rollback(&store, "does-not-exist", &default_options())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        RollbackError::NoSuchRevision("does-not-exist".to_owned())
    );
    assert_eq!(
        store.read().await.unwrap(),
        Some(Versioned {
            value: s1,
            version: v1,
        })
    );
    assert_eq!(store.history().await.unwrap().len(), 1);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn rollback_already_current_returns_error_and_releases_lock() {
    let store = MemoryStore::new();

    let mut s1 = State::new();
    s1.bind("places.start", "100");
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = store.write(&s1, None).await.unwrap();

    let mut s2 = s1.clone();
    s2.bind("passes.vip", "200");
    s2.stamp("rollout 0.1.0", "2026-12-01T10:05:00Z");
    let v2 = store.write(&s2, Some(&v1)).await.unwrap();

    // Rolling back to the current version itself is AlreadyCurrent.
    let err_same = rollback(&store, &v2, &default_options()).await.unwrap_err();
    assert_eq!(err_same, RollbackError::AlreadyCurrent(v2));
    assert_eq!(store.history().await.unwrap().len(), 2);
    assert_eq!(store.read_lock().await.unwrap(), None);

    // Rolling back to v1 succeeds once; rolling back to v1 again is AlreadyCurrent even though
    // v1 has an older serial and different stamps than the current revision.
    let rolled = rollback(&store, &v1, &default_options()).await.unwrap();
    assert_eq!(store.history().await.unwrap().len(), 3);

    let err_older = rollback(&store, &v1, &default_options()).await.unwrap_err();
    assert_eq!(err_older, RollbackError::AlreadyCurrent(v1));
    assert_eq!(store.history().await.unwrap().len(), 3);
    assert_eq!(
        store.read().await.unwrap(),
        Some(Versioned {
            value: rolled.state,
            version: rolled.version,
        })
    );
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn rollback_fails_when_lock_held_by_another_without_modifying_store_or_lock() {
    let store = MemoryStore::new();

    let mut s1 = State::new();
    s1.bind("places.start", "100");
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = store.write(&s1, None).await.unwrap();

    let mut s2 = s1.clone();
    s2.bind("passes.vip", "200");
    s2.stamp("rollout 0.1.0", "2026-12-01T10:05:00Z");
    let v2 = store.write(&s2, Some(&v1)).await.unwrap();

    let holder = acquire_lock(&store, "bob", 1_900, 300, Some("apply"))
        .await
        .unwrap();

    let err = rollback(&store, &v1, &default_options()).await.unwrap_err();
    assert_eq!(
        err,
        RollbackError::Store(StoreError::Locked {
            holder: holder.clone(),
        })
    );
    assert_eq!(
        store.read().await.unwrap(),
        Some(Versioned {
            value: s2,
            version: v2,
        })
    );
    assert_eq!(store.history().await.unwrap().len(), 2);
    assert_eq!(store.read_lock().await.unwrap(), Some(holder));
}

struct ConflictOnWriteStore {
    inner: MemoryStore,
    concurrent_version: String,
}

impl StateStore for ConflictOnWriteStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, _state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        Err(StoreError::Conflict {
            expected: expected.map(str::to_owned),
            found: Some(self.concurrent_version.clone()),
        })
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
async fn rollback_propagates_write_conflict_and_releases_lock() {
    let inner = MemoryStore::new();

    let mut s1 = State::new();
    s1.bind("places.start", "100");
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = inner.write(&s1, None).await.unwrap();

    let mut s2 = s1.clone();
    s2.bind("passes.vip", "200");
    s2.stamp("rollout 0.1.0", "2026-12-01T10:05:00Z");
    let v2 = inner.write(&s2, Some(&v1)).await.unwrap();

    let store = ConflictOnWriteStore {
        inner: inner.clone(),
        concurrent_version: "99".to_owned(),
    };

    let err = rollback(&store, &v1, &default_options()).await.unwrap_err();
    assert_eq!(
        err,
        RollbackError::Store(StoreError::Conflict {
            expected: Some(v2.clone()),
            found: Some("99".to_owned()),
        })
    );
    assert_eq!(
        inner.read().await.unwrap(),
        Some(Versioned {
            value: s2,
            version: v2,
        })
    );
    assert_eq!(inner.history().await.unwrap().len(), 2);
    assert_eq!(inner.read_lock().await.unwrap(), None);
}

struct NoCurrentStateStore {
    inner: MemoryStore,
    revision_id: String,
    revision_state: State,
    seen_expected: Mutex<Option<Option<String>>>,
}

impl StateStore for NoCurrentStateStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        Ok(None)
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        {
            let mut slot = self.seen_expected.lock().unwrap();
            *slot = Some(expected.map(str::to_owned));
        }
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
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        if version == self.revision_id {
            return Ok(Some(self.revision_state.clone()));
        }
        Ok(None)
    }
}

#[tokio::test]
async fn rollback_without_current_state_expects_none_and_starts_serial_at_one() {
    let inner = MemoryStore::new();

    let mut archived = State::new();
    archived.bind("places.start", "508693446");
    archived.serial = 7;
    archived.written_by = "rollout 0.1.0".to_owned();
    archived.written_at = "2026-12-01T09:00:00Z".to_owned();

    let store = NoCurrentStateStore {
        inner: inner.clone(),
        revision_id: "archived-v7".to_owned(),
        revision_state: archived.clone(),
        seen_expected: Mutex::new(None),
    };

    let options = default_options();
    let rolled = rollback(&store, "archived-v7", &options).await.unwrap();

    assert_eq!(rolled.replaced, None);
    assert_eq!(rolled.restored, "archived-v7");
    assert_eq!(rolled.state.resources, archived.resources);
    assert_eq!(rolled.state.serial, 1);
    assert_eq!(rolled.state.written_by, options.written_by);
    assert_eq!(rolled.state.written_at, options.written_at);
    assert_eq!(*store.seen_expected.lock().unwrap(), Some(None));
    assert_eq!(
        inner.read().await.unwrap(),
        Some(Versioned {
            value: rolled.state,
            version: rolled.version,
        })
    );
    assert_eq!(inner.read_lock().await.unwrap(), None);
}

struct FailingDeleteLockStore {
    inner: MemoryStore,
}

impl StateStore for FailingDeleteLockStore {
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
        Err(StoreError::Io("delete lock failed".to_owned()))
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

#[tokio::test]
async fn rollback_ignores_lock_release_failure_on_success_and_error() {
    let inner = MemoryStore::new();

    let mut s1 = State::new();
    s1.bind("places.start", "100");
    s1.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let v1 = inner.write(&s1, None).await.unwrap();

    let mut s2 = s1.clone();
    s2.bind("passes.vip", "200");
    s2.stamp("rollout 0.1.0", "2026-12-01T10:05:00Z");
    let _v2 = inner.write(&s2, Some(&v1)).await.unwrap();

    let store = FailingDeleteLockStore {
        inner: inner.clone(),
    };

    // Release failure does not hide a rollback error.
    let err = rollback(&store, "missing", &default_options())
        .await
        .unwrap_err();
    assert_eq!(err, RollbackError::NoSuchRevision("missing".to_owned()));

    // Clear the lock on inner so the next rollback can acquire it, then verify release failure
    // does not hide a successful rollback.
    inner.delete_lock().await.unwrap();
    let rolled = rollback(&store, &v1, &default_options()).await.unwrap();
    assert_eq!(rolled.restored, v1);
    assert_eq!(rolled.state.resources, s1.resources);
    assert_eq!(rolled.state.serial, 3);
}

#[tokio::test]
async fn the_shown_variants_replace_only_the_version_that_was_shown() {
    let store = MemoryStore::new();
    let mut s1 = State::new();
    s1.bind("places.start", "100");
    s1.stamp("rollout 0.1.0", "t");
    let v1 = store.write(&s1, None).await.unwrap();
    let mut s2 = s1.clone();
    s2.bind("passes.vip", "200");
    s2.stamp("rollout 0.1.0", "t");
    let v2 = store.write(&s2, Some(&v1)).await.unwrap();

    // Shown v1, but v2 is stored: nothing is written, by either variant.
    let err = crate::rollback_shown(&store, &v1, Some(&v1), &default_options())
        .await
        .unwrap_err();
    assert_eq!(err, RollbackError::Changed);
    let err = crate::restore_shown(&store, s1.clone(), "file", Some(&v1), &default_options())
        .await
        .unwrap_err();
    assert_eq!(err, RollbackError::Changed);
    assert_eq!(store.read().await.unwrap().unwrap().version, v2);
    assert_eq!(store.read_lock().await.unwrap(), None);

    // Shown v2: it goes through.
    let done = crate::rollback_shown(&store, &v1, Some(&v2), &default_options())
        .await
        .unwrap();
    assert_eq!(done.replaced, Some(v2));
}
