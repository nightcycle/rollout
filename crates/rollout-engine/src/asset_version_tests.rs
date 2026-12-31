//! Tests for the asset version kind, through the engine, over the built-in definitions.
//!
//! An asset's versions are Roblox's record of its history: the plan shows the newest of each
//! asset state binds and how many there are, and import binds every one without writing any to
//! the project. Nothing writes a version, so every test checks that no request that changes
//! anything was sent. None of this has been run against Roblox.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{HttpRequest, Method};
use rollout_resources::{Definition, Observed};
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, Outcome, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, import, no_parent_bound_reason};
use crate::observed::{Observation, observed_values};
use crate::plan::{Plan, PlanInput, plan};
use crate::testing::{RoutedClient, definition, routed_client};

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-asset-version-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The asset and its versions, in the order the engine is given them.
fn definitions() -> Vec<Definition> {
    vec![definition("asset"), definition("assetVersion")]
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
    dir: PathBuf,
}

impl Env {
    fn new(name: &str) -> Self {
        let (client, transport) = routed_client();
        Self {
            client,
            transport,
            dir: dir(name),
        }
    }

    fn versions(&self, asset: &str, body: Value) {
        self.transport.route_json(
            Method::Get,
            &format!("assets/v1/assets/{asset}/versions"),
            200,
            body,
        );
    }

    fn page(&self, asset: &str, token: &str, status: u16, body: Value) {
        // A page routed by its token goes ahead of the asset's first page.
        self.transport.route_json(
            Method::Get,
            &format!("assets/v1/assets/{asset}/versions?maxPageSize=50&pageToken={token}"),
            status,
            body,
        );
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    fn gets(&self, fragment: &str) -> Vec<HttpRequest> {
        self.requests()
            .into_iter()
            .filter(|r| r.method == Method::Get && r.url.contains(fragment))
            .collect()
    }

    /// Nothing was sent that changes anything, and no request fell outside the routes.
    fn assert_no_writes(&self) {
        let writes: Vec<String> = self
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .map(|r| format!("{} {}", r.method, r.url))
            .collect();
        assert!(
            writes.is_empty(),
            "requests that change something: {writes:?}"
        );
        assert!(
            self.transport.unmatched().is_empty(),
            "requests matched no route: {:?}",
            self.transport
                .unmatched()
                .iter()
                .map(|r| format!("{} {}", r.method, r.url))
                .collect::<Vec<_>>()
        );
    }
}

/// One version of an asset as Roblox lists it.
fn version(asset: &str, number: u32, time: &str, published: bool) -> Value {
    json!({
        "path": format!("assets/{asset}/versions/{number}"),
        "createTime": time,
        "published": published,
        "moderationResult": {"moderationState": "Approved"},
        "creationContext": {"creator": {"userId": "42"}}
    })
}

/// The versions `first` to `last` of an asset, version n made at 10:00 plus n minutes.
fn run_of(asset: &str, first: u32, last: u32) -> Vec<Value> {
    (first..=last)
        .map(|n| version(asset, n, &format!("2026-12-01T10:{n:02}:00Z"), n % 2 == 0))
        .collect()
}

fn listing(versions: Vec<Value>) -> Value {
    json!({ "assetVersions": versions })
}

fn paged(versions: Vec<Value>, next: &str) -> Value {
    json!({ "assetVersions": versions, "nextPageToken": next })
}

fn bound(assets: &[(&str, &str)]) -> State {
    let mut state = State::new();
    for (label, id) in assets {
        state.bind(&format!("assets.{label}"), id);
    }
    state
}

/// The project with an empty entry for each asset state binds (an asset left out of the project would be planned
/// for removal, which is no part of what is tried here), unless it says its own `assets`.
fn sections(project: Value, state: &State) -> Map<String, Value> {
    let mut sections = project.as_object().cloned().unwrap();
    if !sections.contains_key("assets") {
        let labels: Map<String, Value> = state
            .resources
            .keys()
            .filter_map(|address| address.strip_prefix("assets."))
            .map(|label| (label.to_owned(), json!({})))
            .collect();
        sections.insert("assets".to_owned(), Value::Object(labels));
    }
    sections
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    try_plan(env, project, state).await.unwrap()
}

async fn try_plan(
    env: &Env,
    project: Value,
    state: &State,
) -> Result<Plan, crate::reader::EngineError> {
    let defs = definitions();
    let sections = sections(project, state);
    plan(
        &env.client,
        &PlanInput {
            definitions: &defs,
            sections: &sections,
            state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
}

async fn run_import(env: &Env, state: &State) -> ImportResult {
    // Import reads each asset the state binds, as it always did; the asset is no part of what is tried here.
    for id in state
        .resources
        .iter()
        .filter(|(address, _)| address.starts_with("assets."))
        .map(|(_, bound)| bound.id.clone())
    {
        env.transport.route_json(
            Method::Get,
            &format!("assets/v1/assets/{id}"),
            200,
            json!({
                "assetType": "Image",
                "displayName": "Asset",
                "description": "",
                "creationContext": {"creator": {"userId": "42"}},
                "revisionId": "1",
                "state": "Active",
                "isPublished": true,
                "moderationResult": {"moderationState": "Approved"}
            }),
        );
    }
    let defs = definitions();
    import(
        &env.client,
        &ImportInput {
            definitions: &defs,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state,
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap()
}

/// The plan has a resource for each asset and nothing for a version, and none of them changes anything.
fn only_the_assets_and_unchanged(plan: &Plan) {
    assert!(
        plan.resources
            .iter()
            .all(|r| r.address.starts_with("assets.") && r.action == crate::plan::Action::None),
        "{:?}",
        plan.resources
    );
}

/// What import skipped of the versions (the asset it also reads is no part of what is tried here).
fn skipped_of_versions(result: &ImportResult) -> Vec<&crate::import::SkippedImport> {
    result
        .skipped
        .iter()
        .filter(|skipped| skipped.address.starts_with("assetVersions"))
        .collect()
}

fn labels(observation: &Observation) -> Vec<&str> {
    observation.shown.iter().map(|i| i.label.as_str()).collect()
}

fn value<'a>(observation: &'a Observation, label: &str, name: &str) -> &'a Observed {
    let item = observation
        .shown
        .iter()
        .find(|item| item.label == label)
        .unwrap();
    &item.values.iter().find(|(n, _)| n == name).unwrap().1
}

// -------------------------------------------------------------------------------- the plan

#[tokio::test]
async fn the_plan_shows_the_newest_five_of_an_assets_versions_and_how_many_there_are() {
    let env = Env::new("newest-five");
    // Roblox's order is not said: this one gives the oldest first.
    env.versions("123", listing(run_of("123", 1, 7)));
    env.versions("456", listing(run_of("456", 1, 2)));
    let state = bound(&[("logo", "123"), ("sfx", "456")]);
    let plan = run_plan(&env, json!({}), &state).await;

    assert_eq!(plan.observed.len(), 2);
    let first = &plan.observed[0];
    assert_eq!(first.section, "assetVersions");
    assert_eq!(first.kind, "assetVersion");
    assert_eq!(first.place, Some(("asset".to_owned(), "123".to_owned())));
    assert_eq!(first.total, 7);
    assert_eq!(first.failed, None);
    // The newest five, newest first, whatever order Roblox listed them in.
    assert_eq!(
        labels(first),
        [
            "assets123Versions7",
            "assets123Versions6",
            "assets123Versions5",
            "assets123Versions4",
            "assets123Versions3"
        ]
    );
    // Every one read is kept in the report, for import to tell what it no longer shows; the plan shows five.
    assert_eq!(first.items.len(), 7);
    let second = &plan.observed[1];
    assert_eq!(second.place, Some(("asset".to_owned(), "456".to_owned())));
    assert_eq!(second.total, 2);
    assert_eq!(labels(second), ["assets456Versions2", "assets456Versions1"]);

    // Reported, never a change.
    only_the_assets_and_unchanged(&plan);
    assert!(!plan.has_changes());
    env.assert_no_writes();
}

#[tokio::test]
async fn each_version_has_its_id_from_the_path_and_the_values_the_spec_gives() {
    let env = Env::new("values");
    env.versions("123", listing(run_of("123", 1, 3)));
    let plan = run_plan(&env, json!({}), &bound(&[("logo", "123")])).await;
    let seen = &plan.observed[0];
    let newest = &seen.shown[0];
    assert_eq!(newest.id, "assets/123/versions/3");
    assert_eq!(newest.label, "assets123Versions3");
    assert_eq!(
        value(seen, "assets123Versions3", "asset"),
        &Observed::Known(json!("123"))
    );
    assert_eq!(
        value(seen, "assets123Versions3", "path"),
        &Observed::Known(json!("assets/123/versions/3"))
    );
    assert_eq!(
        value(seen, "assets123Versions3", "published"),
        &Observed::Known(json!(false))
    );
    assert_eq!(
        value(seen, "assets123Versions2", "published"),
        &Observed::Known(json!(true))
    );
    assert_eq!(
        value(seen, "assets123Versions3", "createTime"),
        &Observed::Known(json!("2026-12-01T10:03:00Z"))
    );
    assert_eq!(
        value(seen, "assets123Versions3", "moderation"),
        &Observed::Known(json!("approved"))
    );
    assert_eq!(
        value(seen, "assets123Versions3", "creator.user"),
        &Observed::Known(json!("42"))
    );
    assert_eq!(
        value(seen, "assets123Versions3", "creator.group"),
        &Observed::Absent
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn the_largest_page_is_asked_for_and_each_asset_is_listed_by_its_own_id() {
    let env = Env::new("page-size");
    env.versions("123", listing(run_of("123", 1, 1)));
    env.versions("456", listing(run_of("456", 1, 1)));
    run_plan(&env, json!({}), &bound(&[("a", "123"), ("b", "456")])).await;
    let urls: Vec<String> = env.requests().into_iter().map(|r| r.url).collect();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(
        urls[0].ends_with("/assets/v1/assets/123/versions?maxPageSize=50"),
        "{urls:?}"
    );
    assert!(
        urls[1].ends_with("/assets/v1/assets/456/versions?maxPageSize=50"),
        "{urls:?}"
    );
    // Documented operations only: the list, and nothing that reads one version or downloads one.
    assert!(urls.iter().all(|url| !url.contains("asset-delivery")));
    env.assert_no_writes();
}

#[tokio::test]
async fn versions_are_ordered_by_the_instant_not_the_text_and_one_with_no_time_comes_last() {
    let env = Env::new("order");
    env.versions(
        "123",
        listing(vec![
            // 11:00 at +01:00 is 10:00 UTC, older than 10:30 UTC though it spells a later hour.
            version("123", 1, "2026-12-01T11:00:00+01:00", true),
            version("123", 2, "2026-12-01T10:30:00Z", true),
            json!({"path": "assets/123/versions/3", "published": true}),
            version("123", 4, "2026-12-01T10:30:00.5Z", true),
        ]),
    );
    let plan = run_plan(&env, json!({}), &bound(&[("logo", "123")])).await;
    assert_eq!(
        labels(&plan.observed[0]),
        [
            "assets123Versions4",
            "assets123Versions2",
            "assets123Versions1",
            "assets123Versions3"
        ]
    );
    // The one with no time is unknown in its time, and only there; a warning says so.
    assert_eq!(
        value(&plan.observed[0], "assets123Versions3", "createTime"),
        &Observed::Unknown
    );
    assert!(!plan.warnings.is_empty());
}

#[tokio::test]
async fn pages_are_followed_with_their_tokens_and_counted_together() {
    let env = Env::new("paging");
    env.page("123", "t2", 200, paged(run_of("123", 4, 6), "t3"));
    env.page("123", "t3", 200, listing(run_of("123", 7, 8)));
    env.versions("123", paged(run_of("123", 1, 3), "t2"));
    let plan = run_plan(&env, json!({}), &bound(&[("logo", "123")])).await;
    let seen = &plan.observed[0];
    assert_eq!(seen.total, 8);
    assert_eq!(seen.failed, None);
    assert_eq!(labels(seen)[0], "assets123Versions8");
    assert_eq!(env.gets("assets/123/versions").len(), 3);
    assert_eq!(env.gets("pageToken=t2").len(), 1);
    assert_eq!(env.gets("pageToken=t3").len(), 1);
    env.assert_no_writes();
}

#[tokio::test]
async fn a_page_that_fails_fails_that_assets_history_and_no_other() {
    let env = Env::new("page-fails");
    env.page("123", "t2", 500, json!({"message": "boom"}));
    env.versions("123", paged(run_of("123", 1, 3), "t2"));
    env.versions("456", listing(run_of("456", 1, 2)));
    let plan = run_plan(&env, json!({}), &bound(&[("a", "123"), ("b", "456")])).await;
    assert_eq!(plan.observed.len(), 2);
    // Part of a history is not shown as if it were the whole: nothing of the asset is, and it says why.
    let failed = &plan.observed[0];
    assert!(
        failed
            .failed
            .as_deref()
            .is_some_and(|why| why.contains("500")),
        "{failed:?}"
    );
    assert_eq!(failed.total, 0);
    assert!(failed.shown.is_empty() && failed.items.is_empty());
    // The other asset is read as usual.
    assert_eq!(plan.observed[1].failed, None);
    assert_eq!(plan.observed[1].total, 2);
    // A failure to list a history is no failure of the plan.
    only_the_assets_and_unchanged(&plan);
    env.assert_no_writes();
}

#[tokio::test]
async fn an_asset_roblox_does_not_have_says_so_and_the_plan_goes_on() {
    let env = Env::new("not-found");
    env.transport.route_json(
        Method::Get,
        "assets/v1/assets/123/versions",
        404,
        json!({"message": "Asset not found."}),
    );
    let plan = run_plan(&env, json!({}), &bound(&[("gone", "123")])).await;
    assert!(
        plan.observed[0]
            .failed
            .as_deref()
            .is_some_and(|why| why.contains("404")),
        "{:?}",
        plan.observed[0]
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn an_asset_with_no_versions_is_none_and_not_a_failure() {
    let env = Env::new("empty");
    // Roblox leaves an empty list out.
    env.versions("123", json!({}));
    env.versions("456", listing(vec![]));
    let plan = run_plan(&env, json!({}), &bound(&[("a", "123"), ("b", "456")])).await;
    for seen in &plan.observed {
        assert_eq!(seen.total, 0);
        assert_eq!(seen.failed, None);
        assert!(seen.shown.is_empty());
    }
    env.assert_no_writes();
}

#[tokio::test]
async fn a_damaged_field_makes_only_that_property_unknown_and_the_rest_are_still_shown() {
    let env = Env::new("damaged");
    env.versions(
        "123",
        listing(vec![
            json!({
                "path": "assets/123/versions/1",
                "createTime": "2026-12-01T10:01:00Z",
                "published": "yes",
                "moderationResult": {"moderationState": "Sideways"},
                "creationContext": {"creator": {"userId": ["42"]}}
            }),
            version("123", 2, "2026-12-01T10:02:00Z", true),
            // No path: the item has no ID, and is skipped with a warning, as any item without one is.
            json!({"createTime": "2026-12-01T10:03:00Z", "published": true}),
        ]),
    );
    let plan = run_plan(&env, json!({}), &bound(&[("logo", "123")])).await;
    let seen = &plan.observed[0];
    assert_eq!(seen.total, 2);
    assert_eq!(labels(seen), ["assets123Versions2", "assets123Versions1"]);
    assert_eq!(
        value(seen, "assets123Versions1", "published"),
        &Observed::Unknown
    );
    assert_eq!(
        value(seen, "assets123Versions1", "moderation"),
        &Observed::Unknown
    );
    assert_eq!(
        value(seen, "assets123Versions1", "creator.user"),
        &Observed::Unknown
    );
    // The fields that were fine are known, and so is the whole of the other version.
    assert_eq!(
        value(seen, "assets123Versions1", "createTime"),
        &Observed::Known(json!("2026-12-01T10:01:00Z"))
    );
    assert_eq!(
        value(seen, "assets123Versions2", "published"),
        &Observed::Known(json!(true))
    );
    assert!(plan.warnings.len() >= 4, "{:?}", plan.warnings);
    env.assert_no_writes();
}

#[tokio::test]
async fn an_asset_state_does_not_bind_is_not_listed_and_with_none_nothing_is_asked() {
    let env = Env::new("none-bound");
    let plan = run_plan(&env, json!({}), &State::new()).await;
    assert!(plan.observed.is_empty());
    assert!(env.requests().is_empty());
    // A binding that is not an asset is no value either.
    let mut state = State::new();
    state.bind("passes.vip", "555");
    let plan = run_plan(&env, json!({}), &state).await;
    assert!(plan.observed.is_empty());
    assert!(env.requests().is_empty());
}

#[tokio::test]
async fn a_version_state_binds_is_neither_planned_for_removal_nor_a_new_label() {
    let env = Env::new("bound-versions");
    env.versions("123", listing(run_of("123", 1, 2)));
    let mut state = bound(&[("logo", "123")]);
    // Import bound the second version under a label of its own earlier: the plan names it so.
    state.bind("assetVersions.latest", "assets/123/versions/2");
    state.bind("assetVersions.assets123Versions1", "assets/123/versions/1");
    // A version Roblox no longer lists is not removed either: nothing of this kind is written.
    state.bind("assetVersions.gone", "assets/123/versions/99");
    let plan = run_plan(&env, json!({}), &state).await;
    only_the_assets_and_unchanged(&plan);
    assert!(!plan.has_changes());
    assert_eq!(labels(&plan.observed[0]), ["latest", "assets123Versions1"]);
    env.assert_no_writes();
}

#[tokio::test]
async fn the_project_does_not_name_a_version_and_a_section_for_them_is_refused_before_anything_is_read()
 {
    let env = Env::new("refused");
    env.versions("123", listing(run_of("123", 1, 2)));
    let state = bound(&[("logo", "123")]);
    for project in [
        json!({"assetVersions": {"first": {}}}),
        json!({"assetVersions": {"first": {"published": true}}}),
        json!({"assetVersions": ["assets/123/versions/1"]}),
    ] {
        let error = try_plan(&env, project, &state)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("assetVersions: "), "{error}");
        assert!(error.contains("never writes it"), "{error}");
        assert!(
            error.contains("remove the section from rollout.yml"),
            "{error}"
        );
    }
    assert!(env.requests().is_empty(), "{:?}", env.requests());
    // An empty section, or none, is a project that has nothing of it.
    for project in [
        json!({}),
        json!({"assetVersions": {}}),
        json!({"assetVersions": null}),
    ] {
        assert!(try_plan(&env, project, &state).await.is_ok());
    }
    env.assert_no_writes();
}

#[tokio::test]
async fn an_asset_the_project_creates_is_not_listed_until_it_is_bound() {
    let env = Env::new("unbound-asset");
    // The asset has a label in the project and no binding: it would be a create, and has no ID.
    let project = json!({"assets": {"logo": {"name": "Logo"}}});
    let plan = run_plan(&env, project, &State::new()).await;
    assert!(plan.observed.is_empty());
    assert!(
        env.gets("/versions").is_empty(),
        "{:?}",
        env.requests().iter().map(|r| &r.url).collect::<Vec<_>>()
    );
}

// ------------------------------------------------------------------------------------ apply

#[tokio::test]
async fn apply_does_not_list_versions_and_sends_nothing_for_them() {
    let env = Env::new("apply");
    // No route for the versions: a request for them would match none and be seen below.
    let defs = definitions();
    let mut state = bound(&[("logo", "123")]);
    state.bind("assetVersions.assets123Versions1", "assets/123/versions/1");
    let sections = sections(json!({}), &state);
    let input = ApplyInput {
        definitions: &defs,
        sections: &sections,
        universe: "100",
        project_dir: &env.dir,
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
    };
    let store = MemoryStore::new();
    let before = state.clone();
    let mut version = None;
    let report = apply(&env.client, &input, &mut state, &mut version, &store)
        .await
        .unwrap();
    assert!(
        report
            .resources
            .iter()
            .all(|r| r.address.starts_with("assets.") && r.outcome == Outcome::Unchanged),
        "{:?}",
        report.resources
    );
    // The bindings stand: nothing removed the version, and nothing forgot it.
    assert_eq!(state.resources, before.resources);
    assert!(env.gets("/versions").is_empty());
    env.assert_no_writes();
}

// ----------------------------------------------------------------------------------- import

#[tokio::test]
async fn import_binds_the_versions_shown_and_writes_none_of_them_to_the_project() {
    let env = Env::new("import");
    env.versions("123", listing(run_of("123", 1, 7)));
    env.versions("456", listing(run_of("456", 1, 2)));
    let state = bound(&[("logo", "123"), ("sfx", "456")]);
    let result = run_import(&env, &state).await;

    // Nothing of the kind is written: it is not in the project's sections.
    assert!(
        result.sections.get("assetVersions").is_none(),
        "{:?}",
        result.sections
    );
    // The versions shown are bound and no others: five of the first asset and both of the second.
    let bindings: Vec<(&str, &str)> = result
        .bindings
        .iter()
        .filter(|b| b.address.starts_with("assetVersions."))
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert_eq!(bindings.len(), 7, "{bindings:?}");
    assert!(bindings.contains(&("assetVersions.assets123Versions7", "assets/123/versions/7")));
    assert!(
        !bindings
            .iter()
            .any(|(address, _)| address.ends_with("assets123Versions1"))
    );
    assert!(bindings.contains(&("assetVersions.assets456Versions2", "assets/456/versions/2")));
    // What is shown is the newest five of the first asset and both of the second.
    assert_eq!(result.observed.len(), 2);
    assert_eq!(result.observed[0].shown.len(), 5);
    assert_eq!(result.observed[0].total, 7);
    assert_eq!(result.observed[1].shown.len(), 2);
    assert!(
        skipped_of_versions(&result).is_empty(),
        "{:?}",
        result.skipped
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn a_second_import_binds_the_same_labels_and_a_new_version_is_added_to_them() {
    let env = Env::new("reimport");
    env.versions("123", listing(run_of("123", 1, 3)));
    let mut state = bound(&[("logo", "123")]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(state.resources.len(), 4);

    // A fourth version appears; the others keep their labels and the new one is given its own.
    let env = Env::new("reimport-again");
    env.versions("123", listing(run_of("123", 1, 4)));
    let second = run_import(&env, &state).await;
    let mut again = state.clone();
    crate::import::apply_to_state(&mut again, &second);
    assert_eq!(again.resources.len(), 5);
    for number in 1..=4 {
        assert_eq!(
            again
                .resource(&format!("assetVersions.assets123Versions{number}"))
                .unwrap()
                .id,
            format!("assets/123/versions/{number}")
        );
    }
    env.assert_no_writes();
}

#[tokio::test]
async fn import_keeps_the_label_state_already_gives_a_version() {
    let env = Env::new("import-label");
    env.versions("123", listing(run_of("123", 1, 2)));
    let mut state = bound(&[("logo", "123")]);
    state.bind("assetVersions.shipped", "assets/123/versions/2");
    let result = run_import(&env, &state).await;
    let versions: Vec<&str> = result
        .bindings
        .iter()
        .filter(|b| b.address.starts_with("assetVersions."))
        .map(|b| b.address.as_str())
        .collect();
    assert_eq!(
        versions,
        ["assetVersions.shipped", "assetVersions.assets123Versions1"]
    );
}

#[tokio::test]
async fn import_with_no_asset_bound_says_so_and_asks_nothing() {
    let env = Env::new("import-none");
    let result = run_import(&env, &State::new()).await;
    assert!(result.observed.is_empty());
    assert!(result.bindings.is_empty());
    let skipped = skipped_of_versions(&result);
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].address, "assetVersions");
    assert_eq!(skipped[0].property, None);
    assert_eq!(
        skipped[0].reason,
        no_parent_bound_reason("assetVersions", "asset")
    );
    assert!(env.requests().is_empty());
}

#[tokio::test]
async fn import_of_an_asset_that_cannot_be_listed_binds_nothing_of_it_and_goes_on() {
    let env = Env::new("import-fails");
    env.transport.route_json(
        Method::Get,
        "assets/v1/assets/123/versions",
        403,
        json!({"message": "Forbidden"}),
    );
    env.versions("456", listing(run_of("456", 1, 2)));
    let state = bound(&[("a", "123"), ("b", "456")]);
    let result = run_import(&env, &state).await;
    let bound_here: Vec<&str> = result
        .bindings
        .iter()
        .map(|b| b.address.as_str())
        .filter(|address| address.starts_with("assetVersions."))
        .collect();
    assert_eq!(
        bound_here,
        [
            "assetVersions.assets456Versions2",
            "assetVersions.assets456Versions1"
        ]
    );
    let skipped = skipped_of_versions(&result);
    assert_eq!(skipped.len(), 1);
    assert!(
        skipped[0]
            .reason
            .starts_with("could not be listed for asset 123: ")
            && skipped[0].reason.contains("403"),
        "{skipped:?}"
    );
    // The failed asset is still an observation, with its reason, so the report can say it.
    assert!(result.observed[0].failed.is_some());
    env.assert_no_writes();
}

// ------------------------------------------------------------------------------ the report

#[tokio::test]
async fn the_report_says_how_many_there_are_and_the_values_that_are_set() {
    let env = Env::new("lines");
    env.versions("123", listing(run_of("123", 1, 7)));
    env.versions("456", listing(vec![]));
    let plan = run_plan(&env, json!({}), &bound(&[("a", "123"), ("b", "456")])).await;
    let lines = plan.observed[0].lines();
    assert_eq!(lines[0], "  asset 123: 7 in all, the newest 5 shown");
    assert_eq!(lines.len(), 6);
    assert_eq!(
        lines[1],
        "    assets123Versions7 (assets/123/versions/7): published: false, createTime: 2026-12-01T10:07:00Z, moderation: approved, creator.user: 42"
    );
    assert_eq!(plan.observed[1].lines(), ["  asset 456: none"]);
}

#[test]
fn a_report_of_a_place_that_failed_says_why_and_a_short_one_does_not_say_newest() {
    let failed = Observation {
        section: "assetVersions".to_owned(),
        kind: "assetVersion".to_owned(),
        place: Some(("asset".to_owned(), "9".to_owned())),
        total: 0,
        shown: Vec::new(),
        items: Vec::new(),
        failed: Some("HTTP 500".to_owned()),
        incomplete: None,
        newest_known: false,
        ordered: true,
    };
    assert_eq!(failed.lines(), ["  asset 9: could not be listed: HTTP 500"]);
    let json = failed.to_json();
    assert_eq!(json["failed"], "HTTP 500");
    assert_eq!(json["place"], json!({"property": "asset", "value": "9"}));
    assert_eq!(json["total"], 0);
}

#[tokio::test]
async fn the_json_form_has_the_values_and_names_the_ones_that_could_not_be_read() {
    let env = Env::new("json");
    env.versions(
        "123",
        listing(vec![json!({
            "path": "assets/123/versions/1",
            "createTime": "2026-12-01T10:01:00Z",
            "published": [],
        })]),
    );
    let plan = run_plan(&env, json!({}), &bound(&[("logo", "123")])).await;
    let json = plan.to_json();
    let seen = &json["observed"][0];
    assert_eq!(seen["section"], "assetVersions");
    assert_eq!(seen["total"], 1);
    let item = &seen["shown"][0];
    assert_eq!(item["label"], "assets123Versions1");
    assert_eq!(item["id"], "assets/123/versions/1");
    assert_eq!(item["values"]["createTime"], "2026-12-01T10:01:00Z");
    assert_eq!(item["values"]["creator.user"], Value::Null);
    assert_eq!(item["unknown"], json!(["published", "moderation"]));
    // A plan with nothing observed has no such key.
    let env = Env::new("json-none");
    let plan = run_plan(&env, json!({}), &State::new()).await;
    assert!(plan.to_json().get("observed").is_none());
}

#[test]
fn the_values_are_the_ids_state_binds_under_the_parents_section() {
    let defs = definitions();
    let versions = &defs[1];
    let mut state = bound(&[("logo", "123"), ("sfx", "456"), ("again", "123")]);
    state.bind("passes.vip", "555");
    assert_eq!(
        observed_values(&defs, versions, &state),
        Some(vec!["123".to_owned(), "456".to_owned()])
    );
    // A kind that is not a report on its parent's items has no values to ask for.
    assert_eq!(observed_values(&defs, &defs[0], &state), None);
}

// ------------------------------------------------------------ round 34: what state keeps, the bound, whole or not

/// The addresses of the versions state binds.
fn kept_versions(state: &State) -> Vec<String> {
    state
        .resources
        .keys()
        .filter(|address| address.starts_with("assetVersions."))
        .cloned()
        .collect()
}

#[tokio::test]
async fn import_binds_only_the_versions_the_plan_shows_and_state_holds_no_more_for_an_asset() {
    // Finding 3: 2,500 versions of one asset, and state holds the five shown, not all of them.
    let env = Env::new("keeps-shown");
    env.versions("123", listing(run_of("123", 1, 7)));
    let mut state = bound(&[("logo", "123")]);
    let result = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &result);
    let kept = kept_versions(&state);
    assert_eq!(kept.len(), 5, "{kept:?}");
    assert!(kept.contains(&"assetVersions.assets123Versions7".to_owned()));
    assert!(!kept.contains(&"assetVersions.assets123Versions1".to_owned()));
    env.assert_no_writes();
}

#[tokio::test]
async fn a_second_import_unbinds_a_version_roblox_no_longer_lists_and_one_no_longer_shown() {
    // Finding 1, a version that left the newest five or Roblox's list.
    let env = Env::new("stale-versions");
    env.versions("123", listing(run_of("123", 1, 5)));
    let mut state = bound(&[("logo", "123")]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept_versions(&state).len(), 5);

    // Version 1 is gone, and a sixth has come: the newest five are 2 to 6 and nothing else is bound.
    let env = Env::new("stale-versions-again");
    env.versions("123", listing(run_of("123", 2, 6)));
    let second = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &second);
    let kept = kept_versions(&state);
    assert_eq!(kept.len(), 5, "{kept:?}");
    assert!(!kept.contains(&"assetVersions.assets123Versions1".to_owned()));
    assert!(kept.contains(&"assetVersions.assets123Versions6".to_owned()));
}

#[tokio::test]
async fn a_second_import_unbinds_the_versions_of_an_asset_state_no_longer_binds() {
    // Finding 1, an asset that left the project.
    let env = Env::new("stale-asset");
    env.versions("123", listing(run_of("123", 1, 2)));
    env.versions("456", listing(run_of("456", 1, 2)));
    let mut state = bound(&[("logo", "123"), ("sfx", "456")]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept_versions(&state).len(), 4);

    state.unbind("assets.logo");
    let env = Env::new("stale-asset-again");
    env.versions("456", listing(run_of("456", 1, 2)));
    let second = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &second);
    let kept = kept_versions(&state);
    assert_eq!(
        kept,
        [
            "assetVersions.assets456Versions1",
            "assetVersions.assets456Versions2"
        ]
    );

    // No asset left: none of the versions stays.
    state.unbind("assets.sfx");
    let env = Env::new("stale-no-asset");
    let third = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &third);
    assert!(kept_versions(&state).is_empty());
    assert!(env.requests().is_empty());
}

#[tokio::test]
async fn an_import_whose_read_of_an_asset_was_not_complete_changes_nothing_for_that_asset() {
    let env = Env::new("stale-incomplete");
    env.versions("123", listing(run_of("123", 1, 3)));
    env.versions("456", listing(run_of("456", 1, 3)));
    let mut state = bound(&[("a", "123"), ("b", "456")]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept_versions(&state).len(), 6);

    // The second page of 123 fails; 456 is read in full and now lists 3 to 8, so 3 is listed and no longer shown,
    // and 1 and 2 are no longer listed.
    let env = Env::new("stale-incomplete-again");
    env.page("123", "t2", 500, json!({"message": "boom"}));
    env.versions("123", paged(run_of("123", 1, 3), "t2"));
    env.versions("456", listing(run_of("456", 3, 8)));
    let second = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &second);
    let kept = kept_versions(&state);
    let has = |label: &str| kept.contains(&format!("assetVersions.{label}"));
    // Nothing of 123 changed.
    assert!(
        has("assets123Versions1") && has("assets123Versions3"),
        "{kept:?}"
    );
    // 456's complete read took the one it lists and no longer shows, and bound the new ones shown.
    assert!(!has("assets456Versions3"), "{kept:?}");
    assert!(
        has("assets456Versions8") && has("assets456Versions4"),
        "{kept:?}"
    );
    // What Roblox stopped listing cannot be told from the other asset's while that one was not read in full:
    // it is unbound by the next import in which every asset is read in full.
    assert!(has("assets456Versions1"), "{kept:?}");
    let env = Env::new("stale-incomplete-complete");
    env.versions("123", listing(run_of("123", 1, 3)));
    env.versions("456", listing(run_of("456", 3, 8)));
    let third = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &third);
    let kept = kept_versions(&state);
    assert_eq!(kept.len(), 8, "{kept:?}");
    assert!(
        !kept.contains(&"assetVersions.assets456Versions1".to_owned()),
        "{kept:?}"
    );
}

/// The first page of an asset with `pages` pages of fifty versions (the first is the one `versions` routes).
fn long_history(env: &Env, asset: &str, pages: u32) {
    for page in (2..=pages).rev() {
        let first = (page - 1) * 50 + 1;
        let mut body = json!({"assetVersions": run_of_times(asset, first, first + 49)});
        if page < pages {
            body["nextPageToken"] = json!(format!("{asset}-p{}", page + 1));
        }
        env.page(asset, &format!("{asset}-p{page}"), 200, body);
    }
    env.versions(
        asset,
        json!({"assetVersions": run_of_times(asset, 1, 50), "nextPageToken": format!("{asset}-p2")}),
    );
}

/// As `run_of`, with a time that holds for numbers past 59.
fn run_of_times(asset: &str, first: u32, last: u32) -> Vec<Value> {
    (first..=last)
        .map(|n| {
            version(
                asset,
                n,
                &format!(
                    "2026-12-{:02}T{:02}:{:02}:00Z",
                    1 + n / 1440,
                    (n / 60) % 24,
                    n % 60
                ),
                true,
            )
        })
        .collect()
}

#[tokio::test]
async fn a_plan_for_an_asset_with_2500_versions_reads_no_more_pages_than_the_bound() {
    // Finding 3.
    let env = Env::new("bounded-plan");
    long_history(&env, "123", 50);
    let plan = run_plan(&env, json!({}), &bound(&[("logo", "123")])).await;
    let calls = env.gets("assets/123/versions").len();
    assert!(calls <= 3, "{calls} calls for one asset");
    let seen = &plan.observed[0];
    assert_eq!(seen.failed, None);
    assert!(seen.total < 2_500, "{}", seen.total);
    // The count is not shown as the whole, and the newest shown are those of the pages read.
    let lines = seen.lines().join("\n");
    assert!(lines.contains("at least"), "{lines}");
    assert!(lines.contains("of those read"), "{lines}");
    env.assert_no_writes();
}

#[tokio::test]
async fn an_import_of_an_asset_with_2500_versions_holds_five_and_reads_no_more_pages_than_the_bound()
 {
    let env = Env::new("bounded-import");
    long_history(&env, "123", 50);
    let mut state = bound(&[("logo", "123")]);
    let result = run_import(&env, &state).await;
    assert!(env.gets("assets/123/versions").len() <= 3);
    crate::import::apply_to_state(&mut state, &result);
    assert!(
        kept_versions(&state).len() <= 5,
        "{:?}",
        kept_versions(&state)
    );
}

#[tokio::test]
async fn an_asset_history_at_its_page_bound_changes_nothing_in_state() {
    // The order of asset versions is not documented and was not probed (`observed.newest-first` is not set for
    // them), so a history cut at the page bound is not known to hold the newest: state is left as it is.
    let env = Env::new("bound-changes-nothing");
    env.versions("123", listing(run_of("123", 1, 3)));
    let mut state = bound(&[("logo", "123")]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept_versions(&state).len(), 3);

    let env = Env::new("bound-changes-nothing-again");
    long_history(&env, "123", 50);
    let second = run_import(&env, &state).await;
    assert!(second.unbound.is_empty(), "{:?}", second.unbound);
    assert!(
        second
            .bindings
            .iter()
            .all(|b| !b.address.starts_with("assetVersions.")),
        "{:?}",
        second.bindings
    );
    assert!(second.observed[0].incomplete.is_some());
    assert!(!second.observed[0].newest_known);
    let before = kept_versions(&state);
    crate::import::apply_to_state(&mut state, &second);
    assert_eq!(kept_versions(&state), before);
}

#[tokio::test]
async fn a_row_with_no_path_is_never_shown_as_a_whole_count() {
    // Finding 4.
    let env = Env::new("row-no-path");
    let mut broken = version("123", 4, "2026-12-01T10:04:00Z", true);
    broken.as_object_mut().unwrap().remove("path");
    let mut rows = run_of("123", 1, 3);
    rows.push(broken);
    env.versions("123", listing(rows));
    let plan = run_plan(&env, json!({}), &bound(&[("logo", "123")])).await;
    let seen = &plan.observed[0];
    let lines = seen.lines();
    assert!(lines[0].contains("at least 3"), "{lines:?}");
    assert!(
        !lines[0].contains("3 in all,") || lines[0].contains("at least"),
        "{lines:?}"
    );
    assert!(lines[0].contains("no usable ID"), "{lines:?}");
    assert!(
        seen.to_json()["incomplete"].is_string(),
        "{}",
        seen.to_json()
    );
}

#[tokio::test]
async fn an_import_with_a_row_with_no_path_changes_nothing_for_that_asset() {
    let env = Env::new("row-no-path-import");
    env.versions("123", listing(run_of("123", 1, 3)));
    let mut state = bound(&[("logo", "123")]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept_versions(&state).len(), 3);

    let env = Env::new("row-no-path-import-again");
    let mut broken = version("123", 4, "2026-12-01T10:04:00Z", true);
    broken.as_object_mut().unwrap().remove("path");
    env.versions("123", listing(vec![broken, run_of("123", 3, 3).remove(0)]));
    let second = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &second);
    // Versions 1 and 2 are not listed this time, but the read was not complete, so they stay.
    assert_eq!(
        kept_versions(&state).len(),
        3,
        "{:?}",
        kept_versions(&state)
    );
}
