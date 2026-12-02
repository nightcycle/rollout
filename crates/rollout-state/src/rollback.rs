use crate::format::State;
use crate::lock::{acquire_lock, release_lock};
use crate::store::{StateStore, StoreError};

/// Why a rollback did not happen.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RollbackError {
    /// The store has no such revision, or no longer keeps it.
    #[error("there is no revision `{0}`")]
    NoSuchRevision(String),
    /// The revision is already the current state.
    #[error("revision `{0}` is already the current state")]
    AlreadyCurrent(String),
    /// The stored state is no longer the version the caller showed (and kept) before it asked
    /// for the replacement. Nothing was written.
    #[error("the state changed after it was shown; nothing was replaced")]
    Changed,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// What a rollback did.
#[derive(Debug, Clone, PartialEq)]
pub struct RolledBack {
    /// The version that was current before, if there was any state.
    pub replaced: Option<String>,
    /// The revision whose contents were restored.
    pub restored: String,
    /// The version the restored state was saved as.
    pub version: String,
    /// The state as saved.
    pub state: State,
}

/// What a rollback needs besides the store and the revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RollbackOptions<'a> {
    pub lock_owner: &'a str,
    /// The current Unix time in seconds, and how long the lock lasts.
    pub now: u64,
    pub lock_seconds: u64,
    pub written_by: &'a str,
    pub written_at: &'a str,
}

/// Write an old revision back as a new one. History is kept: nothing is deleted, and the
/// rollback is itself a new revision that can be rolled back.
pub async fn rollback<S: StateStore>(
    store: &S,
    revision: &str,
    options: &RollbackOptions<'_>,
) -> Result<RolledBack, RollbackError> {
    rollback_core(store, revision, None, options).await
}

/// [`rollback`] for a caller that showed the current state first: the replacement is made only if
/// the stored state is still `shown` (the version it read, `None` for no state at all). If it is
/// not, nothing is written and the result is [`RollbackError::Changed`].
pub async fn rollback_shown<S: StateStore>(
    store: &S,
    revision: &str,
    shown: Option<&str>,
    options: &RollbackOptions<'_>,
) -> Result<RolledBack, RollbackError> {
    rollback_core(store, revision, Some(shown), options).await
}

async fn rollback_core<S: StateStore>(
    store: &S,
    revision: &str,
    shown: Option<Option<&str>>,
    options: &RollbackOptions<'_>,
) -> Result<RolledBack, RollbackError> {
    acquire_lock(
        store,
        options.lock_owner,
        options.now,
        options.lock_seconds,
        Some("rollback"),
    )
    .await?;

    let result = rollback_locked(store, revision, shown, options).await;
    let _ = release_lock(store, options.lock_owner).await;
    result
}

/// Write `state` as the new current state, under the lock, with the serial raised: the same
/// replacement a rollback makes, for a state that came from a file instead of a revision. History
/// is kept. `from` names it in the result (`RolledBack::restored`).
pub async fn restore<S: StateStore>(
    store: &S,
    state: State,
    from: &str,
    options: &RollbackOptions<'_>,
) -> Result<RolledBack, RollbackError> {
    restore_core(store, state, from, None, options).await
}

/// [`restore`] for a caller that showed the current state first: see [`rollback_shown`].
pub async fn restore_shown<S: StateStore>(
    store: &S,
    state: State,
    from: &str,
    shown: Option<&str>,
    options: &RollbackOptions<'_>,
) -> Result<RolledBack, RollbackError> {
    restore_core(store, state, from, Some(shown), options).await
}

async fn restore_core<S: StateStore>(
    store: &S,
    state: State,
    from: &str,
    shown: Option<Option<&str>>,
    options: &RollbackOptions<'_>,
) -> Result<RolledBack, RollbackError> {
    acquire_lock(
        store,
        options.lock_owner,
        options.now,
        options.lock_seconds,
        Some("restore"),
    )
    .await?;
    let result = match store.read().await {
        Ok(current) if !is_shown(&current, shown) => Err(RollbackError::Changed),
        Ok(current) => replace_current(store, current, state, from, options).await,
        Err(error) => Err(error.into()),
    };
    let _ = release_lock(store, options.lock_owner).await;
    result
}

/// Whether the stored state is the one the caller showed. A caller that showed nothing (`None`)
/// accepts whatever is stored.
fn is_shown(current: &Option<crate::store::Versioned<State>>, shown: Option<Option<&str>>) -> bool {
    shown.is_none_or(|version| current.as_ref().map(|v| v.version.as_str()) == version)
}

async fn rollback_locked<S: StateStore>(
    store: &S,
    revision: &str,
    shown: Option<Option<&str>>,
    options: &RollbackOptions<'_>,
) -> Result<RolledBack, RollbackError> {
    let current = store.read().await?;
    if !is_shown(&current, shown) {
        return Err(RollbackError::Changed);
    }
    let Some(target) = store.read_version(revision).await? else {
        return Err(RollbackError::NoSuchRevision(revision.to_owned()));
    };
    replace_current(store, current, target, revision, options).await
}

async fn replace_current<S: StateStore>(
    store: &S,
    current: Option<crate::store::Versioned<State>>,
    mut target: State,
    revision: &str,
    options: &RollbackOptions<'_>,
) -> Result<RolledBack, RollbackError> {
    if let Some(existing) = &current
        && target.resources == existing.value.resources
    {
        return Err(RollbackError::AlreadyCurrent(revision.to_owned()));
    }

    // A create that was started and not recorded is still unknown after a rollback: the older
    // revision cannot know about it, and forgetting it would let the item be created again.
    if let Some(existing) = &current {
        for (address, entry) in &existing.value.pending {
            target
                .pending
                .entry(address.clone())
                .or_insert_with(|| entry.clone());
        }
    }
    target.serial = current.as_ref().map_or(0, |v| v.value.serial);
    target.stamp(options.written_by, options.written_at);

    let replaced = current.map(|v| v.version);
    let version = store.write(&target, replaced.as_deref()).await?;

    Ok(RolledBack {
        replaced,
        restored: revision.to_owned(),
        version,
        state: target,
    })
}
