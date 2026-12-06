use std::path::Path;

use serde_json::Value;

use super::*;
use crate::tests::{Fixtures, args};

fn checked_in() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../schema")
}

fn directory_arg(fixtures: &Fixtures) -> String {
    fixtures
        .directory
        .join("schema")
        .to_str()
        .unwrap()
        .to_owned()
}

#[test]
fn the_checked_in_schema_is_current() {
    let output = run(&args(&["--check"])).unwrap();
    assert_eq!(output.exit_code, 0, "{}", output.text);
    assert!(output.text.contains("up to date"), "{}", output.text);
    // The same, by comparing each file with what the generator makes.
    for (name, text) in builtin_files().unwrap() {
        let path = checked_in().join(&name);
        let current = fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            current.replace("\r\n", "\n"),
            text,
            "{name} is out of date; run cargo xtask schema"
        );
    }
}

#[test]
fn the_folder_holds_exactly_the_generated_files() {
    let wanted: BTreeSet<String> = builtin_files()
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let found: BTreeSet<String> = fs::read_dir(checked_in())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(found, wanted);
    assert!(wanted.contains(PROJECT_FILE));
}

#[test]
fn every_file_is_json_with_lf_line_endings_and_no_version() {
    for (name, text) in builtin_files().unwrap() {
        assert!(!text.contains('\r'), "{name}");
        assert!(text.ends_with("}\n"), "{name}");
        let value: Value = serde_json::from_str(&text).unwrap();
        assert!(value.get("$id").is_none(), "{name}");
        assert_eq!(
            value["$schema"], "http://json-schema.org/draft-07/schema#",
            "{name}"
        );
        assert!(!text.contains("0.7.0"), "{name} names a version");
    }
}

#[test]
fn a_property_that_needs_the_cookie_says_so_in_the_real_schema() {
    let (definitions, spec) = coverage::builtin_inputs("schema").unwrap();
    let facts = cookie_facts(&definitions, &spec);
    assert!(!facts.reads.is_empty() && !facts.writes.is_empty());
    let text = builtin_files().unwrap().remove(0).1;
    let schema: Value = serde_json::from_str(&text).unwrap();
    let (kind, property) = &facts.reads[0];
    let definition = definitions.iter().find(|d| &d.kind == kind).unwrap();
    let section = if definition.singleton {
        definition.kind.as_str()
    } else {
        definition.section.as_deref().unwrap_or(&definition.kind)
    };
    let item = if definition.singleton {
        &schema["properties"][section]["anyOf"][0]
    } else {
        &schema["properties"][section]["additionalProperties"]["anyOf"][0]
    };
    let mut node = item;
    for part in property.split('.') {
        if node["properties"].is_null() && node["anyOf"].is_array() {
            node = &node["anyOf"][1];
        }
        node = &node["properties"][part];
    }
    let description = node["description"].as_str().unwrap();
    assert!(
        description.contains("\u{1f36a} needs a cookie to read"),
        "{kind}.{property}: {description}"
    );
    // Every cookie-only write is marked in its property's text somewhere in the file.
    assert!(text.contains("\u{1f36a} needs a cookie to write"));
}

#[test]
fn writing_then_checking_a_folder_round_trips() {
    let fixtures = Fixtures::new();
    let folder = directory_arg(&fixtures);
    let missing = run(&args(&["--check", "--out", &folder])).unwrap();
    assert_eq!(missing.exit_code, 1);
    assert!(missing.text.contains("out of date"));
    assert!(
        !fixtures.directory.join("schema").exists(),
        "--check writes nothing"
    );
    let written = run(&args(&["--out", &folder])).unwrap();
    assert_eq!(written.exit_code, 0, "{}", written.text);
    let again = run(&args(&["--check", "--out", &folder])).unwrap();
    assert_eq!(again.exit_code, 0, "{}", again.text);
    let project = fs::read_to_string(fixtures.directory.join("schema").join(PROJECT_FILE)).unwrap();
    assert_eq!(project, builtin_files().unwrap().remove(0).1);
}

#[test]
fn a_changed_missing_or_extra_file_is_stale_and_a_write_repairs_it() {
    let fixtures = Fixtures::new();
    let folder = directory_arg(&fixtures);
    run(&args(&["--out", &folder])).unwrap();
    let dir = fixtures.directory.join("schema");
    fs::write(dir.join(PROJECT_FILE), "{}\n").unwrap();
    fs::remove_file(dir.join("pass.schema.json")).unwrap();
    fs::write(dir.join("gone.schema.json"), "{}\n").unwrap();
    fs::write(dir.join("notes.txt"), "kept\n").unwrap();
    let check = run(&args(&["--check", "--out", &folder])).unwrap();
    assert_eq!(check.exit_code, 1);
    for line in [
        "rollout.schema.json: missing or changed",
        "pass.schema.json: missing or changed",
        "gone.schema.json: no longer generated",
    ] {
        assert!(check.text.contains(line), "{}", check.text);
    }
    assert!(
        dir.join("gone.schema.json").exists(),
        "--check removes nothing"
    );
    run(&args(&["--out", &folder])).unwrap();
    assert!(!dir.join("gone.schema.json").exists());
    assert!(
        dir.join("notes.txt").exists(),
        "a file that is not a schema is left alone"
    );
    assert_eq!(
        run(&args(&["--check", "--out", &folder]))
            .unwrap()
            .exit_code,
        0
    );
}

#[test]
fn a_file_with_windows_line_endings_is_current() {
    let fixtures = Fixtures::new();
    let folder = directory_arg(&fixtures);
    run(&args(&["--out", &folder])).unwrap();
    let path = fixtures.directory.join("schema").join(PROJECT_FILE);
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace('\n', "\r\n")).unwrap();
    assert_eq!(
        run(&args(&["--check", "--out", &folder]))
            .unwrap()
            .exit_code,
        0
    );
}

#[test]
fn bad_options_are_usage_errors() {
    for bad in [
        &["--out"][..],
        &["--check", "--check"],
        &["--nothing"],
        &["--out", "--check"],
    ] {
        let error = run(&args(bad)).unwrap_err();
        assert!(error.contains("Usage"), "{bad:?}: {error}");
    }
}
