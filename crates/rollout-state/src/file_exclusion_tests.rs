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
use std::time::{Duration, Instant};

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
fn the_lock_file_is_left_in_place_and_does_not_block_the_next_store() {
    let temp = TempDir::new("takes-turns");
    let a = FileStore::new(temp.path());
    let b = impatient(temp.path());
    run(acquire_lock(&a, "A", 1000, 600, None)).unwrap();
    assert!(run(release_lock(&a, "A")).unwrap());
    run(acquire_lock(&b, "B", 1000, 600, None)).unwrap();
    // The lock file is never deleted, and an older version's guard file is never made.
    assert!(temp.path().join("state.lock").exists());
    assert!(!temp.path().join(".guard").exists());
}

#[test]
fn a_lock_file_left_by_a_dead_holder_does_not_block() {
    let temp = TempDir::new("dead-holder");
    std::fs::create_dir_all(temp.path()).unwrap();
    // A dead process leaves its file, with the lock released by the system.
    std::fs::write(temp.path().join("state.lock"), "left behind").unwrap();
    // So does a version that used a guard file, however old.
    std::fs::write(temp.path().join(".guard"), "old").unwrap();
    run(acquire_lock(&impatient(temp.path()), "A", 1000, 600, None)).unwrap();
    let held = run(FileStore::new(temp.path()).read_lock())
        .unwrap()
        .unwrap();
    assert_eq!(held.owner, "A");
}

#[test]
fn a_lock_held_by_another_handle_is_respected_until_it_is_let_go() {
    let temp = TempDir::new("held");
    std::fs::create_dir_all(temp.path()).unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(temp.path().join("state.lock"))
        .unwrap();
    file.lock().unwrap();
    let refused = run(acquire_lock(&impatient(temp.path()), "A", 1000, 600, None));
    match refused {
        Err(StoreError::Io(message)) => {
            assert!(message.contains("state.lock"), "{message}");
            assert!(message.contains("another rollout process"), "{message}");
        }
        other => panic!("expected the store to be refused, found {other:?}"),
    }
    assert!(
        run(FileStore::new(temp.path()).read_lock())
            .unwrap()
            .is_none()
    );
    drop(file);
    // Asked with a store that waits, not one that tries once: another test in this binary spawns a
    // child process, and until it execs, the child holds a copy of every open file of this one, a
    // lock file just let go included. A lock that was never let go would still fail after the wait.
    run(acquire_lock(
        &FileStore::new(temp.path()),
        "A",
        1000,
        600,
        None,
    ))
    .unwrap();
}

#[test]
fn a_failed_change_does_not_leave_the_directory_locked() {
    let temp = TempDir::new("failed-change");
    // A lock file that cannot be read as a lock: the comparison fails, with the lock held.
    std::fs::create_dir_all(temp.path()).unwrap();
    std::fs::write(temp.path().join("lock.json"), "not json").unwrap();
    let store = impatient(temp.path());
    let expected = LockRecord {
        owner: "A".to_owned(),
        acquired_at: 0,
        expires_at: 1,
        note: None,
    };
    assert!(run(store.remove_lock(&expected)).is_err());
    // Asked with a store that waits, not one that tries once: another test in this binary spawns a
    // child process, and until it execs, the child holds a copy of every open file of this one, a
    // lock file just let go included. A lock that was never let go would still fail after the wait.
    assert!(run(FileStore::new(temp.path()).delete_lock()).is_ok());
}

#[test]
fn threads_with_separate_stores_are_never_inside_a_change_together() {
    let temp = TempDir::new("threads");
    run(acquire_lock(
        &FileStore::new(temp.path()),
        "start",
        1000,
        600,
        None,
    ))
    .unwrap();
    let inside = Arc::new(AtomicU64::new(0));
    let overlaps = Arc::new(AtomicU64::new(0));
    let entered = Arc::new(AtomicU64::new(0));
    let threads: Vec<_> = (0..4)
        .map(|n| {
            let dir = temp.path().to_path_buf();
            let (inside, overlaps, entered) = (inside.clone(), overlaps.clone(), entered.clone());
            std::thread::spawn(move || {
                let store = FileStore::new(&dir).with_hook(move || {
                    if inside.fetch_add(1, Ordering::SeqCst) != 0 {
                        overlaps.fetch_add(1, Ordering::SeqCst);
                    }
                    entered.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(1));
                    inside.fetch_sub(1, Ordering::SeqCst);
                });
                for i in 0..10 {
                    if let Ok(Some(current)) = run(store.read_lock()) {
                        let next = LockRecord {
                            owner: format!("t{n}-{i}"),
                            acquired_at: current.acquired_at,
                            expires_at: current.expires_at,
                            note: None,
                        };
                        let _ = run(store.replace_lock(&next, &current));
                    }
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert!(entered.load(Ordering::SeqCst) > 0);
    assert_eq!(overlaps.load(Ordering::SeqCst), 0);
}

#[test]
fn a_second_store_waits_for_the_first_and_then_succeeds() {
    let temp = TempDir::new("waits");
    run(acquire_lock(
        &FileStore::new(temp.path()),
        "A",
        1000,
        600,
        None,
    ))
    .unwrap();
    let dir = temp.path().to_path_buf();
    let hook_ended = Arc::new(Mutex::new(None::<Instant>));
    let waiter = Arc::new(Mutex::new(None::<std::thread::JoinHandle<Instant>>));
    let (ended, spawned) = (hook_ended.clone(), waiter.clone());
    let a = FileStore::new(temp.path()).with_hook(move || {
        // While A is part-way, B starts, and has to wait for A.
        let dir = dir.clone();
        let handle = std::thread::spawn(move || {
            run(FileStore::new(&dir).delete_lock()).unwrap();
            Instant::now()
        });
        *spawned.lock().unwrap() = Some(handle);
        std::thread::sleep(Duration::from_millis(5));
        *ended.lock().unwrap() = Some(Instant::now());
    });
    let held = run(a.read_lock()).unwrap().unwrap();
    assert!(run(a.remove_lock(&held)).unwrap());
    let handle = waiter.lock().unwrap().take().unwrap();
    let b_done = handle.join().unwrap();
    let a_done = hook_ended.lock().unwrap().unwrap();
    assert!(b_done >= a_done, "B went on while A was part-way");
}

/// Run by `a_killed_holder_does_not_block_the_next_run`, in a child process of its own, which
/// holds the lock until it is killed. Alone, with no directory named, it does nothing.
#[test]
fn child_holding_the_lock() {
    use std::io::Write as _;
    let Some(dir) = std::env::var_os("ROLLOUT_STATE_TEST_CHILD_DIR") else {
        return;
    };
    let store = FileStore::new(PathBuf::from(dir)).with_hook(|| {
        println!("READY");
        let _ = std::io::stdout().flush();
        std::thread::sleep(Duration::from_secs(120));
    });
    let _ = run(store.write(&State::new(), None));
}

#[test]
fn a_killed_holder_does_not_block_the_next_run() {
    use std::io::BufRead as _;
    let temp = TempDir::new("killed-holder");
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut child = std::process::Command::new(exe)
        .args([
            "--exact",
            "file_exclusion_tests::child_holding_the_lock",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("ROLLOUT_STATE_TEST_CHILD_DIR", temp.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut ready = false;
    let mut line = String::new();
    while out.read_line(&mut line).unwrap() > 0 {
        if line.contains("READY") {
            ready = true;
            break;
        }
        line.clear();
    }
    assert!(ready, "the child never took the lock");
    // While the child lives, the lock is its own.
    assert!(matches!(
        run(acquire_lock(&impatient(temp.path()), "A", 1000, 600, None)),
        Err(StoreError::Io(_))
    ));
    child.kill().unwrap();
    child.wait().unwrap();
    // Killed, it holds nothing, and its file is left behind.
    run(acquire_lock(&impatient(temp.path()), "A", 1000, 600, None)).unwrap();
}

// ---------------------------------------------------------------------------------------------
// Round 7, fix 7: the lock record is whole or absent, and a damaged one is named.
// ---------------------------------------------------------------------------------------------

fn record(owner: &str, expires_at: u64) -> LockRecord {
    LockRecord {
        owner: owner.to_owned(),
        acquired_at: 1000,
        expires_at,
        note: None,
    }
}

#[test]
fn a_damaged_lock_record_is_named_and_taking_the_lock_fails_on_it() {
    for (name, content) in [
        ("empty", ""),
        ("half", "{\n  \"owner\": \"run\",\n  \"acquiredAt\": 10"),
        ("not-a-lock", "[1, 2, 3]"),
    ] {
        let temp = TempDir::new(&format!("damaged-{name}"));
        std::fs::create_dir_all(temp.path()).unwrap();
        std::fs::write(temp.path().join("lock.json"), content).unwrap();
        let store = FileStore::new(temp.path());
        assert!(
            matches!(run(store.read_lock()), Err(StoreError::LockDamaged(_))),
            "{name}"
        );
        assert!(
            matches!(
                run(acquire_lock(&store, "me", 1000, 600, None)),
                Err(StoreError::LockDamaged(_))
            ),
            "{name}"
        );
        // Neither creating over it nor renewing it makes it a lock.
        assert!(!run(store.create_lock(&record("me", 1600))).unwrap());
        assert_eq!(
            std::fs::read_to_string(temp.path().join("lock.json")).unwrap(),
            content,
            "{name}: the damaged record is left as it was"
        );
        // Forcing it away is the way out, and the lock can then be taken.
        run(store.delete_lock()).unwrap();
        assert!(run(acquire_lock(&store, "me", 1000, 600, None)).is_ok());
    }
}

#[test]
fn a_crash_before_the_rename_leaves_the_old_record_whole_and_the_next_write_cleans_up() {
    let temp = TempDir::new("crash-before-rename");
    let store = FileStore::new(temp.path());
    let first = run(acquire_lock(&store, "first", 1000, 600, None)).unwrap();
    // A writer died after writing part of its temporary file and before renaming it.
    let leftover = temp.path().join(".lock.json.4242.0.tmp");
    std::fs::write(&leftover, "{\"owner\": \"dying\", \"acq").unwrap();
    // The old record is intact, and the leftover is not looked at.
    assert_eq!(run(store.read_lock()).unwrap(), Some(first.clone()));
    // The next successful write removes it.
    let renewed = record("first", 2600);
    assert!(run(store.replace_lock(&renewed, &first)).unwrap());
    assert!(!leftover.exists());
    assert_eq!(run(store.read_lock()).unwrap(), Some(renewed));
    // The same for a lock that is created afresh.
    run(store.delete_lock()).unwrap();
    std::fs::write(&leftover, "").unwrap();
    assert!(run(store.create_lock(&record("second", 3000))).unwrap());
    assert!(!leftover.exists());
}

#[test]
fn a_new_lock_record_is_published_by_rename_so_no_empty_file_is_ever_there() {
    let temp = TempDir::new("publish-by-rename");
    let lock_path = temp.path().join("lock.json");
    let watched = lock_path.clone();
    // Whenever the store is between its comparison and its change, the record is not yet there:
    // it has never been created empty ahead of its contents.
    let (store, seen) = with_other(temp.path(), move || watched.exists());
    assert!(run(store.create_lock(&record("run", 1600))).unwrap());
    assert!(!seen.lock().unwrap().is_empty());
    assert!(seen.lock().unwrap().iter().all(|existed| !existed));
    let text = std::fs::read_to_string(&lock_path).unwrap();
    assert!(serde_json::from_str::<LockRecord>(&text).is_ok(), "{text}");
}

#[test]
fn a_new_lock_record_is_written_to_a_temporary_name_and_renamed_into_place() {
    // Watched between the temporary file being written and its rename: the record is whole under
    // a temporary name, and nothing is at the final name yet. A write made in place has no such
    // moment, and the hook is never called.
    let temp = TempDir::new("temporary-then-rename");
    let lock_path = temp.path().join("lock.json");
    let seen: Arc<Mutex<Vec<(String, String, bool)>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let final_path = lock_path.clone();
    crate::file::BEFORE_RENAME.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |tmp: &Path, target: &Path| {
            assert_eq!(target, final_path);
            let name = tmp.file_name().unwrap().to_string_lossy().into_owned();
            let content = std::fs::read_to_string(tmp).unwrap_or_default();
            sink.lock()
                .unwrap()
                .push((name, content, final_path.exists()));
        }));
    });
    let store = FileStore::new(temp.path());
    let created = run(store.create_lock(&record("run", 1600)));
    crate::file::BEFORE_RENAME.with(|hook| *hook.borrow_mut() = None);
    assert!(created.unwrap());
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "{seen:?}");
    let (name, content, final_existed) = &seen[0];
    assert!(
        name.starts_with(".lock.json.") && name.ends_with(".tmp"),
        "{name}"
    );
    assert!(!final_existed, "the final name existed before the rename");
    // The whole record was in the temporary file, and is what ends up at the final name.
    assert_eq!(*content, std::fs::read_to_string(&lock_path).unwrap());
    assert!(
        serde_json::from_str::<LockRecord>(content).is_ok(),
        "{content}"
    );
}
