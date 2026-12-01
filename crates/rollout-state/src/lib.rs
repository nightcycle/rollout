//! rollout's state: the format, conditional writes, the lock, and local backends.
//!
//! See `docs/06-state.md`.

mod file;
mod format;
mod lock;
mod memory;
mod store;

#[cfg(test)]
mod tests;

pub use file::FileStore;
pub use format::{FORMAT, FileBinding, LoadWarning, ResourceState, State, StateError};
pub use lock::{acquire_lock, release_lock};
pub use memory::MemoryStore;
pub use store::{LockRecord, Revision, StateStore, StoreError, Versioned};
