//! Round 14, fix 2: `money` is judged by what is sent, and an enum's values have wire values of
//! their own ("A guard on spending" in `docs/13`).
//!
//! The guard on a resume compared the project's value, by name, with the names `money` lists. Two
//! values of one enum may share a wire value, so a patch file that gave `ACTIVE` a second name, or
//! that gave `paused` the wire value `ACTIVE` by a slip, loaded, and the project's `status: running`
//! then resumed a campaign without the flag, with the plan showing no spending.
//!
//! Nothing here is run against Roblox.

use serde_json::{Value, json};

use super::*;

const SUMMER_ID: &str = "555";

fn ctx() -> ParamContext<'static> {
    ParamContext {
        id: Some(SUMMER_ID),
        experience_id: Some("100"),
        parent_id: Some("100"),
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn campaign() -> Definition {
    builtin_definition("adCampaign").unwrap().unwrap()
}

/// The built-in campaign's `status` values, as a patch file restates them.
fn restated(values: Value) -> Value {
    json!({"properties": {"status": {"values": values}}})
}

fn load_error(patch: &Value) -> (String, String) {
    match builtin_with_patches(&[("adCampaign", patch)]).unwrap_err() {
        DefinitionError::Invalid { location, message } => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

/// A definition of the built-in campaign that was NOT loaded from text with the slip in it: the
/// enum's values are changed by hand, so that nothing the loader checks stands in the way. It shows
/// what the guard does by itself, for a definition built another way.
fn built_by_hand(change: impl FnOnce(&mut Vec<EnumValue>)) -> Definition {
    let mut definition = campaign();
    let (_, status) = definition
        .properties
        .iter_mut()
        .find(|(name, _)| name == "status")
        .unwrap();
    let PropertyKind::Enum { values } = &mut status.kind else {
        panic!("status is an enum");
    };
    change(values);
    definition
}

fn value(name: &str, wire: &str) -> EnumValue {
    EnumValue {
        name: name.to_owned(),
        wire: wire.to_owned(),
        number: None,
        read_only: false,
    }
}

/// Make the value `name` choose the resume, as a patch that adds the value would (`write-when`
/// names the values that choose a call; one it does not name is written by no call).
fn chooses_the_resume(definition: &mut Definition, name: &str) {
    let (_, status) = definition
        .properties
        .iter_mut()
        .find(|(property, _)| property == "status")
        .unwrap();
    status.write_when.push((
        json!(name),
        WriteRef {
            target: "resume".to_owned(),
            pointer: "/status".to_owned(),
        },
    ));
}

// ------------------------------------------------ a definition that is loaded refuses a shared wire

/// The twelfth reading's b1, first form: a patch file gives `ACTIVE` a second name.
#[test]
fn a_patch_that_gives_active_a_second_name_fails_the_load_and_names_both_values() {
    let patch = restated(json!([
        {"name": "active", "wire": "ACTIVE"},
        {"name": "paused", "wire": "PAUSED"},
        {"name": "cancelled", "wire": "CANCELLED", "read-only": true},
        {"name": "running", "wire": "ACTIVE"}
    ]));
    let (location, message) = load_error(&patch);
    assert_eq!(location, "properties.status.values[3].wire");
    assert_eq!(
        message,
        "`active` and `running` share the wire value `ACTIVE`; a wire value names one value of an enum, since it is all that tells two values apart"
    );
}

/// The twelfth reading's b1, second form: a slip gives `paused` the wire value `ACTIVE`.
#[test]
fn a_patch_that_gives_paused_the_wire_value_of_active_fails_the_load() {
    let patch = restated(json!([
        {"name": "active", "wire": "ACTIVE"},
        {"name": "paused", "wire": "ACTIVE"},
        {"name": "cancelled", "wire": "CANCELLED", "read-only": true}
    ]));
    let (location, message) = load_error(&patch);
    assert_eq!(location, "properties.status.values[1].wire");
    assert_eq!(
        message,
        "`active` and `paused` share the wire value `ACTIVE`; a wire value names one value of an enum, since it is all that tells two values apart"
    );
}

/// A wire value that differs only in case is the same wire value to a read, which does not tell
/// the two apart, so it is refused too, and says so.
#[test]
fn a_wire_value_that_differs_only_in_case_is_the_same_wire_value() {
    let patch = restated(json!([
        {"name": "active", "wire": "ACTIVE"},
        {"name": "paused", "wire": "PAUSED"},
        {"name": "running", "wire": "Active"}
    ]));
    let (location, message) = load_error(&patch);
    assert_eq!(location, "properties.status.values[2].wire");
    assert_eq!(
        message,
        "`active` and `running` share a wire value, as `ACTIVE` and `Active` read without regard to case; a wire value names one value of an enum, since it is all that tells two values apart"
    );
}

/// An enum written in a definition's own text is refused the same way, wherever it is.
#[test]
fn an_enum_with_two_values_of_one_wire_value_fails_the_load_of_any_definition() {
    let text = "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  level:\n    type: enum\n    read: main:/level\n    values:\n      - { name: low, wire: LOW }\n      - { name: high, wire: HIGH }\n      - { name: tall, wire: HIGH }\n";
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => {
            assert_eq!(location, "properties.level.values[2].wire");
            assert!(message.starts_with("`high` and `tall` share"), "{message}");
        }
        other => panic!("expected an Invalid error, got {other:?}"),
    }
    // The same two names with wire values of their own load.
    let text = text.replace("name: tall, wire: HIGH", "name: tall, wire: TALL");
    Definition::from_yaml_str(&text).unwrap();
}

/// Names that differ and wires that differ are all the check wants: every built-in definition
/// still loads, and none has an enum with two values of one wire value.
#[test]
fn every_built_in_definition_still_loads_and_none_shares_a_wire_value() {
    let definitions = builtin().unwrap();
    assert!(definitions.len() > 20);
    for definition in &definitions {
        for (name, property) in &definition.properties {
            let PropertyKind::Enum { values } = &property.kind else {
                continue;
            };
            for (i, one) in values.iter().enumerate() {
                for other in &values[i + 1..] {
                    assert!(
                        !one.wire.eq_ignore_ascii_case(&other.wire),
                        "{}.{name}: `{}` and `{}` share a wire value",
                        definition.kind,
                        one.name,
                        other.name
                    );
                }
            }
        }
    }
}

// --------------------------------- what is sent decides, whether or not the load check is there

/// The check at load is taken out of the picture by building the definition by hand. The guard
/// still holds the resume, because it judges what a change would send: `running` sends `ACTIVE`,
/// which is the wire value of `active`, the name `money` lists.
#[test]
fn a_second_name_for_active_still_commits_money_when_nothing_checked_the_load() {
    let mut definition = built_by_hand(|values| values.push(value("running", "ACTIVE")));
    chooses_the_resume(&mut definition, "running");
    let (calls, left) = plan_update(
        &definition,
        &desired(&[("status", json!("running"))]),
        &ctx(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "resume");
    assert_eq!(calls[0].properties, ["status"]);
    // What it sends is the resume, and the call is guarded as a resume is.
    match &calls[0].body {
        WriteBody::Json(body) => assert_eq!(body, &json!({"status": "ACTIVE"})),
        other => panic!("expected a json body, got {other:?}"),
    }
    assert!(calls[0].spends_money, "{:?}", calls[0]);
    // The name that was always listed still does.
    let (calls, _) = plan_update(
        &definition,
        &desired(&[("status", json!("active"))]),
        &ctx(),
    )
    .unwrap();
    assert!(calls[0].spends_money);
}

/// The second form: `paused` was given the wire value `ACTIVE` by a slip. `status: paused` then
/// sends a resume, and is held as one.
#[test]
fn a_pause_that_sends_the_wire_value_of_active_commits_money_when_nothing_checked_the_load() {
    let definition = built_by_hand(|values| {
        for value in values.iter_mut().filter(|v| v.name == "paused") {
            value.wire = "ACTIVE".to_owned();
        }
    });
    let (calls, _) = plan_update(
        &definition,
        &desired(&[("status", json!("paused"))]),
        &ctx(),
    )
    .unwrap();
    assert_eq!(calls.len(), 1);
    match &calls[0].body {
        WriteBody::Json(body) => assert_eq!(body, &json!({"status": "ACTIVE"})),
        other => panic!("expected a json body, got {other:?}"),
    }
    assert!(calls[0].spends_money, "{:?}", calls[0]);
}

/// A pause that sends `PAUSED` still commits nothing, in the same definitions: the judgement is by
/// the wire value, not a blanket hold on the property.
#[test]
fn what_sends_a_wire_value_that_is_not_listed_commits_nothing() {
    let mut definition = built_by_hand(|values| values.push(value("running", "ACTIVE")));
    chooses_the_resume(&mut definition, "running");
    let (calls, _) = plan_update(
        &definition,
        &desired(&[("status", json!("paused"))]),
        &ctx(),
    )
    .unwrap();
    assert_eq!(calls.len(), 1);
    assert!(!calls[0].spends_money, "{:?}", calls[0]);
}
