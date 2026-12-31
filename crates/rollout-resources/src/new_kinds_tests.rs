//! Tests for the secret and notification definitions, which are not built in yet.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

fn secret() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/secret.yml")).unwrap()
}

fn notification() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/notification.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("abc"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn sources(name: &str, value: Value) -> Sources {
    let mut s = Sources::new();
    s.insert(name, value);
    s
}

fn observed(definition: &Definition, s: &Sources) -> Vec<(String, Observed)> {
    let mut warnings = Warnings::new();
    let out = observe(definition, s, "test", &mut warnings);
    assert!(warnings.is_empty(), "unexpected warnings");
    out
}

fn source_names(definition: &Definition) -> Vec<&str> {
    definition.read.iter().map(|(n, _)| n.as_str()).collect()
}

fn update_names(definition: &Definition) -> Vec<&str> {
    definition.update.iter().map(|(n, _)| n.as_str()).collect()
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

#[test]
fn both_definitions_match_the_pinned_spec() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&secret(), &spec), []);
    assert_eq!(validate(&notification(), &spec), []);
}

#[test]
fn secret_shape() {
    let d = secret();
    assert_eq!(d.kind, "secret");
    assert_eq!(d.section.as_deref(), Some("secrets"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    assert!(!d.singleton);
    // A secret is named by the project: its label is its ID, as written.
    assert!(d.id_is_label());
    assert!(d.label.is_none());
    // The public key is read once, for the context; no property reads from it.
    assert_eq!(source_names(&d), ["key"]);
    assert!(sources_needed(&d, None).is_empty());
    assert!(reads_item(&d, None));
    assert_eq!(update_names(&d), ["main"]);
    assert!(d.create.is_some());
    let RemoveDef::Call(remove) = &d.remove else {
        panic!("a secret is removed by a call, found {:?}", d.remove);
    };
    assert_eq!(
        remove.op,
        "DELETE apis/cloud/v2/universes/{universeId}/secrets/{secretId}"
    );
    assert_eq!(remove.body, BodyKind::None);
    let list = d.list.as_ref().unwrap();
    assert_eq!(list.items, "/secrets");
    assert_eq!(list.id, "/id");
    assert_eq!(list.page.as_ref().unwrap().param, "cursor");
}

#[test]
fn notification_shape() {
    let d = notification();
    assert_eq!(d.kind, "notification");
    assert_eq!(d.section.as_deref(), Some("notifications"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    assert_eq!(source_names(&d), ["main"]);
    assert_eq!(update_names(&d), ["main"]);
    assert!(d.create.is_some());
    assert!(matches!(&d.remove, RemoveDef::Call(t) if t.body == BodyKind::Json));
    assert!(!reads_item(&d, None));
    let list = d.list.as_ref().unwrap();
    assert_eq!(list.items, "/notificationStringConfigs");
    assert_eq!(list.page.as_ref().unwrap().param, "Cursor");
}

#[test]
fn every_writable_property_has_a_write() {
    for d in [secret(), notification()] {
        for (name, property) in &d.properties {
            assert!(
                property.read_only || !property.write.is_empty(),
                "{} `{name}` is neither read-only nor written",
                d.kind
            );
        }
    }
    // The secret's value, `secret` in the spec, is a sealed property: written, never returned.
    // `key_id` is not a property: it is the key's ID, sent with the value.
    let d = secret();
    let names: Vec<&str> = d.properties.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["value", "domain"]);
}

#[test]
fn secret_label_and_observe() {
    let d = secret();
    let item = json!({
        "id": "stripe-key",
        "domain": "api.stripe.com",
        "key_id": "k1",
        "create_time": "2026-01-01T00:00:00Z",
        "update_time": "2026-01-02T00:00:00Z"
    });
    let s = sources("item", item);
    let out = observed(&d, &s);
    // The value is not observed at all: Roblox does not return it.
    assert_eq!(
        out,
        [(
            "domain".to_owned(),
            Observed::Known(json!("api.stripe.com"))
        )]
    );
}

#[test]
fn secret_update_sends_the_domain_and_the_key_id_without_a_mask() {
    let d = secret();
    let keys = [("keyId".to_owned(), Ok("k1".to_owned()))];
    let (calls, left) = plan_update(
        &d,
        &desired(&[("domain", json!("example.com"))]),
        &ParamContext {
            context: &keys,
            ..context()
        },
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(
        call.op,
        "PATCH apis/cloud/v2/universes/{universeId}/secrets/{secretId}"
    );
    assert_eq!(call.params.get("universeId"), Some(&json!("5")));
    assert_eq!(call.params.get("secretId"), Some(&json!("abc")));
    assert_eq!(call.params.len(), 2);
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"domain": "example.com", "key_id": "k1"}))
    );
    assert_eq!(call.properties, ["domain"]);
}

#[test]
fn secret_create_sends_the_name_the_key_id_and_the_sealed_value() {
    let d = secret();
    let keys = [
        ("publicKey".to_owned(), Ok("KEY".to_owned())),
        ("keyId".to_owned(), Ok("k1".to_owned())),
    ];
    let context = ParamContext {
        id: Some("DISCORD_WEBHOOK"),
        context: &keys,
        ..context()
    };
    let (call, left) = plan_create(
        &d,
        &desired(&[("value", json!("SEALED")), ("domain", json!("*"))]),
        &context,
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(call.op, "POST apis/cloud/v2/universes/{universeId}/secrets");
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "id": "DISCORD_WEBHOOK",
            "key_id": "k1",
            "secret": "SEALED",
            "domain": "*"
        }))
    );
    assert_eq!(call.properties, ["value", "domain"]);
}

#[test]
fn notification_label_and_observe() {
    let d = notification();
    let item = json!({"id": "n1", "name": "Daily Reward", "content": "Come and claim it"});
    // The label reads the `main` source, so a list item is given as `main`.
    let s = sources("main", item);
    assert_eq!(suggest_label(&d, &s, &BTreeSet::new()), "dailyReward");
    assert_eq!(
        observed(&d, &s),
        [
            ("name".to_owned(), Observed::Known(json!("Daily Reward"))),
            (
                "content".to_owned(),
                Observed::Known(json!("Come and claim it"))
            ),
        ]
    );
}

#[test]
fn notification_update_call() {
    let d = notification();
    let (calls, left) =
        plan_update(&d, &desired(&[("content", json!("New text"))]), &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(
        call.op,
        "POST apis/notifications/v1/developer-configuration/update-notification"
    );
    assert!(call.params.is_empty());
    // The body carries the notification's ID, which the spec types as a string.
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"id": "abc", "content": "New text"}))
    );
}

#[test]
fn notification_create_call() {
    let d = notification();
    let (call, left) = plan_create(
        &d,
        &desired(&[
            ("name", json!("Daily Reward")),
            ("content", json!("Come and claim it")),
        ]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_eq!(
        call.op,
        "POST apis/notifications/v1/developer-configuration/create-notification"
    );
    assert!(call.params.is_empty());
    assert_eq!(call.properties, ["name", "content"]);
    assert_eq!(call.id_pointer.as_deref(), Some("/id"));
    assert!(!call.costs_robux);
    // The body carries the experience ID, which the spec types as an integer: a JSON number.
    assert_eq!(
        call.body,
        WriteBody::Json(
            json!({"universeId": 5, "name": "Daily Reward", "content": "Come and claim it"})
        )
    );
    let WriteBody::Json(body) = &call.body else {
        panic!("expected a json body");
    };
    assert!(body["universeId"].is_u64());
}

#[test]
fn notification_remove_archives_with_the_id_as_text() {
    let call = plan_remove(&notification(), &context()).unwrap().unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(
        call.op,
        "POST apis/notifications/v1/developer-configuration/archive-notification"
    );
    assert!(call.params.is_empty());
    assert!(call.properties.is_empty());
    assert!(!call.costs_robux);
    assert_eq!(call.body, WriteBody::Json(json!({"id": "abc"})));
}

#[test]
fn secret_remove_deletes_without_a_body() {
    let call = plan_remove(&secret(), &context()).unwrap().unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(
        call.op,
        "DELETE apis/cloud/v2/universes/{universeId}/secrets/{secretId}"
    );
    assert_eq!(call.params.get("universeId"), Some(&json!("5")));
    assert_eq!(call.params.get("secretId"), Some(&json!("abc")));
    assert_eq!(call.params.len(), 2);
    assert_eq!(call.body, WriteBody::None);
    assert!(call.properties.is_empty());
}

#[test]
fn list_params_carry_the_experience_id_in_the_query() {
    let d = notification();
    let list = d.list.as_ref().unwrap();
    let params = resolve_params(&list.params, &context()).unwrap();
    assert_eq!(params.get("UniverseId"), Some(&json!("5")));
    assert_eq!(params.get("Count"), Some(&json!(100)));
    let one = &d.read[0].1;
    assert_eq!(
        resolve_params(&one.params, &context()).unwrap().get("Id"),
        Some(&json!("abc"))
    );
}
