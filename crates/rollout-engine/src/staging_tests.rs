//! The staging folder of an import (round 11, fix 3): files go to it while import reads Roblox, move
//! into the project only when the caller says so, and nothing of it is left when it is dropped.
//! Every test uses a project folder of its own, cleared before use, and nothing here calls Roblox.

use std::path::{Path, PathBuf};

use crate::import::ImportedFile;
use crate::staging::{STAGING_MARKER, STALE_STAGING_SECONDS, Staging, remove_stale_staging};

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
        error.message,
        "a file appeared at assets/two.png after import began, and without --overwrite-files import does not write over one"
    );
    assert!(error.left.is_empty());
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
        error.message,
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
        error
            .message
            .starts_with("could not put two/b.png in place: "),
        "{error:?}"
    );
    assert!(error.left.is_empty(), "{error:?}");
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
    // A killed run's folder has the marker the run wrote when it made it. Anything else is made by
    // hand, with none.
    let make = |name: &str, marked: bool| {
        let folder = dir.join(".rollout").join(name);
        std::fs::create_dir_all(folder.join("assets")).unwrap();
        std::fs::write(folder.join("assets/a.png"), "x").unwrap();
        if marked {
            std::fs::write(folder.join(STAGING_MARKER), "a staging folder").unwrap();
        }
    };
    make(&format!("import-{old}-rollout-4-{old}-aa"), true);
    make(&format!("import-{}-rollout-4-{old}-bb", old - 1), true);
    make(&format!("import-{}-rollout-4-{old}-cc", old + 1), true);
    make(&format!("import-{now}-rollout-4-{now}-dd"), true);
    make("import-notes", true);
    make("import-", true);
    make("rollback", true);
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

// ---------------------------------------------------------------------------------------------
// Round 13, fix 3: what was moved into the project can be put back, and what was moved over is
// kept first (the eleventh review's finding 10, and its minor point on `--overwrite-files`).
// ---------------------------------------------------------------------------------------------

#[test]
fn a_staging_folder_has_a_marker_file_from_the_moment_it_is_made() {
    let dir = project("marker");
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    assert!(!staging.dir().exists());
    staging.put("assets/a.png", b"png").unwrap();
    assert!(staging.dir().join(STAGING_MARKER).is_file());
    // The project's own files are all under `assets/`: the marker cannot be one of them.
    assert!(!staging.dir().join("assets").join(STAGING_MARKER).exists());
}

#[test]
fn a_folder_named_like_a_staging_folder_that_has_no_marker_is_never_removed() {
    // A person's `.rollout/import-2024-notes` is `import-` and a number: the rule used to take it
    // for a killed import's folder, a day or more old, and remove it (the eleventh review).
    let dir = project("lookalike");
    let now = 1_800_000_000;
    let mine = dir.join(".rollout/import-2024-notes");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("keep.txt"), "mine").unwrap();
    let theirs = dir.join(format!(
        ".rollout/import-{}-rollout-4-1-aa",
        now - 2 * 86_400
    ));
    std::fs::create_dir_all(theirs.join("assets")).unwrap();
    std::fs::write(theirs.join("assets/a.png"), "x").unwrap();
    assert_eq!(remove_stale_staging(&dir, now), 0);
    assert!(mine.join("keep.txt").is_file());
    assert!(theirs.join("assets/a.png").is_file());
    // The same folder with the marker is a staging folder, and is removed.
    std::fs::write(theirs.join(STAGING_MARKER), "a staging folder").unwrap();
    assert_eq!(remove_stale_staging(&dir, now), 1);
    assert!(!theirs.exists());
    assert!(mine.join("keep.txt").is_file());
}

#[test]
fn placed_files_are_taken_out_again_with_the_folders_they_made() {
    let dir = project("undo-new");
    std::fs::create_dir_all(dir.join("assets/kept")).unwrap();
    std::fs::write(dir.join("assets/kept/theirs.png"), "theirs").unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/kept/one.png", b"1").unwrap();
    staging.put("assets/new/folder/two.png", b"2").unwrap();
    let placed = staging
        .place(
            &dir,
            &[
                file("assets/kept/one.png", true),
                file("assets/new/folder/two.png", true),
            ],
            false,
        )
        .unwrap();
    assert!(dir.join("assets/kept/one.png").is_file());
    assert!(dir.join("assets/new/folder/two.png").is_file());
    assert_eq!(placed.undo(), Vec::<String>::new());
    // What import moved in is gone, with the folders it made; what was there is as it was.
    assert!(!dir.join("assets/kept/one.png").exists());
    assert!(!dir.join("assets/new").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("assets/kept/theirs.png")).unwrap(),
        "theirs"
    );
}

#[test]
fn a_file_moved_over_another_is_put_back_from_the_copy_kept_before_the_move() {
    let dir = project("undo-overwrite");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/one.png"), "old bytes").unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/one.png", b"new bytes").unwrap();
    let placed = staging
        .place(&dir, &[file("assets/one.png", true)], true)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("assets/one.png")).unwrap(),
        "new bytes"
    );
    assert_eq!(placed.undo(), Vec::<String>::new());
    assert_eq!(
        std::fs::read_to_string(dir.join("assets/one.png")).unwrap(),
        "old bytes"
    );
}

#[test]
fn a_move_that_fails_midway_puts_back_the_file_it_overwrote() {
    // The first staged file replaces one that is there (`--overwrite-files`); the second needs a
    // folder where there is a file. The move stops, and the first file is what it was: only what the
    // moves made new used to be put back.
    let dir = project("fails-midway-overwrite");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/one.png"), "old bytes").unwrap();
    std::fs::write(dir.join("two"), "in the way").unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/one.png", b"new bytes").unwrap();
    staging.put("two/b.png", b"2").unwrap();
    let error = staging
        .place(
            &dir,
            &[file("assets/one.png", true), file("two/b.png", true)],
            true,
        )
        .unwrap_err();
    assert!(
        error
            .message
            .starts_with("could not put two/b.png in place: "),
        "{error:?}"
    );
    assert!(error.left.is_empty(), "{error:?}");
    assert_eq!(
        std::fs::read_to_string(dir.join("assets/one.png")).unwrap(),
        "old bytes"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("two")).unwrap(),
        "in the way"
    );
}

#[test]
fn undo_names_each_file_it_cannot_put_back_and_the_copy_that_is_kept_for_it() {
    let dir = project("undo-fails");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/one.png"), "old bytes").unwrap();
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/one.png", b"new bytes").unwrap();
    staging.put("assets/two.png", b"2").unwrap();
    let placed = staging
        .place(
            &dir,
            &[file("assets/one.png", true), file("assets/two.png", true)],
            true,
        )
        .unwrap();
    // Something else takes the place of both files before they are put back: a folder with a file
    // in it, which neither a copy nor a removal of a file can replace.
    for name in ["one.png", "two.png"] {
        let path = dir.join("assets").join(name);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("inside.txt"), "x").unwrap();
    }
    let left = placed.undo();
    assert_eq!(left.len(), 2, "{left:?}");
    // The new file that could not be removed is named by its path.
    assert!(
        left.iter().any(|l| l.contains("assets/two.png")),
        "{left:?}"
    );
    // The old file that could not be put back is named by its path, with the copy that holds it.
    let copy = staging.dir().join(".backup").join("assets").join("one.png");
    let one = left
        .iter()
        .find(|l| l.contains("assets/one.png"))
        .unwrap_or_else(|| panic!("{left:?}"));
    assert!(one.contains(&copy.display().to_string()), "{one}");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "old bytes");
}

#[test]
fn a_staging_folder_that_is_kept_survives_its_drop_and_is_no_staging_folder_any_more() {
    // Something could not be put back, so the copies in the folder are all that is left of it: the
    // folder stays, and its marker goes, so that no later import clears it as a killed run's.
    let dir = project("kept");
    let staging = Staging::new(&dir, 1_800_000_000, "rollout-1-1800000000-abc");
    staging.put("assets/a.png", b"png").unwrap();
    let folder = staging.dir().to_path_buf();
    staging.keep();
    drop(staging);
    assert!(folder.join("assets/a.png").is_file());
    assert!(!folder.join(STAGING_MARKER).exists());
    assert_eq!(remove_stale_staging(&dir, 1_800_000_000 + 10 * 86_400), 0);
    assert!(folder.join("assets/a.png").is_file());
}
