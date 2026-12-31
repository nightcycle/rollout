//! Tests for `$idempotency` ("A key bound to the request" in `docs/13`): a value for a create's
//! `fixed` that the engine fills in with a UUID made from the request. The format only says where
//! it goes: where it is allowed, what field it can fill, and the call that is built with a place
//! left for it.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// A campaign-like kind whose create carries an idempotency key.
const KEYED: &str = r#"
kind: keyed
section: keyeds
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
create:
  op: POST apis/ads-management/v1/campaigns
  body: json
  id: /id
  fixed:
    /targetUniverseId: $experience.id
    /idempotencyKey: $idempotency
update:
  main:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
properties:
  name:
    type: string
    read: main:/name
    write: [create:/name, main:/name]
  objective:
    type: string
    read: main:/objective
    write: create:/objective
  paymentType:
    type: string
    read: main:/paymentType
    write: create:/paymentType
  budget.type:
    type: string
    read: main:/budget/type
    write: create:/budget/type
  budget.amountMicros:
    type: string
    read: main:/budget/amountMicros
    write: [create:/budget/amountMicros, main:/budget/amountMicros]
  schedule.startTime:
    type: time
    read: main:/schedule/startTime
    write: create:/schedule/startTime
  schedule.durationInDays:
    type: integer
    read: main:/schedule/durationInDays
    write: create:/schedule/durationInDays
  creativeAssetIds:
    type: json
    read: main:/creativeAssetIds
    write: create:/creativeAssetIds
"#;

fn keyed() -> Definition {
    Definition::from_yaml_str(KEYED).unwrap()
}

fn with(from: &str, to: &str) -> String {
    assert!(KEYED.contains(from), "`{from}` is not in the definition");
    KEYED.replacen(from, to, 1)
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

fn ctx() -> ParamContext<'static> {
    ParamContext {
        id: Some("77"),
        experience_id: Some("5"),
        parent_id: Some("5"),
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn campaign() -> Vec<(String, Value)> {
    [
        ("name", json!("Summer")),
        ("objective", json!("PLAYS")),
        ("paymentType", json!("CREDIT_CARD")),
        ("budget.type", json!("DAILY")),
        ("budget.amountMicros", json!("5000000")),
        ("schedule.startTime", json!("2027-01-01T00:00:00Z")),
        ("schedule.durationInDays", json!(7)),
        ("creativeAssetIds", json!(["111"])),
    ]
    .into_iter()
    .map(|(n, v)| (n.to_owned(), v))
    .collect()
}

#[test]
fn it_parses_in_a_creates_fixed_and_the_definition_matches_the_spec() {
    let def = keyed();
    let fixed = &def.create.as_ref().unwrap().fixed;
    assert_eq!(fixed.len(), 2);
    assert_eq!(fixed[1].0, "/idempotencyKey");
    assert_eq!(
        fixed[1].1,
        FixedValue {
            value: ParamValue::Idempotency,
            integer: false,
        }
    );
    assert_eq!(contract(KEYED), []);
}

#[test]
fn it_is_a_contract_problem_in_the_fixed_of_an_update_or_a_remove() {
    assert_eq!(
        contract(&with(
            "    params: { id: $id }\n    body: json\nproperties:",
            "    params: { id: $id }\n    body: json\n    fixed: { /name: $idempotency }\nproperties:"
        )),
        [pair("bad-expression", "update.main.fixed./name")]
    );
    assert_eq!(
        contract(&with(
            "properties:",
            "remove:\n  op: PATCH apis/ads-management/v1/campaigns/{id}\n  params: { id: $id }\n  body: json\n  fixed: { /name: $idempotency }\nproperties:"
        )),
        [pair("bad-expression", "remove.fixed./name")]
    );
}

#[test]
fn it_is_refused_where_loading_cannot_take_it_and_says_where_it_is_allowed() {
    // A write's parameter, a list's parameter, and a follow-up call's fixed field.
    let (location, message) = parse_err(&with(
        "    params: { id: $id }\n    body: json\nproperties:",
        "    params: { id: $idempotency }\n    body: json\nproperties:",
    ));
    assert_eq!(location, "update.main.params.id");
    assert_eq!(
        message,
        "`$idempotency` is only allowed in a create's `fixed`"
    );
    let (location, message) = parse_err(&with(
        "  params: { targetUniverseIds: $experience.id }",
        "  params: { targetUniverseIds: $idempotency }",
    ));
    assert_eq!(location, "list.params.targetUniverseIds");
    assert_eq!(
        message,
        "`$idempotency` is only allowed in a create's `fixed`"
    );
    let then = with(
        "  fixed:\n    /targetUniverseId: $experience.id\n",
        "  then:\n    op: PATCH apis/ads-management/v1/campaigns/{id}\n    params: { id: $response:/id }\n    body: json\n    fixed: { /name: $idempotency }\n  fixed:\n    /targetUniverseId: $experience.id\n",
    );
    let (location, message) = parse_err(&then);
    assert_eq!(location, "create.then.fixed./name");
    assert_eq!(
        message,
        "`$idempotency` is only allowed in a create's `fixed`"
    );
}

#[test]
fn it_is_text_so_it_takes_no_integer_type() {
    let (location, message) = parse_err(&with(
        "/idempotencyKey: $idempotency",
        "/idempotencyKey: { value: $idempotency, type: integer }",
    ));
    assert_eq!(location, "create.fixed./idempotencyKey.type");
    assert_eq!(
        message,
        "`$idempotency` is text, so `type: integer` cannot apply"
    );
}

#[test]
fn it_fills_a_field_the_spec_types_as_text() {
    // The field is the one the spec types as a UUID string. An integer field is refused.
    let into_integer = with(
        "    /idempotencyKey: $idempotency\n",
        "    /schedule/durationInDays: $idempotency\n",
    )
    .replace(
        "    write: create:/schedule/durationInDays\n",
        "    write: main:/schedule/durationInDays\n",
    );
    assert_eq!(
        contract(&into_integer),
        [pair("bad-write", "create.fixed./schedule/durationInDays")]
    );
}

#[test]
fn it_needs_a_json_body() {
    let text = r#"
kind: pass
section: passes
parent: experience
label:
  from: main:/name
list:
  op: GET apis/game-passes/v1/universes/{universeId}/game-passes/creator
  params: { universeId: $experience.id }
  items: /gamePasses
  id: /gamePassId
read:
  main:
    op: GET apis/game-passes/v1/universes/{universeId}/game-passes/{gamePassId}/creator
    params: { universeId: $experience.id, gamePassId: $id }
create:
  op: POST apis/game-passes/v1/universes/{universeId}/game-passes
  params: { universeId: $experience.id }
  body: multipart
  id: /gamePassId
  fixed: { /description: $idempotency }
properties:
  name:
    type: string
    read: main:/name
    write: create:/name
"#;
    assert_eq!(
        contract(text),
        [pair("bad-expression", "create.fixed./description")]
    );
    // And no call is built: a form field is text, and the key is made from the body.
    let def = Definition::from_yaml_str(text).unwrap();
    let error = plan_create(&def, &[("name".to_owned(), json!("VIP"))], &ctx()).unwrap_err();
    assert!(error.contains("$idempotency"), "{error}");
}

#[test]
fn a_create_call_names_where_the_key_goes_and_leaves_the_field_empty() {
    let def = keyed();
    let (call, left) = plan_create(&def, &campaign(), &ctx()).unwrap();
    assert!(left.is_empty());
    assert_eq!(call.idempotency.as_deref(), Some("/idempotencyKey"));
    let WriteBody::Json(body) = &call.body else {
        panic!("expected a JSON body");
    };
    // The field is there, so that a required field counts as present, and its value is the
    // engine's to make from the rest of the body.
    assert_eq!(body["idempotencyKey"], Value::Null);
    assert_eq!(body["targetUniverseId"], json!("5"));
    assert_eq!(body["name"], json!("Summer"));
}

#[test]
fn a_call_with_no_such_field_has_no_pointer() {
    let def = keyed();
    let plain =
        Definition::from_yaml_str(&with("    /idempotencyKey: $idempotency\n", "")).unwrap();
    assert_eq!(
        plan_create(&plain, &campaign(), &ctx())
            .unwrap()
            .0
            .idempotency,
        None
    );
    let update =
        plan_update_target(&def, &[("name".to_owned(), json!("New"))], "main", &ctx()).unwrap();
    assert_eq!(update.idempotency, None);
}

#[test]
fn the_key_is_placed_at_the_pointer_and_nowhere_else() {
    let def = keyed();
    let (mut call, _) = plan_create(&def, &campaign(), &ctx()).unwrap();
    call.set_idempotency_key("11111111-2222-8333-9444-555555555555")
        .unwrap();
    let WriteBody::Json(body) = &call.body else {
        panic!("expected a JSON body");
    };
    assert_eq!(
        body["idempotencyKey"],
        json!("11111111-2222-8333-9444-555555555555")
    );
    assert_eq!(body["name"], json!("Summer"));
    // A call with no place for a key refuses one, rather than adding a field Roblox would refuse.
    let (mut other, _) = plan_create(
        &Definition::from_yaml_str(&with("    /idempotencyKey: $idempotency\n", "")).unwrap(),
        &campaign(),
        &ctx(),
    )
    .unwrap();
    assert!(other.set_idempotency_key("k").is_err());
}

#[test]
fn a_parameter_cannot_resolve_it() {
    let error = resolve_params(&[("key".to_owned(), ParamValue::Idempotency)], &ctx()).unwrap_err();
    assert!(error.contains("$idempotency"), "{error}");
}

#[test]
fn a_key_is_refused_by_a_call_whose_body_is_not_json_or_has_no_such_field() {
    let def = keyed();
    // The body is not JSON: nothing to put the key in.
    let (mut call, _) = plan_create(&def, &campaign(), &ctx()).unwrap();
    call.body = WriteBody::None;
    let error = call.set_idempotency_key("k").unwrap_err();
    assert!(error.contains("is not JSON"), "{error}");
    // The pointer names a place the body does not have: the key is not added where Roblox would
    // refuse it.
    let (mut call, _) = plan_create(&def, &campaign(), &ctx()).unwrap();
    call.idempotency = Some("/nowhere".to_owned());
    let error = call.set_idempotency_key("k").unwrap_err();
    assert!(error.contains("has no `/nowhere`"), "{error}");
    let WriteBody::Json(body) = &call.body else {
        panic!("expected a JSON body");
    };
    assert!(body.get("nowhere").is_none());
}
