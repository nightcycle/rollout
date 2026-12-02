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
//! A run that is killed cannot remove its folder. The folder is named with the Unix second the run
//! began, and a later import clears the folders that began a day or more before it
//! ([`remove_stale_staging`]): an import is over in minutes, so such a folder is nobody's. A
//! younger folder is left alone, since the import that made it may be running now.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::import::ImportedFile;

/// How old, in seconds, a staging folder is before a later import takes it for a killed run's and
/// removes it.
pub const STALE_STAGING_SECONDS: u64 = 24 * 60 * 60;

/// The first part of the name of a staging folder.
const PREFIX: &str = "import-";

/// The folder one import run downloads into. Nothing exists on disk until a file is staged, and
/// dropping the value removes whatever does.
#[derive(Debug)]
pub struct Staging {
    /// `<project>/.rollout/import-<time>-<unique>`.
    dir: PathBuf,
    /// `<project>/.rollout`.
    parent: PathBuf,
    /// Staging made `.rollout` itself, so it takes it away again when it is left empty.
    made_parent: AtomicBool,
}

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
        }
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Write one downloaded file, `path` being where the project will have it (relative, with
    /// forward slashes), into the staging folder.
    pub(crate) fn put(&self, path: &str, bytes: &[u8]) -> std::io::Result<()> {
        let target = self.dir.join(path);
        if let Some(parent) = target.parent() {
            if !self.parent.exists() {
                self.made_parent.store(true, Ordering::SeqCst);
            }
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(target, bytes)
    }

    /// Move every file `files` says was staged to its place in the project. A file is not moved
    /// over one that is there, unless `overwrite` is set: the check that skips a file already at
    /// its path was made when the file was read, and a file that came since is not written over
    /// either. Every check is made before the first move, so a refusal leaves the project as it
    /// was; a move that fails midway puts back what the earlier ones made new.
    pub fn place(
        &self,
        project_dir: &Path,
        files: &[ImportedFile],
        overwrite: bool,
    ) -> Result<(), String> {
        let staged: Vec<&ImportedFile> = files.iter().filter(|file| file.staged).collect();
        for file in &staged {
            if !self.dir.join(&file.path).is_file() {
                return Err(format!(
                    "the file downloaded for {}.{} is no longer in the staging folder, so it cannot be put at {}",
                    file.address, file.property, file.path
                ));
            }
            if !overwrite && project_dir.join(&file.path).exists() {
                return Err(format!(
                    "a file appeared at {} after import began, and without --overwrite-files import does not write over one",
                    file.path
                ));
            }
        }
        // What the moves made new: a folder that was not there (with everything under it), and
        // each file put in a folder that was.
        let mut made: Vec<PathBuf> = Vec::new();
        for file in staged {
            let from = self.dir.join(&file.path);
            let to = project_dir.join(&file.path);
            let existed = to.exists();
            let new_folder = to.parent().and_then(first_missing);
            let moved = to
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| {
                    std::fs::rename(&from, &to).or_else(|_| {
                        // A rename cannot cross file systems; copying can.
                        std::fs::copy(&from, &to).and_then(|_| std::fs::remove_file(&from))
                    })
                });
            match moved {
                Ok(()) => {
                    if let Some(folder) = new_folder {
                        made.push(folder);
                    } else if !existed {
                        made.push(to);
                    }
                }
                Err(error) => {
                    if let Some(folder) = new_folder {
                        made.push(folder);
                    } else if !existed && to.exists() {
                        // A copy that went halfway.
                        made.push(to);
                    }
                    for path in made.iter().rev() {
                        let _ = if path.is_dir() {
                            std::fs::remove_dir_all(path)
                        } else {
                            std::fs::remove_file(path)
                        };
                    }
                    return Err(format!("could not put {} in place: {error}", file.path));
                }
            }
        }
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        if self.made_parent.load(Ordering::SeqCst) {
            // Only if it is empty: a `.rollout` that has anything else in it stays.
            let _ = std::fs::remove_dir(&self.parent);
        }
    }
}

/// The highest folder on the way to `dir` that does not exist yet, if any.
fn first_missing(dir: &Path) -> Option<PathBuf> {
    let mut missing = None;
    let mut here = Some(dir);
    while let Some(folder) = here {
        if folder.exists() {
            break;
        }
        missing = Some(folder.to_path_buf());
        here = folder.parent();
    }
    missing
}

/// Remove the staging folders in the project's `.rollout/` that began `STALE_STAGING_SECONDS` or
/// more before `now`: an import that was killed left them. A younger one is left alone, as is
/// anything that is not named like a staging folder. Returns how many it removed.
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
        if now.saturating_sub(began) >= STALE_STAGING_SECONDS
            && entry.path().is_dir()
            && std::fs::remove_dir_all(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}
