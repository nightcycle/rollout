//! Round 52: `read.<source>.confirm-empty` ("A read that answers empty") and `never-gone` ("An item that is never gone"),
//! in `docs/13`.

use rollout_spec::Spec;
use serde_json::json;

use super::*;

fn with_source(extra: &str) -> Result<Definition, DefinitionError> {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID{extra} }}\nproperties:\n  p:\n    type: string\n    read: main:/p\n"
    ))
}

#[test]
fn confirm_empty_parses_and_defaults_to_none() {
    let found =
        with_source(", confirm-empty: { at: [/entries, /conditionalRules/rules], after: 10 }")
            .unwrap();
    let confirm = found.source("main").unwrap().confirm_empty.clone().unwrap();
    assert_eq!(confirm.at, vec!["/entries", "/conditionalRules/rules"]);
    assert_eq!(confirm.after, 10);
    assert!(
        with_source("")
            .unwrap()
            .source("main")
            .unwrap()
            .confirm_empty
            .is_none()
    );
    // One pointer may be written as text.
    let one = with_source(", confirm-empty: { at: /entries, after: 3 }").unwrap();
    assert_eq!(
        one.source("main")
            .unwrap()
            .confirm_empty
            .clone()
            .unwrap()
            .at,
        vec!["/entries"]
    );
}

#[test]
fn confirm_empty_refuses_every_malformed_form() {
    for bad in [
        "confirm-empty: 10",
        "confirm-empty: { after: 10 }",
        "confirm-empty: { at: [/entries] }",
        "confirm-empty: { at: [], after: 10 }",
        "confirm-empty: { at: [entries], after: 10 }",
        "confirm-empty: { at: [3], after: 10 }",
        "confirm-empty: { at: [''], after: 10 }",
        "confirm-empty: { at: [/entries], after: 0 }",
        "confirm-empty: { at: [/entries], after: 61 }",
        "confirm-empty: { at: [/entries], after: ten }",
        "confirm-empty: { at: [/entries], after: 10, extra: 1 }",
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

#[test]
fn a_response_is_empty_when_every_pointer_holds_nothing() {
    let confirm = ConfirmEmpty {
        at: vec!["/entries".to_owned(), "/conditionalRules/rules".to_owned()],
        after: 10,
    };
    for empty in [
        json!({}),
        json!({"entries": {}}),
        json!({"entries": null, "conditionalRules": null}),
        json!({"entries": {}, "conditionalRules": {"rules": {}, "rulesOrder": []}}),
        json!({"metadata": {"configVersion": 3}, "entries": {}, "conditionalRules": null}),
        json!({"entries": [], "conditionalRules": {"rules": []}}),
    ] {
        assert!(confirm.is_empty(&empty), "{empty}");
    }
    for members in [
        json!({"entries": {"k": "v"}}),
        json!({"entries": {}, "conditionalRules": {"rules": {"r": {"tokens": []}}}}),
        json!({"conditionalRules": {"rules": {"r": {}}}}),
        json!({"entries": "text"}),
        json!({"entries": 0}),
    ] {
        assert!(!confirm.is_empty(&members), "{members}");
    }
}

fn config_with(at: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsingleton: true\nread:\n  main:\n    op: GET apis/creator-configs-public-api/v1/configs/universes/{{universeId}}/repositories/{{repository}}\n    params: {{ universeId: $experience.id, repository: $id }}\n    confirm-empty: {{ at: [{at}], after: 10 }}\nproperties:\n  p:\n    type: integer\n    read: main:/metadata/configVersion\n"
    ))
    .unwrap()
}

#[test]
fn the_contract_checks_the_pointers_of_confirm_empty_against_the_response() {
    let spec = Spec::embedded().unwrap();
    let found = validate(&config_with("/entries, /conditionalRules/rules"), &spec);
    assert!(
        !found.iter().any(|p| p.location.contains("confirm-empty")),
        "{found:?}"
    );
    let found = validate(&config_with("/entries, /nothere"), &spec);
    assert!(
        found
            .iter()
            .any(|p| p.kind == "unknown-pointer" && p.location == "read.main.confirm-empty.at"),
        "{found:?}"
    );
}

fn never_gone(extra: &str) -> Result<Definition, DefinitionError> {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsection: things\nid: label\nnever-gone: true\nread:\n  main: {{ op: GET x/ID{extra} }}\ncreate: {{ op: PUT x/ID, body: json }}\nproperties:\n  p:\n    type: string\n    read: main:/p\n    write: [create:/p]\n"
    ))
}

#[test]
fn never_gone_parses_defaults_to_false_and_needs_a_create_and_a_read() {
    assert!(never_gone("").unwrap().never_gone);
    let plain = Definition::from_yaml_str(
        "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  p:\n    type: string\n    read: main:/p\n",
    )
    .unwrap();
    assert!(!plain.never_gone);
    for bad in [
        // no create
        "kind: thing\nsection: things\nid: label\nnever-gone: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  p:\n    type: string\n    read: main:/p\n",
        // a singleton
        "kind: thing\nsingleton: true\nnever-gone: true\nread:\n  main: { op: GET x/ID }\ncreate: { op: PUT x/ID, body: json }\nproperties:\n  p:\n    type: string\n    read: main:/p\n    write: [create:/p]\n",
        // not a boolean
        "kind: thing\nsection: things\nid: label\nnever-gone: yes please\nread:\n  main: { op: GET x/ID }\ncreate: { op: PUT x/ID, body: json }\nproperties:\n  p:\n    type: string\n    read: main:/p\n    write: [create:/p]\n",
    ] {
        assert!(
            matches!(
                Definition::from_yaml_str(bad),
                Err(DefinitionError::Invalid { .. })
            ),
            "{bad}"
        );
    }
}

#[test]
fn the_built_in_config_says_both() {
    let config = builtin_definition("config").unwrap().unwrap();
    assert!(config.never_gone);
    let published = config.source("published").unwrap();
    let confirm = published.confirm_empty.clone().unwrap();
    assert_eq!(confirm.at, vec!["/entries", "/conditionalRules/rules"]);
    assert_eq!(confirm.after, 10);
    // The draft's read is not confirmed: an empty draft is no evidence of anything, and it is read for a partial update only.
    assert!(config.source("draft").unwrap().confirm_empty.is_none());
    // No other built-in kind says it (the kinds it could apply to are listed in `docs/13`).
    for definition in builtin().unwrap() {
        if definition.kind != "config" {
            assert!(!definition.never_gone, "{}", definition.kind);
        }
    }
}
