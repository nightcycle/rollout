#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Round 75: a path parameter that is exactly `.` or `..` is refused by the client before it is sent, since a URL would
//! resolve it to another path. These tests pin what apply makes of the refusal: the call was not sent (`Fate::NotSent`),
//! so nothing was made, a binding is kept, nothing is pending and nothing is left to adopt. They come from the probe of
//! the fifty-fifth reading's follow-up. The kinds made for the tests use real operations of the pinned spec (the secrets
//! list, its `PATCH` and its `DELETE`, whose path takes the item's ID), so each URL is built as for a built-in kind.
//! Nothing here calls Roblox.

use std::path::Path;

use rbx_web::http::Method;
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, apply};
use crate::testing::routed_client;

/// Items Roblox names, bound by state: an update and a removal put the bound ID in the path.
const BOUND: &str = r#"
kind: dot
section: dots
parent: experience
label:
  from: item:/domain
list:
  op: GET apis/cloud/v2/universes/{universeId}/secrets
  params: { universeId: $experience.id }
  items: /secrets
  id: /id
update:
  main:
    op: PATCH apis/cloud/v2/universes/{universeId}/secrets/{secretId}
    params: { universeId: $experience.id, secretId: $id }
    body: json
remove:
  op: DELETE apis/cloud/v2/universes/{universeId}/secrets/{secretId}
  params: { universeId: $experience.id, secretId: $id }
  body: none
properties:
  domain:
    type: string
    read: item:/domain
    write: [main:/domain]
"#;

/// Items the project names (`id: label`), as `config` does: the create puts the label in the path.
const NAMED: &str = r#"
kind: dot
section: dots
parent: experience
id: label
list:
  op: GET apis/cloud/v2/universes/{universeId}/secrets
  params: { universeId: $experience.id }
  items: /secrets
  id: /id
create:
  op: PATCH apis/cloud/v2/universes/{universeId}/secrets/{secretId}
  params: { universeId: $experience.id, secretId: $id }
  body: json
properties:
  domain:
    type: string
    read: item:/domain
    write: [create:/domain]
"#;

/// Items Roblox names (no `id: label`), whose create takes a path value from a context value read from Roblox: as
/// `secret` reads its key, here the key's `key_id` names the queue. A create of such a kind is written down as pending
/// before it is sent, so whether the refusal counts as not sent decides whether the entry stays.
const ASSIGNED: &str = r#"
kind: dot
section: dots
parent: experience
label:
  from: item:/domain
read:
  key:
    op: GET apis/cloud/v2/universes/{universeId}/secrets/public-key
    params: { universeId: $experience.id }
context:
  queue: key:/key_id
list:
  op: GET apis/cloud/v2/universes/{universeId}/secrets
  params: { universeId: $experience.id }
  items: /secrets
  id: /id
create:
  op: POST apis/cloud/v2/universes/{universe_id}/memory-store/queues/{queue_id}/items
  params: { universe_id: $experience.id, queue_id: $context.queue }
  body: json
  id: /id
properties:
  domain:
    type: string
    read: item:/domain
    write: [create:/domain]
"#;

struct Applied {
    report: ApplyReport,
    /// Every request apply sent, as its method and URL.
    sent: Vec<(Method, String)>,
    state: State,
}

/// Applies `project` with the kind `kind` over `state`, with Roblox listing `listed` and answering any write. With
/// `key_id`, the experience's public key names it (this route comes first: the list's URL is a prefix of its URL).
async fn run_apply(
    kind: &str,
    key_id: Option<&str>,
    listed: Value,
    state: State,
    project: Value,
) -> Applied {
    let definitions = [Definition::from_yaml_str(kind).unwrap()];
    let (client, transport) = routed_client();
    if let Some(key_id) = key_id {
        transport.route_json(
            Method::Get,
            "cloud/v2/universes/100/secrets/public-key",
            200,
            json!({"secret": "c2VjcmV0", "key_id": key_id}),
        );
    }
    transport.route_json(
        Method::Get,
        "cloud/v2/universes/100/secrets",
        200,
        json!({ "secrets": listed }),
    );
    transport.route_json(
        Method::Patch,
        "cloud/v2/universes/100/secrets",
        200,
        json!({"domain": "new.example"}),
    );
    transport.route_json(
        Method::Delete,
        "cloud/v2/universes/100/secrets",
        200,
        json!({}),
    );
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    let input = ApplyInput {
        definitions: &definitions,
        sections: &sections,
        universe: "100",
        project_dir: Path::new("unused"),
        other_tables: &[],
        unknown_tables: &[],
        options: ApplyOptions {
            allow_purchases: false,
            allow_spending: false,
            publish: false,
            written_by: "test",
            written_at: "2026-12-06T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let mut state = state;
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
    let sent = transport
        .requests()
        .iter()
        .map(|r| (r.method, r.url.clone()))
        .collect();
    Applied {
        report,
        sent,
        state,
    }
}

/// Applies `project` with [`BOUND`], over a state that binds `dots.x` to `id` and with Roblox listing that item.
async fn run_bound(id: &str, project: Value) -> Applied {
    let mut state = State::new();
    state.bind("dots.x", id);
    run_apply(
        BOUND,
        None,
        json!([{"id": id, "domain": "old.example"}]),
        state,
        project,
    )
    .await
}

fn update() -> Value {
    json!({"dots": {"x": {"domain": "new.example"}}})
}

fn remove() -> Value {
    json!({"dots": {}})
}

fn refusal(verb: &str, id: &str) -> Value {
    json!(format!(
        "{verb} apis/cloud/v2/universes/{{universeId}}/secrets/{{secretId}}: path parameter `secretId` is `{id}`, which \
         is a dot segment a URL would resolve to another path; not sent"
    ))
}

#[tokio::test]
async fn an_item_whose_id_is_a_dot_segment_is_neither_updated_nor_removed_and_its_binding_is_kept()
{
    for id in ["..", "."] {
        for (case, project, verb) in [
            ("update", update(), "PATCH"),
            ("remove", remove(), "DELETE"),
        ] {
            let applied = run_bound(id, project).await;
            let json = applied.report.to_json();
            let resource = &json["resources"][0];
            assert_eq!(resource["address"], "dots.x", "{id} {case}");
            assert_eq!(resource["outcome"], "failed", "{id} {case}: {resource}");
            assert_eq!(resource["written"], json!([]), "{id} {case}");
            assert_eq!(resource["unconfirmed"], json!([]), "{id} {case}");
            assert_eq!(resource["error"], refusal(verb, id), "{id} {case}");
            assert!(!applied.report.succeeded(), "{id} {case}");
            // Only reads went out: no write reached any path.
            assert!(
                applied
                    .sent
                    .iter()
                    .all(|(method, _)| *method == Method::Get),
                "{id} {case}: {:?}",
                applied.sent
            );
            // The write was not made, so state does not change: the binding stays and nothing waits on an outcome.
            assert_eq!(
                applied.state.resource("dots.x").map(|r| r.id.clone()),
                Some(id.to_owned()),
                "{id} {case}"
            );
            assert!(!applied.state.is_pending("dots.x"), "{id} {case}");
        }
    }
}

/// The refusal is `Fate::NotSent`: a create that was never sent cannot have made the item, so nothing is left pending
/// for adoption. (Counted as an unknown outcome, the create would be kept as one that may have been made.)
#[tokio::test]
async fn a_create_whose_path_would_hold_a_dot_segment_is_not_sent_and_leaves_nothing_to_adopt() {
    for label in ["..", "."] {
        let address = format!("dots.{label}");
        let project = json!({ "dots": { label: { "domain": "new.example" } } });
        let applied = run_apply(NAMED, None, json!([]), State::new(), project).await;
        let json = applied.report.to_json();
        let resource = &json["resources"][0];
        assert_eq!(resource["address"], json!(address), "{label}: {resource}");
        assert_eq!(resource["outcome"], "failed", "{label}: {resource}");
        assert_eq!(resource["error"], refusal("PATCH", label), "{label}");
        assert!(!applied.report.succeeded(), "{label}");
        assert!(
            applied
                .sent
                .iter()
                .all(|(method, _)| *method == Method::Get),
            "{label}: {:?}",
            applied.sent
        );
        assert!(applied.state.resource(&address).is_none(), "{label}");
        assert!(!applied.state.is_pending(&address), "{label}");
    }
}

/// The arm this pins: a create of a kind whose IDs Roblox assigns is written down as pending before it is sent, and
/// the entry is cleared only when nothing can have been made. The refusal is not sent, so the entry goes. (Counted as
/// an unknown outcome, the entry would stay, for a person to adopt an item that was never made.)
#[tokio::test]
async fn a_create_refused_for_a_dot_segment_leaves_no_pending_entry() {
    for queue in ["..", "."] {
        let project = json!({"dots": {"x": {"domain": "new.example"}}});
        let applied = run_apply(ASSIGNED, Some(queue), json!([]), State::new(), project).await;
        let json = applied.report.to_json();
        let resource = &json["resources"][0];
        assert_eq!(resource["address"], "dots.x", "{queue}: {resource}");
        assert_eq!(resource["outcome"], "failed", "{queue}: {resource}");
        assert_eq!(
            resource["error"],
            json!(format!(
                "POST apis/cloud/v2/universes/{{universe_id}}/memory-store/queues/{{queue_id}}/items: path parameter \
                 `queue_id` is `{queue}`, which is a dot segment a URL would resolve to another path; not sent"
            )),
            "{queue}"
        );
        assert!(
            applied
                .sent
                .iter()
                .all(|(method, _)| *method == Method::Get),
            "{queue}: {:?}",
            applied.sent
        );
        assert!(applied.state.resource("dots.x").is_none(), "{queue}");
        assert!(!applied.state.is_pending("dots.x"), "{queue}");
    }

    // The same create with a usable queue is sent, which shows that the kind's create works and that the refusal
    // above is the dot segment's.
    let project = json!({"dots": {"x": {"domain": "new.example"}}});
    let applied = run_apply(ASSIGNED, Some("q1"), json!([]), State::new(), project).await;
    assert!(
        applied
            .sent
            .iter()
            .any(|(method, url)| *method == Method::Post
                && url.ends_with("cloud/v2/universes/100/memory-store/queues/q1/items")),
        "{:?}",
        applied.sent
    );
}

#[tokio::test]
async fn an_id_that_only_holds_dots_is_written_as_before() {
    for (id, path) in [
        ("...", "secrets/..."),
        ("a.b", "secrets/a.b"),
        ("%2e%2e", "secrets/%252e%252e"),
    ] {
        let applied = run_bound(id, update()).await;
        let json = applied.report.to_json();
        assert_eq!(json["resources"][0]["outcome"], "updated", "{id}: {json}");
        assert!(
            applied
                .sent
                .iter()
                .any(|(method, url)| *method == Method::Patch && url.ends_with(path)),
            "{id}: {:?}",
            applied.sent
        );
        assert_eq!(
            applied.state.resource("dots.x").map(|r| r.id.clone()),
            Some(id.to_owned())
        );

        let applied = run_bound(id, remove()).await;
        assert_eq!(
            applied.report.to_json()["resources"][0]["outcome"],
            "removed",
            "{id}"
        );
        assert!(
            applied
                .sent
                .iter()
                .any(|(method, url)| *method == Method::Delete && url.ends_with(path)),
            "{id}: {:?}",
            applied.sent
        );
        assert!(applied.state.resource("dots.x").is_none(), "{id}");
    }
}
