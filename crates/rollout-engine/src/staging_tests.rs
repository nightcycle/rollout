//! The staging folder of an import (round 11, fix 3): files go to it while import reads Roblox, move
//! into the project only when the caller says so, and nothing of it is left when it is dropped.
//! Every test uses a project folder of its own, cleared before use, and nothing here calls Roblox.

use std::path::{Path, PathBuf};

use crate::import::ImportedFile;
use crate::staging::{STALE_STAGING_SECONDS, Staging, remove_stale_staging};

fn project(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-import-tests")
        .join(format!("staging-{name}"));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn file(path: &str, staged: bool) -> ImportedFile {
    ImportedFile {
        address: "passes.vip".to_owned(),
        property: "icon".to_owned(),
        path: path.to_owned(),
        sha256: "abc".to_owned(),
        remote_id: "123".to_owned(),
        lossy: false,
        bytes: 3,
        staged,
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn nothing_exists_until_a_file_is_staged() {
    let dir = project("lazy");
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    assert!(!dir.join(".rollout").exists());
    assert!(!staging.dir().exists());
    drop(staging);
    assert!(!dir.join(".rollout").exists());
}

#[test]
fn a_staging_folder_is_named_for_when_its_run_began_and_is_its_runs_own() {
    let dir = project("names");
    let one = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-aaa");
    let two = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-bbb");
    assert_ne!(one.dir(), two.dir());
    assert_eq!(
        one.dir().file_name().unwrap().to_str().unwrap(),
        "import-1800000000-rollout-1-1800000000-aaa"
    );
    // Only letters, digits and dashes are kept of what makes it the run's own.
    let odd = Staging::new(&dir, 5, "a/b\\c..d e");
    assert_eq!(
        odd.dir().file_name().unwrap().to_str().unwrap(),
        "import-5-abcde"
    );
}

#[test]
fn staged_files_move_into_the_project_and_the_folder_goes_with_the_value() {
    let dir = project("place");
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/passes/vip/icon.png", b"png").unwrap();
    staging.put("assets/passes/vip/other.png", b"two").unwrap();
    // Staged, and not in the project.
    assert!(staging.dir().join("assets/passes/vip/icon.png").is_file());
    assert!(!dir.join("assets").exists());
    staging
        .place(
            &dir,
            &[
                file("assets/passes/vip/icon.png", true),
                file("assets/passes/vip/other.png", true),
            ],
            false,
        )
        .unwrap();
    assert_eq!(
        std::fs::read(dir.join("assets/passes/vip/icon.png")).unwrap(),
        b"png"
    );
    assert_eq!(
        std::fs::read(dir.join("assets/passes/vip/other.png")).unwrap(),
        b"two"
    );
    assert!(!staging.dir().join("assets/passes/vip/icon.png").exists());
    let folder = staging.dir().to_path_buf();
    drop(staging);
    // The folder, and the `.rollout` that only it made, are gone.
    assert!(!folder.exists());
    assert!(!dir.join(".rollout").exists());
}

#[test]
fn a_rollout_folder_that_holds_anything_else_stays() {
    let dir = project("keeps-rollout");
    std::fs::create_dir_all(dir.join(".rollout/state/production")).unwrap();
    std::fs::write(dir.join(".rollout/state/production/state.json"), "{}").unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/a.png", b"png").unwrap();
    drop(staging);
    assert_eq!(names(&dir.join(".rollout")), ["state"]);
    assert!(dir.join(".rollout/state/production/state.json").is_file());
}

#[test]
fn a_rollout_folder_that_was_there_empty_stays_too() {
    let dir = project("empty-rollout");
    std::fs::create_dir_all(dir.join(".rollout")).unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/a.png", b"png").unwrap();
    drop(staging);
    assert!(dir.join(".rollout").is_dir());
    assert!(names(&dir.join(".rollout")).is_empty());
}

#[test]
fn a_staged_file_is_not_moved_over_one_that_is_there_and_nothing_moves() {
    let dir = project("no-overwrite");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/two.png"), "theirs").unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/one.png", b"1").unwrap();
    staging.put("assets/two.png", b"2").unwrap();
    let error = staging
        .place(
            &dir,
            &[file("assets/one.png", true), file("assets/two.png", true)],
            false,
        )
        .unwrap_err();
    assert_eq!(
        error,
        "a file appeared at assets/two.png after import began, and without --overwrite-files import does not write over one"
    );
    // The refusal came before the first move: the first file did not go either.
    assert!(!dir.join("assets/one.png").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("assets/two.png")).unwrap(),
        "theirs"
    );
    assert!(staging.dir().join("assets/one.png").is_file());
}

#[test]
fn with_overwrite_a_staged_file_replaces_the_one_that_is_there() {
    let dir = project("overwrite");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/one.png"), "old").unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/one.png", b"new").unwrap();
    staging
        .place(&dir, &[file("assets/one.png", true)], true)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("assets/one.png")).unwrap(),
        "new"
    );
}

#[test]
fn a_file_that_was_not_staged_is_left_where_it_is() {
    // A file the project already has under another name is listed, and was never written.
    let dir = project("not-staged");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/kept.png"), "kept").unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging
        .place(&dir, &[file("assets/kept.png", false)], false)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("assets/kept.png")).unwrap(),
        "kept"
    );
}

#[test]
fn a_staged_file_that_is_missing_is_said_before_any_other_is_moved() {
    let dir = project("missing");
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/one.png", b"1").unwrap();
    let error = staging
        .place(
            &dir,
            &[file("assets/one.png", true), file("assets/gone.png", true)],
            false,
        )
        .unwrap_err();
    assert_eq!(
        error,
        "the file downloaded for passes.vip.icon is no longer in the staging folder, so it cannot be put at assets/gone.png"
    );
    assert!(!dir.join("assets").exists());
}

#[test]
fn a_move_that_fails_midway_puts_back_what_the_earlier_moves_made() {
    let dir = project("fails-midway");
    // `two` is a file where the second download needs a folder.
    std::fs::write(dir.join("two"), "in the way").unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("one/a.png", b"1").unwrap();
    staging.put("two/b.png", b"2").unwrap();
    let error = staging
        .place(
            &dir,
            &[file("one/a.png", true), file("two/b.png", true)],
            false,
        )
        .unwrap_err();
    assert!(
        error.starts_with("could not put two/b.png in place: "),
        "{error}"
    );
    // Nothing the first move made is left, and what was in the way is as it was.
    assert!(!dir.join("one").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("two")).unwrap(),
        "in the way"
    );
}

#[test]
fn stale_staging_folders_are_removed_and_young_ones_and_other_folders_are_not() {
    let dir = project("stale");
    let now = 1_800_000_000;
    let old = now - STALE_STAGING_SECONDS;
    let make = |name: &str| {
        let folder = dir.join(".rollout").join(name);
        std::fs::create_dir_all(folder.join("assets")).unwrap();
        std::fs::write(folder.join("assets/a.png"), "x").unwrap();
    };
    make(&format!("import-{old}-rollout-4-{old}-aa"));
    make(&format!("import-{}-rollout-4-{old}-bb", old - 1));
    make(&format!("import-{}-rollout-4-{old}-cc", old + 1));
    make(&format!("import-{now}-rollout-4-{now}-dd"));
    make("import-notes");
    make("import-");
    make("rollback");
    std::fs::write(dir.join(".rollout/import-1-a-file"), "not a folder").unwrap();
    let removed = remove_stale_staging(&dir, now);
    // One a day old to the second, and one older: both are a killed run's.
    assert_eq!(removed, 2);
    assert_eq!(
        names(&dir.join(".rollout")),
        [
            "import-",
            "import-1-a-file",
            &format!("import-{}-rollout-4-{old}-cc", old + 1),
            &format!("import-{now}-rollout-4-{now}-dd"),
            "import-notes",
            "rollback",
        ]
    );
}

#[test]
fn clearing_stale_folders_in_a_project_with_no_rollout_folder_does_nothing() {
    let dir = project("stale-none");
    assert_eq!(remove_stale_staging(&dir, 1_800_000_000), 0);
    assert!(!dir.join(".rollout").exists());
}
