//! Tests for `unset-is` ("Empty values Roblox adds" in `docs/13`): which empty values Roblox gives for a member of
//! a `json` value that the project leaves out, and so are no change. The read-back is the one the live run of draft
//! experiments on 2026-12-04 recorded in `docs/09`.

use serde_json::{Value, json};

use super::*;
use crate::desired::compare;

const ITEMS: &str = r#"
kind: thing
singleton: true
read:
  main: { op: GET x/ID }
properties:
  items:
    type: json
    read: main:/items
    unset-is: ["", null]
"#;

fn items() -> PropertyDef {
    Definition::from_yaml_str(ITEMS)
        .unwrap()
        .properties
        .remove(0)
        .1
}

fn with(extra: &str) -> Result<Definition, DefinitionError> {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nproperties:\n  p:\n    read: main:/p\n{extra}"
    ))
}

fn same(wanted: Value, live: Value) -> bool {
    compare(&items(), &wanted, &Observed::Known(live)) == Difference::Same
}

/// What the project writes of the two variants of a draft, and what Roblox read back (`docs/09`, 2026-12-04).
fn written() -> Value {
    json!([
        {"variantMeta": {"label": "control", "isBaseline": true, "weight": 50},
         "configEntry": {"key": "rolloutTest"}},
        {"variantMeta": {"label": "plus", "isBaseline": false, "weight": 50},
         "configEntry": {"key": "rolloutTest", "entryValue": 2}}
    ])
}

fn read_back() -> Value {
    json!([
        {"variantMeta": {"variantId": "", "label": "control", "isBaseline": true, "weight": 50},
         "configEntry": {"key": "rolloutTest", "entryValue": null, "description": ""}},
        {"variantMeta": {"variantId": "", "label": "plus", "isBaseline": false, "weight": 50},
         "configEntry": {"key": "rolloutTest", "entryValue": 2, "description": ""}}
    ])
}

#[test]
fn the_values_parse_on_a_json_property_and_default_to_none() {
    assert_eq!(items().unset_is, [json!(""), Value::Null]);
    let plain = Definition::from_yaml_str(&ITEMS.replace("    unset-is: [\"\", null]\n", ""))
        .unwrap()
        .properties
        .remove(0)
        .1;
    assert!(plain.unset_is.is_empty());
}

#[test]
fn it_is_refused_where_it_means_nothing() {
    let message = |result: Result<Definition, DefinitionError>| match result {
        Err(DefinitionError::Invalid { location, message }) => format!("{location}: {message}"),
        other => panic!("expected Invalid, got {other:?}"),
    };
    assert_eq!(
        message(with("    type: string\n    unset-is: [\"\"]\n")),
        "properties.p.unset-is: `unset-is` is only allowed on a `json` property"
    );
    assert!(
        message(with("    type: json\n    unset-is: \"\"\n")).starts_with("properties.p.unset-is:")
    );
    assert!(
        message(with("    type: json\n    unset-is: [{}]\n")).starts_with("properties.p.unset-is:")
    );
    assert!(
        message(with(
            "    type: json\n    merge: true\n    write: main:/p\n    unset-is: [null]\n"
        ))
        .starts_with("properties.p.unset-is:")
    );
}

#[test]
fn the_read_back_the_live_run_recorded_is_no_change() {
    assert!(same(written(), read_back()));
}

#[test]
fn a_member_with_another_value_is_still_a_change() {
    let mut live = read_back();
    live[0]["configEntry"]["description"] = json!("added by hand");
    assert!(!same(written(), live));
    let mut live = read_back();
    live[1]["configEntry"]["entryValue"] = json!(3);
    assert!(!same(written(), live));
    // The control's value is set live while the project leaves it unset: a change.
    let mut live = read_back();
    live[0]["configEntry"]["entryValue"] = json!("Hello");
    assert!(!same(written(), live));
}

#[test]
fn only_a_member_the_project_leaves_out_is_given_leave() {
    // The project says a value for the member, and Roblox has another: a change, even though it is empty.
    let mut wanted = written();
    wanted[0]["configEntry"]["description"] = json!("greeting");
    assert!(!same(wanted, read_back()));
    // A member the project sets to the empty value is the same as Roblox giving it.
    let mut wanted = written();
    wanted[0]["configEntry"]["description"] = json!("");
    assert!(same(wanted, read_back()));
}

#[test]
fn a_list_of_another_length_or_a_member_roblox_lacks_is_a_change() {
    let mut live = read_back();
    live.as_array_mut().unwrap().pop();
    assert!(!same(written(), live));
    let mut wanted = written();
    wanted[0]["configEntry"]["description"] = json!("greeting");
    let mut live = read_back();
    live[0]["configEntry"]
        .as_object_mut()
        .unwrap()
        .remove("description");
    assert!(!same(wanted, live));
}

#[test]
fn without_the_key_the_empty_members_are_a_change() {
    let mut property = items();
    property.unset_is.clear();
    assert_ne!(
        compare(&property, &written(), &Observed::Known(read_back())),
        Difference::Same
    );
}

#[test]
fn a_change_shows_the_live_value_as_read() {
    let mut live = read_back();
    live[1]["configEntry"]["entryValue"] = json!(3);
    match compare(&items(), &written(), &Observed::Known(live.clone())) {
        Difference::Changed { from, to } => {
            assert_eq!(from, Some(live));
            assert_eq!(to, written());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_experiment_definition_says_it_of_its_variants() {
    let definition = builtin_definition("experiment").unwrap().unwrap();
    let property = definition.property("inGameConfigVariants").unwrap();
    assert_eq!(property.unset_is, [json!(""), Value::Null]);
    assert_eq!(
        compare(property, &written(), &Observed::Known(read_back())),
        Difference::Same
    );
}
