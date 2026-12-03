use crate::format::State;
use crate::lock::{acquire_lock, release_lock};
use crate::rollback::RollbackOptions;
use crate::store::{StateStore, StoreError};

/// Why a binding was not moved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MoveError {
    /// A singleton, such as `experience`, has no label to change.
    #[error(
        "`{0}` cannot be moved: only labelled resources, such as passes.vip, can be given a new label"
    )]
    NotLabelled(String),
    #[error(
        "`{from}` and `{to}` are in different sections; a binding can only move within its section"
    )]
    DifferentSections { from: String, to: String },
    #[error("`{0}` is both the old and the new address; there is nothing to move")]
    SameAddress(String),
    /// State has no binding for the address to move from.
    #[error("`{0}` is not bound in state, so there is nothing to move")]
    NotBound(String),
    /// State already has a binding for the address to move to.
    #[error("`{0}` is already bound in state; it would be overwritten")]
    AlreadyBound(String),
    /// A create for the address was started and its outcome is not recorded. Its entry stays at
    /// the address, so moving the binding would separate the two. The address may be bound too (a
    /// replacement was started, and it is bound to the item it would replace), and then `bind`
    /// needs `--force` to adopt the new item, or the old ID again to keep the old one.
    #[error(
        "`{0}` has a create whose outcome is not recorded, so it cannot be moved or moved onto. Settle it first. If {0} is not bound: `rollout state bind {0} <id>` if the item exists on Roblox, or `rollout state unbind {0}` if it does not. If {0} is bound to an item (a replacement was started: rollout state show says so): `rollout state bind {0} <id> --force` if the new item exists on Roblox (the item it is bound to then stays there, unmanaged), or `rollout state bind {0} <the ID it is bound to>` if it does not, which keeps the binding and clears the entry."
    )]
    Pending(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// What a move did.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    /// The version that was current before the move.
    pub replaced: String,
    /// The version the new state was saved as.
    pub version: String,
    /// The state as saved.
    pub state: State,
}

/// Splits `section.label`. `None` for a singleton, or when either part is empty.
fn split(address: &str) -> Option<(&str, &str)> {
    address
        .split_once('.')
        .filter(|(section, label)| !section.is_empty() && !label.is_empty())
}

/// Check that a binding may move from one address to the other, before touching the store.
fn check_addresses(from: &str, to: &str) -> Result<(), MoveError> {
    let Some((from_section, _)) = split(from) else {
        return Err(MoveError::NotLabelled(from.to_owned()));
    };
    let Some((to_section, _)) = split(to) else {
        return Err(MoveError::NotLabelled(to.to_owned()));
    };
    if from_section != to_section {
        return Err(MoveError::DifferentSections {
            from: from.to_owned(),
            to: to.to_owned(),
        });
    }
    if from == to {
        return Err(MoveError::SameAddress(from.to_owned()));
    }
    Ok(())
}

/// Move the binding of `from` to `to`, keeping its ID and its file bindings, and save the result
/// as a new revision. Changes nothing on Roblox. The two addresses must be in the same section,
/// `from` must be bound and `to` must not be, and neither may have a pending create (a create
/// whose outcome was never recorded): the entry would stay behind at the old address, and the
/// next plan would offer to create the item again. The person settles it first, with `rollout
/// state bind` or `unbind`.
///
/// The state is read and written under the lock, so a rename cannot slip between an apply's read
/// and its save. The lock is released whatever the result.
pub async fn move_binding<S: StateStore>(
    store: &S,
    from: &str,
    to: &str,
    options: &RollbackOptions<'_>,
) -> Result<Moved, MoveError> {
    check_addresses(from, to)?;
    acquire_lock(
        store,
        options.lock_owner,
        options.now,
        options.lock_seconds,
        Some("state mv"),
    )
    .await?;

    let result = move_locked(store, from, to, options).await;
    let _ = release_lock(store, options.lock_owner).await;
    result
}

async fn move_locked<S: StateStore>(
    store: &S,
    from: &str,
    to: &str,
    options: &RollbackOptions<'_>,
) -> Result<Moved, MoveError> {
    let Some(current) = store.read().await? else {
        return Err(MoveError::NotBound(from.to_owned()));
    };
    let mut state = current.value;
    // A pending create stays at its address when a binding moves, which would leave the entry
    // that guards against a second create beside the wrong binding, or none. Either address.
    for address in [from, to] {
        if state.is_pending(address) {
            return Err(MoveError::Pending(address.to_owned()));
        }
    }
    if state.resource(from).is_none() {
        return Err(MoveError::NotBound(from.to_owned()));
    }
    if state.resource(to).is_some() {
        return Err(MoveError::AlreadyBound(to.to_owned()));
    }
    if !state.rename(from, to) {
        return Err(MoveError::NotBound(from.to_owned()));
    }
    state.stamp(options.written_by, options.written_at);
    let version = store.write(&state, Some(&current.version)).await?;
    Ok(Moved {
        replaced: current.version,
        version,
        state,
    })
}
