//! Tests for a read-only property written to a `whole` update target ("What `read-only` means" under
//! "Properties" in `docs/13`): a value that Roblox wants in every call that replaces the item whole,
//! and that rollout does not manage. The project cannot set it, and a call carries the value
//! Roblox has. A scoring configuration's custom signal weights are one: the update cannot leave the
//! map out, and the weights are the signals' own. Every definition here is built inline.

use rbx_web::spec::Spec;
use serde_json::json;

use super::*;

const CONFIG: &str =
    "GET apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}";
const UPDATE: &str =
    "PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}";

/// A scoring configuration, replaced whole by its update, with `{weights}` as the keys of its
/// custom signal weights, and `{update}` as more keys of its update target.
fn demo(weights: &str, update: &str) -> String {
    format!(
        r#"
kind: demo
section: demos
parent: experience
read:
  scoring:
    op: {CONFIG}
    params: {{ scoringConfigurationId: $id }}
update:
  main:
    op: {UPDATE}
    params: {{ scoringConfigurationId: $id }}
    body: json
    fixed: {{ /scoringConfigurationId: $id }}
{update}properties:
  name:
    type: string
    read: scoring:/scoringConfiguration/name
    write: main:/name
  customSignalWeights:
    type: json
    read: scoring:/scoringConfiguration/customSignals
    each: /weight
    default: {{}}
    read-only: true
{weights}"#
    )
}

const WHOLE: &str = "    whole: true\n";
const WRITTEN: &str = "    write: main:/customSignalWeights\n";

fn parse(text: &str) -> Definition {
    Definition::from_yaml_str(text).unwrap()
}

fn invalid(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an invalid definition, found {other:?}"),
    }
}

fn context(id: &str) -> ParamContext<'_> {
    ParamContext {
        id: Some(id),
        experience_id: Some("5"),
        parent_id: Some("5"),
        value: None,
        context: &[],
        fresh: &[],
    }
}

// ------------------------------------------------------------------ what is allowed

#[test]
fn a_read_only_property_may_be_written_to_a_whole_target() {
    let d = parse(&demo(WRITTEN, WHOLE));
    let weights = d.property("customSignalWeights").unwrap();
    assert!(weights.read_only);
    assert_eq!(
        weights.write,
        [WriteRef {
            target: "main".to_owned(),
            pointer: "/customSignalWeights".to_owned(),
        }]
    );
    // It is written to a target, so it is among what the call carries, whoever asks for the call.
    assert_eq!(weights.write_targets(), ["main"]);
    assert_eq!(written_together(&d, "name"), ["customSignalWeights"]);
    assert_eq!(written_together(&d, "customSignalWeights"), ["name"]);
}

#[test]
fn it_is_still_read_only_when_it_is_not_written_at_all() {
    let d = parse(&demo("", WHOLE));
    let weights = d.property("customSignalWeights").unwrap();
    assert!(weights.read_only && weights.write.is_empty());
    assert!(written_together(&d, "name").is_empty());
}

// ------------------------------------------------------------------ what is not

#[test]
fn it_is_refused_a_write_to_a_target_that_is_not_whole() {
    let (location, message) = invalid(&demo(WRITTEN, ""));
    assert_eq!(location, "properties.customSignalWeights.write");
    assert!(
        message.contains("`whole`") && message.contains("`main`"),
        "{message}"
    );
    // A list of writes is refused at the key, as a single one is.
    let many = "    write: [main:/customSignalWeights, main:/other]\n";
    let (location, _) = invalid(&demo(many, ""));
    assert_eq!(location, "properties.customSignalWeights.write");
}

#[test]
fn it_is_refused_a_write_to_create_or_to_a_target_the_definition_lacks() {
    for target in ["create", "nowhere"] {
        let weights = format!("    write: {target}:/customSignalWeights\n");
        let (location, message) = invalid(&demo(&weights, WHOLE));
        assert_eq!(location, "properties.customSignalWeights.write", "{target}");
        assert!(message.contains("`whole`"), "{target}: {message}");
    }
}

#[test]
fn it_is_refused_every_other_way_of_being_written() {
    let (location, message) = invalid(&demo("    write-when: { x: main }\n", WHOLE));
    assert_eq!(location, "properties.customSignalWeights.write-when");
    assert!(message.contains("read-only"), "{message}");
    let flags = demo("", WHOLE).replace(
        "  customSignalWeights:\n    type: json\n    read: scoring:/scoringConfiguration/customSignals\n    each: /weight\n    default: {}\n    read-only: true\n",
        "  modes:\n    type: flags\n    read-only: true\n    members:\n      on: { read: 'scoring:/a', write: 'main:/a' }\n",
    );
    let (location, message) = invalid(&flags);
    assert_eq!(location, "properties.modes.members.on.write");
    assert!(message.contains("read-only"), "{message}");
}

#[test]
fn it_cannot_be_recreated_or_taken_away() {
    let (location, _) = invalid(&demo(&format!("{WRITTEN}    recreate: true\n"), WHOLE));
    assert_eq!(location, "properties.customSignalWeights.recreate");
    // A read-only value of a kind that can be null is still never taken away.
    let note = format!(
        "{WRITTEN}  note:\n    type: string\n    read: scoring:/scoringConfiguration/name\n    read-only: true\n    unset: main\n"
    );
    let (location, message) = invalid(&demo(&note, WHOLE));
    assert_eq!(location, "properties.note.unset");
    assert!(message.contains("read-only"), "{message}");
}

// ------------------------------------------------------------------ the calls

#[test]
fn a_call_carries_the_value_it_is_given_for_the_property() {
    let d = parse(&demo(WRITTEN, WHOLE));
    let values = vec![
        ("name".to_owned(), json!("Casual")),
        ("customSignalWeights".to_owned(), json!({"skill": 8})),
    ];
    let (calls, left) = plan_update(&d, &values, &context("c1")).unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "main");
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({
            "scoringConfigurationId": "c1",
            "name": "Casual",
            "customSignalWeights": {"skill": 8}
        }))
    );
    assert_eq!(calls[0].properties, ["name", "customSignalWeights"]);
}

// ------------------------------------------------------------------ the contract

#[test]
fn the_definition_matches_the_pinned_spec_including_required_fields() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&parse(&demo(WRITTEN, WHOLE)), &spec), []);
    assert_eq!(validate(&parse(&demo("", WHOLE)), &spec), []);
}

#[test]
fn the_contract_refuses_what_a_definition_built_another_way_could_break() {
    let spec = Spec::embedded().unwrap();
    let make = |change: &dyn Fn(&mut Definition)| {
        let mut d = parse(&demo(WRITTEN, WHOLE));
        change(&mut d);
        validate(&d, &spec)
            .into_iter()
            .map(|p| (p.kind, p.location))
            .collect::<Vec<_>>()
    };
    // The target is not whole.
    assert_eq!(
        make(&|d| {
            for (_, target) in &mut d.update {
                target.whole = false;
            }
        }),
        [(
            "bad-write".to_owned(),
            "properties.customSignalWeights.write".to_owned()
        )]
    );
}
