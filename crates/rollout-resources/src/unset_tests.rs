//! Tests for `unset` ("Taking a value away with another call" in `docs/13`): a property whose
//! value Roblox takes away with a call of its own, and not by writing nothing. Setting a place's
//! scoring configuration is a POST that names the configuration, and taking it away is a DELETE
//! that names only the place. Every definition here is built inline.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const PLACES: &str =
    "GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}/places";
const ASSIGN: &str = "POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/place";
const UNASSIGN: &str =
    "DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/place/{placeId}";

/// A kind over the real operations that assign a place's configuration and take it away, with
/// `{property}` as its properties.
fn demo(property: &str) -> String {
    format!(
        r#"
kind: demo
section: demos
parent: experience
read:
  places:
    op: {PLACES}
    params: {{ universeId: $experience.id }}
update:
  assign:
    op: {ASSIGN}
    body: json
    fixed: {{ /placeId: {{ value: $id, type: integer }} }}
  unassign:
    op: {UNASSIGN}
    params: {{ placeId: $id }}
    body: none
properties:
{property}"#
    )
}

const GOOD: &str = "  configuration:\n    type: string\n    read: places:/placeScoringConfigurations/$id/id\n    write: assign:/scoringConfigurationId\n    unset: unassign\n";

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

fn changed(name: &str, value: Value) -> Vec<(String, Value)> {
    vec![(name.to_owned(), value)]
}

// ------------------------------------------------------------------ the key

#[test]
fn unset_names_the_update_target_that_takes_the_value_away() {
    let d = parse(&demo(GOOD));
    let property = d.property("configuration").unwrap();
    assert_eq!(property.unset.as_deref(), Some("unassign"));
    // The call that takes the value away is one the property writes to, for what needs the
    // credential of every call a property makes.
    assert_eq!(property.write_targets(), ["assign", "unassign"]);
    assert!(property.is_written());
    let plain = parse(&demo(&GOOD.replace("    unset: unassign\n", "")));
    let property = plain.property("configuration").unwrap();
    assert_eq!(property.unset, None);
    assert_eq!(property.write_targets(), ["assign"]);
}

#[test]
fn unset_is_refused_where_it_cannot_mean_anything() {
    for (property, location, fragment) in [
        (
            GOOD.replace("unset: unassign", "unset: nowhere"),
            "properties.configuration.unset",
            "there is no update target `nowhere`",
        ),
        (
            GOOD.replace("unset: unassign", "unset: create"),
            "properties.configuration.unset",
            "an update target, not `create`",
        ),
        (
            GOOD.replace("unset: unassign", "unset: assign"),
            "properties.configuration.unset",
            "`body: none`",
        ),
        (
            GOOD.replace("    write: assign:/scoringConfigurationId\n", ""),
            "properties.configuration.unset",
            "no `write`",
        ),
        (
            GOOD.replace("    read: places:/placeScoringConfigurations/$id/id\n", ""),
            "properties.configuration.unset",
            "no `read`",
        ),
        (
            "  configuration:\n    type: string\n    read: places:/placeScoringConfigurations/$id/id\n    read-only: true\n    unset: unassign\n".to_owned(),
            "properties.configuration.unset",
            "read-only",
        ),
        (
            GOOD.replace("type: string", "type: json"),
            "properties.configuration.unset",
            "json",
        ),
        (
            "  configuration:\n    type: flags\n    members:\n      on: places:/placeScoringConfigurations/$id/on\n    unset: unassign\n".to_owned(),
            "properties.configuration.unset",
            "flags",
        ),
        (
            GOOD.replace("unset: unassign", "unset: 5"),
            "properties.configuration.unset",
            "expected text",
        ),
        (
            GOOD.replace("unset: unassign", "unset: ''"),
            "properties.configuration.unset",
            "must not be empty",
        ),
    ] {
        let (found, message) = invalid(&demo(&property));
        assert_eq!(found, location, "{message}");
        assert!(message.contains(fragment), "{message}");
    }
}

#[test]
fn unset_is_allowed_on_the_scalar_kinds() {
    for kind in ["string", "integer", "number", "boolean", "time"] {
        let property = GOOD.replace("type: string", &format!("type: {kind}"));
        let d = parse(&demo(&property));
        assert_eq!(
            d.property("configuration").unwrap().unset.as_deref(),
            Some("unassign"),
            "{kind}"
        );
    }
    let property = GOOD.replace(
        "type: string",
        "type: enum\n    values: [{ name: a }, { name: b }]",
    );
    assert!(Definition::from_yaml_str(&demo(&property)).is_ok());
}

// ------------------------------------------------------------------ the calls

#[test]
fn a_value_is_written_by_the_call_that_sets_it() {
    let d = parse(&demo(GOOD));
    let wanted = changed("configuration", json!("abc"));
    let (targets, left) = update_targets(&d, &wanted).unwrap();
    assert_eq!(targets, ["assign"]);
    assert!(left.is_empty());
    let (calls, left) = plan_update(&d, &wanted, &context("7")).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "assign");
    assert_eq!(call.op, ASSIGN);
    assert!(call.params.is_empty());
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"placeId": 7, "scoringConfigurationId": "abc"}))
    );
    assert_eq!(call.properties, ["configuration"]);
}

#[test]
fn null_is_taken_away_by_the_other_call_and_the_setting_call_is_not_made() {
    let d = parse(&demo(GOOD));
    let wanted = changed("configuration", Value::Null);
    let (targets, left) = update_targets(&d, &wanted).unwrap();
    assert_eq!(targets, ["unassign"]);
    assert!(left.is_empty(), "{left:?}");
    let (calls, left) = plan_update(&d, &wanted, &context("7")).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "unassign");
    assert_eq!(call.op, UNASSIGN);
    assert_eq!(call.params.len(), 1);
    assert_eq!(call.params.get("placeId"), Some(&json!("7")));
    assert_eq!(call.body, WriteBody::None);
    assert_eq!(call.properties, ["configuration"]);
    // The call that sets the value would carry nothing of it: the null is not written there.
    let assign = plan_update_target(&d, &wanted, "assign", &context("7")).unwrap();
    assert!(assign.properties.is_empty());
    assert_eq!(assign.body, WriteBody::Json(json!({"placeId": 7})));
}

#[test]
fn the_call_that_takes_away_a_value_that_commits_money_is_held_as_the_call_that_sets_it_is() {
    // A call that carries a property marked `money` is held for the flag, and the call that takes
    // the value away carries the property as the one that sets it does.
    let text = demo(&GOOD.replace(
        "    type: string
",
        "    type: string
    money: true
",
    ));
    let d = parse(&text);
    for value in [json!("abc"), Value::Null] {
        let (calls, left) =
            plan_update(&d, &changed("configuration", value.clone()), &context("7")).unwrap();
        assert!(left.is_empty(), "{value}: {left:?}");
        assert_eq!(calls.len(), 1, "{value}");
        assert!(calls[0].spends_money, "{value}");
    }
    // Without the mark neither is.
    let (calls, _) = plan_update(
        &parse(&demo(GOOD)),
        &changed("configuration", Value::Null),
        &context("7"),
    )
    .unwrap();
    assert!(!calls[0].spends_money);
}

#[test]
fn without_it_a_null_is_written_by_the_call_that_sets_the_value() {
    // What a property with no `unset` always did: the call that writes it is sent the null.
    let d = parse(&demo(&GOOD.replace("    unset: unassign\n", "")));
    let wanted = changed("configuration", Value::Null);
    let (targets, _) = update_targets(&d, &wanted).unwrap();
    assert_eq!(targets, ["assign"]);
    let (calls, _) = plan_update(&d, &wanted, &context("7")).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({"placeId": 7, "scoringConfigurationId": null}))
    );
}

/// Two properties of a kind that is changed with one call, one of which can be taken away with
/// another.
const THING: &str = r#"
kind: thing
singleton: true
read:
  main: { op: 'GET x/{id}' }
update:
  FIRST
  SECOND
properties:
  value: { type: string, read: 'main:/v', write: 'main:/v', unset: clear }
  other: { type: string, read: 'main:/o', write: 'main:/o' }
"#;

fn thing(first: &str, second: &str) -> Definition {
    let main = "main: { op: 'PATCH x/{id}', body: json }";
    let clear = "clear: { op: 'DELETE x/{id}/value', body: none }";
    parse(
        &THING
            .replace("FIRST", if first == "main" { main } else { clear })
            .replace("SECOND", if second == "main" { main } else { clear }),
    )
}

#[test]
fn an_unset_leaves_the_other_changes_of_the_item_where_they_are_written() {
    let d = thing("main", "clear");
    let both = vec![
        ("value".to_owned(), Value::Null),
        ("other".to_owned(), json!("x")),
    ];
    let (calls, left) = plan_update(&d, &both, &context("1")).unwrap();
    assert!(left.is_empty());
    let found: Vec<(&str, Vec<&str>)> = calls
        .iter()
        .map(|c| {
            (
                c.target.as_str(),
                c.properties.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(found, [("main", vec!["other"]), ("clear", vec!["value"])]);
    assert_eq!(calls[0].body, WriteBody::Json(json!({"o": "x"})));
    assert_eq!(calls[1].body, WriteBody::None);
    // With a value, the same property goes into the same call as the other.
    let both = vec![
        ("value".to_owned(), json!("v")),
        ("other".to_owned(), json!("x")),
    ];
    let (calls, _) = plan_update(&d, &both, &context("1")).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].body, WriteBody::Json(json!({"v": "v", "o": "x"})));
}

#[test]
fn the_calls_go_in_the_order_the_targets_are_written() {
    let d = thing("clear", "main");
    let both = vec![
        ("value".to_owned(), Value::Null),
        ("other".to_owned(), json!("x")),
    ];
    let (targets, _) = update_targets(&d, &both).unwrap();
    assert_eq!(targets, ["clear", "main"]);
}

#[test]
fn a_property_with_no_value_to_take_away_is_not_a_change_and_is_never_asked_about() {
    // A null the project sets for a property that Roblox does not have is the same value, so it is
    // no change, and the plan never asks for a call.
    let d = parse(&demo(GOOD));
    let property = d.property("configuration").unwrap();
    assert_eq!(
        compare(property, &Value::Null, &Observed::Absent),
        Difference::Same
    );
    assert_eq!(
        compare(property, &Value::Null, &Observed::Known(json!("abc"))),
        Difference::Changed {
            from: Some(json!("abc")),
            to: Value::Null
        }
    );
}

#[test]
fn a_change_that_goes_out_unsaved_is_judged_by_the_call_the_value_chooses() {
    let d = parse(&demo(GOOD));
    // Neither call is marked, so neither goes out without its item's ID saved.
    assert!(!goes_out_unsaved(&d, "configuration", &Value::Null));
    assert!(!goes_out_unsaved(&d, "configuration", &json!("abc")));
    let marked = demo(GOOD).replace(
        "    params: { placeId: $id }\n    body: none\n",
        "    params: { placeId: $id }\n    body: none\n    even-if-unsaved: true\n",
    );
    let d = parse(&marked);
    assert!(goes_out_unsaved(&d, "configuration", &Value::Null));
    assert!(!goes_out_unsaved(&d, "configuration", &json!("abc")));
}

// ------------------------------------------------------------------ the contract

#[test]
fn the_definition_matches_the_pinned_spec_including_required_fields() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&parse(&demo(GOOD)), &spec), []);
}

fn pairs(problems: Vec<ContractProblem>) -> Vec<(String, String)> {
    problems.into_iter().map(|p| (p.kind, p.location)).collect()
}

#[test]
fn the_contract_refuses_what_a_definition_built_another_way_could_break() {
    let spec = Spec::embedded().unwrap();
    let make = |change: &dyn Fn(&mut PropertyDef)| {
        let mut d = parse(&demo(GOOD));
        let (_, property) = d
            .properties
            .iter_mut()
            .find(|(name, _)| name == "configuration")
            .unwrap();
        change(property);
        pairs(validate(&d, &spec))
    };
    let at = "properties.configuration.unset".to_owned();
    assert_eq!(
        make(&|p| p.unset = Some("nowhere".to_owned())),
        [("unknown-target".to_owned(), at.clone())]
    );
    assert_eq!(
        make(&|p| p.unset = Some("create".to_owned())),
        [("bad-write".to_owned(), at.clone())]
    );
    // A target with a body is not a call that is the write.
    assert_eq!(
        make(&|p| p.unset = Some("assign".to_owned())),
        [("bad-write".to_owned(), at.clone())]
    );
    assert_eq!(
        make(&|p| p.write.clear()),
        [("bad-write".to_owned(), at.clone())]
    );
    assert_eq!(
        make(&|p| p.read.clear()),
        [(
            "bad-read".to_owned(),
            "properties.configuration.unset".to_owned()
        )]
    );
    // A read-only property is never changed, and the call it writes to is not a whole one.
    assert_eq!(
        make(&|p| p.read_only = true),
        [
            ("bad-write".to_owned(), at),
            (
                "bad-write".to_owned(),
                "properties.configuration.write".to_owned()
            ),
        ]
    );
}

#[test]
fn nothing_else_writes_to_the_call_that_takes_a_value_away() {
    // The existing rule for a target with no body, which takes no fields, holds for it too.
    let property = GOOD.replace(
        "write: assign:/scoringConfigurationId",
        "write: [assign:/scoringConfigurationId, unassign:/scoringConfigurationId]",
    );
    let spec = Spec::embedded().unwrap();
    assert_eq!(
        pairs(validate(&parse(&demo(&property)), &spec)),
        [(
            "bad-write".to_owned(),
            "properties.configuration.write[1]".to_owned()
        )]
    );
}
