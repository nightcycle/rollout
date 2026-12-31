use std::fmt;
use std::future::Future;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::format::{State, StateError};

/// A value plus the storage's opaque version of it (an etag or revision ID).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versioned<T> {
    pub value: T,
    pub version: String,
}

/// How long past a lock's expiry another run's clock must read before the lock counts as expired:
/// to be taken over, to be seen by a plan as free of a live run, and to be removed by
/// `rollout state unlock` without `--force`. A run judges another run's lease by its own clock, and
/// the holder stops sending by its own, so a taker whose clock is ahead could otherwise take the
/// lock, or plan, while the holder is still at work. One constant, used wherever a lock is judged
/// expired; there is no setting for it. A holder's own view of its lease is unchanged.
pub const LOCK_GRACE_SECONDS: u64 = 60;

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

impl LockRecord {
    /// The Unix second from which another run may treat this lock as expired: its expiry and the
    /// grace ([`LOCK_GRACE_SECONDS`]) after it.
    pub fn takeover_at(&self) -> u64 {
        self.expires_at.saturating_add(LOCK_GRACE_SECONDS)
    }

    /// Whether a run whose clock reads `now` (Unix seconds) may treat this lock as expired: take it
    /// over, plan as if it were not there, or remove it without `--force`. Until then it is held,
    /// even though its expiry has passed.
    pub fn can_be_taken_over(&self, now: u64) -> bool {
        now >= self.takeover_at()
    }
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
    /// A run was to take over the expired lock it had seen (held by `owner`, its lease ended at
    /// `expires_at`), and the lock is no longer that record: it was renewed, released, or taken by
    /// another run. Nothing was taken.
    #[error("the lock is no longer the record that was seen (it was {owner}'s, to {expires_at})")]
    LockMoved { owner: String, expires_at: u64 },
    #[error("corrupt state storage: {0}")]
    Corrupt(String),
    /// The stored lock record cannot be read as a lock (a crash left it half written, or
    /// something else wrote there). It is neither held nor free: only a person can say, and
    /// `rollout state unlock --force` removes it. The text says what was wrong with it.
    #[error("the lock record is damaged ({0})")]
    LockDamaged(String),
    #[error("state storage I/O error: {0}")]
    Io(String),
    /// A save of the state failed, and it may have been made all the same: an attempt of the request
    /// ended in a transport error or a server error (or the answer that came was to a retry of
    /// one), so Roblox may have carried it out and the state stored may be the one that was sent.
    /// Unlike [`StoreError::Conflict`] and a failure that is a plain refusal ([`StoreError::Io`]),
    /// which say that nothing was saved, this says that nobody can tell. A caller that has changed
    /// other things for the save does not put them back, because a state that was saved depends on
    /// them. `reason` says what happened. `another_state_stored` is whether the entry was read
    /// afterwards and found to hold a state that is not the one that was sent: the version it
    /// carries then says nothing of whether this save was made.
    #[error("{reason}")]
    SaveUnknown {
        reason: String,
        another_state_stored: bool,
    },
    #[error(transparent)]
    State(#[from] StateError),
}

/// The latest a request of a store may still be sent, for a caller that holds its calls to a lease
/// (`docs/06`). Both times are on the clocks of the client a data store sends through, which is the
/// client the caller measures its lease on: a monotonic time, as [`CallOptions::dispatch_by`] says,
/// and a Unix second on the wall clock. A request is not sent, or sent again after a retry wait, at
/// or after either. A request already sent is not interrupted. The default has no limit.
///
/// [`CallOptions::dispatch_by`]: rbx_web::client::CallOptions::dispatch_by
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SendLimit {
    /// A time on the client's monotonic clock (`Client::clock_now`).
    pub monotonic: Option<Duration>,
    /// A Unix second on the client's wall clock (`Client::wall_secs`).
    pub wall: Option<u64>,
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

    /// As [`StateStore::write`], for a caller whose lease ends: a store that sends requests
    /// (the data store) sends none, and retries none, at or after `limit`, and the call then fails.
    /// A store that sends nothing over a network ignores it, as the default does.
    fn write_by(
        &self,
        state: &State,
        expected: Option<&str>,
        limit: &SendLimit,
    ) -> impl Future<Output = Result<String, StoreError>> + Send {
        let _ = limit;
        self.write(state, expected)
    }

    /// As [`StateStore::read_lock`], held to `limit` as [`StateStore::write_by`] is.
    fn read_lock_by(
        &self,
        limit: &SendLimit,
    ) -> impl Future<Output = Result<Option<LockRecord>, StoreError>> + Send {
        let _ = limit;
        self.read_lock()
    }

    /// As [`StateStore::replace_lock`], held to `limit` as [`StateStore::write_by`] is: every
    /// request the replacement makes is.
    fn replace_lock_by(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
        limit: &SendLimit,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send {
        let _ = limit;
        self.replace_lock(lock, expected)
    }
}
