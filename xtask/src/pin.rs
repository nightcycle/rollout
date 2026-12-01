//! Validate and replace a local snapshot and its ordered pin metadata.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use rollout_spec::Spec;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::validation;

pub(crate) fn run(args: &[String]) -> Result<String, String> {
    let [source, flags @ ..] = args else {
        return Err(validation::usage("Invalid spec-pin arguments."));
    };
    validation::path(source)?;
    let options = validation::options(
        flags,
        &["--commit", "--committed-at", "--fetched-at", "--spec-dir"],
    )?;
    let commit = validation::required(&options, "--commit")?;
    let committed_at = validation::required(&options, "--committed-at")?;
    let fetched_at = validation::required(&options, "--fetched-at")?;
    validation::commit(commit)?;
    if !validation::timestamp(committed_at) {
        return Err(validation::usage(
            "--committed-at must be an RFC 3339 time.",
        ));
    }
    if !validation::date(fetched_at) {
        return Err(validation::usage(
            "--fetched-at must be a valid YYYY-MM-DD date.",
        ));
    }
    let directory = options.get("--spec-dir").copied().unwrap_or("spec");
    validation::path(directory)?;
    let directory = Path::new(directory);
    let snapshot_path = directory.join("openapi.json");
    let pin_path = directory.join("pin.json");

    // Complete every validation and serialization before creating any files.
    let bytes = fs::read(source).map_err(|error| format!("Could not read {source:?}: {error}"))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|error| format!("Could not read {source:?} as UTF-8: {error}"))?;
    let spec = Spec::from_json_str(text)
        .map_err(|error| format!("Could not parse {source:?}: {error}"))?;
    if spec.is_empty() {
        return Err(format!(
            "Spec {source:?} contains no operations; the pin was not changed."
        ));
    }
    let pin_text = fs::read_to_string(&pin_path)
        .map_err(|error| format!("Could not read {}: {error}", pin_path.display()))?;
    let mut pin: Value = serde_json::from_str(&pin_text)
        .map_err(|error| format!("Could not parse {}: {error}", pin_path.display()))?;
    let object = pin
        .as_object_mut()
        .ok_or_else(|| format!("{} must contain a JSON object.", pin_path.display()))?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    for (key, value) in [
        ("commit", commit),
        ("committed_at", committed_at),
        ("fetched_at", fetched_at),
        ("sha256", hash.as_str()),
    ] {
        // preserve_order replaces a value in place and appends a missing key.
        object.insert(key.to_owned(), Value::String(value.to_owned()));
    }
    let mut updated = serde_json::to_vec_pretty(&pin)
        .map_err(|error| format!("Could not encode pin: {error}"))?;
    updated.push(b'\n');
    replace_pair(directory, &snapshot_path, &bytes, &pin_path, &updated)?;
    Ok(format!(
        "Pinned {} to {commit} (sha256 {hash}) and updated {}.",
        snapshot_path.display(),
        pin_path.display()
    ))
}

// Stage complete files in the destination directory so each rename is atomic.
// The two renames are not a filesystem transaction: roll back the snapshot if
// the pin rename fails. An abrupt process/machine failure between them still
// requires a rerun; the workflow only commits after this command succeeds.
fn replace_pair(
    directory: &Path,
    snapshot_path: &Path,
    snapshot: &[u8],
    pin_path: &Path,
    pin: &[u8],
) -> Result<(), String> {
    let original = match fs::read(snapshot_path) {
        Ok(bytes) => Some(StagedFile::new(directory, &bytes)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "Could not read {}: {error}",
                snapshot_path.display()
            ));
        }
    };
    let staged_snapshot = StagedFile::new(directory, snapshot)?;
    let staged_pin = StagedFile::new(directory, pin)?;
    staged_snapshot.install(snapshot_path)?;
    if let Err(error) = staged_pin.install(pin_path) {
        let rollback = match original {
            Some(original) => original.install(snapshot_path),
            None => fs::remove_file(snapshot_path)
                .map_err(|error| format!("Could not remove {}: {error}", snapshot_path.display())),
        };
        return match rollback {
            Ok(()) => Err(format!("{error}; original snapshot restored.")),
            Err(rollback) => Err(format!(
                "{error}; snapshot rollback also failed: {rollback}"
            )),
        };
    }
    Ok(())
}

struct StagedFile(PathBuf);

impl StagedFile {
    fn new(directory: &Path, bytes: &[u8]) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = directory.join(format!(
                ".rollout-spec-pin-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let staged = Self(path);
                    file.write_all(bytes)
                        .and_then(|()| file.sync_all())
                        .map_err(|error| {
                            format!("Could not stage {}: {error}", staged.0.display())
                        })?;
                    return Ok(staged);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("Could not stage {}: {error}", path.display())),
            }
        }
    }

    fn install(&self, destination: &Path) -> Result<(), String> {
        fs::rename(&self.0, destination)
            .map_err(|error| format!("Could not replace {}: {error}", destination.display()))
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests;
