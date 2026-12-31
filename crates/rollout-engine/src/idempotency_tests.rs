//! Tests for the request-bound key ("A key bound to the request" in `docs/13`): the UUID the engine
//! makes from the experience, the address and the body of a create, so that the same create sent
//! again is one item at Roblox's end and a changed one is another.
//!
//! The kind is written inline over the pinned spec's campaign create. Every client is over a
//! `RoutedTransport` with a `FakeClock`, every store is a memory store, and every test that
//! applies checks the create it sent, with its exact body.

use std::path::Path;

use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, apply};
use crate::idempotency::key;
use crate::testing::routed_client;

const ROOT: &str = "ads-management/v1/campaigns";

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
properties:
  name:
    type: string
    read: main:/name
    write: create:/name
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
    write: create:/budget/amountMicros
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

fn campaign(amount: &str) -> Value {
    json!({
        "name": "Summer",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "budget": {"type": "DAILY", "amountMicros": amount},
        "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
        "creativeAssetIds": ["111"]
    })
}

/// What Roblox answers for the new campaign: every field the kind reads.
fn live(amount: &str) -> Value {
    let mut body = campaign(amount);
    body["id"] = json!("555");
    body
}

/// The create the apply sent: its body, after checking it is the only write and what it was.
async fn sent(universe: &str, address_label: &str, amount: &str) -> Value {
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, ROOT, 200, json!({"id": "555"}));
    transport.route_json(Method::Get, &format!("{ROOT}/555"), 200, live(amount));
    let definitions = [Definition::from_yaml_str(KEYED).unwrap()];
    let sections = json!({"keyeds": {address_label: campaign(amount)}})
        .as_object()
        .cloned()
        .unwrap();
    let input = ApplyInput {
        definitions: &definitions,
        sections: &sections,
        universe,
        project_dir: Path::new("unused"),
        other_tables: &[],
        unknown_tables: &[],
        options: ApplyOptions {
            allow_purchases: false,
            allow_spending: true,
            publish: false,
            written_by: "test",
            written_at: "2026-12-01T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let mut state = State::new();
    let mut version = None;
    let report = apply(
        &client,
        &input,
        &mut state,
        &mut version,
        &MemoryStore::new(),
    )
    .await
    .unwrap();
    assert!(report.succeeded(), "{report:?}");
    let writes: Vec<HttpRequest> = transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .collect();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].method, Method::Post);
    assert!(transport.unmatched().is_empty());
    match writes[0].body.as_ref() {
        Some(Body::Json(body)) => body.clone(),
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

/// A UUID as text: 8-4-4-4-12 lower-case hex digits.
fn is_uuid_text(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(&groups).all(|(length, group)| {
            group.len() == *length
                && group
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
        })
}

fn key_of(body: &Value) -> String {
    body["idempotencyKey"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn the_create_carries_a_key_that_is_a_version_8_uuid() {
    let body = sent("100", "summer", "5000000").await;
    let text = key_of(&body);
    assert!(is_uuid_text(&text), "{text}");
    // The thirteenth digit is the version, and the seventeenth gives the variant (10xx).
    assert_eq!(text.as_bytes()[14], b'8', "{text}");
    assert!(
        matches!(text.as_bytes()[19], b'8' | b'9' | b'a' | b'b'),
        "{text}"
    );
    // The rest of the body is what the project says and the fixed field.
    let mut without = body.clone();
    without.as_object_mut().unwrap().remove("idempotencyKey");
    let mut expected = campaign("5000000");
    expected["targetUniverseId"] = json!("100");
    assert_eq!(without, expected);
}

#[tokio::test]
async fn the_same_project_makes_the_same_key_on_a_second_run() {
    let first = key_of(&sent("100", "summer", "5000000").await);
    let second = key_of(&sent("100", "summer", "5000000").await);
    assert_eq!(first, second);
}

#[tokio::test]
async fn a_changed_budget_makes_another_key() {
    let first = key_of(&sent("100", "summer", "5000000").await);
    let second = key_of(&sent("100", "summer", "5000001").await);
    assert_ne!(first, second);
    assert!(is_uuid_text(&second), "{second}");
}

#[tokio::test]
async fn another_address_or_another_experience_makes_another_key() {
    let base = key_of(&sent("100", "summer", "5000000").await);
    assert_ne!(base, key_of(&sent("100", "autumn", "5000000").await));
    assert_ne!(base, key_of(&sent("101", "summer", "5000000").await));
}

#[test]
fn the_key_is_made_from_the_rest_of_the_body_and_not_from_the_field_it_fills() {
    let with_null = json!({"a": 1, "idempotencyKey": null});
    let with_text = json!({"a": 1, "idempotencyKey": "anything"});
    let without = json!({"a": 1});
    let base = key("100", "keyeds.summer", &without, "/idempotencyKey");
    assert_eq!(
        base,
        key("100", "keyeds.summer", &with_null, "/idempotencyKey")
    );
    assert_eq!(
        base,
        key("100", "keyeds.summer", &with_text, "/idempotencyKey")
    );
    assert_ne!(
        base,
        key("100", "keyeds.summer", &json!({"a": 2}), "/idempotencyKey")
    );
}

#[test]
fn the_order_of_a_maps_keys_makes_no_difference_and_the_order_of_a_list_does() {
    let one = json!({"a": {"x": 1, "y": [1, 2]}, "b": "text"});
    let other = json!({"b": "text", "a": {"y": [1, 2], "x": 1}});
    let reversed = json!({"b": "text", "a": {"y": [2, 1], "x": 1}});
    let pointer = "/idempotencyKey";
    assert_eq!(
        key("1", "a.b", &one, pointer),
        key("1", "a.b", &other, pointer)
    );
    assert_ne!(
        key("1", "a.b", &one, pointer),
        key("1", "a.b", &reversed, pointer)
    );
}

#[test]
fn what_is_hashed_cannot_run_together() {
    // An experience and an address that would read the same if joined are two different requests.
    let body = json!({});
    let pointer = "/idempotencyKey";
    assert_ne!(
        key("12", "3", &body, pointer),
        key("1", "23", &body, pointer)
    );
    assert_ne!(
        key("1", "a", &json!({"s": "x\"y"}), pointer),
        key("1", "a", &json!({"s": "x", "y": 1}), pointer)
    );
}

#[test]
fn a_nested_field_is_set_and_left_out_of_the_hash_too() {
    let pointer = "/request/key";
    let placeholder = json!({"request": {"key": null, "name": "n"}});
    let bare = json!({"request": {"name": "n"}});
    let made = key("1", "a", &bare, pointer);
    assert_eq!(made, key("1", "a", &placeholder, pointer));
    assert!(is_uuid_text(&made), "{made}");
}

#[test]
fn a_call_with_no_place_for_a_key_is_left_as_it_is_and_one_that_cannot_hold_it_is_refused() {
    use rollout_resources::{ParamContext, WriteBody, plan_create};
    let definition = Definition::from_yaml_str(KEYED).unwrap();
    let desired: Vec<(String, Value)> = [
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
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    let context = ParamContext {
        id: None,
        experience_id: Some("100"),
        parent_id: Some("100"),
        value: None,
        context: &[],
        fresh: &[],
    };
    let (mut call, _) = plan_create(&definition, &desired, &context).unwrap();
    // With a place for it the key is made.
    crate::idempotency::fill(&mut call, "100", "keyeds.summer").unwrap();
    let WriteBody::Json(body) = &call.body else {
        panic!("expected a JSON body");
    };
    assert!(is_uuid_text(body["idempotencyKey"].as_str().unwrap()));
    // With none, the call is left alone.
    let before = call.clone();
    call.idempotency = None;
    crate::idempotency::fill(&mut call, "100", "keyeds.summer").unwrap();
    assert_eq!(call.body, before.body);
    // A call that has a place for a key and no JSON body to hold it cannot be built.
    call.idempotency = Some("/idempotencyKey".to_owned());
    call.body = WriteBody::None;
    let error = crate::idempotency::fill(&mut call, "100", "keyeds.summer").unwrap_err();
    assert!(error.contains("is not JSON"), "{error}");
}
