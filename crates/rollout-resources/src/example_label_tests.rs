//! Documentation-only example labels for kinds named by the project.

use rbx_web::spec::Spec;
use serde_json::json;

use super::*;

const NAMED: &str = "\
kind: item
section: items
id: label
list: { op: GET apis/items, items: /items, id: /id }
properties:
  name: { type: string, read: item:/name }
";

fn parse_error(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an invalid definition, got {other:?}"),
    }
}

#[test]
fn example_label_accepts_text_and_whole_numbers_without_changing_behaviour() {
    let original = Definition::from_yaml_str(NAMED).unwrap();
    assert_eq!(original.example_label, None);
    for (yaml, expected) in [
        ("es", "es"),
        ("'156'", "156"),
        ("'00156'", "00156"),
        ("156", "156"),
        ("0", "0"),
        ("-156", "-156"),
        ("18446744073709551615", "18446744073709551615"),
    ] {
        let mut definition =
            Definition::from_yaml_str(&format!("{NAMED}example-label: {yaml}\n")).unwrap();
        assert_eq!(definition.example_label.take().as_deref(), Some(expected));
        assert_eq!(definition, original);
    }
}

#[test]
fn empty_and_wrong_type_example_labels_fail_at_the_key() {
    for (yaml, message) in [
        ("''", "must not be empty"),
        ("null", "expected text or a whole number"),
        ("true", "expected text or a whole number"),
        ("1.5", "expected text or a whole number"),
        ("156.0", "expected text or a whole number"),
        ("[es]", "expected text or a whole number"),
        ("{name: es}", "expected text or a whole number"),
    ] {
        let (location, actual) = parse_error(&format!("{NAMED}example-label: {yaml}\n"));
        assert_eq!(location, "example-label", "{yaml}");
        assert!(actual.contains(message), "{yaml}: {actual}");
    }
}

#[test]
fn example_labels_require_a_kind_named_by_the_project_at_load_time() {
    for id in ["", "id: name\n", "id: 156\n"] {
        let text = NAMED.replace("id: label\n", id);
        let (location, message) = parse_error(&format!("{text}example-label: es\n"));
        assert_eq!(location, "example-label", "{id}");
        assert!(message.contains("the label of this kind is the developer's choice"));
    }
    let singleton = "kind: settings\nsingleton: true\nread: { main: { op: GET apis/items } }\nproperties: { name: { type: string, read: main:/name } }\nexample-label: es\n";
    let (location, message) = parse_error(singleton);
    assert_eq!(location, "example-label");
    assert!(message.contains("the label of this kind is the developer's choice"));
}

#[test]
fn the_contract_checks_example_labels_on_definitions_constructed_in_code() {
    let spec = Spec::from_value(json!({
        "servers": [{"url": "https://apis.roblox.com"}],
        "paths": {"/items": {"get": {}}}
    }))
    .unwrap();
    let mut definition = Definition::from_yaml_str(NAMED).unwrap();
    for label in [None, Some("es")] {
        definition.example_label = label.map(str::to_owned);
        assert!(validate(&definition, &spec).is_empty());
    }
    for (id, label, message) in [
        (Some("label"), "", "must not be empty"),
        (
            None,
            "es",
            "the label of this kind is the developer's choice",
        ),
        (
            Some("name"),
            "es",
            "the label of this kind is the developer's choice",
        ),
    ] {
        definition.id = id.map(str::to_owned);
        definition.example_label = Some(label.to_owned());
        let problems = validate(&definition, &spec);
        let problem = problems
            .iter()
            .find(|p| p.location == "example-label")
            .unwrap();
        assert_eq!(problem.kind, "bad-label");
        assert!(problem.message.contains(message));
    }
}

#[test]
fn builtins_have_their_valid_example_labels_and_config_keeps_its_comment_fallback() {
    let definitions = builtin().unwrap();
    for (kind, expected) in [
        ("language", Some("es")),
        ("translation", Some("es")),
        ("translator", Some("156")),
        ("translatorGroup", Some("156")),
        ("translatorGroupRole", Some("156")),
        ("config", None),
    ] {
        let definition = definitions.iter().find(|d| d.kind == kind).unwrap();
        assert!(definition.id_is_label(), "{kind}");
        assert_eq!(definition.example_label.as_deref(), expected, "{kind}");
    }
}
