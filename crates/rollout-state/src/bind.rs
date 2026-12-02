use crate::format::State;
use crate::lock::{acquire_lock, release_lock};
use crate::rollback::RollbackOptions;
use crate::store::{StateStore, StoreError};

/// Why a binding was not made or forgotten.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BindError {
    /// A singleton, such as `experience`, is always the experience: there is nothing to adopt.
    #[error(
        "`{0}` cannot be bound or unbound by hand: only labelled resources, such as assets.logo, can"
    )]
    NotLabelled(String),
    #[error("the ID to bind must not be empty")]
    EmptyId,
    /// The address already stands for an item.
    #[error(
        "`{address}` is already bound to {id}; run `rollout state unbind {address}` first if it should stand for something else"
    )]
    AlreadyBound { address: String, id: String },
    /// State has no binding for the address.
    #[error("`{0}` is not bound in state, so there is nothing to forget")]
    NotBound(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// What a bind or an unbind did.
#[derive(Debug, Clone, PartialEq)]
pub struct Rebound {
    /// The ID the address was bound to (unbind) or is now bound to (bind).
    pub id: String,
    /// The version that was current before, or `None` when there was no state.
    pub replaced: Option<String>,
    /// The version the new state was saved as.
    pub version: String,
    /// The state as saved.
    pub state: State,
    /// The address had a pending create (a create whose outcome was never recorded), and that
    /// entry is gone now. For an unbind of an address that was only pending, `id` is empty.
    pub cleared_pending: bool,
}

/// `section.label` with both parts non-empty.
fn labelled(address: &str) -> Result<(), BindError> {
    match address.split_once('.') {
        Some((section, label)) if !section.is_empty() && !label.is_empty() => Ok(()),
        _ => Err(BindError::NotLabelled(address.to_owned())),
    }
}

/// Whether the address has a section before its first dot.
fn has_section(address: &str) -> bool {
    matches!(address.split_once('.'), Some((section, _)) if !section.is_empty())
}

/// An address as a person types it for a command: a section, a dot and a label. A label that is
/// empty or only white space is not a label, and a project that has one is refused where it is
/// read; but an older run may have left such an address in state (a binding or a pending create,
/// under the address exactly as stored, `passes.` for the label ``), and it must be possible to
/// name it to settle it. So the address is accepted when state holds it as it is.
fn nameable(state: &State, address: &str) -> Result<(), BindError> {
    if state.resource(address).is_some() || state.is_pending(address) {
        // Only the section must be there, as for any other address.
        return match address.split_once('.') {
            Some((section, _)) if !section.is_empty() => Ok(()),
            _ => Err(BindError::NotLabelled(address.to_owned())),
        };
    }
    labelled(address)
}

/// Record that `address` stands for the existing Roblox item `id`, so rollout manages it from
/// then on without creating it, and save the result as a new revision. Makes no request. The
/// address must have a section and a label, the ID must not be empty, and the address must not
/// be bound already. With no saved state yet, the binding starts one.
///
/// The state is read and written under the lock, and the lock is released whatever the result.
pub async fn bind_binding<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    // Whether the label may be blank depends on state, which is read under the lock.
    if !has_section(address) {
        return Err(BindError::NotLabelled(address.to_owned()));
    }
    let id = id.trim();
    if id.is_empty() {
        return Err(BindError::EmptyId);
    }
    acquire_lock(
        store,
        options.lock_owner,
        options.now,
        options.lock_seconds,
        Some("state bind"),
    )
    .await?;
    let result = bind_locked(store, address, id, options).await;
    let _ = release_lock(store, options.lock_owner).await;
    result
}

async fn bind_locked<S: StateStore>(
    store: &S,
    address: &str,
    id: &str,
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    let current = store.read().await?;
    let (mut state, replaced) = match current {
        Some(current) => (current.value, Some(current.version)),
        None => (State::new(), None),
    };
    nameable(&state, address)?;
    // An address with a pending create may be bound already: a replacement started creating the
    // new item while the old one was bound. Adopting the new item rebinds it.
    let cleared_pending = state.is_pending(address);
    if let Some(bound) = state.resource(address)
        && !cleared_pending
    {
        return Err(BindError::AlreadyBound {
            address: address.to_owned(),
            id: bound.id.clone(),
        });
    }
    state.bind(address, id);
    // The person has said which item the address stands for: that settles a pending create even
    // when the ID is the one the address already had.
    state.clear_pending(address);
    state.stamp(options.written_by, options.written_at);
    let version = store.write(&state, replaced.as_deref()).await?;
    Ok(Rebound {
        id: id.to_owned(),
        replaced,
        version,
        state,
        cleared_pending,
    })
}

/// Forget the binding of `address`, with its file bindings, and save the result as a new
/// revision. Changes nothing on Roblox and makes no request. The address must be bound, or have a
/// pending create (a create whose outcome was never recorded), which this clears.
///
/// The state is read and written under the lock, and the lock is released whatever the result.
pub async fn unbind_binding<S: StateStore>(
    store: &S,
    address: &str,
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    if !has_section(address) {
        return Err(BindError::NotLabelled(address.to_owned()));
    }
    acquire_lock(
        store,
        options.lock_owner,
        options.now,
        options.lock_seconds,
        Some("state unbind"),
    )
    .await?;
    let result = unbind_locked(store, address, options).await;
    let _ = release_lock(store, options.lock_owner).await;
    result
}

async fn unbind_locked<S: StateStore>(
    store: &S,
    address: &str,
    options: &RollbackOptions<'_>,
) -> Result<Rebound, BindError> {
    let Some(current) = store.read().await? else {
        return Err(BindError::NotBound(address.to_owned()));
    };
    let mut state = current.value;
    // An address that is not held in state is unbound, whatever its label looks like, so the
    // answer for it is the one for any address that is not bound.
    if state.resource(address).is_some() || state.is_pending(address) {
        nameable(&state, address)?;
    } else {
        labelled(address)?;
    }
    let cleared_pending = state.clear_pending(address);
    let id = match state.unbind(address) {
        Some(forgotten) => forgotten.id,
        None if cleared_pending => String::new(),
        None => return Err(BindError::NotBound(address.to_owned())),
    };
    state.stamp(options.written_by, options.written_at);
    let version = store.write(&state, Some(&current.version)).await?;
    Ok(Rebound {
        id,
        replaced: Some(current.version),
        version,
        state,
        cleared_pending,
    })
}
