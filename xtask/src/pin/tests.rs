use super::*;
use crate::tests::{Fixtures, args};

const COMMIT: &str = "a1b2c3d456789012345678901234567890123456";
const INPUT: &[u8] = b"{\"servers\":[{\"url\":\"https://apis.roblox.com\"}],\"paths\":{\"/test\":{\"get\":{}}}}\r\n \t";
const HASH: &str = "52539e32acd47d9b74c3bdd55bec563dd6fec8007b65157cb1e502030fffdcda";
const PIN: &str = r#"{
  "source": "https://github.com/Roblox/creator-docs",
  "custom": {"z": [1, true, null], "a": "keep"},
  "sha256": "old hash",
  "path": "content/en-us/reference/cloud/openapi.json",
  "commit": "47ec857",
  "license": "CC-BY-4.0",
  "fetched_at": "2026-11-30",
  "committed_at": "2026-11-25T10:09:45Z"
}
"#;

fn arguments(fixtures: &Fixtures, input: &str) -> Vec<String> {
    args(&[
        "spec-pin",
        input,
        "--commit",
        COMMIT,
        "--committed-at",
        "2026-12-01T12:34:56.123+05:30",
        "--fetched-at",
        "2026-12-01",
        "--spec-dir",
        fixtures.directory.to_str().unwrap(),
    ])
}

fn setup() -> (Fixtures, String) {
    let fixtures = Fixtures::new();
    let input = fixtures.write("download.json", INPUT);
    fixtures.write("openapi.json", b"previous snapshot bytes");
    fixtures.write("pin.json", PIN.as_bytes());
    (fixtures, input)
}

fn unchanged(fixtures: &Fixtures) {
    assert_eq!(
        fs::read(fixtures.directory.join("openapi.json")).unwrap(),
        b"previous snapshot bytes"
    );
    assert_eq!(
        fs::read_to_string(fixtures.directory.join("pin.json")).unwrap(),
        PIN
    );
    assert!(!fs::read_dir(&fixtures.directory).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")
    }));
}

#[test]
fn successful_pin_copies_exact_bytes_and_preserves_all_keys_and_order() {
    let (fixtures, input) = setup();
    let output = crate::tests::run(&arguments(&fixtures, &input)).unwrap();
    assert_eq!(output.lines().count(), 1);
    assert!(output.contains(COMMIT));
    assert!(output.contains(HASH));
    assert_eq!(
        fs::read(fixtures.directory.join("openapi.json")).unwrap(),
        INPUT
    );
    let pin_text = fs::read_to_string(fixtures.directory.join("pin.json")).unwrap();
    assert!(pin_text.ends_with('\n'));
    assert!(!pin_text.ends_with("\n\n"));
    let pin: Value = serde_json::from_str(&pin_text).unwrap();
    let original: Value = serde_json::from_str(PIN).unwrap();
    assert_eq!(pin["commit"], COMMIT);
    assert_eq!(pin["committed_at"], "2026-12-01T12:34:56.123+05:30");
    assert_eq!(pin["fetched_at"], "2026-12-01");
    assert_eq!(pin["sha256"], HASH);
    for key in ["source", "path", "license", "custom"] {
        assert_eq!(pin[key], original[key]);
    }
    assert_eq!(
        pin.as_object().unwrap().keys().collect::<Vec<_>>(),
        original.as_object().unwrap().keys().collect::<Vec<_>>()
    );
    assert_eq!(
        pin["custom"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        vec!["z", "a"]
    );
    assert!(pin_text.contains("\n  \"custom\": {\n    \"z\": [\n      1,"));
    assert_eq!(fs::read_dir(&fixtures.directory).unwrap().count(), 3);
    // The same arguments are idempotent, including the pin's exact formatting.
    crate::tests::run(&arguments(&fixtures, &input)).unwrap();
    assert_eq!(
        fs::read_to_string(fixtures.directory.join("pin.json")).unwrap(),
        pin_text
    );
}

#[test]
fn missing_owned_keys_are_appended_and_snapshot_can_be_new_or_its_own_source() {
    let fixtures = Fixtures::new();
    let input = fixtures.write("download.json", INPUT);
    fixtures.write("pin.json", br#"{"license":"keep","source":"keep"}"#);
    crate::tests::run(&arguments(&fixtures, &input)).unwrap();
    let pin: Value =
        serde_json::from_slice(&fs::read(fixtures.directory.join("pin.json")).unwrap()).unwrap();
    assert_eq!(
        pin.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "license",
            "source",
            "commit",
            "committed_at",
            "fetched_at",
            "sha256"
        ]
    );
    let snapshot = fixtures.directory.join("openapi.json");
    crate::tests::run(&arguments(&fixtures, snapshot.to_str().unwrap())).unwrap();
    assert_eq!(fs::read(snapshot).unwrap(), INPUT);
}

#[test]
fn malformed_empty_and_zero_operation_specs_change_nothing() {
    for invalid in [
        b"".as_slice(),
        b"{",
        b"[]",
        b"{}",
        b"\xff",
        br#"{"paths":{}}"#,
        br#"{"paths":{"/test":{"get":{}}}}"#,
        br#"{"servers":[{"url":"https://apis.roblox.com"}],"paths":{"/test":{"get":false}}}"#,
    ] {
        let (fixtures, _) = setup();
        let input = fixtures.write("download.json", invalid);
        assert!(
            crate::tests::run(&arguments(&fixtures, &input)).is_err(),
            "{invalid:?}"
        );
        unchanged(&fixtures);
    }
}

#[test]
fn missing_pin_changes_nothing_and_does_not_create_it() {
    let fixtures = Fixtures::new();
    let input = fixtures.write("download.json", INPUT);
    fixtures.write("openapi.json", b"old");
    let error = crate::tests::run(&arguments(&fixtures, &input)).unwrap_err();
    assert!(error.contains("Could not read"));
    assert!(error.contains("pin.json"));
    assert_eq!(
        fs::read(fixtures.directory.join("openapi.json")).unwrap(),
        b"old"
    );
    assert!(!fixtures.directory.join("pin.json").exists());
    assert_eq!(fs::read_dir(&fixtures.directory).unwrap().count(), 2);
}

#[test]
fn unreadable_malformed_and_non_object_pins_change_nothing() {
    for invalid in [b"{".as_slice(), b"[]", b"null", b"\xff"] {
        let (fixtures, input) = setup();
        fixtures.write("pin.json", invalid);
        assert!(crate::tests::run(&arguments(&fixtures, &input)).is_err());
        assert_eq!(
            fs::read(fixtures.directory.join("openapi.json")).unwrap(),
            b"previous snapshot bytes"
        );
        assert_eq!(
            fs::read(fixtures.directory.join("pin.json")).unwrap(),
            invalid
        );
    }
    let fixtures = Fixtures::new();
    let input = fixtures.write("download.json", INPUT);
    fs::create_dir(fixtures.directory.join("pin.json")).unwrap();
    assert!(
        crate::tests::run(&arguments(&fixtures, &input))
            .unwrap_err()
            .contains("Could not read")
    );
    assert!(!fixtures.directory.join("openapi.json").exists());
    assert_eq!(fs::read_dir(&fixtures.directory).unwrap().count(), 2);
}

#[test]
fn unreadable_source_changes_nothing() {
    let (fixtures, _) = setup();
    for input in [
        fixtures.directory.clone(),
        fixtures.directory.join("absent.json"),
    ] {
        assert!(
            crate::tests::run(&arguments(&fixtures, input.to_str().unwrap()))
                .unwrap_err()
                .contains("Could not read")
        );
        unchanged(&fixtures);
    }
}

#[test]
fn fetched_date_validation_includes_calendar_rules() {
    let (fixtures, input) = setup();
    for invalid in [
        "2026-2-01",
        "2026-02-29",
        "1900-02-29",
        "2026-04-31",
        "2026-13-01",
        "2026-00-01",
        "2026-12-00",
        "2026-12-32",
        "2026-12-01\n",
        "not-a-date",
        "２０２６-12-01",
    ] {
        let mut arguments = arguments(&fixtures, &input);
        arguments[7] = invalid.to_owned();
        assert!(
            crate::tests::run(&arguments)
                .unwrap_err()
                .starts_with("--fetched-at must be a valid YYYY-MM-DD date."),
            "{invalid:?}"
        );
        unchanged(&fixtures);
    }
    for valid in ["2024-02-29", "2000-02-29", "2026-12-01"] {
        assert!(validation::date(valid));
    }
}

#[test]
fn committed_timestamp_validation_accepts_offsets_and_rejects_injection() {
    let (fixtures, input) = setup();
    for invalid in [
        "2026-12-01",
        "2026-02-29T12:34:56Z",
        "2026-12-01T24:34:56Z",
        "2026-12-01T12:60:00Z",
        "2026-12-01T12:34:61Z",
        "2026-12-01T12:34:56",
        "2026-12-01 12:34:56Z",
        "2026-12-01T12:34:56.Z",
        "2026-12-01T12:34:56+24:00",
        "2026-12-01T12:34:56+01:60",
        "2026-12-01T12:34:56Z\nextra",
        "ééééééééééééé",
    ] {
        let mut arguments = arguments(&fixtures, &input);
        arguments[5] = invalid.to_owned();
        assert!(
            crate::tests::run(&arguments)
                .unwrap_err()
                .contains("RFC 3339"),
            "{invalid:?}"
        );
        unchanged(&fixtures);
    }
    for valid in [
        "2026-12-01T12:34:56Z",
        "2026-12-01t12:34:56z",
        "2026-12-01T12:34:56.123456789+05:30",
        "2026-12-01T12:34:56-06:00",
        "2016-12-31T23:59:60Z",
    ] {
        assert!(validation::timestamp(valid), "{valid}");
    }
}

#[test]
fn pin_commit_and_argument_errors_happen_before_writes() {
    let (fixtures, input) = setup();
    for invalid in [
        "123456",
        "12345678901234567890123456789012345678901",
        "abcdeg1",
        "abcdef1-->",
        "abcdef1\n",
    ] {
        let mut arguments = arguments(&fixtures, &input);
        arguments[3] = invalid.to_owned();
        assert!(
            crate::tests::run(&arguments)
                .unwrap_err()
                .contains("7 to 40 hexadecimal")
        );
        unchanged(&fixtures);
    }
    for arguments in [
        args(&["spec-pin"]),
        args(&["spec-pin", &input]),
        args(&["spec-pin", "--help", "extra"]),
        args(&["spec-pin", &input, "--commit"]),
        args(&["spec-pin", &input, "--unknown", "abc"]),
        args(&["spec-pin", &input, "--commit", COMMIT, "--commit", COMMIT]),
    ] {
        assert!(
            crate::tests::run(&arguments)
                .unwrap_err()
                .contains("Usage:")
        );
    }
    unchanged(&fixtures);
}

#[test]
fn failed_pin_install_rolls_back_snapshot_and_cleans_staged_files() {
    for existing_snapshot in [false, true] {
        let fixtures = Fixtures::new();
        let snapshot = fixtures.directory.join("openapi.json");
        if existing_snapshot {
            fs::write(&snapshot, b"original").unwrap();
        }
        let pin = fixtures.directory.join("pin.json");
        fs::create_dir(&pin).unwrap();
        let error =
            replace_pair(&fixtures.directory, &snapshot, INPUT, &pin, b"new pin").unwrap_err();
        assert!(error.contains("original snapshot restored"));
        if existing_snapshot {
            assert_eq!(fs::read(snapshot).unwrap(), b"original");
        } else {
            assert!(!snapshot.exists());
        }
        assert_eq!(
            fs::read_dir(&fixtures.directory).unwrap().count(),
            if existing_snapshot { 2 } else { 1 }
        );
    }
}
