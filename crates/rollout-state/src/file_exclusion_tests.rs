//! The file store's lock between separate stores over one directory, as separate processes are.
//!
//! Each test forces the interleaving: the store under test runs a hook between its comparison and
//! its change, and the hook is another, independently constructed store acting on the same
//! directory at that moment. No thread, no timing. The other store is told not to wait for a busy
//! directory, so a store that is excluded fails at once instead of waiting for the first.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, SystemTime};

use crate::{
    FileStore, LockRecord, State, StateStore, StoreError, acquire_lock, release_lock, renew_lock,
};

/// Run a future that never waits on anything but the file system to its end.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rollout-state-exclusion-{name}-{}-{seq}",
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

/// A store over `dir` that, between its comparison and its change, runs `other` and keeps what it
/// returned in `seen`.
fn with_other<T: Send + 'static>(
    dir: &Path,
    other: impl Fn() -> T + Send + Sync + 'static,
) -> (FileStore, Arc<Mutex<Vec<T>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keep = seen.clone();
    let store = FileStore::new(dir).with_hook(move || keep.lock().unwrap().push(other()));
    (store, seen)
}

/// A store that does not wait for a directory another store is using.
fn impatient(dir: &Path) -> FileStore {
    FileStore::new(dir).without_waiting()
}

fn expired_lock_of(dir: &Path, owner: &str) {
    run(acquire_lock(&FileStore::new(dir), owner, 0, 1, None)).unwrap();
}

#[test]
fn two_contenders_for_an_expired_lock_exactly_one_wins() {
    let temp = TempDir::new("two-contenders");
    expired_lock_of(temp.path(), "dead");
    let dir = temp.path().to_path_buf();
    // A is between its comparison and its rename when B tries to take the same lock.
    let (a, seen) = with_other(temp.path(), move || {
        run(acquire_lock(&impatient(&dir), "B", 1000, 600, None))
    });
    let a_result = run(acquire_lock(&a, "A", 1000, 600, None));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].is_err(),
        "B got through while A was part-way: {:?}",
        seen[0]
    );
    assert_eq!(a_result.unwrap().owner, "A");
    let held = run(FileStore::new(temp.path()).read_lock())
        .unwrap()
        .unwrap();
    assert_eq!(held.owner, "A");
}

#[test]
fn a_renewal_cannot_be_overwritten_by_a_takeover_made_part_way() {
    let temp = TempDir::new("renewal-vs-takeover");
    expired_lock_of(temp.path(), "slow");
    let dir = temp.path().to_path_buf();
    // `slow` renews its (expired, but not yet taken) lock; while it is part-way, B takes over.
    let (a, seen) = with_other(temp.path(), move || {
        run(acquire_lock(&impatient(&dir), "B", 1000, 600, None))
    });
    let renewed = run(renew_lock(&a, "slow", 1000, 600)).unwrap();
    let seen = seen.lock().unwrap();
    assert!(seen[0].is_err(), "the takeover got through: {:?}", seen[0]);
    assert!(renewed);
    let held = run(FileStore::new(temp.path()).read_lock())
        .unwrap()
        .unwrap();
    assert_eq!(held.owner, "slow");
    assert_eq!(held.expires_at, 1600);
}

#[test]
fn a_release_cannot_remove_a_takeover_made_part_way() {
    let temp = TempDir::new("release-vs-takeover");
    expired_lock_of(temp.path(), "slow");
    let dir = temp.path().to_path_buf();
    let (a, seen) = with_other(temp.path(), move || {
        run(acquire_lock(&impatient(&dir), "B", 1000, 600, None))
    });
    let released = run(release_lock(&a, "slow")).unwrap();
    let seen = seen.lock().unwrap();
    assert!(seen[0].is_err(), "the takeover got through: {:?}", seen[0]);
    // The release was the only change, so it is the one that happened, and nobody's lock was
    // removed from under them.
    assert!(released);
    assert!(
        run(FileStore::new(temp.path()).read_lock())
            .unwrap()
            .is_none()
    );
}

#[test]
fn two_conditional_saves_from_the_same_version_one_wins() {
    let temp = TempDir::new("two-saves");
    let first = {
        let mut state = State::new();
        state.bind("passes.vip", "1");
        state.stamp("test", "t");
        state
    };
    let base = run(FileStore::new(temp.path()).write(&first, None)).unwrap();
    let dir = temp.path().to_path_buf();
    let rival_base = base.clone();
    let (a, seen) = with_other(temp.path(), move || {
        let mut state = State::new();
        state.serial = 1;
        state.bind("passes.vip", "rival");
        state.stamp("test", "t");
        run(impatient(&dir).write(&state, Some(&rival_base)))
    });
    let mut mine = State::new();
    mine.serial = 1;
    mine.bind("passes.vip", "mine");
    mine.stamp("test", "t");
    let result = run(a.write(&mine, Some(&base)));
    let seen = seen.lock().unwrap();
    assert!(
        seen[0].is_err(),
        "the rival save got through: {:?}",
        seen[0]
    );
    assert!(result.is_ok(), "{result:?}");
    let stored = run(FileStore::new(temp.path()).read()).unwrap().unwrap();
    assert_eq!(stored.value.resource("passes.vip").unwrap().id, "mine");
}

#[test]
fn a_store_that_is_excluded_waits_and_goes_on_when_the_other_is_done() {
    // With the default patience the second store is not refused: it takes its turn.
    let temp = TempDir::new("takes-turns");
    let a = FileStore::new(temp.path());
    let b = FileStore::new(temp.path());
    run(acquire_lock(&a, "A", 1000, 600, None)).unwrap();
    assert!(run(release_lock(&a, "A")).unwrap());
    run(acquire_lock(&b, "B", 1000, 600, None)).unwrap();
    assert!(
        !temp.path().join(".guard").exists(),
        "the guard was left behind"
    );
}

#[test]
fn a_guard_held_by_a_live_run_is_respected_and_an_abandoned_one_is_not() {
    let temp = TempDir::new("abandoned");
    run(acquire_lock(
        &FileStore::new(temp.path()),
        "A",
        1000,
        600,
        None,
    ))
    .unwrap();
    let lock: LockRecord = run(FileStore::new(temp.path()).read_lock())
        .unwrap()
        .unwrap();
    let guard = temp.path().join(".guard");
    std::fs::write(&guard, "someone else").unwrap();

    // A guard that was made just now belongs to a run that is part-way: an impatient store is
    // refused, and the lock is untouched.
    let refused = run(impatient(temp.path()).remove_lock(&lock));
    assert!(matches!(refused, Err(StoreError::Io(_))), "{refused:?}");
    assert!(
        run(FileStore::new(temp.path()).read_lock())
            .unwrap()
            .is_some()
    );
    assert!(guard.exists(), "a live run's guard was removed");

    // A guard far older than any critical section is a run that died. It is taken over.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&guard)
        .unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    drop(file);
    let removed = run(impatient(temp.path()).remove_lock(&lock));
    assert!(removed.unwrap());
    assert!(
        run(FileStore::new(temp.path()).read_lock())
            .unwrap()
            .is_none()
    );
    assert!(!guard.exists(), "the guard was left behind");
}

#[test]
fn a_failed_change_does_not_leave_the_guard_behind() {
    let temp = TempDir::new("failed-change");
    // A lock file that cannot be read as a lock: the comparison fails, with the guard held.
    std::fs::create_dir_all(temp.path()).unwrap();
    std::fs::write(temp.path().join("lock.json"), "not json").unwrap();
    let store = FileStore::new(temp.path());
    let expected = LockRecord {
        owner: "A".to_owned(),
        acquired_at: 0,
        expires_at: 1,
        note: None,
    };
    assert!(run(store.remove_lock(&expected)).is_err());
    assert!(!temp.path().join(".guard").exists());
}
