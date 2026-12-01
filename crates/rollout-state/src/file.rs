use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::format::{State, StateError};
use crate::store::{LockRecord, Revision, StateStore, StoreError, Versioned};

const STATE_FILE: &str = "state.json";
const LOCK_FILE: &str = "lock.json";
const HISTORY_DIR: &str = "history";

/// Local directory [`StateStore`]: `state.json`, `lock.json`, and `history/<version>.json`.
#[derive(Debug, Clone)]
pub struct FileStore {
    dir: PathBuf,
    guard: Arc<Mutex<()>>,
}

impl FileStore {
    /// Create a file-backed store rooted at `dir`. The directory is created on first write.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            guard: Arc::new(Mutex::new(())),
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
        if self.read_lock_file()?.as_ref() != Some(expected) {
            return Ok(false);
        }
        let mut json = serde_json::to_string_pretty(lock)
            .map_err(|err| StoreError::Io(format!("failed to serialize lock record: {err}")))?;
        json.push('\n');
        // The new lock is written to a temporary file beside the lock file and renamed over it, so
        // a reader sees the old lock or the new one, never none. What remains possible is a gap
        // between the check above that the file holds `expected` and the rename: another process
        // on the same disk could delete the lock file or replace it with its own in that gap, and
        // the rename would then overwrite theirs. The same gap is in `remove_lock` and in the
        // takeover of an expired lock, which is a `replace_lock`. This store is meant for one machine, where this process's calls are
        // ordered by the guard above and a second run is refused when it tries to acquire the lock;
        // the gap is a few file operations long and has no network in it, so it is accepted. The
        // data store, which several machines share, replaces the lock conditionally on its version.
        write_atomic(&self.lock_path(), json.as_bytes())?;
        Ok(true)
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        let _guard = self.guard.lock().unwrap_or_else(|e| e.into_inner());
        if self.read_lock_file()?.as_ref() != Some(expected) {
            return Ok(false);
        }
        // As in `replace_lock`: calls in this process are ordered by the guard, and another
        // process could change the file between the check above and this removal.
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
                serial: state.serial,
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
