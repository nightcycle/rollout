//! The command layer's two possible stores. No dynamic dispatch is needed for
//! StateStore's asynchronous methods.

use rollout_engine::doctor::STATE_STORE_ADVICE;
use rollout_http::{Clock, Transport};
use rollout_state::{
    DataStoreBackend, FileStore, LockRecord, Revision, SendLimit, State, StateStore, StoreError,
    Versioned,
};

pub(crate) enum ProjectStore<T: Transport, C: Clock> {
    Local(FileStore),
    DataStore(DataStoreBackend<T, C>),
}

/// What is added to a failure of the data store that was Roblox refusing the API key (401 or 403),
/// so the person reading it knows what to do. The data store's error carries Roblox's answer as
/// text (`<operation>: HTTP <status>: <message>`), and that is what is read here.
pub(crate) fn explain_refusal(error: StoreError) -> StoreError {
    match error {
        StoreError::Io(text) if text.contains(": HTTP 401:") || text.contains(": HTTP 403:") => {
            StoreError::Io(format!(
                "{}. Roblox refused the API key for this project's data store: {STATE_STORE_ADVICE}.",
                text.trim_end().trim_end_matches(['.', ':']).trim_end()
            ))
        }
        other => other,
    }
}

impl<T: Transport, C: Clock> StateStore for ProjectStore<T, C> {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        match self {
            Self::Local(store) => store.read().await,
            Self::DataStore(store) => store.read().await.map_err(explain_refusal),
        }
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        match self {
            Self::Local(store) => store.write(state, expected).await,
            Self::DataStore(store) => store.write(state, expected).await.map_err(explain_refusal),
        }
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        match self {
            Self::Local(store) => store.read_lock().await,
            Self::DataStore(store) => store.read_lock().await.map_err(explain_refusal),
        }
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.create_lock(lock).await,
            Self::DataStore(store) => store.create_lock(lock).await.map_err(explain_refusal),
        }
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.replace_lock(lock, expected).await,
            Self::DataStore(store) => store
                .replace_lock(lock, expected)
                .await
                .map_err(explain_refusal),
        }
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.remove_lock(expected).await,
            Self::DataStore(store) => store.remove_lock(expected).await.map_err(explain_refusal),
        }
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        match self {
            Self::Local(store) => store.delete_lock().await,
            Self::DataStore(store) => store.delete_lock().await.map_err(explain_refusal),
        }
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        match self {
            Self::Local(store) => store.history().await,
            Self::DataStore(store) => store.history().await.map_err(explain_refusal),
        }
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        match self {
            Self::Local(store) => store.read_version(version).await,
            Self::DataStore(store) => store.read_version(version).await.map_err(explain_refusal),
        }
    }

    // The three calls a run holds to its lease. They are forwarded, not left to the defaults: a
    // default would drop the limit, and the data store would send what it was never to send.
    async fn write_by(
        &self,
        state: &State,
        expected: Option<&str>,
        limit: &SendLimit,
    ) -> Result<String, StoreError> {
        match self {
            Self::Local(store) => store.write_by(state, expected, limit).await,
            Self::DataStore(store) => store
                .write_by(state, expected, limit)
                .await
                .map_err(explain_refusal),
        }
    }

    async fn read_lock_by(&self, limit: &SendLimit) -> Result<Option<LockRecord>, StoreError> {
        match self {
            Self::Local(store) => store.read_lock_by(limit).await,
            Self::DataStore(store) => store.read_lock_by(limit).await.map_err(explain_refusal),
        }
    }

    async fn replace_lock_by(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
        limit: &SendLimit,
    ) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.replace_lock_by(lock, expected, limit).await,
            Self::DataStore(store) => store
                .replace_lock_by(lock, expected, limit)
                .await
                .map_err(explain_refusal),
        }
    }
}

#[cfg(test)]
#[path = "state_store_tests.rs"]
mod tests;
