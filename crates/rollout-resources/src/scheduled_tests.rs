//! Tests for `scheduled` and `scheduled-at` ("A change Roblox applies later" in `docs/13`): where a
//! value that Roblox has queued is read from. What loading accepts, the contract check of the two
//! pointers, and reading what is scheduled out of a response.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// A kind with no create: a budget whose decrease Roblox applies at the next midnight, and says so.
const SCHEDULED: &str = r#"
kind: scheduled
section: scheduleds
parent: experience
label:
  from: item:/name
list:
  op: GET apis/ads-management/v1/campaigns
  params: { targetUniverseIds: $experience.id }
  items: /campaigns
  id: /id
read:
  main:
    op: GET apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
  other:
    op: GET apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
update:
  main:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
properties:
  budget.amountMicros:
    type: string
    read: main:/budget/amountMicros
    scheduled: main:/budget/scheduledAmountMicros
    scheduled-at: main:/budget/scheduledEffectiveTime
    write: main:/budget/amountMicros
"#;

fn scheduled() -> Definition {
    Definition::from_yaml_str(SCHEDULED).unwrap()
}

fn with(from: &str, to: &str) -> String {
    assert!(
        SCHEDULED.contains(from),
        "`{from}` is not in the definition"
    );
    SCHEDULED.replacen(from, to, 1)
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

fn reference(source: &str, pointer: &str) -> ReadRef {
    ReadRef {
        source: source.to_owned(),
        pointer: pointer.to_owned(),
    }
}

fn budget() -> PropertyDef {
    scheduled().property("budget.amountMicros").unwrap().clone()
}

fn sources(body: Value) -> Sources {
    let mut sources = Sources::new();
    sources.insert("main", body);
    sources
}

// ------------------------------------------------------------------ loading

#[test]
fn the_two_keys_parse_as_source_and_pointer_and_default_to_none() {
    let property = budget();
    assert_eq!(
        property.scheduled,
        Some(reference("main", "/budget/scheduledAmountMicros"))
    );
    assert_eq!(
        property.scheduled_at,
        Some(reference("main", "/budget/scheduledEffectiveTime"))
    );
    let plain = Definition::from_yaml_str(
        &SCHEDULED
            .replace("    scheduled: main:/budget/scheduledAmountMicros\n", "")
            .replace(
                "    scheduled-at: main:/budget/scheduledEffectiveTime\n",
                "",
            ),
    )
    .unwrap();
    let property = plain.property("budget.amountMicros").unwrap();
    assert_eq!(
        (&property.scheduled, &property.scheduled_at),
        (&None, &None)
    );
}

#[test]
fn the_time_is_optional() {
    let definition = Definition::from_yaml_str(&with(
        "    scheduled-at: main:/budget/scheduledEffectiveTime\n",
        "",
    ))
    .unwrap();
    let property = definition.property("budget.amountMicros").unwrap();
    assert!(property.scheduled.is_some());
    assert_eq!(property.scheduled_at, None);
}

#[test]
fn the_definition_matches_the_pinned_spec() {
    assert_eq!(contract(SCHEDULED), []);
}

#[test]
fn a_time_without_a_scheduled_value_is_refused() {
    let (location, message) = parse_err(&with(
        "    scheduled: main:/budget/scheduledAmountMicros\n",
        "",
    ));
    assert_eq!(location, "properties.budget.amountMicros.scheduled-at");
    assert_eq!(message, "`scheduled-at` needs `scheduled`");
}

#[test]
fn a_scheduled_value_is_about_a_read() {
    let (location, message) = parse_err(&with("    read: main:/budget/amountMicros\n", ""));
    assert_eq!(location, "properties.budget.amountMicros.scheduled");
    assert_eq!(
        message,
        "`scheduled` is about a read, and this property has none"
    );
}

#[test]
fn both_are_read_from_a_source_the_property_reads() {
    let (location, message) = parse_err(&with(
        "    scheduled: main:/budget/scheduledAmountMicros\n",
        "    scheduled: other:/budget/scheduledAmountMicros\n",
    ));
    assert_eq!(location, "properties.budget.amountMicros.scheduled");
    assert_eq!(
        message,
        "`scheduled` reads from `other`, which is not a source this property reads"
    );
    let (location, message) = parse_err(&with(
        "    scheduled-at: main:/budget/scheduledEffectiveTime\n",
        "    scheduled-at: other:/budget/scheduledEffectiveTime\n",
    ));
    assert_eq!(location, "properties.budget.amountMicros.scheduled-at");
    assert_eq!(
        message,
        "`scheduled-at` reads from `other`, which is not a source this property reads"
    );
}

#[test]
fn a_pointer_that_is_not_one_is_refused_with_its_location() {
    let (location, _) = parse_err(&with(
        "    scheduled: main:/budget/scheduledAmountMicros\n",
        "    scheduled: scheduledAmountMicros\n",
    ));
    assert_eq!(location, "properties.budget.amountMicros.scheduled");
    let (location, _) = parse_err(&with(
        "    scheduled-at: main:/budget/scheduledEffectiveTime\n",
        "    scheduled-at: 7\n",
    ));
    assert_eq!(location, "properties.budget.amountMicros.scheduled-at");
}

#[test]
fn a_file_has_no_scheduled_value() {
    let text = "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  icon:\n    type: file\n    read: main:/icon\n    scheduled: main:/pending\n";
    let (location, message) = parse_err(text);
    assert_eq!(location, "properties.icon.scheduled");
    assert_eq!(
        message,
        "a file's identity is not something Roblox schedules"
    );
}

#[test]
fn the_pointers_are_checked_against_the_response_of_their_source() {
    assert_eq!(
        contract(&with(
            "    scheduled: main:/budget/scheduledAmountMicros\n",
            "    scheduled: main:/budget/pendingAmount\n"
        )),
        [pair(
            "unknown-pointer",
            "properties.budget.amountMicros.scheduled"
        )]
    );
    assert_eq!(
        contract(&with(
            "    scheduled-at: main:/budget/scheduledEffectiveTime\n",
            "    scheduled-at: main:/budget/pendingTime\n"
        )),
        [pair(
            "unknown-pointer",
            "properties.budget.amountMicros.scheduled-at"
        )]
    );
}

// ------------------------------------------------------------------- reading

#[test]
fn what_is_scheduled_is_read_with_the_time_it_takes_effect() {
    let property = budget();
    let body = json!({"budget": {
        "amountMicros": "5000000",
        "scheduledAmountMicros": "3000000",
        "scheduledEffectiveTime": "2026-12-02T08:00:00Z"
    }});
    let mut warnings = Warnings::new();
    let found = observe_scheduled(&property, &sources(body), "scheduleds.x", &mut warnings);
    assert_eq!(
        found,
        Some(Scheduled {
            value: json!("3000000"),
            at: Some("2026-12-02T08:00:00Z".to_owned()),
        })
    );
    assert!(warnings.is_empty());
}

#[test]
fn nothing_is_scheduled_when_roblox_leaves_the_fields_out_or_says_null_and_that_is_no_warning() {
    let property = budget();
    for body in [
        json!({"budget": {"amountMicros": "5000000"}}),
        json!({"budget": {"amountMicros": "5000000", "scheduledAmountMicros": null}}),
        json!({"budget": null}),
        json!({}),
    ] {
        let mut warnings = Warnings::new();
        assert_eq!(
            observe_scheduled(
                &property,
                &sources(body.clone()),
                "scheduleds.x",
                &mut warnings
            ),
            None,
            "{body}"
        );
        assert!(warnings.is_empty(), "{body}: {warnings:?}");
    }
}

#[test]
fn a_value_with_no_time_is_still_scheduled() {
    let property = budget();
    let mut warnings = Warnings::new();
    let body = json!({"budget": {"scheduledAmountMicros": "3000000"}});
    assert_eq!(
        observe_scheduled(&property, &sources(body), "scheduleds.x", &mut warnings),
        Some(Scheduled {
            value: json!("3000000"),
            at: None,
        })
    );
    // And a property with no `scheduled-at` never has one.
    let definition = Definition::from_yaml_str(&with(
        "    scheduled-at: main:/budget/scheduledEffectiveTime\n",
        "",
    ))
    .unwrap();
    let body = json!({"budget": {
        "scheduledAmountMicros": "3000000",
        "scheduledEffectiveTime": "2026-12-02T08:00:00Z"
    }});
    let found = observe_scheduled(
        definition.property("budget.amountMicros").unwrap(),
        &sources(body),
        "scheduleds.x",
        &mut warnings,
    );
    assert_eq!(found.unwrap().at, None);
}

#[test]
fn a_scheduled_field_of_the_wrong_shape_is_not_scheduled_and_says_so() {
    let property = budget();
    let mut warnings = Warnings::new();
    let body = json!({"budget": {"scheduledAmountMicros": {"amount": 3}}});
    assert_eq!(
        observe_scheduled(&property, &sources(body), "scheduleds.x", &mut warnings),
        None
    );
    assert!(!warnings.is_empty());
}

#[test]
fn a_property_with_no_scheduled_key_has_nothing_scheduled() {
    let plain = Definition::from_yaml_str(
        &SCHEDULED
            .replace("    scheduled: main:/budget/scheduledAmountMicros\n", "")
            .replace(
                "    scheduled-at: main:/budget/scheduledEffectiveTime\n",
                "",
            ),
    )
    .unwrap();
    let body = json!({"budget": {"scheduledAmountMicros": "3000000"}});
    let mut warnings = Warnings::new();
    assert_eq!(
        observe_scheduled(
            plain.property("budget.amountMicros").unwrap(),
            &sources(body),
            "scheduleds.x",
            &mut warnings
        ),
        None
    );
}
