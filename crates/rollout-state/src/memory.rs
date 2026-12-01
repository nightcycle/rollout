use std::sync::{Arc, Mutex};

use crate::format::State;
use crate::store::{LockRecord, Revision, StateStore, StoreError, Versioned};

#[derive(Debug, Default)]
struct MemoryStoreInner {
    next_version: u64,
    current: Option<Versioned<State>>,
    history: Vec<(String, State)>,
    lock: Option<LockRecord>,
}

/// In-memory [`StateStore`]. For tests in this and other crates. Cheap to clone; clones share
/// storage.
#[derive(Debug, Clone, Default)]
pub struct MemoryStore {
    inner: Arc<Mutex<MemoryStoreInner>>,
}

impl MemoryStore {
    /// Create an empty in-memory store.
    pub fn new() -> Self {
        Self::default()
    }
}

impl StateStore for MemoryStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Ok(inner.current.clone())
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let current_version = inner.current.as_ref().map(|v| v.version.as_str());
        if current_version != expected {
            return Err(StoreError::Conflict {
                expected: expected.map(str::to_owned),
                found: inner.current.as_ref().map(|v| v.version.clone()),
            });
        }

        inner.next_version = inner.next_version.saturating_add(1);
        let version = inner.next_version.to_string();
        let snapshot = state.clone();
        inner.current = Some(Versioned {
            value: snapshot.clone(),
            version: version.clone(),
        });
        inner.history.push((version.clone(), snapshot));
        Ok(version)
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Ok(inner.lock.clone())
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.lock.is_some() {
            return Ok(false);
        }
        inner.lock = Some(lock.clone());
        Ok(true)
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.lock.as_ref() == Some(expected) {
            inner.lock = Some(lock.clone());
            Ok(true)
        } else {
            Ok(false)
        }
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.lock.as_ref() == Some(expected) {
            inner.lock = None;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.lock = None;
        Ok(())
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let revisions = inner
            .history
            .iter()
            .rev()
            .map(|(version, state)| Revision {
                version: version.clone(),
                serial: Some(state.serial),
                written_at: state.written_at.clone(),
                written_by: state.written_by.clone(),
            })
            .collect();
        Ok(revisions)
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let found = inner
            .history
            .iter()
            .find(|(v, _)| v == version)
            .map(|(_, state)| state.clone());
        Ok(found)
    }
}
