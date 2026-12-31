//! Round 60, the director's follow-up: a row with no ID is left out of the count only when a filter positively leaves
//! it out; and import lets go of the bindings of a kind read on request that the project no longer asks for.
//!
//! Every client is over a `RoutedTransport`: nothing here can open a connection.

use std::path::PathBuf;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::State;
use serde_json::{Map, Value, json};

use crate::import::{ImportInput, ImportOptions, ImportResult, import_in_project};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::reader::{ListRead, ReadContext, list_read, read_context_full};
use crate::testing::{RoutedClient, definition, routed_client};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/w-a/test-scratch/round60")
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
}

impl Env {
    fn new() -> Self {
        let (client, transport) = routed_client();
        Self { client, transport }
    }

    fn urls(&self) -> Vec<String> {
        self.transport
            .requests()
            .into_iter()
            .map(|r: HttpRequest| r.url)
            .collect()
    }
}

async fn read_of(env: &Env, kind: &str) -> (ListRead, rbx_web::lenient::Warnings) {
    let definition = definition(kind);
    let context = ReadContext {
        experience_id: "100",
        parent_id: None,
    };
    let mut warnings = rbx_web::lenient::Warnings::new();
    let ctx = read_context_full(&env.client, &definition, None, &context, &mut warnings).await;
    let read = list_read(&env.client, &definition, &context, &ctx, &mut warnings)
        .await
        .unwrap();
    (read, warnings)
}

async fn plan_of(env: &Env, defs: &[Definition], sections: Value, state: &State) -> Plan {
    let sections = sections.as_object().cloned().unwrap();
    plan(
        &env.client,
        &PlanInput {
            definitions: defs,
            sections: &sections,
            state,
            universe: "100",
            project_dir: &dir(),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

async fn import_of(
    env: &Env,
    defs: &[Definition],
    sections: &Map<String, Value>,
    state: &State,
) -> ImportResult {
    import_in_project(
        &env.client,
        &ImportInput {
            definitions: defs,
            universe: "100",
            project_dir: &dir(),
            other_tables: &[],
            unknown_tables: &[],
            state,
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
        sections,
    )
    .await
    .unwrap()
}

// ------------------------------------------------ a row a filter does not positively leave out

#[tokio::test]
async fn group_event_rows_with_neither_host_type_nor_id_make_the_read_not_complete() {
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "/universes/100/game-events",
        200,
        json!({"gameEvents": [{"title": "a"}, {"host": {"hostId": 5}}]}),
    );
    let (read, warnings) = read_of(&env, "groupEvent").await;
    assert!(read.items.is_empty());
    assert!(!read.complete);
    // As before round 60: no warning, and the items that were read are whole.
    assert!(read.items_whole);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(read.shortfalls.len(), 1, "{:?}", read.shortfalls);
    // So no item is shown gone by it, which is what apply's confirming reads and removals ask.
    assert!(!read.shows_absent("e1"));
}

#[tokio::test]
async fn a_plan_with_a_bound_group_event_and_a_garbled_list_offers_no_create() {
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "/universes/100/game-events",
        200,
        json!({"gameEvents": [{"title": "a"}, {"title": "b"}]}),
    );
    env.transport.route_json(
        Method::Get,
        "/v3/game-events/e1",
        404,
        json!({"message": "not found"}),
    );
    let mut state = State::new();
    state.bind("groupEvents.launch", "e1");
    let defs = vec![definition("groupEvent")];
    let plan = plan_of(
        &env,
        &defs,
        json!({"groupEvents": {"launch": {"title": "Launch"}}}),
        &state,
    )
    .await;
    let launch = plan
        .resources
        .iter()
        .find(|r| r.address == "groupEvents.launch")
        .unwrap();
    assert_ne!(launch.action, Action::Create, "{launch:?}");
    assert_ne!(launch.action, Action::Replace, "{launch:?}");
    assert!(
        plan.resources.iter().all(|r| r.action != Action::Create),
        "{:?}",
        plan.resources
    );
}

#[tokio::test]
async fn language_rows_with_neither_code_type_nor_code_make_the_read_not_complete() {
    let env = Env::new();
    source_language(&env);
    env.transport.route_json(
        Method::Get,
        "/supported-languages/games/100",
        200,
        json!({"data": [{"name": "Spanish"}, {"isEnabled": true}]}),
    );
    let (read, _) = read_of(&env, "language").await;
    assert!(read.items.is_empty());
    assert!(!read.complete);
}

#[tokio::test]
async fn a_garbled_language_list_does_not_show_a_bound_language_gone() {
    // What apply's confirming reads and removals judge an item gone by is `shows_absent`: with the rows garbled it
    // must say no. (The plan decides a create by the list's gap, which a garbled row is not: as before round 60.)
    let env = Env::new();
    source_language(&env);
    env.transport.route_json(
        Method::Get,
        "/supported-languages/games/100",
        200,
        json!({"data": [{"name": "Spanish"}]}),
    );
    let (read, _) = read_of(&env, "language").await;
    assert!(!read.shows_absent("es"));
}

#[tokio::test]
async fn media_images_are_not_counted_but_a_row_with_neither_asset_type_nor_video_id_is() {
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "/v2/games/100/media",
        200,
        json!({"data": [
            {"assetType": "Image", "imageId": 1},
            {"assetType": "YouTubeVideo", "videoId": "v1"},
        ]}),
    );
    let (read, warnings) = read_of(&env, "videoThumbnail").await;
    assert!(read.complete && read.items_whole);
    assert_eq!(read.items.len(), 1);
    assert!(warnings.is_empty());

    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "/v2/games/100/media",
        200,
        json!({"data": [
            {"assetType": "YouTubeVideo", "videoId": "v1"},
            {"imageId": 2},
        ]}),
    );
    let (read, warnings) = read_of(&env, "videoThumbnail").await;
    assert!(!read.complete);
    assert_eq!(read.items.len(), 1);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(read.shortfalls.len(), 1);
}

#[tokio::test]
async fn a_row_whose_where_field_is_an_object_and_has_no_id_makes_the_read_not_complete() {
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "/v2/games/100/media",
        200,
        json!({"data": [{"assetType": {"nested": true}}]}),
    );
    let (read, _) = read_of(&env, "videoThumbnail").await;
    assert!(read.items.is_empty());
    assert!(!read.complete);
}

#[tokio::test]
async fn an_except_that_positively_matches_a_row_with_no_id_leaves_it_out_and_the_read_is_complete()
{
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "/custom-dashboards",
        200,
        json!({"dashboards": [
            {"dashboardId": "d1", "lifecycleState": "DASHBOARD_LIFECYCLE_STATE_ACTIVE"},
            {"lifecycleState": "DASHBOARD_LIFECYCLE_STATE_DELETED"},
        ]}),
    );
    let (read, warnings) = read_of(&env, "dashboard").await;
    assert_eq!(read.items.len(), 1);
    assert!(read.complete && read.items_whole);
    assert!(warnings.is_empty(), "{warnings:?}");
}

// ------------------------------------------- a kind read on request that the project stops asking for

fn only_videos() -> Vec<Definition> {
    vec![definition("videoThumbnail")]
}

fn media(env: &Env) {
    env.transport.route_json(
        Method::Get,
        "/v2/games/100/media",
        200,
        json!({"data": [{"assetType": "YouTubeVideo", "videoId": "v1", "videoTitle": "T"}]}),
    );
}

fn asking(names: &[&str]) -> Map<String, Value> {
    let mut sections = Map::new();
    sections.insert("observe".to_owned(), json!(names));
    sections
}

#[tokio::test]
async fn import_of_a_project_that_stops_asking_lets_go_of_the_bindings_and_reads_nothing() {
    let env = Env::new();
    let mut state = State::new();
    state.bind("videoThumbnails.t", "v1");
    state.bind("videoThumbnails.u", "v2");
    state.bind("passes.vip", "9");
    let result = import_of(&env, &only_videos(), &Map::new(), &state).await;
    let mut gone = result.unbound.clone();
    gone.sort();
    assert_eq!(gone, ["videoThumbnails.t", "videoThumbnails.u"]);
    assert!(result.observed.is_empty());
    assert!(result.bindings.is_empty());
    assert!(env.urls().is_empty(), "{:?}", env.urls());
}

#[tokio::test]
async fn import_of_a_project_that_still_asks_keeps_what_it_binds() {
    let env = Env::new();
    media(&env);
    let mut state = State::new();
    state.bind("videoThumbnails.t", "v1");
    let result = import_of(&env, &only_videos(), &asking(&["videoThumbnails"]), &state).await;
    assert!(result.unbound.is_empty(), "{:?}", result.unbound);
}

#[tokio::test]
async fn import_with_nothing_bound_for_an_unasked_kind_lets_go_of_nothing() {
    let env = Env::new();
    let result = import_of(&env, &only_videos(), &Map::new(), &State::new()).await;
    assert!(result.unbound.is_empty());
}

#[tokio::test]
async fn a_plan_does_not_read_show_or_offer_anything_for_bindings_of_an_unasked_kind() {
    let env = Env::new();
    let mut state = State::new();
    state.bind("videoThumbnails.t", "v1");
    let plan = plan_of(&env, &only_videos(), json!({}), &state).await;
    assert!(plan.observed.is_empty());
    assert!(plan.resources.is_empty(), "{:?}", plan.resources);
    assert!(!plan.has_changes());
    assert!(env.urls().is_empty(), "{:?}", env.urls());
}

/// The experience's source language, which the language list leaves out (`except: $context.language`).
fn source_language(env: &Env) {
    env.transport.route_json(
        Method::Get,
        "/source-language/games/100",
        200,
        json!({"languageCode": "en"}),
    );
}
