//! Round 49: `names-in` ("A name with nothing behind it" in `docs/13`) and `members-need` ("A rule with nothing in it"),
//! the two keys that let a definition say what Roblox does with a rule that has no tokens (seen live on 2026-12-04: it is
//! dropped, and its name stays in the order).

use rbx_web::lenient::Warnings;
use serde_json::{Value, json};

use super::*;
use crate::desired::{compare, hollow_members};
use crate::observe::{Sources, observe_property};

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
    read: main:/rules
    write: overwrite:/rules
    members-need:
      at: /tokens
      text: "Roblox drops a rule with no tokens"
      with: [order]
  order:
    type: json
    read: main:/order
    write: overwrite:/order
    names-in: main:/rules
"#;

fn definition() -> Definition {
    Definition::from_yaml_str(RULES).unwrap()
}

fn property(name: &str) -> PropertyDef {
    definition().property(name).cloned().unwrap()
}

fn with(extra: &str) -> Result<Definition, DefinitionError> {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nupdate:\n  overwrite: {{ op: PUT x/ID, body: json }}\nproperties:\n  p:\n    read: main:/p\n{extra}"
    ))
}

fn message(result: Result<Definition, DefinitionError>) -> String {
    match result {
        Err(DefinitionError::Invalid { location, message }) => format!("{location}: {message}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

fn read_order(body: Value) -> (Observed, Warnings) {
    let mut sources = Sources::new();
    sources.insert("main", body);
    let mut warnings = Warnings::new();
    let observed = observe_property(
        "order",
        &property("order"),
        &sources,
        "thing",
        &mut warnings,
    );
    (observed, warnings)
}

// ---- names-in

#[test]
fn names_in_parses_and_defaults_to_none() {
    let found = property("order").names_in.unwrap();
    assert_eq!(
        (found.source.as_str(), found.pointer.as_str()),
        ("main", "/rules")
    );
    assert!(property("rules").names_in.is_none());
}

#[test]
fn names_in_is_refused_where_it_means_nothing() {
    assert_eq!(
        message(with(
            "    type: string
    names-in: main:/q
"
        )),
        "properties.p.names-in: `names-in` is only allowed on a `json` property"
    );
    for bad in ["noslash", "7", "[main:/q]"] {
        let found = message(with(&format!(
            "    type: json
    names-in: {bad}
"
        )));
        assert!(
            found.starts_with("properties.p.names-in:"),
            "{bad}: {found}"
        );
    }
    assert!(
        message(with(
            "    type: json
    names-in: nothere:/q
"
        ))
        .contains("not a source this property reads")
    );
    assert!(
        message(with(
            "    type: json
    merge: true
    write: overwrite:/p
    names-in: main:/q
"
        ))
        .starts_with("properties.p.names-in:")
    );
}

#[test]
fn a_name_with_no_rule_in_the_same_read_is_left_out() {
    let (observed, warnings) = read_order(json!({
        "rules": {"a": {"tokens": [1]}}, "order": ["a", "dangling"]
    }));
    assert_eq!(observed, Observed::Known(json!(["a"])));
    assert!(warnings.is_empty());
    // Every name is dangling when there are no rules: null, or none at all.
    for rules in [
        json!({"rules": null, "order": ["x"]}),
        json!({"order": ["x"]}),
    ] {
        assert_eq!(read_order(rules).0, Observed::Known(json!([])));
    }
}

#[test]
fn names_that_all_have_rules_are_read_as_they_are_in_their_order() {
    let (observed, _) = read_order(json!({
        "rules": {"a": {}, "b": {}}, "order": ["b", "a"]
    }));
    assert_eq!(observed, Observed::Known(json!(["b", "a"])));
}

#[test]
fn the_dangling_name_is_no_change_and_a_real_difference_still_is() {
    let order = property("order");
    let live = read_order(json!({"rules": {}, "order": ["gone"]})).0;
    assert_eq!(compare(&order, &json!([]), &live), Difference::Same);
    let live = read_order(json!({"rules": {"a": {}, "b": {}}, "order": ["a", "b", "gone"]})).0;
    assert_eq!(compare(&order, &json!(["a", "b"]), &live), Difference::Same);
    assert!(matches!(
        compare(&order, &json!(["b", "a"]), &live),
        Difference::Changed { .. }
    ));
}

#[test]
fn an_object_that_cannot_be_read_leaves_the_order_as_roblox_gave_it() {
    // One damaged field makes only its own property unknown: the order is read as it is, and `rules` warns for itself.
    let (observed, warnings) = read_order(json!({"rules": "none", "order": ["a"]}));
    assert_eq!(observed, Observed::Known(json!(["a"])));
    assert!(warnings.is_empty());
}

// ---- members-need

#[test]
fn members_need_parses_with_its_text_and_companions() {
    let need = property("rules").members_need.unwrap();
    assert_eq!(need.at, "/tokens");
    assert_eq!(need.with, ["order"]);
    assert!(need.text.contains("drops a rule"));
    assert!(property("order").members_need.is_none());
}

#[test]
fn members_need_is_refused_where_it_means_nothing() {
    for (extra, expect) in [
        (
            "    type: string\n    write: overwrite:/p\n    members-need: { at: /t, text: x }\n",
            "properties.p.members-need: `members-need` is only allowed on a `json` property",
        ),
        (
            "    type: json\n    members-need: { at: /t, text: x }\n",
            "properties.p.members-need: `members-need` is about a value the project writes, and this property has no write",
        ),
        (
            "    type: json\n    write: overwrite:/p\n    members-need: { at: /t }\n",
            "properties.p.members-need.text: required key is missing",
        ),
        (
            "    type: json\n    write: overwrite:/p\n    members-need: { text: x }\n",
            "properties.p.members-need.at: required key is missing",
        ),
        (
            "    type: json\n    write: overwrite:/p\n    members-need: { at: \"\", text: x }\n",
            "properties.p.members-need.at: `at` must name a field of each member, not the member itself",
        ),
        (
            "    type: json\n    write: overwrite:/p\n    members-need: { at: /t, text: x, with: q }\n",
            "properties.p.members-need.with: expected a list of property names; found \"q\"",
        ),
        (
            "    type: json\n    write: overwrite:/p\n    members-need: { at: /t, text: x, other: 1 }\n",
            "properties.p.members-need.other: unknown key `other`",
        ),
    ] {
        let found = message(with(extra));
        assert!(found.starts_with(expect), "{extra}: {found}");
    }
}

#[test]
fn a_member_with_nothing_at_the_pointer_is_hollow() {
    let rules = property("rules");
    let found = hollow_members(
        &rules,
        &json!({
            "empty": {"tokens": []}, "missing": {}, "null": {"tokens": null},
            "text": {"tokens": ""}, "full": {"tokens": [{"operand": "x"}]}, "number": {"tokens": 0}
        }),
    );
    assert_eq!(found, ["empty", "missing", "null", "text"]);
    assert!(hollow_members(&rules, &json!({})).is_empty());
    assert!(hollow_members(&rules, &json!("not a map")).is_empty());
    // A property with no such need has no hollow member.
    assert!(hollow_members(&property("order"), &json!({"a": {}})).is_empty());
}

#[test]
fn the_built_in_config_says_both() {
    let config = crate::builtin_definition("config").unwrap().unwrap();
    let rules = config.property("conditionalRules.rules").unwrap();
    let need = rules.members_need.as_ref().unwrap();
    assert_eq!(need.at, "/tokens");
    assert_eq!(need.with, ["conditionalRules.rulesOrder"]);
    assert!(need.text.contains("give it tokens or take it out"));
    let order = config.property("conditionalRules.rulesOrder").unwrap();
    let names = order.names_in.as_ref().unwrap();
    assert_eq!(
        (names.source.as_str(), names.pointer.as_str()),
        ("published", "/conditionalRules/rules")
    );
}
