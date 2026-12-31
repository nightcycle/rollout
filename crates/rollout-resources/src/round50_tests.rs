//! Round 50: `version-at` on a read source ("A read whose version goes backwards" in `docs/13`) and `names-in` read on the
//! project's side as well as Roblox's ("A name with nothing behind it").

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;
use crate::observe::{Sources, keep_named_desired};

const RULES: &str = r#"
kind: thing
singleton: true
read:
  main: { op: GET x/ID }
update:
  overwrite: { op: PUT x/ID, body: json, whole: true }
properties:
  rules:
    type: json
    default: {}
    read: main:/rules
    write: overwrite:/rules
  order:
    type: json
    default: []
    read: main:/order
    write: overwrite:/order
    names-in: main:/rules
"#;

fn definition() -> Definition {
    Definition::from_yaml_str(RULES).unwrap()
}

fn roblox(body: Value) -> Sources {
    let mut sources = Sources::new();
    sources.insert("main", body);
    sources
}

fn kept(desired: &[(&str, Value)], value: Value, body: Value) -> Value {
    let desired: Vec<(String, Value)> = desired
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect();
    keep_named_desired(&definition(), "order", &value, (&desired, &roblox(body)))
}

// ---- version-at

fn with_source(extra: &str) -> Result<Definition, DefinitionError> {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID{extra} }}\nproperties:\n  p:\n    type: string\n    read: main:/p\n"
    ))
}

#[test]
fn version_at_parses_and_defaults_to_none() {
    let found = with_source(", version-at: /metadata/configVersion").unwrap();
    assert_eq!(
        found.source("main").unwrap().version_at.as_deref(),
        Some("/metadata/configVersion")
    );
    assert!(
        with_source("")
            .unwrap()
            .source("main")
            .unwrap()
            .version_at
            .is_none()
    );
}

#[test]
fn version_at_must_be_a_pointer_to_a_field() {
    for bad in [
        "version-at: ''",
        "version-at: configVersion",
        "version-at: 3",
    ] {
        assert!(
            matches!(
                with_source(&format!(", {bad}")),
                Err(DefinitionError::Invalid { .. })
            ),
            "{bad}"
        );
    }
}

fn config_with(pointer: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsingleton: true\nread:\n  main:\n    op: GET apis/creator-configs-public-api/v1/configs/universes/{{universeId}}/repositories/{{repository}}\n    params: {{ universeId: $experience.id, repository: $id }}\n    version-at: {pointer}\nproperties:\n  p:\n    type: integer\n    read: main:/metadata/configVersion\n"
    ))
    .unwrap()
}

#[test]
fn the_contract_checks_that_the_version_is_a_whole_number_in_the_response() {
    let spec = Spec::embedded().unwrap();
    let found = validate(&config_with("/metadata/configVersion"), &spec);
    assert!(
        !found.iter().any(|p| p.location.contains("version-at")),
        "{found:?}"
    );
    let found = validate(&config_with("/metadata/nothere"), &spec);
    assert!(
        found
            .iter()
            .any(|p| p.kind == "unknown-pointer" && p.location == "read.main.version-at"),
        "{found:?}"
    );
    let found = validate(&config_with("/entries"), &spec);
    assert!(
        found
            .iter()
            .any(|p| p.kind == "bad-read" && p.location == "read.main.version-at"),
        "{found:?}"
    );
}

// ---- names-in on the project's side

#[test]
fn a_name_the_projects_own_rules_lack_is_left_out_of_its_order() {
    let value = kept(
        &[("rules", json!({"a": {}}))],
        json!(["a", "ghost"]),
        json!({"rules": {"b": {}}, "order": []}),
    );
    assert_eq!(value, json!(["a"]));
}

#[test]
fn a_project_that_sets_no_rules_is_judged_by_the_rules_roblox_has() {
    let body = json!({"rules": {"b": {}}, "order": []});
    assert_eq!(kept(&[], json!(["b", "ghost"]), body.clone()), json!(["b"]));
    // Roblox has no rules at all: every name is dangling.
    let none = json!({"rules": null, "order": ["x"]});
    assert_eq!(kept(&[], json!(["b"]), none), json!([]));
}

#[test]
fn a_project_with_null_rules_has_none() {
    let value = kept(
        &[("rules", Value::Null)],
        json!(["a"]),
        json!({"rules": {"a": {}}}),
    );
    assert_eq!(value, json!([]));
}

#[test]
fn the_order_is_kept_as_it_is_when_a_side_cannot_be_told() {
    // The project's rules are not a map.
    let value = kept(
        &[("rules", json!("odd"))],
        json!(["a"]),
        json!({"rules": {}}),
    );
    assert_eq!(value, json!(["a"]));
    // Roblox's rules cannot be read (the source failed).
    let mut sources = Sources::new();
    sources.insert_failure("main", "down");
    let desired: Vec<(String, Value)> = Vec::new();
    let value = keep_named_desired(&definition(), "order", &json!(["a"]), (&desired, &sources));
    assert_eq!(value, json!(["a"]));
}

#[test]
fn an_element_that_is_not_text_and_a_value_that_is_not_a_list_are_kept() {
    let rules = [("rules", json!({"a": {}}))];
    assert_eq!(
        kept(&rules, json!(["a", 3, null]), json!({})),
        json!(["a", 3, null])
    );
    assert_eq!(kept(&rules, json!("a"), json!({})), json!("a"));
    // A property with no `names-in` is left as it is.
    let desired: Vec<(String, Value)> = Vec::new();
    let value = keep_named_desired(
        &definition(),
        "rules",
        &json!(["x"]),
        (&desired, &Sources::new()),
    );
    assert_eq!(value, json!(["x"]));
}

#[test]
fn the_two_sides_agree_for_the_same_dangling_name() {
    // Roblox's order is filtered as it is read, the project's as it is compared: the same order, whichever side names it.
    let body = json!({"rules": {}, "order": ["rolloutRule"]});
    let mut warnings = Warnings::new();
    let live = crate::observe::observe_property(
        "order",
        definition().property("order").unwrap(),
        &roblox(body.clone()),
        "thing",
        &mut warnings,
    );
    let desired = kept(&[], json!(["rolloutRule"]), body);
    assert_eq!(live, crate::observe::Observed::Known(desired));
}
