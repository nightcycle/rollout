//! Tests for `read-only` with a sentence ("Properties" in `docs/13`): a value rollout reports and
//! never changes, which says where it is set instead, so that a project that sets it is told. The
//! custom signal's weight is one: Roblox ignores it in the signal's own calls, and takes it from the
//! scoring configuration's update.

use serde_json::json;

use crate::{Definition, DefinitionError, builtin_definition, builtin_with_patches};

fn definition(property: &str) -> String {
    format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: 'GET x/{{id}}' }}\nupdate:\n  main: {{ op: 'PATCH x/{{id}}', body: json }}\nproperties:\n{property}"
    )
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

const SENTENCE: &str = "A signal's weight is set under its scoring configuration, in `customSignalWeights`, by the signal's name: Roblox ignores the weight in the signal's own calls.";

#[test]
fn a_read_only_property_may_say_where_its_value_is_set_instead() {
    let found = Definition::from_yaml_str(&definition(
        "  p: { type: number, read: 'main:/v', read-only: 'Set it in the other kind.' }\n",
    ))
    .unwrap();
    let property = found.property("p").unwrap();
    assert!(property.read_only);
    assert_eq!(
        property.read_only_note.as_deref(),
        Some("Set it in the other kind.")
    );
}

#[test]
fn true_says_nothing_more_and_false_is_not_read_only() {
    for (key, read_only) in [
        ("read-only: true", true),
        ("read-only: false", false),
        ("type: number", false),
    ] {
        let found = Definition::from_yaml_str(&definition(&format!(
            "  p: {{ type: number, read: 'main:/v', {key} }}\n"
        )))
        .unwrap();
        let property = found.property("p").unwrap();
        assert_eq!(property.read_only, read_only, "{key}");
        assert_eq!(property.read_only_note, None, "{key}");
    }
}

#[test]
fn an_empty_sentence_and_any_other_kind_of_value_is_refused_at_the_key() {
    let (location, message) = parse_err(&definition(
        "  p: { type: number, read: 'main:/v', read-only: '' }\n",
    ));
    assert_eq!(location, "properties.p.read-only");
    assert_eq!(message, "must not be empty");
    for value in ["7", "[a]", "{ a: b }"] {
        let (location, message) = parse_err(&definition(&format!(
            "  p: {{ type: number, read: 'main:/v', read-only: {value} }}\n"
        )));
        assert_eq!(location, "properties.p.read-only", "{value}");
        assert!(
            message.starts_with("expected true, false or a sentence"),
            "{value}: {message}"
        );
    }
}

#[test]
fn a_sentence_does_not_let_the_value_be_written() {
    // The sentence is `read-only` all the same: a write to a target that is not `whole` is refused,
    // as it is for `true`.
    let (location, message) = parse_err(&definition(
        "  p: { type: number, read: 'main:/v', read-only: 'Set it elsewhere.', write: 'main:/v' }\n",
    ));
    assert_eq!(location, "properties.p.write");
    assert!(message.contains("`whole`"), "{message}");
}

#[test]
fn the_custom_signals_weight_says_where_it_is_set() {
    let signals = builtin_definition("customSignal").unwrap().unwrap();
    let weight = signals.property("weight").unwrap();
    assert!(weight.read_only);
    assert_eq!(weight.read_only_note.as_deref(), Some(SENTENCE));
    // Only one more built-in property says it: the visibility of an experience. The rest are plain `true`, or not read-only.
    let with_a_sentence = crate::builtin()
        .unwrap()
        .iter()
        .flat_map(|d| &d.properties)
        .filter(|(_, p)| p.read_only_note.is_some())
        .count();
    assert_eq!(with_a_sentence, 2);
}

#[test]
fn a_patch_can_set_the_sentence_and_a_null_takes_the_key_away() {
    let set = json!({"properties": {"weight": {"read-only": "Set it somewhere else."}}});
    let definitions = builtin_with_patches(&[("customSignal", &set)]).unwrap();
    let signals = definitions
        .iter()
        .find(|d| d.kind == "customSignal")
        .unwrap();
    let weight = signals.property("weight").unwrap();
    assert!(weight.read_only);
    assert_eq!(
        weight.read_only_note.as_deref(),
        Some("Set it somewhere else.")
    );
    // A null removes the key, the sentence and the read-only mark with it, as it does for any key.
    let remove = json!({"properties": {"weight": {"read-only": null}}});
    let definitions = builtin_with_patches(&[("customSignal", &remove)]).unwrap();
    let signals = definitions
        .iter()
        .find(|d| d.kind == "customSignal")
        .unwrap();
    let weight = signals.property("weight").unwrap();
    assert!(!weight.read_only);
    assert_eq!(weight.read_only_note, None);
    // A patch that makes it `true` takes the sentence away.
    let plain = json!({"properties": {"weight": {"read-only": true}}});
    let definitions = builtin_with_patches(&[("customSignal", &plain)]).unwrap();
    let signals = definitions
        .iter()
        .find(|d| d.kind == "customSignal")
        .unwrap();
    let weight = signals.property("weight").unwrap();
    assert!(weight.read_only);
    assert_eq!(weight.read_only_note, None);
}
