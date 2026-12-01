use std::fmt;
use std::future::Future;

use serde::{Deserialize, Serialize};

use crate::format::{State, StateError};

/// A value plus the storage's opaque version of it (an etag or revision ID).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versioned<T> {
    pub value: T,
    pub version: String,
}

/// Information recorded when a run holds the state lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockRecord {
    pub owner: String,
    /// Unix timestamp in seconds when the lock was acquired.
    pub acquired_at: u64,
    /// Unix timestamp in seconds when the lock expires.
    pub expires_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl fmt::Display for LockRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (expires at {})", self.owner, self.expires_at)
    }
}

/// Summary of one historical state revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub version: String,
    /// The state's serial at this revision, when the store can tell without reading the revision.
    /// A data store's list of revisions carries no contents, so there it is `None`.
    pub serial: Option<u64>,
    pub written_at: String,
    pub written_by: String,
}

/// Error returned by a [`StateStore`] operation or lock helper.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// The stored version is not the one the caller expected. Someone else wrote in between.
    #[error("state version conflict: expected {expected:?}, found {found:?}")]
    Conflict {
        expected: Option<String>,
        found: Option<String>,
    },
    /// The lock is held by someone else and has not expired.
    #[error("state is locked by {holder}")]
    Locked { holder: LockRecord },
    #[error("corrupt state storage: {0}")]
    Corrupt(String),
    /// The stored lock record cannot be read as a lock (a crash left it half written, or
    /// something else wrote there). It is neither held nor free: only a person can say, and
    /// `rollout state unlock --force` removes it. The text says what was wrong with it.
    #[error("the lock record is damaged ({0})")]
    LockDamaged(String),
    #[error("state storage I/O error: {0}")]
    Io(String),
    #[error(transparent)]
    State(#[from] StateError),
}

/// Where state is kept. Every method is one storage operation; none of them contains policy.
pub trait StateStore: Send + Sync {
    /// `None` when no state has been written yet.
    fn read(&self) -> impl Future<Output = Result<Option<Versioned<State>>, StoreError>> + Send;

    /// Write only if the stored version equals `expected` (`None` means "nothing stored yet").
    /// Returns the new version.
    fn write(
        &self,
        state: &State,
        expected: Option<&str>,
    ) -> impl Future<Output = Result<String, StoreError>> + Send;

    fn read_lock(&self) -> impl Future<Output = Result<Option<LockRecord>, StoreError>> + Send;

    /// Create the lock only if none exists. Returns `false` if one already exists.
    fn create_lock(
        &self,
        lock: &LockRecord,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send;

    /// Replace the stored lock with `lock`, in one step, only if the lock stored is exactly
    /// `expected` (every field). Returns `false`, changing nothing, when there is no lock, the lock
    /// is not `expected` (someone else's, or this owner's with another expiry, which says it was
    /// taken over or renewed since it was read), or the lock changed while this call ran.
    fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send;

    /// Remove the lock, in one step, only if the lock stored is exactly `expected`. Returns
    /// `false`, changing nothing, when there is no lock, it is not `expected`, or it changed while
    /// this call ran. After a `true`, [`StateStore::read_lock`] gives `None` and
    /// [`StateStore::create_lock`] succeeds.
    fn remove_lock(
        &self,
        expected: &LockRecord,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send;

    /// Remove the lock, whoever holds it, and whatever it holds. Removing a lock that does not
    /// exist is not an error. Only for a person clearing a lock by hand: a run uses
    /// [`StateStore::remove_lock`].
    fn delete_lock(&self) -> impl Future<Output = Result<(), StoreError>> + Send;

    /// Past versions, newest first. A store that keeps no history returns an empty list.
    fn history(&self) -> impl Future<Output = Result<Vec<Revision>, StoreError>> + Send;

    /// The state as it was at `version`, if the store still has it.
    fn read_version(
        &self,
        version: &str,
    ) -> impl Future<Output = Result<Option<State>, StoreError>> + Send;
}
