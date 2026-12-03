//! Where an import puts the files it downloads until it is sure it will write ("Import checks that
//! state has not moved" in `docs/06`).
//!
//! An import reads Roblox for a while, and only then takes the lock and finds out whether the
//! state it read from has moved. A file it had already put in the project would be left behind when
//! it stops, and the import it advises next would skip that file as one that already exists. So the
//! files go to a folder of this run's own, `.rollout/import-<time>-<unique>/`, in the same layout
//! as the project, and are moved into place ([`Staging::place`]) only after the check, just before
//! `rollout.yml` is written. The folder is removed when the [`Staging`] value is dropped, which is
//! when the import ends, however it ends.
//!
//! The move is not the last thing import does: it writes `rollout.yml` and saves state after it,
//! and either can fail. What [`Staging::place`] moved is therefore kept in a [`Placed`], which puts
//! the project back ([`Placed::undo`]): it removes each file that was moved in and the folders it
//! made, and puts back each file that was moved over another (`--overwrite-files`) from a copy
//! kept in the staging folder before the move. What cannot be put back is named, and the staging
//! folder, which holds the copies, is then kept ([`Staging::keep`]).
//!
//! A run that is killed cannot remove its folder. The folder is named with the Unix second the run
//! began and holds a marker file ([`STAGING_MARKER`]) from the moment it is made, and a later import
//! clears the folders that have the marker and began a day or more before it
//! ([`remove_stale_staging`]): an import is over in minutes, so such a folder is nobody's. A
//! younger one is left alone, since the import that made it may be running now. A folder with no
//! marker is never touched, whatever it is called: it is not ours.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::import::ImportedFile;

/// How old, in seconds, a staging folder is before a later import takes it for a killed run's and
/// removes it.
pub const STALE_STAGING_SECONDS: u64 = 24 * 60 * 60;

/// The name of the file a staging folder holds from the moment it is made. Only a folder that has
/// it is one rollout made, so only such a folder is removed as a killed run's. It is at the root of
/// the folder, and every file a project stages is under `assets/`, so it is never one of them.
pub const STAGING_MARKER: &str = ".rollout-staging";

/// What the marker says, for a person who finds the folder.
const MARKER_TEXT: &str = "rollout import made this folder. It holds files the import downloaded and has not put in the project yet, and copies of files it replaced. It is removed when the import ends. A later import removes it after a day, if the import was killed.\n";

/// The first part of the name of a staging folder.
const PREFIX: &str = "import-";

/// Where [`Staging::place`] keeps a copy of each file it moves over, inside the staging folder.
const BACKUP_DIR: &str = ".backup";

/// The folder one import run downloads into. Nothing exists on disk until a file is staged, and
/// dropping the value removes whatever does (unless [`Staging::keep`] was called).
#[derive(Debug)]
pub struct Staging {
    /// `<project>/.rollout/import-<time>-<unique>`.
    dir: PathBuf,
    /// `<project>/.rollout`.
    parent: PathBuf,
    /// Staging made `.rollout` itself, so it takes it away again when it is left empty.
    made_parent: AtomicBool,
    /// The folder holds the only copy of something, so dropping the value leaves it.
    kept: AtomicBool,
}

/// Why [`Staging::place`] stopped, and what it could not put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceError {
    /// What stopped it, as a sentence with no full stop at the end.
    pub message: String,
    /// What the moves it had already made could not put back, each naming its path. Empty when the
    /// project is as it was.
    pub left: Vec<String>,
}

impl PlaceError {
    fn refused(message: String) -> Self {
        Self {
            message,
            left: Vec::new(),
        }
    }
}

impl fmt::Display for PlaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if !self.left.is_empty() {
            write!(f, ". Not put back: {}", self.left.join("; "))?;
        }
        Ok(())
    }
}

impl std::error::Error for PlaceError {}

impl Staging {
    /// The staging folder of a run that began at Unix second `now`. `unique` is something no other
    /// run can have (the run's lock owner is one); only letters, digits and `-` are kept of it.
    /// Nothing is created.
    pub fn new(project_dir: &Path, now: u64, unique: &str) -> Self {
        let unique: String = unique
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        let parent = project_dir.join(".rollout");
        Self {
            dir: parent.join(format!("{PREFIX}{now}-{unique}")),
            parent,
            made_parent: AtomicBool::new(false),
            kept: AtomicBool::new(false),
        }
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Make the folder, and the marker that says it is rollout's, if they are not there.
    fn make(&self) -> std::io::Result<()> {
        if !self.parent.exists() {
            self.made_parent.store(true, Ordering::SeqCst);
        }
        std::fs::create_dir_all(&self.dir)?;
        let marker = self.dir.join(STAGING_MARKER);
        if !marker.exists() {
            std::fs::write(marker, MARKER_TEXT)?;
        }
        Ok(())
    }

    /// Write one downloaded file, `path` being where the project will have it (relative, with
    /// forward slashes), into the staging folder.
    pub(crate) fn put(&self, path: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.make()?;
        let target = self.dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(target, bytes)
    }

    /// Leave the folder where it is when this value is dropped, and take its marker away so that no
    /// later import removes it as a killed run's. For when something could not be put back, and the
    /// copies the folder holds are what is left of it.
    pub fn keep(&self) {
        self.kept.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_file(self.dir.join(STAGING_MARKER));
    }

    /// Move every file `files` says was staged to its place in the project. A file is not moved
    /// over one that is there, unless `overwrite` is set: the check that skips a file already at
    /// its path was made when the file was read, and a file that came since is not written over
    /// either. Every check is made before the first move, so a refusal leaves the project as it
    /// was. A file moved over another is first copied into the staging folder.
    ///
    /// What was moved is returned as a [`Placed`], to put the project back if what import does
    /// next fails. A move that fails midway puts back what the earlier ones did, the file it
    /// overwrote included, and says what it could not.
    pub fn place(
        &self,
        project_dir: &Path,
        files: &[ImportedFile],
        overwrite: bool,
    ) -> Result<Placed, PlaceError> {
        let staged: Vec<&ImportedFile> = files.iter().filter(|file| file.staged).collect();
        for file in &staged {
            if !self.dir.join(&file.path).is_file() {
                return Err(PlaceError::refused(format!(
                    "the file downloaded for {}.{} is no longer in the staging folder, so it cannot be put at {}",
                    file.address, file.property, file.path
                )));
            }
            if !overwrite && project_dir.join(&file.path).exists() {
                return Err(PlaceError::refused(format!(
                    "a file appeared at {} after import began, and without --overwrite-files import does not write over one",
                    file.path
                )));
            }
        }
        let mut placed = Placed::new(project_dir);
        for file in staged {
            if let Err(error) = self.move_one(project_dir, file, &mut placed) {
                // What the earlier moves made, and this one, is put back before anything is said.
                let left = std::mem::take(&mut placed).undo();
                if !left.is_empty() {
                    self.keep();
                }
                return Err(PlaceError {
                    message: format!("could not put {} in place: {error}", file.path),
                    left,
                });
            }
        }
        Ok(placed)
    }

    /// Move one staged file into the project, recording in `placed` what it changes as it changes
    /// it, so that a failure at any step can be put back.
    fn move_one(
        &self,
        project_dir: &Path,
        file: &ImportedFile,
        placed: &mut Placed,
    ) -> std::io::Result<()> {
        let from = under(&self.dir, &file.path);
        let to = under(project_dir, &file.path);
        let existed = to.exists();
        if existed {
            // What the move replaces is kept first, in the staging folder, and recorded as soon as
            // it is whole: a move that fails after it has begun to write is put back from it.
            let backup = under(&self.dir.join(BACKUP_DIR), &file.path);
            if let Some(parent) = backup.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&to, &backup).inspect_err(|_| {
                let _ = std::fs::remove_file(&backup);
            })?;
            placed.replaced.push((to.clone(), backup));
        }
        if let Some(parent) = to.parent() {
            let missing = missing_folders(parent);
            let made = std::fs::create_dir_all(parent);
            // Whichever of them now exist were made by this move, also when it stopped halfway.
            placed
                .folders
                .extend(missing.into_iter().filter(|folder| folder.is_dir()));
            made?;
        }
        let moved = std::fs::rename(&from, &to).or_else(|_| {
            // A rename cannot cross file systems; copying can.
            std::fs::copy(&from, &to).and_then(|_| std::fs::remove_file(&from))
        });
        // A file that was not there and is now is this move's, even when a copy went halfway.
        if !existed && to.exists() {
            placed.new_files.push(to);
        }
        moved
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.kept.load(Ordering::SeqCst) {
            return;
        }
        let _ = std::fs::remove_dir_all(&self.dir);
        if self.made_parent.load(Ordering::SeqCst) {
            // Only if it is empty: a `.rollout` that has anything else in it stays.
            let _ = std::fs::remove_dir(&self.parent);
        }
    }
}

/// What [`Staging::place`] changed in the project, so that [`Placed::undo`] can put it back.
#[derive(Debug, Default)]
pub struct Placed {
    /// The project folder, to name a path relative to it.
    root: PathBuf,
    /// Folders that were not there and were made for a file, outermost first, in the order made.
    folders: Vec<PathBuf>,
    /// Files that were not there and are now.
    new_files: Vec<PathBuf>,
    /// Files that were there and were moved over: the file, and the copy kept of what it was.
    replaced: Vec<(PathBuf, PathBuf)>,
}

impl Placed {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            ..Self::default()
        }
    }

    /// The path of `path` in the project, with forward slashes.
    fn named(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Put the project back as it was before the files were moved in: remove each file that was
    /// moved in, put back each file that was moved over another from the copy kept before the move,
    /// and remove the folders that were made. Returns what could not be put back, each naming its
    /// path (and, for a file that was replaced, the copy that holds what it was): empty when the
    /// project is as it was. A file that is already gone counts as removed.
    pub fn undo(self) -> Vec<String> {
        let mut left = Vec::new();
        for (file, backup) in self.replaced.iter().rev() {
            if let Err(error) = std::fs::copy(backup, file) {
                left.push(format!(
                    "{} could not be put back ({error}); the copy of the file it replaced is at {}",
                    self.named(file),
                    backup.display()
                ));
            }
        }
        for file in self.new_files.iter().rev() {
            match std::fs::remove_file(file) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => left.push(format!(
                    "{} could not be removed ({error})",
                    self.named(file)
                )),
            }
        }
        for folder in self.folders.iter().rev() {
            match std::fs::remove_dir(folder) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                // A folder that holds what could not be removed is said by that file, not twice.
                Err(_) if !left.is_empty() => {}
                Err(error) => left.push(format!(
                    "{} was made for the files and could not be removed ({error}); it holds something import did not put there",
                    self.named(folder)
                )),
            }
        }
        left
    }
}

/// `relative`, a path of the project with forward slashes, under `base`, as the system spells it.
fn under(base: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .filter(|segment| !segment.is_empty())
        .fold(base.to_path_buf(), |path, segment| path.join(segment))
}

/// The folders on the way to `dir` that do not exist yet, outermost first.
fn missing_folders(dir: &Path) -> Vec<PathBuf> {
    let mut missing = Vec::new();
    let mut here = Some(dir);
    while let Some(folder) = here {
        if folder.exists() {
            break;
        }
        missing.push(folder.to_path_buf());
        here = folder.parent();
    }
    missing.reverse();
    missing
}

/// Remove the staging folders in the project's `.rollout/` that began `STALE_STAGING_SECONDS` or
/// more before `now`: an import that was killed left them. Only a folder that is named like one and
/// holds the marker ([`STAGING_MARKER`]) is a staging folder: a younger one is left alone, and so
/// is anything else, whatever it is called. Returns how many it removed.
pub fn remove_stale_staging(project_dir: &Path, now: u64) -> usize {
    let Ok(entries) = std::fs::read_dir(project_dir.join(".rollout")) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(began) = name
            .to_str()
            .and_then(|name| name.strip_prefix(PREFIX))
            .and_then(|rest| rest.split('-').next())
            .and_then(|seconds| seconds.parse::<u64>().ok())
        else {
            continue;
        };
        let path = entry.path();
        if now.saturating_sub(began) >= STALE_STAGING_SECONDS
            && path.is_dir()
            && path.join(STAGING_MARKER).is_file()
            && std::fs::remove_dir_all(&path).is_ok()
        {
            removed += 1;
        }
    }
    removed
}
