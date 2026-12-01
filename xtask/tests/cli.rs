use std::process::Command;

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
