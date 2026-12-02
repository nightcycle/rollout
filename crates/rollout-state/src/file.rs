use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::format::{State, StateError};
use crate::store::{LockRecord, Revision, StateStore, StoreError, Versioned};

const STATE_FILE: &str = "state.json";
const LOCK_FILE: &str = "lock.json";
const HISTORY_DIR: &str = "history";
/// The file the operating-system lock is taken on, for the length of each compare-then-change.
/// Its contents mean nothing, and it is never deleted: deleting it would let a second process lock
/// a different file. An older version used `.guard` for this; that file is no longer looked at,
/// and may be deleted.
const LOCK_GUARD_FILE: &str = "state.lock";

/// How long a store waits for the lock file before it gives up.
#[derive(Debug, Clone, Copy)]
struct Patience {
    /// How long to keep trying, in real time. Zero tries once.
    wait: Duration,
    /// How long to pause between tries.
    pause: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            wait: Duration::from_secs(10),
            pause: Duration::from_millis(5),
        }
    }
}

/// Local directory [`StateStore`]: `state.json`, `lock.json`, and `history/<version>.json`.
///
/// Every compare-then-change (a conditional write of state, taking over, renewing, creating or
/// removing the lock) is made while holding an exclusive operating-system lock on one file in the
/// directory, `state.lock`, so two runs that share the directory, in one process or in two, cannot
/// both pass a comparison and then both change. See `hold` for what that rests on.
#[derive(Debug, Clone)]
pub struct FileStore {
    dir: PathBuf,
    guard: Arc<Mutex<()>>,
    patience: Patience,
    #[cfg(test)]
    hook: Option<TestHook>,
}

/// A test's function, called between the comparison and the change of every compare-then-change
/// the store makes: whatever it does, it does while the store is part-way through.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct TestHook(pub(crate) Arc<dyn Fn() + Send + Sync>);

#[cfg(test)]
impl std::fmt::Debug for TestHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TestHook")
    }
}

impl FileStore {
    /// Create a file-backed store rooted at `dir`. The directory is created on first write.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            guard: Arc::new(Mutex::new(())),
            patience: Patience::default(),
            #[cfg(test)]
            hook: None,
        }
    }

    /// Between the comparison and the change of each compare-then-change, run `hook`.
    #[cfg(test)]
    pub(crate) fn with_hook(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.hook = Some(TestHook(Arc::new(hook)));
        self
    }

    /// A store that tries once to take the lock and fails if another process holds it.
    #[cfg(test)]
    pub(crate) fn without_waiting(mut self) -> Self {
        self.patience.wait = Duration::ZERO;
        self
    }

    /// The point between a comparison and the change that depends on it.
    fn between_compare_and_change(&self) {
        #[cfg(test)]
        if let Some(hook) = &self.hook {
            (hook.0)();
        }
    }

    fn state_path(&self) -> PathBuf {
        self.dir.join(STATE_FILE)
    }

    fn lock_path(&self) -> PathBuf {
        self.dir.join(LOCK_FILE)
    }

    fn history_dir(&self) -> PathBuf {
        self.dir.join(HISTORY_DIR)
    }

    /// Take the lock: from here until the returned value is dropped, no other process using
    /// this directory is between a comparison and a change.
    ///
    /// The lock is an exclusive operating-system lock on `state.lock` (`File::try_lock`), taken
    /// on a handle of its own, so it excludes other handles in this process as well as other
    /// processes. The operating system releases it when the handle is closed or the process dies,
    /// so nothing is left behind that has to be judged abandoned or cleared. It is tried for
    /// `patience.wait` of real time, with short pauses. A filesystem that cannot lock files is an
    /// error, not a reason to go without. See `docs/06` ("Locks").
    fn hold(&self) -> Result<Held, StoreError> {
        fs::create_dir_all(&self.dir).map_err(|err| {
            StoreError::Io(format!(
                "failed to create state directory {}: {err}",
                self.dir.display()
            ))
        })?;
        let path = self.dir.join(LOCK_GUARD_FILE);
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|err| {
                StoreError::Io(format!(
                    "failed to open the lock file {}: {err}",
                    path.display()
                ))
            })?;
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Held { _file: file }),
                Err(TryLockError::WouldBlock) => {
                    if started.elapsed() >= self.patience.wait {
                        return Err(StoreError::Io(format!(
                            "the state directory {} is in use by another rollout process (lock file {}); wait for it to finish and try again",
                            self.dir.display(),
                            path.display()
                        )));
                    }
                    std::thread::sleep(self.patience.pause);
                }
                Err(TryLockError::Error(err)) if err.kind() == ErrorKind::Unsupported => {
                    return Err(StoreError::Io(format!(
                        "local state needs a filesystem with file locking, and {} does not have it ({err}); put the state somewhere that does, or use `state: datastore`",
                        self.dir.display()
                    )));
                }
                Err(TryLockError::Error(err)) => {
                    return Err(StoreError::Io(format!(
                        "failed to lock {}: {err}",
                        path.display()
                    )));
                }
            }
        }
    }

    fn read_lock_file(&self) -> Result<Option<LockRecord>, StoreError> {
        let path = self.lock_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(StoreError::Io(format!(
                    "failed to read {}: {err}",
                    path.display()
                )));
            }
        };

        let text = String::from_utf8(bytes)
            .map_err(|err| StoreError::LockDamaged(format!("{}: {err}", path.display())))?;

        let record: LockRecord = serde_json::from_str(&text)
            .map_err(|err| StoreError::LockDamaged(format!("{}: {err}", path.display())))?;
        Ok(Some(record))
    }

    fn read_state_at(path: &Path) -> Result<Option<State>, StoreError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(StoreError::Io(format!(
                    "failed to read {}: {err}",
                    path.display()
                )));
            }
        };

        let text = String::from_utf8(bytes).map_err(|err| {
            StoreError::Corrupt(format!("corrupt state file {}: {err}", path.display()))
        })?;

        match State::from_json_str(&text) {
            Ok((state, _warnings)) => Ok(Some(state)),
            Err(err @ StateError::NewerFormat { .. }) => Err(StoreError::State(err)),
            Err(err) => Err(StoreError::Corrupt(format!(
                "corrupt state file {}: {err}",
                path.display()
            ))),
        }
    }
}

impl StateStore for FileStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.state_path();
        let Some(state) = Self::read_state_at(&path)? else {
            return Ok(None);
        };
        let version = format_version(state.serial);
        Ok(Some(Versioned {
            value: state,
            version,
        }))
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        let _held = self.hold()?;
        let state_path = self.state_path();
        let current = Self::read_state_at(&state_path)?.map(|value| {
            let version = format_version(value.serial);
            Versioned { value, version }
        });

        let current_version = current.as_ref().map(|v| v.version.as_str());
        if current_version != expected {
            return Err(StoreError::Conflict {
                expected: expected.map(str::to_owned),
                found: current.map(|v| v.version),
            });
        }

        if let Some(existing) = &current
            && state.serial <= existing.value.serial
        {
            return Err(StoreError::Corrupt(format!(
                "state serial {} must be greater than stored serial {}",
                state.serial, existing.value.serial
            )));
        }

        self.between_compare_and_change();
        let history_dir = self.history_dir();
        fs::create_dir_all(&history_dir).map_err(|err| {
            StoreError::Io(format!(
                "failed to create state directory {}: {err}",
                history_dir.display()
            ))
        })?;

        let version = format_version(state.serial);
        let json = state.to_json_string();
        let history_path = history_dir.join(format!("{version}.json"));

        write_atomic(&history_path, json.as_bytes())?;
        write_atomic(&state_path, json.as_bytes())?;
        clean_leftovers(&self.dir, STATE_FILE);

        Ok(version)
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        self.read_lock_file()
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        let _held = self.hold()?;
        if self.read_lock_file()?.as_ref() != Some(expected) {
            return Ok(false);
        }
        self.between_compare_and_change();
        let mut json = serde_json::to_string_pretty(lock)
            .map_err(|err| StoreError::Io(format!("failed to serialize lock record: {err}")))?;
        json.push('\n');
        // The new lock is written to a temporary file beside the lock file and renamed over it, so
        // a reader sees the old lock or the new one, never none.
        write_atomic(&self.lock_path(), json.as_bytes())?;
        clean_leftovers(&self.dir, LOCK_FILE);
        Ok(true)
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        let _held = self.hold()?;
        if self.read_lock_file()?.as_ref() != Some(expected) {
            return Ok(false);
        }
        self.between_compare_and_change();
        let path = self.lock_path();
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
            Err(err) => Err(StoreError::Io(format!(
                "failed to remove lock file {}: {err}",
                path.display()
            ))),
        }
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        let _held = self.hold()?;
        fs::create_dir_all(&self.dir).map_err(|err| {
            StoreError::Io(format!(
                "failed to create state directory {}: {err}",
                self.dir.display()
            ))
        })?;

        let mut json = serde_json::to_string_pretty(lock)
            .map_err(|err| StoreError::Io(format!("failed to serialize lock record: {err}")))?;
        json.push('\n');

        // Under the operating-system lock nobody else is between a check and a change, so a lock
        // that is not there can be made by writing the whole record to a temporary file and
        // renaming it into place: the record is whole or absent, never an empty file a crash
        // left between creating it and writing it. A record that is there, damaged or not, is
        // not replaced.
        let path = self.lock_path();
        if path.exists() {
            return Ok(false);
        }
        self.between_compare_and_change();
        write_atomic(&path, json.as_bytes())?;
        clean_leftovers(&self.dir, LOCK_FILE);
        Ok(true)
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        let _held = self.hold()?;
        let path = self.lock_path();
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            Err(err) => Err(StoreError::Io(format!(
                "failed to remove lock file {}: {err}",
                path.display()
            ))),
        }
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        let history_dir = self.history_dir();
        let entries = match fs::read_dir(&history_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => {
                return Err(StoreError::Io(format!(
                    "failed to read history directory {}: {err}",
                    history_dir.display()
                )));
            }
        };

        let mut revisions = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|err| {
                StoreError::Io(format!(
                    "failed to read history entry in {}: {err}",
                    history_dir.display()
                ))
            })?;
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if file_name.starts_with('.') {
                continue;
            }
            let Some(version) = file_name.strip_suffix(".json") else {
                continue;
            };
            if version.is_empty() {
                continue;
            }

            let Some(state) = Self::read_state_at(&path)? else {
                continue;
            };
            revisions.push(Revision {
                version: version.to_owned(),
                serial: Some(state.serial),
                written_at: state.written_at,
                written_by: state.written_by,
            });
        }

        revisions.sort_by(|a, b| {
            b.serial
                .cmp(&a.serial)
                .then_with(|| b.version.cmp(&a.version))
        });

        Ok(revisions)
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        if !is_safe_version_name(version) {
            return Ok(None);
        }
        let path = self.history_dir().join(format!("{version}.json"));
        Self::read_state_at(&path)
    }
}

/// The lock while it is held: dropping it closes the file, and the operating system releases the
/// lock. The file stays.
struct Held {
    _file: File,
}

fn format_version(serial: u64) -> String {
    format!("{serial:010}")
}

fn is_safe_version_name(version: &str) -> bool {
    !version.is_empty()
        && !version.starts_with('.')
        && !version.contains('/')
        && !version.contains('\\')
        && !version.contains("..")
}

/// Remove what a crash left of earlier writes of `target` in `dir`: temporary files named
/// `.<target>.<process>.<number>.tmp`. They are never read, and a write that has just succeeded
/// has no use for them. Called with the operating-system lock held, when no other writer has one
/// in use. Failures are ignored: a file that cannot be removed now is tried again next time.
fn clean_leftovers(dir: &Path, target: &str) {
    let prefix = format!(".{target}.");
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(&prefix) && name.ends_with(".tmp") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// A test's function, called on the thread that writes, between a temporary file being whole and
/// its being renamed into place: it is given the temporary name and the final one.
#[cfg(test)]
type RenameHook = Box<dyn Fn(&Path, &Path)>;

#[cfg(test)]
thread_local! {
    pub(crate) static BEFORE_RENAME: std::cell::RefCell<Option<RenameHook>> =
        std::cell::RefCell::new(None);
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    let parent = path.parent().ok_or_else(|| {
        StoreError::Io(format!("path has no parent directory: {}", path.display()))
    })?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(StoreError::Io(format!(
            "failed to write temporary file {}: {err}",
            tmp_path.display()
        )));
    }

    #[cfg(test)]
    BEFORE_RENAME.with(|hook| {
        if let Some(hook) = &*hook.borrow() {
            hook(&tmp_path, path);
        }
    });

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(StoreError::Io(format!(
            "failed to replace {}: {err}",
            path.display()
        )));
    }

    Ok(())
}
