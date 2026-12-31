//! A list read that is not whole (a full page, an offset not proven against its total) is a gap for the plan: no
//! create is planned or sent for an item the list does not show ("A list that is one page" in `docs/13`).

use std::path::Path;

use rbx_web::http::Method;
use rbx_web::http::testing::RoutedTransport;
use rollout_resources::{Definition, builtin_with_patches};
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, apply};
use crate::plan::{Action, PlanInput};
use crate::testing::{RoutedClient, routed_client};

const CREATIVES: &str = "ads-management/v1/creatives";

fn patched(kind: &str, patch: Value) -> Definition {
    builtin_with_patches(&[(kind, &patch)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == kind)
        .unwrap()
}

fn creative(asset: &str) -> Value {
    json!({
        "id": "0b1f4f8e-1c1e-4c8e-9a53-6f0a1f2b3c4d",
        "assetId": asset,
        "assetName": "Summer banner",
        "assetType": "IMAGE",
        "billingAccountId": "7",
        "isArchived": false,
        "moderationStatus": "APPROVED",
        "source": "UPLOAD",
        "universeId": "100",
        "width": 1280,
        "height": 720
    })
}

fn options<'a>() -> ApplyOptions<'a> {
    ApplyOptions {
        allow_purchases: false,
        allow_spending: false,
        publish: false,
        written_by: "test",
        written_at: "2026-12-01T00:00:00Z",
        lock_owner: "me",
        now: 1_000,
        lock_seconds: 600,
    }
}

async fn plan_and_apply(
    client: &RoutedClient,
    transport: &RoutedTransport,
    definitions: &[Definition],
    project: Value,
    state: State,
) -> (crate::plan::Plan, Vec<String>) {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    let planned = crate::testing::plan(
        client,
        &PlanInput {
            definitions,
            sections: &sections,
            state: &state,
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    let input = ApplyInput {
        definitions,
        sections: &sections,
        universe: "100",
        project_dir: Path::new("unused"),
        other_tables: &[],
        unknown_tables: &[],
        options: options(),
    };
    let mut state = state;
    let mut version = None;
    let _ = apply(
        client,
        &input,
        &mut state,
        &mut version,
        &MemoryStore::new(),
    )
    .await;
    let writes = transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| format!("{} {}", r.method, r.url))
        .collect();
    (planned, writes)
}

/// A written kind (an ad creative, named by the project) whose list a project patch makes one page of two. The page
/// is full, so the read is not complete (`ListRead.complete` false, `Shortfall::PageFull`): docs/13 says "nothing is
/// taken as absent from it". The creative `3` exists past the page. Does the plan create it?
#[tokio::test]
async fn a_full_one_page_list_holds_the_create_of_an_item_past_the_page() {
    let definition = patched(
        "adCreative",
        json!({"list": {"params": {"maxPageSize": 2}, "page": {"param": null, "next": null, "size": "maxPageSize"}}}),
    );
    assert!(definition.list.as_ref().unwrap().one_page.is_some());
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        &format!("{CREATIVES}?"),
        200,
        json!({"creatives": [creative("1"), creative("2")]}),
    );
    transport.route_json(Method::Post, CREATIVES, 201, creative("3"));
    let mut state = State::new();
    state.bind("adCreatives.3", "3");
    let (plan, writes) = plan_and_apply(
        &client,
        &transport,
        &[definition],
        json!({"adCreatives": {"3": {}}}),
        state,
    )
    .await;
    let r = plan
        .resources
        .iter()
        .find(|r| r.address == "adCreatives.3")
        .unwrap();
    assert_ne!(r.action, Action::Create, "plan: {r:?}");
    assert!(
        r.skipped
            .iter()
            .any(|s| s.reason.contains("could not tell whether")),
        "{r:?}"
    );
    assert!(writes.is_empty(), "{writes:?}");
}

/// The same with the offset form, and a server that ignores the offset: before round 35 that list failed
/// ("the page at offset 2 brought no row not listed before; the list does not end"); now it is read as not whole.
#[tokio::test]
async fn an_offset_list_whose_server_ignores_the_offset_holds_the_create() {
    let definition = patched(
        "adCreative",
        json!({"list": {"params": {"maxPageSize": 2}, "page": {"param": null, "next": null, "offset": "skip", "size": "maxPageSize", "total": "/total"}}}),
    );
    assert!(definition.list.as_ref().unwrap().offset.is_some());
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        &format!("{CREATIVES}?"),
        200,
        json!({"creatives": [creative("1"), creative("2")], "total": 3}),
    );
    transport.route_json(Method::Post, CREATIVES, 201, creative("3"));
    let (plan, writes) = plan_and_apply(
        &client,
        &transport,
        &[definition],
        json!({"adCreatives": {"3": {}}}),
        State::new(),
    )
    .await;
    let r = plan
        .resources
        .iter()
        .find(|r| r.address == "adCreatives.3")
        .unwrap();
    assert_ne!(r.action, Action::Create, "plan: {r:?}");
    assert!(
        r.skipped
            .iter()
            .any(|s| s.reason.contains("could not tell whether")),
        "{r:?}"
    );
    assert!(writes.is_empty(), "{writes:?}");
}

/// Control: the same full page with the cursor form and no next cursor is a whole list, and with a gap it is not.
/// Here: the one-page form, a page with no list field (a gap), which the plan does carry.
#[tokio::test]
async fn a_page_with_no_list_field_still_holds_the_create() {
    let definition = patched(
        "adCreative",
        json!({"list": {"params": {"maxPageSize": 2}, "page": {"param": null, "next": null, "size": "maxPageSize"}}}),
    );
    let (client, transport) = routed_client();
    transport.route_json(Method::Get, &format!("{CREATIVES}?"), 200, json!({}));
    let (plan, writes) = plan_and_apply(
        &client,
        &transport,
        &[definition],
        json!({"adCreatives": {"3": {}}}),
        State::new(),
    )
    .await;
    let r = plan
        .resources
        .iter()
        .find(|r| r.address == "adCreatives.3")
        .unwrap();
    assert_ne!(r.action, Action::Create);
    assert!(writes.is_empty());
}

/// Control: the same one-page form with a page shorter than the size asked for is the whole list, and the item it
/// does not show is created.
#[tokio::test]
async fn a_short_one_page_list_is_whole_and_the_create_is_planned() {
    let definition = patched(
        "adCreative",
        json!({"list": {"params": {"maxPageSize": 5}, "page": {"param": null, "next": null, "size": "maxPageSize"}}}),
    );
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        &format!("{CREATIVES}?"),
        200,
        json!({"creatives": [creative("1"), creative("2")]}),
    );
    transport.route_json(Method::Post, CREATIVES, 201, creative("3"));
    let (plan, _writes) = plan_and_apply(
        &client,
        &transport,
        &[definition],
        json!({"adCreatives": {"3": {}}}),
        State::new(),
    )
    .await;
    let r = plan
        .resources
        .iter()
        .find(|r| r.address == "adCreatives.3")
        .unwrap();
    assert_eq!(r.action, Action::Create, "plan: {r:?}");
}
