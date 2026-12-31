//! Two runs that go for one lock at the same time. The interleaving is forced, not left to
//! chance: a store double pauses the first `read_lock` after it has read, so the other run can do
//! everything it wants between that read and what the first run does with it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rbx_web::client::{Client, Credentials, Secret};
use rbx_web::http::testing::FakeClock;
use rbx_web::http::{
    Body, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{
    DataStoreBackend, DataStoreNames, FileStore, LockRecord, MemoryStore, Revision, State,
    StateStore, StoreError, Versioned, acquire_lock, new_lock_owner, release_lock, renew_lock,
};

/// Pauses the first `read_lock` after it has read: it says so on `seen`, then waits for `resume`.
pub(crate) struct Paused<S> {
    pub(crate) inner: S,
    armed: AtomicBool,
    seen: Notify,
    resume: Notify,
}

impl<S> Paused<S> {
    pub(crate) fn new(inner: S) -> Self {
        Self {
            inner,
            armed: AtomicBool::new(true),
            seen: Notify::new(),
            resume: Notify::new(),
        }
    }

    /// Run `other` once the first lock read has happened and is waiting, then let that read go on.
    pub(crate) async fn between<F: std::future::Future>(&self, other: F) -> F::Output {
        self.seen.notified().await;
        let out = other.await;
        self.resume.notify_one();
        out
    }
}

impl<S: StateStore> StateStore for Paused<S> {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        self.inner.write(state, expected).await
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        let read = self.inner.read_lock().await;
        if self.armed.swap(false, Ordering::SeqCst) {
            self.seen.notify_one();
            self.resume.notified().await;
        }
        read
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.inner.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

/// B and C both find the lock `dead` held, which ran out. B reads it and stops; C takes the lock
/// whole; B goes on. Exactly one of them holds the lock afterwards, and it is C.
async fn two_contenders_for_an_expired_lock<S: StateStore>(store: Paused<S>) {
    acquire_lock(&store.inner, "dead", 0, 600, None)
        .await
        .unwrap();
    let (b, c) = tokio::join!(
        acquire_lock(&store, "B", 1000, 600, None),
        store.between(acquire_lock(&store.inner, "C", 1000, 600, None)),
    );
    let c = c.unwrap();
    assert_eq!(c.owner, "C");
    match b {
        Err(StoreError::Locked { holder }) => assert_eq!(holder.owner, "C"),
        other => panic!("B must be told the lock is C's: {other:?}"),
    }
    let held = store.inner.read_lock().await.unwrap().unwrap();
    assert_eq!(held.owner, "C");
    assert_eq!(held.expires_at, 1600);
}

/// A holds the lock, its lease runs out, and B takes the lock over while A is about to release it.
/// A's release must leave B's lock alone.
async fn release_after_a_takeover<S: StateStore>(store: Paused<S>) {
    acquire_lock(&store.inner, "A", 0, 600, None).await.unwrap();
    let (released, taken) = tokio::join!(
        release_lock(&store, "A"),
        store.between(acquire_lock(&store.inner, "B", 1000, 600, None)),
    );
    assert_eq!(taken.unwrap().owner, "B");
    assert!(!released.unwrap(), "A must not release B's lock");
    assert_eq!(store.inner.read_lock().await.unwrap().unwrap().owner, "B");
}

/// The same owner renews while someone takes over what it renews: the renewal does not win back a
/// lock that changed hands.
async fn renewal_after_a_takeover<S: StateStore>(store: Paused<S>) {
    acquire_lock(&store.inner, "A", 0, 600, None).await.unwrap();
    let (renewed, taken) = tokio::join!(
        renew_lock(&store, "A", 1000, 600),
        store.between(acquire_lock(&store.inner, "B", 1000, 600, None)),
    );
    assert_eq!(taken.unwrap().owner, "B");
    assert!(!renewed.unwrap());
    assert_eq!(store.inner.read_lock().await.unwrap().unwrap().owner, "B");
}

/// B reads an expired lock of the owner `dead`; `dead` renews it (so it is live again) and B must
/// not take over a lock that is alive now, even though its owner is still the one B saw.
async fn takeover_of_a_lock_that_was_renewed<S: StateStore>(store: Paused<S>) {
    acquire_lock(&store.inner, "dead", 0, 600, None)
        .await
        .unwrap();
    let (b, renewed) = tokio::join!(
        acquire_lock(&store, "B", 1000, 600, None),
        store.between(renew_lock(&store.inner, "dead", 1000, 600)),
    );
    assert!(renewed.unwrap());
    match b {
        Err(StoreError::Locked { holder }) => assert_eq!(holder.owner, "dead"),
        other => panic!("B must be told the lock is still dead's: {other:?}"),
    }
    let held = store.inner.read_lock().await.unwrap().unwrap();
    assert_eq!(held.owner, "dead");
    assert_eq!(held.expires_at, 1600);
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rollout-state-lock-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn memory_store_gives_an_expired_lock_to_one_contender() {
    two_contenders_for_an_expired_lock(Paused::new(MemoryStore::new())).await;
}

#[tokio::test]
async fn file_store_gives_an_expired_lock_to_one_contender() {
    let temp = TempDir::new("two-contenders");
    two_contenders_for_an_expired_lock(Paused::new(FileStore::new(temp.path()))).await;
}

#[tokio::test]
async fn data_store_gives_an_expired_lock_to_one_contender() {
    two_contenders_for_an_expired_lock(Paused::new(entries_backend().0)).await;
}

#[tokio::test]
async fn memory_store_release_leaves_a_lock_taken_over_meanwhile() {
    release_after_a_takeover(Paused::new(MemoryStore::new())).await;
}

#[tokio::test]
async fn file_store_release_leaves_a_lock_taken_over_meanwhile() {
    let temp = TempDir::new("release");
    release_after_a_takeover(Paused::new(FileStore::new(temp.path()))).await;
}

#[tokio::test]
async fn data_store_release_leaves_a_lock_taken_over_meanwhile() {
    release_after_a_takeover(Paused::new(entries_backend().0)).await;
}

#[tokio::test]
async fn memory_store_renewal_does_not_win_back_a_lock_taken_over_meanwhile() {
    renewal_after_a_takeover(Paused::new(MemoryStore::new())).await;
}

#[tokio::test]
async fn data_store_renewal_does_not_win_back_a_lock_taken_over_meanwhile() {
    renewal_after_a_takeover(Paused::new(entries_backend().0)).await;
}

#[tokio::test]
async fn memory_store_does_not_take_over_a_lock_renewed_meanwhile() {
    takeover_of_a_lock_that_was_renewed(Paused::new(MemoryStore::new())).await;
}

#[tokio::test]
async fn file_store_does_not_take_over_a_lock_renewed_meanwhile() {
    let temp = TempDir::new("renewed");
    takeover_of_a_lock_that_was_renewed(Paused::new(FileStore::new(temp.path()))).await;
}

#[tokio::test]
async fn data_store_does_not_take_over_a_lock_renewed_meanwhile() {
    takeover_of_a_lock_that_was_renewed(Paused::new(entries_backend().0)).await;
}

/// A data store as Roblox keeps it, as far as the lock goes: entries with a version that changes
/// on every write, a create that refuses an entry that exists, an update that refuses a version
/// that is not the current one, and a delete that takes no condition.
#[derive(Clone, Default)]
struct Entries {
    entries: Arc<Mutex<BTreeMap<String, (u64, Value)>>>,
    next: Arc<AtomicU64>,
    requests: Arc<Mutex<Vec<HttpRequest>>>,
}

impl Entries {
    fn reply(status: u16, body: &Value) -> Result<HttpResponse, TransportError> {
        Ok(HttpResponse {
            status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: serde_json::to_vec(body).unwrap_or_default(),
        })
    }

    fn etag(version: u64) -> String {
        format!("e{version}")
    }
}

impl Transport for Entries {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        self.requests.lock().unwrap().push(request.clone());
        let mut entries = self.entries.lock().unwrap();
        let url = request.url.as_str();
        let id = match request.method {
            Method::Post => url.split("entries?id=").nth(1).unwrap_or("").to_owned(),
            _ => url.rsplit("/entries/").next().unwrap_or("").to_owned(),
        };
        let body = match &request.body {
            Some(Body::Json(value)) => value.clone(),
            _ => Value::Null,
        };
        let version = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        match request.method {
            Method::Get => match entries.get(&id) {
                Some((current, value)) => {
                    Self::reply(200, &json!({"etag": Self::etag(*current), "value": value}))
                }
                None => Self::reply(404, &json!({"message": "not found"})),
            },
            Method::Post => {
                if entries.contains_key(&id) {
                    return Self::reply(409, &json!({"message": "already exists"}));
                }
                entries.insert(id, (version, body["value"].clone()));
                Self::reply(
                    200,
                    &json!({"etag": Self::etag(version), "value": body["value"]}),
                )
            }
            Method::Patch => match entries.get_mut(&id) {
                None => Self::reply(404, &json!({"message": "not found"})),
                Some((current, value)) => {
                    if body["etag"] != json!(Self::etag(*current)) {
                        return Self::reply(409, &json!({"message": "the etag is stale"}));
                    }
                    *current = version;
                    *value = body["value"].clone();
                    Self::reply(200, &json!({"etag": Self::etag(version), "value": value}))
                }
            },
            Method::Delete => {
                if entries.remove(&id).is_some() {
                    Self::reply(200, &json!({}))
                } else {
                    Self::reply(404, &json!({"message": "not found"}))
                }
            }
            Method::Put => Self::reply(405, &json!({})),
        }
    }
}

fn entries_backend() -> (DataStoreBackend<Entries, FakeClock>, Entries) {
    let entries = Entries::default();
    let sender = Sender::new(
        entries.clone(),
        FakeClock::new(),
        RetryPolicy {
            max_attempts: 1,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
            max_retry_after: Duration::ZERO,
        },
    );
    let spec = Arc::new(rbx_web::spec::Spec::embedded().unwrap());
    let credentials = Credentials {
        api_key: Some(Secret::new("sk-rollout-fake-api-key-987654321")),
        cookie: None,
        ..rollout_web::no_credentials()
    };
    let client = Arc::new(Client::new(spec, sender, credentials));
    (
        DataStoreBackend::new(client, "123456789", DataStoreNames::default()),
        entries,
    )
}

// Finding 4 (fourth review): an owner no other run can have.

#[test]
fn every_owner_is_different_and_keeps_its_readable_prefix() {
    let owners: Vec<String> = (0..2000).map(|_| new_lock_owner(1000)).collect();
    let distinct: std::collections::BTreeSet<&String> = owners.iter().collect();
    assert_eq!(distinct.len(), owners.len(), "two runs got one owner");
    let prefix = format!("rollout-{}-1000-", std::process::id());
    for owner in &owners {
        let random = owner
            .strip_prefix(&prefix)
            .unwrap_or_else(|| panic!("{owner}"));
        // At least 64 random bits: here 128, as 32 hex digits.
        assert_eq!(random.len(), 32, "{owner}");
        assert!(random.bytes().all(|b| b.is_ascii_hexdigit()), "{owner}");
    }
}

#[tokio::test]
async fn two_runs_that_start_together_cannot_both_hold_the_lock_or_release_each_others() {
    let (store, _) = entries_backend();
    // The same process ID and the same second, as in two CI containers started together.
    let first_owner = new_lock_owner(1000);
    let second_owner = new_lock_owner(1000);
    assert_ne!(first_owner, second_owner);
    let first = acquire_lock(&store, &first_owner, 1000, 600, None)
        .await
        .unwrap();
    match acquire_lock(&store, &second_owner, 1000, 600, None).await {
        Err(StoreError::Locked { holder }) => assert_eq!(holder, first),
        other => panic!("the second run must be refused: {other:?}"),
    }
    // The refused run releasing leaves the first run's lock alone.
    assert!(!release_lock(&store, &second_owner).await.unwrap());
    assert_eq!(store.read_lock().await.unwrap(), Some(first));
    assert!(release_lock(&store, &first_owner).await.unwrap());
    assert!(store.read_lock().await.unwrap().is_none());
}

#[tokio::test]
async fn a_live_lock_of_the_same_owner_is_refreshed_and_never_shortened() {
    // A matching owner is the same run asking again, so it may refresh its own live lock; a
    // repeated request cannot shorten the lease.
    let store = MemoryStore::new();
    acquire_lock(&store, "run", 1000, 600, Some("apply"))
        .await
        .unwrap();
    let again = acquire_lock(&store, "run", 1100, 100, None).await.unwrap();
    assert_eq!(again.expires_at, 1600);
    let longer = acquire_lock(&store, "run", 1200, 900, None).await.unwrap();
    assert_eq!(longer.expires_at, 2100);
    assert_eq!(store.read_lock().await.unwrap(), Some(longer));
}

// ---------------------------------------------------------------------------------------------
// Round 9, fix 2: a lock that a plan saw expired is taken over only as that same record.
// ---------------------------------------------------------------------------------------------

use crate::{SeenLock, acquire_lock_over};

#[tokio::test]
async fn an_expired_lock_is_taken_over_when_it_is_the_record_that_was_seen() {
    let store = MemoryStore::new();
    acquire_lock(&store, "A", 100, 600, Some("apply"))
        .await
        .unwrap(); // to 700
    let seen = SeenLock {
        owner: "A",
        expires_at: 700,
    };
    let taken = acquire_lock_over(&store, "B", 1000, 600, None, Some(seen))
        .await
        .unwrap();
    assert_eq!((taken.owner.as_str(), taken.expires_at), ("B", 1600));
    assert_eq!(store.read_lock().await.unwrap(), Some(taken));
}

#[tokio::test]
async fn a_lock_that_is_not_the_record_that_was_seen_is_not_taken_and_nothing_is_changed() {
    let seen = SeenLock {
        owner: "A",
        expires_at: 700,
    };
    // Renewed (the same owner, another expiry, and long over by the time B asks).
    let store = MemoryStore::new();
    acquire_lock(&store, "A", 100, 600, None).await.unwrap();
    assert!(renew_lock(&store, "A", 150, 600).await.unwrap()); // to 750
    let before = store.read_lock().await.unwrap();
    let error = acquire_lock_over(&store, "B", 1000, 600, None, Some(seen))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        StoreError::LockMoved {
            owner: "A".to_owned(),
            expires_at: 700
        }
    );
    assert_eq!(store.read_lock().await.unwrap(), before);

    // Another run's record, itself expired.
    let store = MemoryStore::new();
    acquire_lock(&store, "C", 100, 600, None).await.unwrap();
    assert!(matches!(
        acquire_lock_over(&store, "B", 1000, 600, None, Some(seen)).await,
        Err(StoreError::LockMoved { .. })
    ));
    assert_eq!(store.read_lock().await.unwrap().unwrap().owner, "C");

    // Another run's record that is live.
    let store = MemoryStore::new();
    acquire_lock(&store, "C", 990, 600, None).await.unwrap();
    assert!(matches!(
        acquire_lock_over(&store, "B", 1000, 600, None, Some(seen)).await,
        Err(StoreError::LockMoved { .. })
    ));

    // Released: no record at all. A plain acquire would create the lock; this one does not.
    let store = MemoryStore::new();
    acquire_lock(&store, "A", 100, 600, None).await.unwrap();
    assert!(release_lock(&store, "A").await.unwrap());
    assert!(matches!(
        acquire_lock_over(&store, "B", 1000, 600, None, Some(seen)).await,
        Err(StoreError::LockMoved { .. })
    ));
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn with_nothing_seen_the_lock_is_taken_as_acquire_lock_takes_it() {
    let store = MemoryStore::new();
    let free = acquire_lock_over(&store, "A", 100, 600, None, None)
        .await
        .unwrap();
    assert_eq!(free.owner, "A");
    let over_expired = acquire_lock_over(&store, "B", 1000, 600, None, None)
        .await
        .unwrap();
    assert_eq!(over_expired.owner, "B");
    assert!(matches!(
        acquire_lock_over(&store, "C", 1000, 600, None, None).await,
        Err(StoreError::Locked { .. })
    ));
}

// ---------------------------------------------------------------------------------------------
// Round 9, fix 3: a lock past its expiry is still held until a grace has passed.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_lock_past_its_expiry_is_taken_over_only_once_sixty_seconds_have_passed() {
    // A's lock runs to 700. How far past it B's clock reads decides whether B may take it: the
    // clock of the run that holds it may be behind B's, and it may still be sending.
    for (past, taken) in [
        (0u64, false),
        (1, false),
        (30, false),
        (59, false),
        (60, true),
        (61, true),
        (3600, true),
    ] {
        let store = MemoryStore::new();
        acquire_lock(&store, "A", 100, 600, None).await.unwrap();
        let result = acquire_lock(&store, "B", 700 + past, 600, None).await;
        match (taken, result) {
            (true, Ok(lock)) => assert_eq!(lock.owner, "B", "{past}"),
            (false, Err(StoreError::Locked { holder })) => {
                assert_eq!(
                    (holder.owner.as_str(), holder.expires_at),
                    ("A", 700),
                    "{past}"
                );
            }
            (_, other) => panic!("{past} seconds past the expiry: {other:?}"),
        }
        // Whoever was refused changed nothing.
        let held = store.read_lock().await.unwrap().unwrap();
        assert_eq!(held.owner, if taken { "B" } else { "A" }, "{past}");
    }
}

#[tokio::test]
async fn a_holder_that_asks_again_inside_the_grace_is_its_own_run_and_is_not_held_off() {
    // A holder's own view of its lease is unchanged: the grace is for another run's judgement.
    let store = MemoryStore::new();
    acquire_lock(&store, "A", 100, 600, None).await.unwrap(); // to 700
    let again = acquire_lock(&store, "A", 730, 600, None).await.unwrap();
    assert_eq!((again.owner.as_str(), again.expires_at), ("A", 1330));
}

#[tokio::test]
async fn a_lock_a_plan_saw_expired_is_held_too_until_the_grace_has_passed() {
    // The record is the one that was seen, but this run's clock has not reached the grace.
    let store = MemoryStore::new();
    acquire_lock(&store, "A", 100, 600, None).await.unwrap();
    let seen = SeenLock {
        owner: "A",
        expires_at: 700,
    };
    assert!(matches!(
        acquire_lock_over(&store, "B", 730, 600, None, Some(seen)).await,
        Err(StoreError::Locked { .. })
    ));
    assert_eq!(
        acquire_lock_over(&store, "B", 760, 600, None, Some(seen))
            .await
            .unwrap()
            .owner,
        "B"
    );
}

#[test]
fn the_grace_is_one_minute_and_every_judgement_of_a_lock_uses_it() {
    assert_eq!(crate::LOCK_GRACE_SECONDS, 60);
    let lock = LockRecord {
        owner: "A".to_owned(),
        acquired_at: 100,
        expires_at: 700,
        note: None,
    };
    assert_eq!(lock.takeover_at(), 760);
    assert!(!lock.can_be_taken_over(700));
    assert!(!lock.can_be_taken_over(759));
    assert!(lock.can_be_taken_over(760));
    // A lock that never expires does not overflow into one that has.
    let forever = LockRecord {
        expires_at: u64::MAX,
        ..lock
    };
    assert_eq!(forever.takeover_at(), u64::MAX);
    assert!(!forever.can_be_taken_over(u64::MAX - 1));
}
