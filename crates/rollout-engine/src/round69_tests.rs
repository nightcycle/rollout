#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Round 69: the fifty-third reading's F1 and L6. An import into a second environment judges a group by its values as
//! the project loads them (a member written as `{ $json: <file> }` counts as its file's value), never leaves a group
//! empty, and counts a group's `null` once. Nothing here calls Roblox.

use serde_json::{Map, Value, json};

use crate::import::{ImportResult, OverridesUpdate, import_overrides_over};
use crate::project::Project;
use crate::testing::definition;

const RULE: &str =
    "{ r1: { tokens: [ { type: PlaceId, values: [\"1\"] } ], overrides: { a: 9 } } }";

fn imported(config: Value) -> ImportResult {
    ImportResult {
        sections: json!({"configs": {"InExperienceConfig": config}})
            .as_object()
            .unwrap()
            .clone(),
        bindings: Vec::new(),
        files: Vec::new(),
        skipped: Vec::new(),
        notes: Vec::new(),
        observed: Vec::new(),
        unbound: Vec::new(),
        warnings: rbx_web::lenient::Warnings::new(),
    }
}

/// The project as the commands read it (`loaded`: the override with each `$json` replaced by its file's value) and the
/// override as it is written (`written`), over a shared config that sets entries and rules.
fn update(loaded: &str, written: Value, live: Value) -> OverridesUpdate {
    let project = Project::from_yaml_str(&format!(
        "environments:\n  production:\n    universe: 1\n  staging:\n    universe: 2\n    overrides:\n      configs:\n        InExperienceConfig:\n{loaded}state: local\nconfigs:\n  InExperienceConfig:\n    entries: {{ a: 1 }}\n    conditionalRules: {{ rules: {RULE}, rulesOrder: [r1] }}\n"
    ))
    .unwrap();
    let staging = project
        .environments
        .iter()
        .find(|e| e.name == "staging")
        .unwrap();
    let written: Map<String, Value> = json!({"configs": {"InExperienceConfig": written}})
        .as_object()
        .unwrap()
        .clone();
    import_overrides_over(
        &[definition("config")],
        &project,
        (staging, Some(&written)),
        &imported(live),
    )
}

fn file(path: &str) -> Value {
    json!({"$json": path})
}

/// Roblox has no rules, and a member comes from a file that holds `null`: the group is empty as loaded, its `null`
/// would replace the file's map, so nothing is written for it, the override is as it was, and a note says what to do.
#[test]
fn a_member_from_a_file_that_holds_null_leaves_the_group_as_it_was_and_says_so() {
    for (name, loaded, written) in [
        (
            "rules",
            "          conditionalRules:\n            rules: null\n            rulesOrder: null\n",
            json!({"conditionalRules": {"rules": file("configs/staging-member.json"), "rulesOrder": null}}),
        ),
        (
            "rulesOrder",
            "          conditionalRules:\n            rulesOrder: null\n            rules: null\n",
            json!({"conditionalRules": {"rulesOrder": file("configs/staging-member.json"), "rules": null}}),
        ),
    ] {
        let after = update(loaded, written.clone(), json!({"entries": {"a": 1}}));
        assert_eq!(
            Value::Object(after.overrides.clone()),
            json!({"configs": {"InExperienceConfig": written}}),
            "{name}: nothing else in the override changes"
        );
        assert!(after.written.is_empty(), "{name}: {:?}", after.written);
        assert_eq!(after.notes.len(), 1, "{name}: {:?}", after.notes);
        let note = &after.notes[0];
        assert!(
            note.starts_with("configs.InExperienceConfig.conditionalRules: "),
            "{note}"
        );
        assert!(note.contains("configs/staging-member.json"), "{note}");
        assert!(note.contains("`conditionalRules: null`"), "{note}");
    }
}

/// Only one member is from the file, the file holds `null`, and the other member is the shared one: import would write
/// a `null` for it, which empties the group. The write is not made.
#[test]
fn the_other_member_is_not_nulled_when_that_would_empty_the_group() {
    for (name, member, other) in [
        ("rules", "rules", "rulesOrder"),
        ("rulesOrder", "rulesOrder", "rules"),
    ] {
        let loaded = format!("          conditionalRules:\n            {member}: null\n");
        let written = json!({"conditionalRules": {member: file("configs/staging-member.json")}});
        let after = update(&loaded, written.clone(), json!({"entries": {"a": 1}}));
        assert_eq!(
            Value::Object(after.overrides),
            json!({"configs": {"InExperienceConfig": written}}),
            "{name}"
        );
        assert!(
            !after.written.iter().any(|path| path.contains(other)),
            "{name}: {:?}",
            after.written
        );
        assert_eq!(after.notes.len(), 1, "{name}: {:?}", after.notes);
    }
}

/// The file holds a value that is not `null`: the group is not empty, and import is as it was (the other member gets
/// its `null`, and the `$json` map stays).
#[test]
fn a_member_from_a_file_that_holds_a_value_keeps_the_existing_behaviour() {
    let after = update(
        "          conditionalRules:\n            rules: { r2: { tokens: [], overrides: { a: 3 } } }\n",
        json!({"conditionalRules": {"rules": file("configs/staging-member.json")}}),
        json!({"entries": {"a": 1}}),
    );
    assert!(after.notes.is_empty(), "{:?}", after.notes);
    assert_eq!(
        Value::Object(after.overrides),
        json!({"configs": {"InExperienceConfig": {"conditionalRules": {
            "rules": file("configs/staging-member.json"),
            "rulesOrder": null,
        }}}})
    );
    assert_eq!(
        after.written,
        ["configs.InExperienceConfig.conditionalRules.rulesOrder"]
    );
}

/// A group with no member from a file is collapsed as before, and its `null` is counted once, not with each member it
/// stands for (L6).
#[test]
fn a_collapsed_group_is_counted_once() {
    let after = update(
        "          conditionalRules:\n            rules: { r2: { tokens: [], overrides: { a: 3 } } }\n            rulesOrder: [r2]\n",
        json!({"conditionalRules": {"rules": {"r2": {"tokens": [], "overrides": {"a": 3}}}, "rulesOrder": ["r2"]}}),
        json!({"entries": {"a": 1}}),
    );
    assert_eq!(
        Value::Object(after.overrides),
        json!({"configs": {"InExperienceConfig": {"conditionalRules": null}}})
    );
    assert_eq!(
        after.written,
        ["configs.InExperienceConfig.conditionalRules"]
    );
    assert!(after.notes.is_empty());
}
