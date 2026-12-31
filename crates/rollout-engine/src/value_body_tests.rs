//! Tests for a value as the body ("Writes" in `docs/13`) through apply: a boolean, a string and
//! an integer are each sent as the whole JSON body, and the bytes are asserted. Inline definitions
//! over real operations of the embedded spec.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and the store is a memory store.
//! Every non-GET request is checked against what the test expected. Each test uses a directory of
//! its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::{Body, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, Outcome, apply};
use crate::testing::routed_client;

const AUTOMATIC: &str = "PATCH gameinternationalization/v1/supported-languages/games/{gameId}/languages/{languageCode}/automatic-translation-status";
const ENTRY: &str =
    "POST apis/datastores/v1/universes/{universeId}/standard-datastores/datastore/entries/entry";

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-value-body-tests")
        .join(unique);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn kind(op: &str, params: &str, property_type: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        r#"
kind: thing
section: things
parent: experience
id: label
list:
  op: GET gameinternationalization/v1/supported-languages/games/{{gameId}}
  params: {{ gameId: $experience.id }}
  items: /data
  id: /languageCode
update:
  main:
    op: {op}
    params: {params}
    body: json
properties:
  value:
    type: {property_type}
    read: item:/value
    write: main:/
"#
    ))
    .unwrap()
}

/// Apply `value` over a live `old`. The list answers `old` first and `value` afterwards. Returns
/// the bytes of the one write, and whether it was confirmed.
async fn send(name: &str, definition: Definition, old: Value, value: Value) -> (String, String) {
    let (client, transport) = routed_client();
    let dir = dir(name);
    transport.route_json_times(
        Method::Get,
        "/supported-languages/games/100",
        200,
        json!({"data": [{"languageCode": "es", "value": old}]}),
        1,
    );
    transport.route_json(
        Method::Get,
        "/supported-languages/games/100",
        200,
        json!({"data": [{"languageCode": "es", "value": value}]}),
    );
    transport.route_json(Method::Patch, "/languages/es/", 200, json!({}));
    transport.route_json(Method::Post, "/entries/entry", 200, json!({}));
    let sections: Map<String, Value> = json!({"things": {"es": {"value": value}}})
        .as_object()
        .cloned()
        .unwrap();
    let definitions = [definition];
    let store = MemoryStore::new();
    let mut state = State::new();
    let mut version = None;
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &definitions,
            sections: &sections,
            universe: "100",
            project_dir: &dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "test",
                written_at: "2026-12-01T00:00:00Z",
                lock_owner: "me",
                now: 1_000,
                lock_seconds: 600,
            },
        },
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    assert!(
        transport.unmatched().is_empty(),
        "{:?}",
        transport.unmatched()
    );
    let writes: Vec<_> = transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .collect();
    assert_eq!(writes.len(), 1, "{writes:?}");
    let result = &report.resources[0];
    assert_eq!(result.outcome, Outcome::Updated, "{result:?}");
    assert!(result.unconfirmed.is_empty(), "{:?}", result.unconfirmed);
    let Some(Body::Json(body)) = &writes[0].body else {
        panic!("expected a JSON body, found {:?}", writes[0].body);
    };
    let bytes = serde_json::to_vec(body).unwrap();
    (String::from_utf8(bytes).unwrap(), writes[0].url.clone())
}

#[tokio::test]
async fn a_boolean_is_sent_as_true_or_false_by_itself() {
    let definition = || {
        kind(
            AUTOMATIC,
            "{ gameId: $experience.id, languageCode: $id }",
            "boolean",
        )
    };
    let (bytes, url) = send("boolean-true", definition(), json!(false), json!(true)).await;
    assert_eq!(bytes, "true");
    assert!(
        url.ends_with("/languages/es/automatic-translation-status"),
        "{url}"
    );
    let (bytes, _) = send("boolean-false", definition(), json!(true), json!(false)).await;
    assert_eq!(bytes, "false");
}

#[tokio::test]
async fn a_string_is_sent_in_quotes_by_itself() {
    let definition = kind(
        ENTRY,
        "{ universeId: $experience.id, datastoreName: $id, entryKey: k }",
        "string",
    );
    let (bytes, url) = send("string", definition, json!("old"), json!("a \"new\" one")).await;
    assert_eq!(bytes, r#""a \"new\" one""#);
    assert!(url.contains("/entries/entry"), "{url}");
}

#[tokio::test]
async fn an_integer_is_sent_as_a_number_by_itself() {
    let definition = kind(
        AUTOMATIC,
        "{ gameId: $experience.id, languageCode: $id }",
        "integer",
    );
    let (bytes, _) = send("integer", definition, json!(4), json!(5)).await;
    assert_eq!(bytes, "5");
}
