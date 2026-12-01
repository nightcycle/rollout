use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use crate::format::{State, StateError};
use crate::store::{LockRecord, Revision, StateStore, StoreError, Versioned};

const STATE_FILE: &str = "state.json";
const LOCK_FILE: &str = "lock.json";
const HISTORY_DIR: &str = "history";
/// The file whose existence says that one process is in the middle of a compare-then-change.
const GUARD_FILE: &str = ".guard";

/// How a store waits for the guard.
#[derive(Debug, Clone, Copy)]
struct Patience {
    /// How many times to try to take the guard before giving up.
    tries: u32,
    /// How long to pause between tries.
    pause: Duration,
    /// A guard older than this belongs to a process that died, and is taken over. A critical
    /// section is a few file operations (milliseconds), so this is thousands of times longer.
    abandoned_after: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        // Up to ten seconds of waiting, in five-millisecond steps.
        Self {
            tries: 2000,
            pause: Duration::from_millis(5),
            abandoned_after: Duration::from_secs(60),
        }
    }
}

/// Local directory [`StateStore`]: `state.json`, `lock.json`, and `history/<version>.json`.
///
/// Every compare-then-change (a conditional write of state, taking over, renewing, creating or
/// removing the lock) is made while holding a guard file, `.guard`, that only one process can
/// hold at a time, so two runs that share the directory, in one process or in two, cannot both
/// pass a comparison and then both change. See `hold` for what that rests on and
/// what it leaves possible.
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

    /// A store that tries once to take the guard and fails if another process holds it.
    #[cfg(test)]
    pub(crate) fn without_waiting(mut self) -> Self {
        self.patience.tries = 1;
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

    /// Take the guard: from here until the returned value is dropped, no other process using
    /// this directory is between a comparison and a change.
    ///
    /// The guard is a file made with `create_new`, which the operating system makes (or refuses)
    /// in one step, so exactly one process holds it. `std` offers nothing stronger without a
    /// dependency or `unsafe`, and it works the same on every platform rollout builds for. A
    /// process that dies while holding it leaves the file behind, so a guard whose file was last
    /// written longer ago than `abandoned_after` is taken to be abandoned: it is moved aside and
    /// the next try makes a new one. See `docs/06` ("Locks").
    fn hold(&self) -> Result<Held, StoreError> {
        fs::create_dir_all(&self.dir).map_err(|err| {
            StoreError::Io(format!(
                "failed to create state directory {}: {err}",
                self.dir.display()
            ))
        })?;
        let path = self.dir.join(GUARD_FILE);
        let token = guard_token();
        let mut waited: u32 = 0;
        let mut broken: u32 = 0;
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    // The token says whose guard it is, so it is only removed by its maker. A
                    // failure to write it is not fatal: the guard is held either way.
                    let _ = file.write_all(token.as_bytes());
                    return Ok(Held { path, token });
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                    // Taking over an abandoned guard is not a wait, but it is bounded.
                    if broken < 10 && self.break_if_abandoned(&path, &token) {
                        broken += 1;
                        continue;
                    }
                    waited += 1;
                    if waited >= self.patience.tries {
                        break;
                    }
                    std::thread::sleep(self.patience.pause);
                }
                Err(err) => {
                    return Err(StoreError::Io(format!(
                        "failed to take the guard {}: {err}",
                        path.display()
                    )));
                }
            }
        }
        Err(StoreError::Io(format!(
            "the state directory {} is in use by another rollout run (guard file {}); try again, \
             and if no run is going, delete that file",
            self.dir.display(),
            path.display()
        )))
    }

    /// Move the guard aside if it is older than `abandoned_after`. True when it was.
    ///
    /// It is renamed to a name of its own, so of several processes that see the same old guard
    /// only one succeeds, and then looked at again: a guard that turns out to be recent was made
    /// by a process that took over just before this one, and it is put back.
    fn break_if_abandoned(&self, path: &Path, token: &str) -> bool {
        let age = |path: &Path| {
            fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        };
        if age(path).is_none_or(|age| age < self.patience.abandoned_after) {
            return false;
        }
        let aside = self.dir.join(format!("{GUARD_FILE}.{token}.abandoned"));
        if fs::rename(path, &aside).is_err() {
            return false;
        }
        if age(&aside).is_some_and(|age| age < self.patience.abandoned_after) {
            // Not the old guard after all. Put it back unless someone has made another since.
            let _ = fs::hard_link(&aside, path);
            let _ = fs::remove_file(&aside);
            return false;
        }
        let _ = fs::remove_file(&aside);
        true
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

        let text = String::from_utf8(bytes).map_err(|err| {
            StoreError::Corrupt(format!("corrupt lock file {}: {err}", path.display()))
        })?;

        let record: LockRecord = serde_json::from_str(&text).map_err(|err| {
            StoreError::Corrupt(format!("corrupt lock file {}: {err}", path.display()))
        })?;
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

        let path = self.lock_path();
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => return Ok(false),
            Err(err) => {
                return Err(StoreError::Io(format!(
                    "failed to create lock file {}: {err}",
                    path.display()
                )));
            }
        };

        let write_result = (|| -> std::io::Result<()> {
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(err) = write_result {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(StoreError::Io(format!(
                "failed to write lock file {}: {err}",
                path.display()
            )));
        }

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

/// The guard while it is held. Dropping it removes the guard file, if the file is still the one
/// this process made.
struct Held {
    path: PathBuf,
    token: String,
}

impl Drop for Held {
    fn drop(&mut self) {
        if fs::read_to_string(&self.path).is_ok_and(|text| text == self.token) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// A name no other holder of a guard has: the process, the time and a count.
fn guard_token() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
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

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(StoreError::Io(format!(
            "failed to replace {}: {err}",
            path.display()
        )));
    }

    Ok(())
}
