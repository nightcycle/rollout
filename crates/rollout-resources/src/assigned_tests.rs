//! Tests for `assigned` ("Members Roblox assigns" in `docs/13`): the members of each item of a `json` list that
//! Roblox gives and the project never writes, so that what Roblox has for one the project leaves out is no change.
//! The case is the one the thirty-fourth reading found: a started experiment's variants carry the `variantId`
//! Roblox gave them when the experiment began to run (the spec: "Only assigned once the experiment starts running").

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
    assigned: [variantMeta/variantId]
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

fn message(result: Result<Definition, DefinitionError>) -> String {
    match result {
        Err(DefinitionError::Invalid { location, message }) => format!("{location}: {message}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

fn same(property: &PropertyDef, wanted: Value, live: Value) -> bool {
    compare(property, &wanted, &Observed::Known(live)) == Difference::Same
}

fn written() -> Value {
    json!([
        {"variantMeta": {"label": "control", "isBaseline": true, "weight": 50},
         "configEntry": {"key": "k"}},
        {"variantMeta": {"label": "plus", "isBaseline": false, "weight": 50},
         "configEntry": {"key": "k", "entryValue": 2}}
    ])
}

/// What Roblox reads for those variants once the experiment is running.
fn started() -> Value {
    json!([
        {"variantMeta": {"variantId": "9001", "label": "control", "isBaseline": true, "weight": 50},
         "configEntry": {"key": "k", "entryValue": null, "description": ""}},
        {"variantMeta": {"variantId": "9002", "label": "plus", "isBaseline": false, "weight": 50},
         "configEntry": {"key": "k", "entryValue": 2, "description": ""}}
    ])
}

#[test]
fn the_paths_parse_on_a_json_property_and_default_to_none() {
    assert_eq!(items().assigned, ["variantMeta/variantId"]);
    let plain =
        Definition::from_yaml_str(&ITEMS.replace("    assigned: [variantMeta/variantId]\n", ""))
            .unwrap()
            .properties
            .remove(0)
            .1;
    assert!(plain.assigned.is_empty());
}

#[test]
fn it_is_refused_where_it_means_nothing() {
    assert_eq!(
        message(with("    type: string\n    assigned: [a]\n")),
        "properties.p.assigned: `assigned` is only allowed on a `json` property"
    );
    for bad in ["x", "[\"\"]", "[/a]", "[a//b]", "[a/]", "[{}]", "[1]"] {
        let found = message(with(&format!("    type: json\n    assigned: {bad}\n")));
        assert!(
            found.starts_with("properties.p.assigned:"),
            "{bad}: {found}"
        );
    }
    assert!(
        message(with(
            "    type: json\n    merge: true\n    write: main:/p\n    assigned: [a]\n"
        ))
        .starts_with("properties.p.assigned:")
    );
}

#[test]
fn a_member_roblox_assigns_that_the_project_leaves_out_is_no_change() {
    assert!(same(&items(), written(), started()));
}

#[test]
fn it_holds_without_the_empty_members_key_too() {
    let mut property = items();
    property.unset_is.clear();
    let mut live = started();
    for item in live.as_array_mut().unwrap() {
        item["configEntry"]
            .as_object_mut()
            .unwrap()
            .remove("description");
        item["configEntry"]
            .as_object_mut()
            .unwrap()
            .remove("entryValue");
    }
    let mut wanted = written();
    wanted[1]["configEntry"]["entryValue"] = json!(2);
    live[1]["configEntry"]["entryValue"] = json!(2);
    assert!(same(&property, wanted, live));
}

#[test]
fn whatever_value_roblox_assigned_is_no_change() {
    let mut live = started();
    live[0]["variantMeta"]["variantId"] = json!(12345);
    live[1]["variantMeta"]["variantId"] = json!({"any": "shape"});
    assert!(same(&items(), written(), live));
}

#[test]
fn a_member_the_project_writes_is_compared_as_any_other() {
    let mut wanted = written();
    wanted[0]["variantMeta"]["variantId"] = json!("9001");
    wanted[1]["variantMeta"]["variantId"] = json!("9002");
    assert!(same(&items(), wanted.clone(), started()));
    wanted[1]["variantMeta"]["variantId"] = json!("other");
    assert!(!same(&items(), wanted, started()));
}

#[test]
fn another_member_that_differs_or_another_length_is_still_a_change() {
    let mut live = started();
    live[1]["variantMeta"]["weight"] = json!(40);
    assert!(!same(&items(), written(), live));
    let mut live = started();
    live.as_array_mut().unwrap().pop();
    assert!(!same(&items(), written(), live));
    let mut live = started();
    live[0]["variantMeta"]["label"] = json!("renamed");
    assert!(!same(&items(), written(), live));
}

#[test]
fn without_the_key_the_assigned_member_is_a_change() {
    let mut property = items();
    property.assigned.clear();
    assert_ne!(
        compare(&property, &written(), &Observed::Known(started())),
        Difference::Same
    );
}

#[test]
fn the_experiment_definition_says_it_of_both_variant_lists() {
    let definition = builtin_definition("experiment").unwrap().unwrap();
    for name in ["inGameConfigVariants", "matchmakingVariants"] {
        let property = definition.property(name).unwrap();
        assert_eq!(property.assigned, ["variantMeta/variantId"], "{name}");
    }
    let property = definition.property("inGameConfigVariants").unwrap();
    assert_eq!(
        compare(property, &written(), &Observed::Known(started())),
        Difference::Same
    );
}

#[test]
fn the_contract_refuses_a_definition_built_another_way_that_misuses_it() {
    let spec = rbx_web::spec::Spec::embedded().unwrap();
    let mut definition = builtin_definition("experiment").unwrap().unwrap();
    for (name, property) in &mut definition.properties {
        match name.as_str() {
            "state" => property.assigned = vec!["variantMeta/variantId".to_owned()],
            "targetingRule" => property.assigned = vec!["a//b".to_owned()],
            _ => {}
        }
    }
    let found: Vec<(String, String)> = validate(&definition, &spec)
        .into_iter()
        .filter(|p| p.location.starts_with("properties."))
        .map(|p| (p.kind, p.location))
        .collect();
    for expected in [
        ("bad-read", "properties.state.assigned"),
        ("bad-read", "properties.targetingRule.assigned"),
    ] {
        assert!(
            found.contains(&(expected.0.to_owned(), expected.1.to_owned())),
            "{expected:?} in {found:?}"
        );
    }
}
