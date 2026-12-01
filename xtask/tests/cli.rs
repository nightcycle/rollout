use std::process::Command;

struct WatcherFixtures(std::path::PathBuf);

impl WatcherFixtures {
    fn new() -> std::io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../target/w-spec/test-fixtures");
        std::fs::create_dir_all(&root)?;
        loop {
            let directory = root.join(format!(
                "xtask-watcher-cli-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            match std::fs::create_dir(&directory) {
                Ok(()) => return Ok(Self(directory)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
        command.current_dir(&self.0);
        command
    }
}

impl Drop for WatcherFixtures {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn help_succeeds_on_stdout_and_invalid_arguments_fail_on_stderr_with_exit_two() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("--help")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .starts_with("Usage:")
    );
    assert!(output.stderr.is_empty());
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("unknown-task")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("Unknown task")
    );
}

#[test]
fn differences_succeed_in_both_formats_and_unreadable_or_invalid_files_exit_two() {
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/w-spec/test-fixtures");
    std::fs::create_dir_all(&root).unwrap();
    let mut serial = 0;
    let directory = loop {
        let path = root.join(format!("xtask-cli-{}-{serial}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => break path,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => serial += 1,
            Err(error) => panic!("Cannot create test directory: {error}"),
        }
    };
    let old = directory.join("old.json");
    let new = directory.join("new.json");
    let invalid = directory.join("invalid.json");
    let missing = directory.join("missing.json");
    std::fs::write(&old, r#"{"paths": {}}"#).unwrap();
    std::fs::write(
        &new,
        r#"{"servers": [{"url": "https://apis.roblox.com"}], "paths": {"/test": {"get": {}}}}"#,
    )
    .unwrap();
    std::fs::write(&invalid, "{").unwrap();
    for format in ["markdown", "json"] {
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg("spec-diff")
            .arg(&old)
            .arg(&new)
            .args(["--format", format])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        if format == "json" {
            let report: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(report["added"][0]["id"], "GET apis/test");
        } else {
            assert!(text.starts_with("1 added, 0 removed, 0 changed"));
        }
    }
    for bad in [&invalid, &missing] {
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg("spec-diff")
            .arg(&old)
            .arg(bad)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .contains("Could not")
        );
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn spec_report_prints_one_json_object_and_errors_use_stderr_and_exit_two() {
    let fixtures = WatcherFixtures::new().unwrap();
    std::fs::write(fixtures.0.join("old.json"), r#"{"paths":{}}"#).unwrap();
    std::fs::write(
        fixtures.0.join("new.json"),
        r#"{"servers":[{"url":"https://apis.roblox.com"}],"paths":{"/test":{"get":{}}}}"#,
    )
    .unwrap();
    for format in [vec![], vec!["--format", "json"]] {
        let output = fixtures
            .command()
            .args([
                "spec-report",
                "old.json",
                "new.json",
                "--old-commit",
                "47ec857",
                "--new-commit",
                "a1b2c3d",
            ])
            .args(format)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout.lines().count(), 1);
        let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(report["class"], "additive");
        assert_eq!(report["marker"], "<!-- rollout-spec-desync:a1b2c3d -->");
    }
    for arguments in [
        vec!["spec-report"],
        vec![
            "spec-report",
            "old.json",
            "new.json",
            "--old-commit",
            "bad",
            "--new-commit",
            "a1b2c3d",
        ],
        vec![
            "spec-report",
            "old.json",
            "missing.json",
            "--old-commit",
            "47ec857",
            "--new-commit",
            "a1b2c3d",
        ],
    ] {
        let output = fixtures.command().args(arguments).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn spec_pin_uses_default_directory_and_invalid_input_exits_two_without_writing() {
    let fixtures = WatcherFixtures::new().unwrap();
    std::fs::create_dir(fixtures.0.join("spec")).unwrap();
    let pin_path = fixtures.0.join("spec/pin.json");
    let snapshot_path = fixtures.0.join("spec/openapi.json");
    std::fs::write(&pin_path, r#"{"source":"preserved"}"#).unwrap();
    let snapshot = b"{\"servers\":[{\"url\":\"https://apis.roblox.com\"}],\"paths\":{\"/test\":{\"get\":{}}}}\r\n";
    std::fs::write(fixtures.0.join("new.json"), snapshot).unwrap();
    let arguments = [
        "spec-pin",
        "new.json",
        "--commit",
        "a1b2c3d",
        "--committed-at",
        "2026-12-01T12:34:56Z",
        "--fetched-at",
        "2026-12-01",
    ];
    let output = fixtures.command().args(arguments).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    assert_eq!(String::from_utf8(output.stdout).unwrap().lines().count(), 1);
    assert_eq!(std::fs::read(&snapshot_path).unwrap(), snapshot);
    let pin = std::fs::read(&pin_path).unwrap();
    for invalid in ["{", r#"{"paths":{}}"#] {
        std::fs::write(fixtures.0.join("new.json"), invalid).unwrap();
        let output = fixtures.command().args(arguments).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
        assert_eq!(std::fs::read(&snapshot_path).unwrap(), snapshot);
        assert_eq!(std::fs::read(&pin_path).unwrap(), pin);
    }
    // A missing pin must fail even with a valid snapshot.
    std::fs::write(fixtures.0.join("new.json"), snapshot).unwrap();
    std::fs::remove_file(&pin_path).unwrap();
    let output = fixtures.command().args(arguments).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("Could not read")
    );
    assert!(!pin_path.exists());
    assert_eq!(std::fs::read(snapshot_path).unwrap(), snapshot);
}
