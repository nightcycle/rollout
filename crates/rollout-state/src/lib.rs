//! rollout's state: the format, conditional writes, the lock, and storage backends.
//!
//! See `docs/06-state.md`.

mod bind;
mod datastore;
mod file;
mod format;
mod lock;
mod memory;
mod mv;
mod rollback;
mod store;
mod time;

#[cfg(test)]
mod adopt_tests;
#[cfg(test)]
mod bind_tests;
#[cfg(test)]
mod datastore_tests;
#[cfg(test)]
mod file_exclusion_tests;
#[cfg(test)]
mod lock_retry_tests;
#[cfg(test)]
mod lock_tests;
#[cfg(test)]
mod mv_tests;
#[cfg(test)]
mod pending_tests;
#[cfg(test)]
mod retried_save_tests;
#[cfg(test)]
mod rollback_tests;
#[cfg(test)]
mod tests;

pub use bind::{
    BindError, BindKind, Rebound, bind_binding, bind_binding_as, bind_binding_with_files,
    rebind_binding, rebind_binding_with_files, unbind_binding,
};
pub use datastore::{DATA_STORE_OPERATIONS, DataStoreBackend, DataStoreNames};
pub use file::FileStore;
pub use format::{
    FORMAT, FileBinding, LoadWarning, PendingCreate, ResourceState, State, StateError,
    UNREAD_FILE_IDENTITY, is_record_address,
};
pub use lock::{
    SeenLock, acquire_lock, acquire_lock_over, new_lock_owner, release_lock, renew_lock,
    renew_lock_by,
};
pub use memory::MemoryStore;
pub use mv::{MoveError, Moved, move_binding};
pub use rollback::{
    RollbackError, RollbackOptions, RolledBack, restore, restore_shown, rollback, rollback_shown,
};
pub use store::{
    LOCK_GRACE_SECONDS, LockRecord, Revision, SendLimit, StateStore, StoreError, Versioned,
};
pub use time::rfc3339_utc;
