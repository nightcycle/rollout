//! `rollback` and `push --from` replace the state they showed and kept, and nothing newer.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rollout_state::{
    FileStore, LockRecord, MemoryStore, Revision, State, StateStore, StoreError, Versioned,
};

use super::{CopyArgs, RollbackArgs, TargetArgs, run_restore, run_rollback};

/// A store that, when the first lock is created, lets "another run" save a newer state first.
struct Interleaved<S> {
    inner: S,
    armed: AtomicBool,
}

impl<S: StateStore> StateStore for Interleaved<S> {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }
    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        self.inner.write(state, expected).await
    }
    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }
    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            let old = self.inner.read().await?.unwrap();
            let mut new = old.value;
            new.bind("passes.concurrent", "999");
            new.stamp("other completed apply", "now");
            self.inner.write(&new, Some(&old.version)).await?;
        }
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

fn scratch(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-cli/test-scratch")
        .join(format!("race-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

const MESSAGE: &str = "state for production changed after it was shown (someone else saved it). Nothing was replaced; run the command again.";

/// Serial 1 (`passes.old`) then serial 2 (`passes.previewed`) are stored; returns the first
/// revision and the file holding serial 1 as a state file.
async fn seed<S: StateStore>(store: &S, dir: &Path) -> (String, PathBuf) {
    let mut target = State::new();
    target.bind("passes.old", "111");
    target.stamp("old", "t");
    let first = store.write(&target, None).await.unwrap();
    let mut second = target.clone();
    second.bind("passes.previewed", "222");
    second.stamp("old", "t");
    store.write(&second, Some(&first)).await.unwrap();
    let file = dir.join("restore.json");
    std::fs::write(&file, target.to_json_string()).unwrap();
    (first, file)
}

async fn race<S: StateStore>(store: &Interleaved<S>, dir: &Path, restore_file: bool) {
    let (rev, file) = seed(store, dir).await;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let args = TargetArgs {
        project: dir.to_path_buf(),
        env: "production".into(),
    };
    let code = if restore_file {
        let copy = CopyArgs {
            target: args,
            force: false,
            from: Some(file),
            yes: true,
        };
        run_restore(copy, "production", store, dir, 1000, &mut out, &mut err).await
    } else {
        let roll = RollbackArgs {
            target: args,
            revision: rev,
            yes: true,
        };
        run_rollback(roll, "production", store, dir, 1000, &mut out, &mut err).await
    };
    let err = String::from_utf8(err).unwrap();
    assert_eq!(code, 1, "{}{err}", String::from_utf8_lossy(&out));
    assert!(err.contains(MESSAGE), "{err}");
    // The newer state is still the current one, and the lock was let go.
    let current = store.read().await.unwrap().unwrap().value;
    assert_eq!(current.serial, 3);
    assert!(current.resource("passes.concurrent").is_some());
    assert_eq!(store.read_lock().await.unwrap(), None);
    // The copy of a state that was not replaced is not left behind as if it were.
    assert!(
        !dir.join(".rollout/rollback/production-serial-2.json")
            .exists()
    );
    assert!(
        !dir.join(".rollout/rollback/production-serial-3.json")
            .exists()
    );
}

#[tokio::test]
async fn rollback_refuses_when_another_run_saved_after_the_preview_memory() {
    let dir = scratch("rb-mem");
    let store = Interleaved {
        inner: MemoryStore::new(),
        armed: AtomicBool::new(true),
    };
    race(&store, &dir, false).await;
}

#[tokio::test]
async fn rollback_refuses_when_another_run_saved_after_the_preview_file() {
    let dir = scratch("rb-file");
    let store = Interleaved {
        inner: FileStore::new(dir.join("state")),
        armed: AtomicBool::new(true),
    };
    race(&store, &dir, false).await;
}

#[tokio::test]
async fn push_from_refuses_when_another_run_saved_after_the_preview_memory() {
    let dir = scratch("push-mem");
    let store = Interleaved {
        inner: MemoryStore::new(),
        armed: AtomicBool::new(true),
    };
    race(&store, &dir, true).await;
}

#[tokio::test]
async fn push_from_refuses_when_another_run_saved_after_the_preview_file() {
    let dir = scratch("push-file");
    let store = Interleaved {
        inner: FileStore::new(dir.join("state")),
        armed: AtomicBool::new(true),
    };
    race(&store, &dir, true).await;
}

#[tokio::test]
async fn an_undisturbed_rollback_still_replaces_and_keeps_the_state_it_showed() {
    let dir = scratch("ordinary");
    let store = Interleaved {
        inner: MemoryStore::new(),
        armed: AtomicBool::new(false),
    };
    let (rev, _) = seed(&store, &dir).await;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let roll = RollbackArgs {
        target: TargetArgs {
            project: dir.clone(),
            env: "production".into(),
        },
        revision: rev,
        yes: true,
    };
    let code = run_rollback(roll, "production", &store, &dir, 1000, &mut out, &mut err).await;
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
    let kept =
        std::fs::read_to_string(dir.join(".rollout/rollback/production-serial-2.json")).unwrap();
    assert!(kept.contains("passes.previewed"));
    let current = store.read().await.unwrap().unwrap().value;
    assert_eq!(current.serial, 3);
    assert!(current.resource("passes.previewed").is_none());
}

// ------------------------------------------------ push --from takes only a state

/// Run `push --from` on a file with `text`; returns the exit code, stdout and stderr, and the
/// state stored afterwards.
async fn push_text(name: &str, text: &str) -> (i32, String, String, State, PathBuf) {
    let dir = scratch(name);
    let store = MemoryStore::new();
    let mut s = State::new();
    s.bind("passes.vip", "123");
    s.stamp("x", "t");
    store.write(&s, None).await.unwrap();
    let file = dir.join("candidate.json");
    std::fs::write(&file, text).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let copy = CopyArgs {
        target: TargetArgs {
            project: dir.clone(),
            env: "production".into(),
        },
        force: false,
        from: Some(file),
        yes: true,
    };
    let code = run_restore(copy, "production", &store, &dir, 1000, &mut out, &mut err).await;
    let stored = store.read().await.unwrap().unwrap().value;
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
        stored,
        dir,
    )
}

async fn refused(name: &str, text: &str, reason: &str) {
    let (code, out, err, stored, dir) = push_text(name, text).await;
    assert!(!dir.join(".rollout").exists(), "nothing is kept");
    assert_eq!(code, 1, "{out}{err}");
    assert!(err.contains("is not a rollout state file: "), "{err}");
    assert!(err.contains(reason), "{err}");
    assert!(out.is_empty(), "nothing is shown for a refused file: {out}");
    assert!(stored.resource("passes.vip").is_some());
}

#[tokio::test]
async fn push_from_refuses_a_fractional_format() {
    refused("frac", r#"{"format":1.5,"resources":{}}"#, "format").await;
}

#[tokio::test]
async fn push_from_refuses_a_format_rollout_does_not_know() {
    refused("newer", r#"{"format":2,"resources":{}}"#, "format").await;
    refused("zero", r#"{"format":0,"resources":{}}"#, "format").await;
}

#[tokio::test]
async fn push_from_refuses_a_binding_that_is_not_well_formed() {
    refused(
        "binding",
        r#"{"format":1,"resources":{"passes.vip":7}}"#,
        "passes.vip",
    )
    .await;
    refused(
        "binding-id",
        r#"{"format":1,"resources":{"passes.vip":{"id":5}}}"#,
        "passes.vip",
    )
    .await;
}

#[tokio::test]
async fn push_from_still_takes_a_real_state_file() {
    let mut s = State::new();
    s.bind("passes.new", "777");
    s.stamp("x", "t");
    let (code, out, err, stored, _) = push_text("real", &s.to_json_string()).await;
    assert_eq!(code, 0, "{out}{err}");
    assert!(stored.resource("passes.new").is_some());
    assert!(stored.resource("passes.vip").is_none());
}
