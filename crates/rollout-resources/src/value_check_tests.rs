//! Tests for `check` ("A rule a value must meet" in `docs/13`): what a property says its value must be
//! before it is sent, how a value is judged, and what the experiment's name and duration say. Each rule of the
//! experiment is Roblox's own message, recorded in `docs/09` on 2026-12-04.

use serde_json::{Value, json};

use super::*;

fn with(extra: &str) -> Result<Definition, DefinitionError> {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nproperties:\n  p:\n    read: main:/p\n    write: main:/p\n{extra}"
    ))
}

fn property(extra: &str) -> PropertyDef {
    with(extra).unwrap().properties.remove(0).1
}

fn invalid(result: Result<Definition, DefinitionError>) -> String {
    match result {
        Err(DefinitionError::Invalid { location, message }) => format!("{location}: {message}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

fn experiment(name: &str) -> PropertyDef {
    builtin_definition("experiment")
        .unwrap()
        .unwrap()
        .property(name)
        .unwrap()
        .clone()
}

const NAME_RULE: &str = "    type: string\n    check: { first: [letters], only: [letters, digits, \"_\", \".\"], max-length: 100, text: \"a name starts with a letter\" }\n";

#[test]
fn a_rule_parses_with_its_parts_and_a_property_has_none_by_default() {
    let rule = property(NAME_RULE).check.unwrap();
    assert_eq!(rule.max_length, Some(100));
    assert_eq!(rule.min_length, None);
    assert_eq!(rule.text, "a name starts with a letter");
    assert!(property("    type: string\n").check.is_none());
    let number = property("    type: integer\n    check: { min: 14, max: 60, text: \"days\" }\n")
        .check
        .unwrap();
    assert_eq!((number.min, number.max), (Some(14.0), Some(60.0)));
}

#[test]
fn a_rule_is_refused_where_it_cannot_apply() {
    let at = |extra: &str| invalid(with(extra));
    assert_eq!(
        at("    type: integer\n    check: { max-length: 3, text: t }\n"),
        "properties.p.check.max-length: `max-length` is for text, and this property is not a string"
    );
    assert_eq!(
        at("    type: string\n    check: { min: 3, text: t }\n"),
        "properties.p.check.min: `min` is for a number, and this property is not an integer or a number"
    );
    assert!(at("    type: string\n    check: { max-length: 3 }\n").contains("check.text"));
    assert!(at("    type: string\n    check: { text: t }\n").contains("states nothing"));
    assert!(
        at("    type: string\n    check: { max-length: 3, wat: 1, text: t }\n").contains("wat")
    );
    assert!(at("    type: integer\n    check: { min: 9, max: 3, text: t }\n").contains("`min`"));
    assert!(at("    type: string\n    check: { first: [spaces], text: t }\n").contains("spaces"));
    assert!(at("    type: string\n    check: { only: [\"ab\"], text: t }\n").contains("\"ab\""));
    assert!(at("    type: string\n    check: 3\n").contains("expected a mapping"));
    // A rule is about a value the project writes.
    let text = "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  p:\n    type: string\n    read: main:/p\n    check: { max-length: 3, text: t }\n";
    assert!(invalid(Definition::from_yaml_str(text)).contains("no write"));
}

fn judge(property: &PropertyDef, value: Value) -> Result<(), String> {
    check_desired("p", property, &value)
}

#[test]
fn text_is_judged_by_its_first_character_its_characters_and_its_length() {
    let name = property(NAME_RULE);
    assert_eq!(judge(&name, json!("rolloutTestA")), Ok(()));
    assert_eq!(judge(&name, json!("a_b.c9")), Ok(()));
    let first = judge(&name, json!("1abc")).unwrap_err();
    assert!(
        first.contains("first character must be a letter"),
        "{first}"
    );
    assert!(first.contains("a name starts with a letter"), "{first}");
    let space = judge(&name, json!("rollout test A")).unwrap_err();
    assert!(space.contains("' '"), "{space}");
    assert!(space.contains("position 8"), "{space}");
    let long = judge(&name, json!("a".repeat(101))).unwrap_err();
    assert!(long.contains("at most 100 characters"), "{long}");
    assert!(long.contains("101"), "{long}");
    assert_eq!(judge(&name, json!("a".repeat(100))), Ok(()));
    assert!(
        judge(&name, json!(""))
            .unwrap_err()
            .contains("first character must be a letter")
    );
}

#[test]
fn a_number_is_judged_by_its_range_and_null_by_nothing() {
    let days =
        property("    type: integer\n    check: { min: 14, max: 60, text: \"14 to 60 days\" }\n");
    assert_eq!(judge(&days, json!(14)), Ok(()));
    assert_eq!(judge(&days, json!(60)), Ok(()));
    let low = judge(&days, json!(13)).unwrap_err();
    assert!(low.contains("at least 14") && low.contains("13"), "{low}");
    let high = judge(&days, json!(61)).unwrap_err();
    assert!(high.contains("at most 60") && high.contains("61"), "{high}");
    assert_eq!(judge(&days, Value::Null), Ok(()));
    let name = property(NAME_RULE);
    assert_eq!(judge(&name, Value::Null), Ok(()));
}

#[test]
fn the_experiment_name_says_what_roblox_said() {
    let name = experiment("name");
    assert_eq!(judge(&name, json!("rolloutTestA")), Ok(()));
    assert!(judge(&name, json!("rollout test A")).is_err());
    assert!(judge(&name, json!("9lives")).is_err());
    assert!(judge(&name, json!("a".repeat(101))).is_err());
    let message = judge(&name, json!("rollout test A")).unwrap_err();
    assert!(
        message.contains("must start with a letter, may include letters, numbers, underscores (_) and periods (.), and be at most 100 characters"),
        "{message}"
    );
}

#[test]
fn the_experiment_duration_is_fourteen_to_sixty_days_in_seconds() {
    let duration = experiment("durationSeconds");
    assert!(judge(&duration, json!(86_400)).is_err());
    assert_eq!(judge(&duration, json!(1_209_600)), Ok(()));
    assert_eq!(judge(&duration, json!(5_184_000)), Ok(()));
    assert!(judge(&duration, json!(5_184_001)).is_err());
    let message = judge(&duration, json!(86_400)).unwrap_err();
    assert!(
        message.contains("must be between 14 and 60 days"),
        "{message}"
    );
}

/// The contract says of a definition built another way what loading says of a file.
#[test]
fn the_contract_refuses_a_rule_and_an_unset_list_that_do_not_fit_their_property() {
    let spec = rbx_web::spec::Spec::embedded().unwrap();
    let mut definition = builtin_definition("experiment").unwrap().unwrap();
    for (name, property) in &mut definition.properties {
        match name.as_str() {
            // A rule about characters on an integer, with no reason.
            "exposurePercent" => {
                let mut rule = property.check.clone().unwrap();
                rule.max_length = Some(3);
                rule.text = String::new();
                property.check = Some(rule);
            }
            // A rule about a range on a string, and on a property that has no write.
            "state" => {
                property.check = Some(ValueRule {
                    first: vec![],
                    only: vec![],
                    min_length: None,
                    max_length: None,
                    min: Some(1.0),
                    max: None,
                    text: "t".to_owned(),
                });
                property.unset_is = vec![json!("")];
            }
            _ => {}
        }
    }
    let found: Vec<(String, String)> = validate(&definition, &spec)
        .into_iter()
        .filter(|p| p.location.starts_with("properties."))
        .map(|p| (p.kind, p.location))
        .collect();
    for expected in [
        ("bad-write", "properties.exposurePercent.check"),
        ("bad-write", "properties.state.check"),
        ("bad-read", "properties.state.unset-is"),
    ] {
        assert!(
            found.contains(&(expected.0.to_owned(), expected.1.to_owned())),
            "{expected:?} in {found:?}"
        );
    }
    // And the shipped definition has none.
    let shipped = builtin_definition("experiment").unwrap().unwrap();
    let problems = validate(&shipped, &spec);
    assert!(problems.is_empty(), "{problems:?}");
}
