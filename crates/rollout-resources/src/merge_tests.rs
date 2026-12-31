//! Tests for `merge` ("A map that Roblox merges into" in `docs/13`): a `json` property whose value is
//! a map that Roblox sets entry by entry and never takes an entry out of by omission, as a scoring
//! configuration's custom signal weights are (seen live on 2026-12-02). What loading accepts, the
//! comparison ("the live map has every entry the project sets, at that value"), what a change sends,
//! and what is left to say about the entries the project does not set.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// A scoring configuration whose map of weights Roblox merges into: read as a map of numbers from
/// the custom signals, written as a map of numbers by the configuration's update.
const SCORING: &str = r#"
kind: scoring
section: scorings
parent: experience
label:
  from: item:/name
list:
  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}
  params: { universeId: $experience.id }
  items: /scoringConfigurations
  id: /id
read:
  scoring:
    op: GET apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}
    params: { scoringConfigurationId: $id }
update:
  main:
    op: PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}
    params: { scoringConfigurationId: $id }
    body: json
    whole: true
    fixed: { /scoringConfigurationId: $id }
properties:
  name:
    type: string
    read: item:/name
    write: main:/name
  weights:
    type: json
    merge: true
    read: scoring:/scoringConfiguration/customSignals
    each: /weight
    default: {}
    write: main:/customSignalWeights
"#;

fn scoring() -> Definition {
    Definition::from_yaml_str(SCORING).unwrap()
}

fn with(from: &str, to: &str) -> String {
    assert!(SCORING.contains(from), "`{from}` is not in the definition");
    SCORING.replacen(from, to, 1)
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn contract(text: &str) -> Vec<(String, String)> {
    validate(
        &Definition::from_yaml_str(text).unwrap(),
        &Spec::embedded().unwrap(),
    )
    .into_iter()
    .map(|p| (p.kind, p.location))
    .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn weights() -> PropertyDef {
    scoring().property("weights").unwrap().clone()
}

fn known(value: Value) -> Observed {
    Observed::Known(value)
}

// ------------------------------------------------------------------ loading

#[test]
fn merge_parses_on_a_json_property_and_is_off_by_default() {
    let def = scoring();
    assert!(def.property("weights").unwrap().merge);
    assert!(!def.property("name").unwrap().merge);
    assert_eq!(contract(SCORING), []);
}

#[test]
fn merge_is_only_for_a_json_property() {
    let (location, message) = parse_err(&with(
        "    type: string\n    read: item:/name\n",
        "    type: string\n    merge: true\n    read: item:/name\n",
    ));
    assert_eq!(location, "properties.name.merge");
    assert_eq!(message, "`merge` is only allowed on a `json` property");
}

#[test]
fn merge_is_about_a_write() {
    let (location, message) = parse_err(&with(
        "    default: {}\n    write: main:/customSignalWeights\n",
        "    default: {}\n",
    ));
    assert_eq!(location, "properties.weights.merge");
    assert_eq!(
        message,
        "`merge` is about a write, and this property has none"
    );
}

#[test]
fn merge_is_for_a_map_and_add_only_for_a_list() {
    let (location, message) = parse_err(&with(
        "    merge: true\n",
        "    merge: true\n    add-only: true\n",
    ));
    assert_eq!(location, "properties.weights.merge");
    assert!(
        message.contains("`add-only`") && message.contains("list"),
        "{message}"
    );
    let (location, message) = parse_err(&with(
        "    merge: true\n",
        "    merge: true\n    text-elements: true\n",
    ));
    assert_eq!(location, "properties.weights.merge");
    assert!(message.contains("`text-elements`"), "{message}");
}

#[test]
fn the_default_of_a_map_that_is_merged_into_is_a_map() {
    let (location, message) = parse_err(&with("    default: {}\n", "    default: []\n"));
    assert_eq!(location, "properties.weights.default");
    assert_eq!(
        message,
        "a map that Roblox merges into has a map for its default"
    );
    // A property with no default stays as it is: a map that Roblox leaves out reads as empty.
    let def = Definition::from_yaml_str(&with("    default: {}\n", "")).unwrap();
    assert_eq!(def.property("weights").unwrap().default, None);
}

#[test]
fn merge_takes_true_or_false() {
    let (location, message) = parse_err(&with("    merge: true\n", "    merge: 3\n"));
    assert_eq!(location, "properties.weights.merge");
    assert!(message.starts_with("expected true or false"), "{message}");
    let def = Definition::from_yaml_str(&with("    merge: true\n", "    merge: false\n")).unwrap();
    assert!(!def.property("weights").unwrap().merge);
}

#[test]
fn the_project_gives_a_map() {
    let property = weights();
    for value in [json!({"skill": 1}), json!({}), json!({"a": {"b": 1}})] {
        assert_eq!(
            normalize_desired("weights", &property, &value),
            Ok(value.clone())
        );
    }
    // Whole numbers are the same number however they are written.
    assert_eq!(
        normalize_desired("weights", &property, &json!({"skill": 8.0})),
        Ok(json!({"skill": 8}))
    );
    for value in [json!(["skill"]), json!("skill"), json!(7), json!(true)] {
        let message = normalize_desired("weights", &property, &value).unwrap_err();
        assert!(
            message.starts_with("expected a map, which Roblox merges an update into;"),
            "{message}"
        );
    }
    // A json property that is not merged into takes any value.
    let plain = Definition::from_yaml_str(&with("    merge: true\n", ""))
        .unwrap()
        .property("weights")
        .unwrap()
        .clone();
    assert_eq!(
        normalize_desired("weights", &plain, &json!("skill")),
        Ok(json!("skill"))
    );
}

// ----------------------------------------------------------------- comparing

#[test]
fn a_live_map_that_has_every_entry_at_its_value_is_the_same_whatever_else_it_holds() {
    let property = weights();
    for (desired, live) in [
        (json!({"skill": 1}), json!({"skill": 1})),
        (json!({"skill": 1}), json!({"skill": 1.0, "rank": 0})),
        (
            json!({"skill": 1, "rank": 2}),
            json!({"rank": 2, "skill": 1}),
        ),
        (json!({}), json!({"skill": 1})),
        (json!({}), json!({})),
    ] {
        assert_eq!(
            compare(&property, &desired, &known(live.clone())),
            Difference::Same,
            "{desired} in {live}"
        );
    }
}

#[test]
fn a_map_that_is_not_there_reads_as_empty() {
    let property = weights();
    for live in [Observed::Absent, known(Value::Null)] {
        assert_eq!(
            compare(&property, &json!({}), &live),
            Difference::Same,
            "{live:?}"
        );
        assert_eq!(
            compare(&property, &json!({"skill": 1}), &live),
            Difference::Changed {
                from: None,
                to: json!({"skill": 1}),
            },
            "{live:?}"
        );
    }
}

#[test]
fn a_map_that_lacks_entries_or_has_them_at_another_value_changes_by_those_entries_only() {
    let property = weights();
    // One entry differs, one is the same, one is missing: the change names the two that differ, in the
    // project's order, and shows what the live map has for them.
    assert_eq!(
        compare(
            &property,
            &json!({"skill": 8, "rank": 2, "age": 3}),
            &known(json!({"skill": 1, "rank": 2, "other": 5}))
        ),
        Difference::Changed {
            from: Some(json!({"skill": 1})),
            to: json!({"skill": 8, "age": 3}),
        }
    );
    // An empty live map: nothing of it to show for the entries.
    assert_eq!(
        compare(&property, &json!({"skill": 8}), &known(json!({}))),
        Difference::Changed {
            from: Some(json!({})),
            to: json!({"skill": 8}),
        }
    );
}

#[test]
fn a_map_that_cannot_be_read_or_is_not_a_map_is_unknown() {
    let property = weights();
    assert_eq!(
        compare(&property, &json!({"skill": 1}), &Observed::Unknown),
        Difference::Unknown
    );
    for live in [json!(["skill"]), json!("skill"), json!(3)] {
        assert_eq!(
            compare(&property, &json!({"skill": 1}), &known(live.clone())),
            Difference::Unknown,
            "{live}"
        );
    }
}

#[test]
fn a_property_that_is_not_merged_into_is_compared_whole_as_it_was() {
    let plain = Definition::from_yaml_str(&with("    merge: true\n", ""))
        .unwrap()
        .property("weights")
        .unwrap()
        .clone();
    assert_eq!(
        compare(
            &plain,
            &json!({"skill": 1}),
            &known(json!({"skill": 1, "rank": 0}))
        ),
        Difference::Changed {
            from: Some(json!({"skill": 1, "rank": 0})),
            to: json!({"skill": 1}),
        }
    );
}

// ----------------------------------------------------------------- the contract

#[test]
fn what_a_map_that_is_merged_into_reads_and_writes_is_a_map_in_the_spec() {
    // The read is the custom signals, a map in the response, and the write is the custom signal
    // weights, a map in the request: the definition above is clean.
    assert_eq!(contract(SCORING), []);
    // Written into a field the spec types as text, it is not a map.
    let found = contract(&with(
        "    write: main:/customSignalWeights\n",
        "    write: main:/name\n",
    ));
    assert!(
        found.contains(&pair("bad-write", "properties.weights.write")),
        "{found:?}"
    );
    // Read from a field the spec types as text.
    let found = contract(&with(
        "    read: scoring:/scoringConfiguration/customSignals\n    each: /weight\n",
        "    read: scoring:/scoringConfiguration/name\n",
    ));
    assert!(
        found.contains(&pair("bad-read", "properties.weights.read")),
        "{found:?}"
    );
}
