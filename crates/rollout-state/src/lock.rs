use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::store::{LockRecord, StateStore, StoreError};

const MAX_RACE_ATTEMPTS: usize = 3;

/// A name for one run of a command that takes the lock: `rollout-<pid>-<unix second>-<32 hex
/// digits>`. No other run has it, however many machines run at once.
///
/// The readable prefix says which process and when, for a person reading `lock.json`. The last
/// part is 128 bits that differ for every call: it is two hashes from `std`'s `RandomState`,
/// whose keys the standard library takes from the operating system's random number generator
/// when the process first needs them (`getrandom`, `BCryptGenRandom` or the platform's
/// equivalent), over a counter, the clock in nanoseconds and the process ID. Nothing in the name
/// can be guessed from outside the process, and two processes with the same PID started in the
/// same second still draw different keys. No dependency is needed.
///
/// A matching owner is treated as the same run ([`acquire_lock`]), so this is the one place
/// every command makes its owner.
pub fn new_lock_owner(now: u64) -> String {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let pid = std::process::id();
    let draw = |salt: u8| -> u64 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u8(salt);
        hasher.write_u64(call);
        hasher.write_u128(nanos);
        hasher.write_u32(pid);
        hasher.finish()
    };
    format!("rollout-{pid}-{now}-{:016x}{:016x}", draw(1), draw(2))
}

/// Take the lock for `owner` until `now + ttl_seconds`.
///
/// - No lock: create it.
/// - A live lock held by the same owner: refresh it. Owners are unique to a run
///   ([`new_lock_owner`]), so a match is the same run asking again (a retried call whose first
///   answer was lost, say), never another run. The refresh
///   never shortens the expiry, so a repeated request cannot turn a lease into a shorter one.
///   Renewing a lease on purpose is [`renew_lock`].
/// - A lock whose `expires_at` is at or before `now`: take it over.
/// - Anything else: [`StoreError::Locked`].
///
/// Taking over, and replacing a lock of the same owner, is one [`StateStore::replace_lock`] call
/// that names the record this function read: it succeeds only if the lock is still exactly that
/// record. Two runs that both read the same expired lock cannot both take it: the second one's
/// call finds the first one's lock there and fails, and this function then reports that lock as
/// the holder. A lock that was renewed after it was read is not taken either.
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
        match store.read_lock().await? {
            Some(existing) => {
                if existing.owner != owner && existing.expires_at > now {
                    return Err(StoreError::Locked { holder: existing });
                }
                let replacement = if existing.owner == owner && existing.expires_at > now {
                    LockRecord {
                        expires_at: existing.expires_at.max(desired.expires_at),
                        ..desired.clone()
                    }
                } else {
                    desired.clone()
                };
                if store.replace_lock(&replacement, &existing).await? {
                    return Ok(replacement);
                }
                // The lock changed after it was read. Read it again: it is now someone's live
                // lock (reported as the holder), or it is gone, or it is expired again.
            }
            None => {
                if store.create_lock(&desired).await? {
                    return Ok(desired);
                }
                if let Some(holder) = store.read_lock().await? {
                    return Err(StoreError::Locked { holder });
                }
            }
        }
    }

    Err(StoreError::Io(
        "could not acquire lock due to concurrent modification".to_owned(),
    ))
}

/// Remove the lock if `owner` holds it. Returns `false`, and leaves the lock alone, if someone
/// else holds it or there is none.
///
/// The removal is one [`StateStore::remove_lock`] call that names the record this function read:
/// a lock that changed hands between the read and the removal (an expired lock someone took over)
/// is left alone, and the result is `false`.
pub async fn release_lock<S: StateStore>(store: &S, owner: &str) -> Result<bool, StoreError> {
    match store.read_lock().await? {
        Some(existing) if existing.owner == owner => store.remove_lock(&existing).await,
        _ => Ok(false),
    }
}

/// Extend the lock `owner` holds so it expires at `now + seconds`. Returns `true` when the lock
/// was still this owner's and has been replaced. Returns `false`, and changes nothing, when there
/// is no lock or it is someone else's.
///
/// The renewal is one [`StateStore::replace_lock`] call that names the record read here, so there
/// is no moment with no lock for another run to take. If the lock changes between the read and
/// that call (it changes hands, or is taken over and the result is a record that merely has the
/// same owner), the store leaves it alone and the result is `false`.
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
        ..existing.clone()
    };
    store.replace_lock(&renewed, &existing).await
}
