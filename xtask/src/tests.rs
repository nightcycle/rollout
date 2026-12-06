use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::{Value, json};

use super::*;

pub(crate) fn run(args: &[String]) -> Result<String, String> {
    super::run(args).map(|output| output.text)
}

pub(crate) struct Fixtures {
    pub(crate) directory: PathBuf,
}

impl Fixtures {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/w-spec/test-fixtures");
        fs::create_dir_all(&root).unwrap();
        loop {
            let directory = root.join(format!(
                "xtask-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&directory) {
                Ok(()) => return Self { directory },
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("Cannot create test directory: {error}"),
            }
        }
    }

    pub(crate) fn write(&self, name: &str, content: &[u8]) -> String {
        let path = self.directory.join(name);
        fs::write(&path, content).unwrap();
        path.to_str().unwrap().to_owned()
    }
}

impl Drop for Fixtures {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub(crate) fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn usage_with_no_args_and_help() {
    for arguments in [
        vec![],
        args(&["--help"]),
        args(&["-h"]),
        args(&["spec-diff", "--help"]),
        args(&["spec-diff", "-h"]),
        args(&["spec-report", "--help"]),
        args(&["spec-report", "-h"]),
        args(&["spec-pin", "--help"]),
        args(&["spec-pin", "-h"]),
        args(&["contract", "--help"]),
        args(&["contract", "-h"]),
        args(&["coverage", "--help"]),
        args(&["coverage", "-h"]),
        args(&["reference", "--help"]),
        args(&["reference", "-h"]),
        args(&["schema", "--help"]),
        args(&["schema", "-h"]),
    ] {
        assert_eq!(run(&arguments).unwrap(), USAGE);
    }
    for command in [
        "contract",
        "coverage",
        "reference",
        "schema",
        "spec-diff",
        "spec-report",
        "spec-pin",
    ] {
        assert!(USAGE.contains(command));
    }
}

#[test]
fn successful_markdown_default_explicit_json_and_no_differences() {
    let fixtures = Fixtures::new();
    let old = fixtures.write("old spec.json", br#"{"paths": {}}"#);
    let new = fixtures.write(
        "new spec.json",
        br#"{"servers": [{"url": "https://apis.roblox.com"}], "paths": {"/test": {"get": {}}}}"#,
    );
    let expected = "1 added, 0 removed, 0 changed, 0 with text-only edits.\n\n## Added (1)\n- `GET apis/test`, public";
    assert_eq!(run(&args(&["spec-diff", &old, &new])).unwrap(), expected);
    assert_eq!(
        run(&args(&["spec-diff", &old, &new, "--format", "markdown"])).unwrap(),
        expected
    );
    let report = run(&args(&["spec-diff", &old, &new, "--format", "json"])).unwrap();
    let report: Value = serde_json::from_str(&report).unwrap();
    assert_eq!(
        report,
        json!({
            "added": [{"id": "GET apis/test", "auth": {"apiKey": false, "cookie": false, "oauth2": false}, "stability": null, "summary": null}],
            "removed": [], "changed": [], "textOnly": 0
        })
    );
    assert_eq!(
        run(&args(&["spec-diff", &old, &old])).unwrap(),
        "No differences."
    );
}

#[test]
fn bad_arguments_are_rejected_before_reading_files() {
    for arguments in [
        vec!["unknown"],
        vec!["--help", "extra"],
        vec!["spec-diff"],
        vec!["spec-diff", "old"],
        vec!["spec-diff", "old", "new", "extra"],
        vec!["spec-diff", "old", "new", "--format"],
        vec!["spec-diff", "old", "new", "--format", "yaml"],
        vec!["spec-diff", "old", "new", "--wrong", "json"],
        vec!["spec-diff", "old", "new", "--format", "json", "extra"],
        vec!["spec-diff", "--help", "new"],
        vec!["spec-diff", "old", "--help"],
    ] {
        let error = run(&args(&arguments)).unwrap_err();
        assert!(error.contains("Usage:"), "{arguments:?}: {error}");
        assert!(!error.contains("Could not read"), "{arguments:?}: {error}");
    }
}

#[test]
fn either_file_read_or_parse_error_identifies_the_file() {
    let fixtures = Fixtures::new();
    let valid = fixtures.write("valid.json", br#"{"paths": {}}"#);
    let malformed = fixtures.write("malformed.json", b"{");
    let invalid_root = fixtures.write("invalid-root.json", b"[]");
    let invalid_paths = fixtures.write("invalid-paths.json", b"{}");
    let non_utf8 = fixtures.write("non-utf8.json", &[0xff]);
    let missing = fixtures
        .directory
        .join("missing.json")
        .to_str()
        .unwrap()
        .to_owned();
    let directory = fixtures.directory.to_str().unwrap().to_owned();
    for (path, prefix) in [
        (malformed, "Could not parse"),
        (invalid_root, "Could not parse"),
        (invalid_paths, "Could not parse"),
        (non_utf8, "Could not read"),
        (missing, "Could not read"),
        (directory, "Could not read"),
    ] {
        for (old, new) in [(&path, &valid), (&valid, &path)] {
            let error = run(&args(&["spec-diff", old, new])).unwrap_err();
            assert!(error.starts_with(prefix), "{error}");
            assert!(error.contains(&format!("{path:?}")), "{error}");
        }
    }
}
