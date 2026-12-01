//! The command layer's two possible stores. No dynamic dispatch is needed for
//! StateStore's asynchronous methods.

use rollout_http::{Clock, Transport};
use rollout_state::{
    DataStoreBackend, FileStore, LockRecord, Revision, State, StateStore, StoreError, Versioned,
};

pub(crate) enum ProjectStore<T: Transport, C: Clock> {
    Local(FileStore),
    DataStore(DataStoreBackend<T, C>),
}

impl<T: Transport, C: Clock> StateStore for ProjectStore<T, C> {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        match self {
            Self::Local(store) => store.read().await,
            Self::DataStore(store) => store.read().await,
        }
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        match self {
            Self::Local(store) => store.write(state, expected).await,
            Self::DataStore(store) => store.write(state, expected).await,
        }
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        match self {
            Self::Local(store) => store.read_lock().await,
            Self::DataStore(store) => store.read_lock().await,
        }
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.create_lock(lock).await,
            Self::DataStore(store) => store.create_lock(lock).await,
        }
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.replace_lock(lock, expected).await,
            Self::DataStore(store) => store.replace_lock(lock, expected).await,
        }
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.remove_lock(expected).await,
            Self::DataStore(store) => store.remove_lock(expected).await,
        }
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        match self {
            Self::Local(store) => store.delete_lock().await,
            Self::DataStore(store) => store.delete_lock().await,
        }
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        match self {
            Self::Local(store) => store.history().await,
            Self::DataStore(store) => store.history().await,
        }
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        match self {
            Self::Local(store) => store.read_version(version).await,
            Self::DataStore(store) => store.read_version(version).await,
        }
    }
}
