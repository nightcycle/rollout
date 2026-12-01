use crate::store::{LockRecord, StateStore, StoreError};

const MAX_RACE_ATTEMPTS: usize = 3;

/// Take the lock for `owner` until `now + ttl_seconds`.
///
/// - No lock: create it.
/// - A lock held by the same owner: replace it, extending the expiry.
/// - A lock whose `expires_at` is at or before `now`: take it over.
/// - Anything else: [`StoreError::Locked`].
///
/// If another process wins the race to create the lock, the result is [`StoreError::Locked`]
/// with that holder.
pub async fn acquire_lock<S: StateStore>(
    store: &S,
    owner: &str,
    now: u64,
    ttl_seconds: u64,
    note: Option<&str>,
) -> Result<LockRecord, StoreError> {
    let desired = LockRecord {
        owner: owner.to_owned(),
        acquired_at: now,
        expires_at: now.saturating_add(ttl_seconds),
        note: note.map(str::to_owned),
    };

    for _ in 0..MAX_RACE_ATTEMPTS {
        if let Some(existing) = store.read_lock().await? {
            if existing.owner != owner && existing.expires_at > now {
                return Err(StoreError::Locked { holder: existing });
            }
            store.delete_lock().await?;
        }

        if store.create_lock(&desired).await? {
            return Ok(desired);
        }

        if let Some(holder) = store.read_lock().await? {
            return Err(StoreError::Locked { holder });
        }
    }

    Err(StoreError::Io(
        "could not acquire lock due to concurrent modification".to_owned(),
    ))
}

/// Remove the lock if `owner` holds it. Returns `false`, and leaves the lock alone, if someone
/// else holds it or there is none.
pub async fn release_lock<S: StateStore>(store: &S, owner: &str) -> Result<bool, StoreError> {
    if let Some(existing) = store.read_lock().await?
        && existing.owner == owner
    {
        store.delete_lock().await?;
        return Ok(true);
    }
    Ok(false)
}

/// Extend the lock `owner` holds so it expires at `now + seconds`. Returns `true` when the lock
/// was still this owner's and has been replaced. Returns `false`, and changes nothing, when there
/// is no lock or it is someone else's.
///
/// A store can only create a lock that does not exist and delete one, so a renewal deletes the
/// lock and creates it again. For that instant there is no lock, and another run could take it. So
/// the lock is read again afterwards, and a lock that is not this owner's makes the result `false`.
pub async fn renew_lock<S: StateStore>(
    store: &S,
    owner: &str,
    now: u64,
    seconds: u64,
) -> Result<bool, StoreError> {
    let Some(existing) = store.read_lock().await? else {
        return Ok(false);
    };
    if existing.owner != owner {
        return Ok(false);
    }
    let renewed = LockRecord {
        expires_at: now.saturating_add(seconds),
        ..existing
    };
    store.delete_lock().await?;
    if store.create_lock(&renewed).await? {
        return Ok(true);
    }
    let held = store.read_lock().await?;
    Ok(held.is_some_and(|lock| lock.owner == owner))
}
