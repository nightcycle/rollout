//! Tests for the homepage thumbnail kinds and the Creator Store product, through the engine, over
//! the built-in definitions.
//!
//! The thumbnails and the personalization configuration are listed by one API and are named by the
//! ID Roblox gives: nothing here creates one, and nothing deletes one. A configuration's thumbnails
//! can be replaced. A Creator Store product is adopted by its ID and read by that ID; its
//! publication and base price are written, and removing it from the project unpublishes it. None of
//! this has been run against Roblox, and a product is not part of the sandbox experience.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Every test that applies checks that each request that is
//! not a GET is one it expected, with its exact body, and that no request fell outside the routes.
//! Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rollout_http::testing::RoutedTransport;
use rollout_http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_spec::Spec;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::doctor::AuthNeed;
use crate::import::{Binding, ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{
    COOKIE, KEY, RoutedClient, definition, header, routed_client, routed_client_without_cookie,
};
use crate::{
    cookie_properties, cookie_writes, operations_used, scopes_needed, write_operations_used,
};

/// The homepage thumbnails of experience 100, its personalization configurations, the call that
/// changes one, and one Creator Store product. Routes are by method too, so the personalization
/// fragment serves the list and the update call apart.
const THUMBNAILS: &str = "/thumbnail-personalization-api/v1/universes/100/thumbnails";
const CONFIGS: &str = "/thumbnail-personalization-api/v1/universes/100/personalization";
const CONFIG_UPDATE: &str =
    "/thumbnail-personalization-api/v1/universes/100/personalization/update";
const PRODUCT: &str = "/cloud/v2/creator-store-products/4242";
const OTHER_PRODUCT: &str = "/cloud/v2/creator-store-products/4343";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-homepage-store-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn thumbnails() -> Vec<Definition> {
    vec![definition("homepageThumbnail")]
}

fn configs() -> Vec<Definition> {
    vec![definition("homepagePersonalization")]
}

fn products() -> Vec<Definition> {
    vec![definition("creatorStoreProduct")]
}

fn everything() -> Vec<Definition> {
    let mut all = thumbnails();
    all.extend(configs());
    all.extend(products());
    all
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

    /// A client with a key and a cookie its policy forbids sending.
    fn key_only(name: &str) -> Self {
        let (client, transport) = routed_client_without_cookie(true);
        Self {
            client,
            transport,
            dir: dir(name),
        }
    }

    fn route(&self, method: Method, fragment: &str, status: u16, body: Value) {
        self.transport.route_json(method, fragment, status, body);
    }

    /// The first GET of `fragment` is answered with `first`, every later one with `later`.
    fn get_then(&self, fragment: &str, first: Value, later: Value) {
        self.transport
            .route_json_times(Method::Get, fragment, 200, first, 1);
        self.route(Method::Get, fragment, 200, later);
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    fn gets(&self, fragment: &str) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method == Method::Get && r.url.contains(fragment))
            .collect()
    }

    fn assert_matched(&self) {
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

    /// The writes were exactly these, in order, with exactly these bodies, and no request fell
    /// outside the routes. Each URL ends with the text given, query included.
    fn assert_writes(&self, expected: &[(Method, &str, Value)]) {
        let writes = self.writes();
        assert_eq!(
            writes.len(),
            expected.len(),
            "unexpected writes: {:?}",
            writes
                .iter()
                .map(|r| format!("{} {}", r.method, r.url))
                .collect::<Vec<_>>()
        );
        for (request, (method, suffix, body)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request.url.ends_with(suffix),
                "{} does not end with {suffix}",
                request.url
            );
            assert_eq!(body_of(request), body, "{}", request.url);
        }
        self.assert_matched();
    }

    /// Nothing was sent that changes anything, and no request fell outside the routes.
    fn assert_no_writes(&self) {
        self.assert_writes(&[]);
    }
}

fn body_of(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

/// One homepage thumbnail as the list gives it, with every field the spec describes.
fn thumbnail_row(id: &str, asset: u64, moderation: &str) -> Value {
    json!({
        "homepageThumbnailId": id,
        "assetId": asset,
        "moderationStatus": moderation,
        "personalizedConfigStatus": "Active",
        "homepageThumbnailStatus": "Active",
    })
}

/// One page of the thumbnail list.
fn thumbnail_page(rows: Vec<Value>, next: Option<&str>) -> Value {
    json!({"homepageThumbnails": rows, "nextCursor": next})
}

/// The active configuration as the list gives it, showing these thumbnails.
fn config_row(id: &str, shown: &[&str]) -> Value {
    let thumbnails: Vec<Value> = shown
        .iter()
        .enumerate()
        .map(|(index, thumbnail)| {
            json!({
                "homepageThumbnailId": thumbnail,
                "assetId": 5_000 + index as u64,
                "personalizedThumbnailStatus": "Active",
                "homepageThumbnailStatus": "Active",
            })
        })
        .collect();
    json!({
        "id": id,
        "personalizedConfigStatus": "Active",
        "createdUtc": "2026-11-20T08:30:00Z",
        "thumbnails": thumbnails,
        "lastServedUtc": null,
    })
}

fn config_page(rows: Vec<Value>) -> Value {
    json!({"personalizedConfigs": rows, "nextCursor": null})
}

/// A Creator Store product with every field of the spec's `CreatorStoreProduct`: a plugin sold by
/// a user, with this publication and base price.
fn product_body(published: bool, significand: i64, exponent: i64) -> Value {
    json!({
        "path": "creator-store-products/4242",
        "basePrice": {
            "currencyCode": "USD",
            "quantity": {"significand": significand, "exponent": exponent}
        },
        "purchasePrice": {
            "currencyCode": "USD",
            "quantity": {"significand": significand, "exponent": exponent}
        },
        "published": published,
        "restrictions": [],
        "purchasable": published,
        "userSeller": "users/1",
        "groupSeller": null,
        "modelAssetId": null,
        "pluginAssetId": "7001",
        "audioAssetId": null,
        "decalAssetId": null,
        "meshPartAssetId": null,
        "videoAssetId": null,
        "fontFamilyAssetId": null
    })
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, definitions: &[Definition], project: Value, state: &State) -> Plan {
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions,
            sections: &sections,
            state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply(env: &Env, definitions: &[Definition], project: Value, state: State) -> Applied {
    let sections = sections(project);
    let input = ApplyInput {
        definitions,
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
    let mut state = state;
    let mut version = None;
    let report = apply(&env.client, &input, &mut state, &mut version, &store)
        .await
        .unwrap();
    Applied { report, state }
}

async fn run_import(env: &Env, definitions: &[Definition], state: &State) -> ImportResult {
    import(
        &env.client,
        &ImportInput {
            definitions,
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

fn result<'a>(applied: &'a Applied, address: &str) -> &'a ResourceResult {
    applied
        .report
        .resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

fn resource<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

fn bound(addresses: &[(&str, &str)]) -> State {
    let mut state = State::new();
    for (address, id) in addresses {
        state.bind(address, id);
    }
    state
}

/// What a plan says would change, as `(name, from, to)`.
fn changes(resource: &ResourcePlan) -> Vec<(&str, Option<&Value>, &Value)> {
    resource
        .changes
        .iter()
        .map(|c| (c.name.as_str(), c.from.as_ref(), &c.to))
        .collect()
}

// ------------------------------------------------------------ homepage thumbnails

#[tokio::test]
async fn import_lists_every_page_and_names_each_thumbnail_by_its_id() {
    let env = Env::new("thumbnails-import");
    // The second page is asked for by its cursor, so its route comes before the list's.
    env.route(
        Method::Get,
        "nextCursor=c2",
        200,
        thumbnail_page(vec![thumbnail_row("t-3", 3_333, "Rejected")], None),
    );
    env.route(
        Method::Get,
        THUMBNAILS,
        200,
        thumbnail_page(
            vec![
                thumbnail_row("t-1", 1_111, "Approved"),
                thumbnail_row("t-2", 2_222, "Reviewing"),
            ],
            Some("c2"),
        ),
    );
    let imported = run_import(&env, &thumbnails(), &State::new()).await;

    // Every property is Roblox's to report, so a label stands for the item and holds nothing.
    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({"homepageThumbnails": {"t-1": {}, "t-2": {}, "t-3": {}}})
    );
    assert_eq!(
        imported.bindings,
        ["t-1", "t-2", "t-3"].map(|id| Binding {
            address: format!("homepageThumbnails.{id}"),
            id: id.to_owned()
        })
    );
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    // The list is read for the experience, page by page, and nothing else is asked.
    let reads = env.gets(THUMBNAILS);
    assert_eq!(reads.len(), 2, "{reads:?}");
    assert!(
        reads[0].url.ends_with("/universes/100/thumbnails"),
        "{}",
        reads[0].url
    );
    assert!(
        reads[1]
            .url
            .ends_with("/universes/100/thumbnails?nextCursor=c2"),
        "{}",
        reads[1].url
    );
    assert_eq!(env.transport.requests().len(), 2);
    env.assert_no_writes();

    // What import wrote is what a plan finds.
    let second = run_plan(
        &env,
        &thumbnails(),
        Value::Object(imported.sections.clone()),
        &State::new(),
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    for label in ["t-1", "t-2", "t-3"] {
        let planned = resource(&second, &format!("homepageThumbnails.{label}"));
        assert_eq!(planned.action, Action::None);
        assert_eq!(planned.id.as_deref(), Some(label));
        assert!(planned.skipped.is_empty(), "{:?}", planned.skipped);
    }
}

#[tokio::test]
async fn a_listed_thumbnail_is_nothing_to_do_and_one_not_listed_cannot_be_created() {
    let env = Env::new("thumbnails-plan");
    env.route(
        Method::Get,
        THUMBNAILS,
        200,
        thumbnail_page(vec![thumbnail_row("t-1", 1_111, "Approved")], None),
    );
    let project = json!({"homepageThumbnails": {"t-1": {}, "t-9": {}}});
    let planned = run_plan(&env, &thumbnails(), project.clone(), &State::new()).await;
    let listed = resource(&planned, "homepageThumbnails.t-1");
    assert_eq!(listed.action, Action::None);
    assert!(listed.changes.is_empty() && listed.skipped.is_empty());
    // The label is the ID, and the list says there is no such thumbnail. A create would need an
    // upload, which no definition offers.
    let missing = resource(&planned, "homepageThumbnails.t-9");
    assert_eq!(missing.action, Action::None);
    assert_eq!(missing.id, None);
    assert!(missing.changes.is_empty());
    assert_eq!(missing.skipped.len(), 1);
    assert_eq!(missing.skipped[0].name, "(create)");
    assert_eq!(
        missing.skipped[0].reason,
        "t-9 does not exist on Roblox, and rollout cannot create a homepageThumbnail"
    );
    assert!(!planned.has_changes());
    env.assert_no_writes();

    // Apply says the same and sends nothing.
    let applied = run_apply(&env, &thumbnails(), project, State::new()).await;
    assert_eq!(
        result(&applied, "homepageThumbnails.t-1").outcome,
        Outcome::Unchanged
    );
    let missing = result(&applied, "homepageThumbnails.t-9");
    assert_eq!(missing.outcome, Outcome::Unchanged);
    assert_eq!(missing.skipped.len(), 1);
    assert_eq!(missing.skipped[0].name, "(create)");
    assert!(applied.state.resource("homepageThumbnails.t-9").is_none());
    env.assert_no_writes();
}

#[tokio::test]
async fn a_thumbnail_removed_from_the_project_is_forgotten_and_nothing_is_deleted() {
    let env = Env::new("thumbnails-remove");
    env.route(
        Method::Get,
        THUMBNAILS,
        200,
        thumbnail_page(vec![thumbnail_row("t-1", 1_111, "Approved")], None),
    );
    // The spec has a delete, and it is never made: it says nothing of undoing, and rollout cannot
    // upload the image again.
    env.route(Method::Delete, THUMBNAILS, 200, json!({"t-1": true}));
    let state = bound(&[("homepageThumbnails.t-1", "t-1")]);
    let planned = run_plan(&env, &thumbnails(), json!({}), &state).await;
    assert_eq!(
        resource(&planned, "homepageThumbnails.t-1").action,
        Action::Remove
    );
    let applied = run_apply(&env, &thumbnails(), json!({}), state).await;
    assert_eq!(
        result(&applied, "homepageThumbnails.t-1").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("homepageThumbnails.t-1").is_none());
    env.assert_no_writes();
}

#[tokio::test]
async fn a_thumbnail_list_roblox_refuses_is_a_skip_with_the_reason_and_nothing_is_sent() {
    let env = Env::new("thumbnails-refused");
    env.route(
        Method::Get,
        THUMBNAILS,
        403,
        json!("Insufficient scope for this universe"),
    );
    let project = json!({"homepageThumbnails": {"t-1": {}}});
    let planned = run_plan(&env, &thumbnails(), project.clone(), &State::new()).await;
    let item = resource(&planned, "homepageThumbnails.t-1");
    assert_eq!(item.action, Action::None);
    assert!(item.changes.is_empty());
    assert_eq!(item.skipped.len(), 1, "{:?}", item.skipped);
    assert_eq!(item.skipped[0].name, "(list)");
    assert!(item.skipped[0].reason.contains("403"), "{:?}", item.skipped);
    let applied = run_apply(&env, &thumbnails(), project, State::new()).await;
    assert_ne!(
        result(&applied, "homepageThumbnails.t-1").outcome,
        Outcome::Failed
    );
    env.assert_no_writes();
}

// ------------------------------------------------------------ homepage personalization

fn active_project(shown: &[&str]) -> Value {
    json!({"homepagePersonalizations": {"cfg-1": {"thumbnails": shown}}})
}

#[tokio::test]
async fn import_reads_the_active_configuration_and_the_thumbnail_ids_it_shows() {
    let env = Env::new("configs-import");
    env.route(
        Method::Get,
        CONFIGS,
        200,
        config_page(vec![config_row("cfg-1", &["t-2", "t-1"])]),
    );
    let imported = run_import(&env, &configs(), &State::new()).await;
    // The status and the creation time are Roblox's; the thumbnails are the project's to set,
    // in the order Roblox lists them.
    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({"homepagePersonalizations": {"cfg-1": {"thumbnails": ["t-2", "t-1"]}}})
    );
    assert_eq!(
        imported.bindings,
        [Binding {
            address: "homepagePersonalizations.cfg-1".to_owned(),
            id: "cfg-1".to_owned()
        }]
    );
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    // One list, asking for the active status the document requires.
    let reads = env.gets(CONFIGS);
    assert_eq!(reads.len(), 1);
    assert!(
        reads[0]
            .url
            .ends_with("/universes/100/personalization?status=Active"),
        "{}",
        reads[0].url
    );
    assert_eq!(env.transport.requests().len(), 1);
    env.assert_no_writes();

    let second = run_plan(
        &env,
        &configs(),
        Value::Object(imported.sections.clone()),
        &State::new(),
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
}

#[tokio::test]
async fn a_configuration_with_no_thumbnails_imports_as_a_label_alone() {
    let env = Env::new("configs-import-empty");
    env.route(
        Method::Get,
        CONFIGS,
        200,
        config_page(vec![config_row("cfg-1", &[])]),
    );
    let imported = run_import(&env, &configs(), &State::new()).await;
    // An empty list is what the definition calls unset, so it is not written.
    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({"homepagePersonalizations": {"cfg-1": {}}})
    );
}

#[tokio::test]
async fn changing_the_thumbnails_replaces_them_in_one_call_and_the_read_confirms_it() {
    let env = Env::new("configs-apply");
    env.get_then(
        CONFIGS,
        config_page(vec![config_row("cfg-1", &["t-1", "t-2"])]),
        config_page(vec![config_row("cfg-1", &["t-2", "t-3"])]),
    );
    // The call answers with one bare string.
    env.route(Method::Post, CONFIG_UPDATE, 200, json!("cfg-1"));

    let planned = run_plan(
        &env,
        &configs(),
        active_project(&["t-2", "t-3"]),
        &State::new(),
    )
    .await;
    let item = resource(&planned, "homepagePersonalizations.cfg-1");
    assert_eq!(item.action, Action::Update);
    assert_eq!(item.id.as_deref(), Some("cfg-1"));
    assert_eq!(
        changes(item),
        [(
            "thumbnails",
            Some(&json!(["t-1", "t-2"])),
            &json!(["t-2", "t-3"])
        )]
    );
    assert!(item.skipped.is_empty(), "{:?}", item.skipped);
    // Planning is reading: the list is the only request, and nothing is written.
    assert_eq!(env.transport.requests().len(), 1);
    env.assert_no_writes();

    // A fresh environment for the apply, whose reads begin again.
    let env = Env::new("configs-apply-run");
    env.get_then(
        CONFIGS,
        config_page(vec![config_row("cfg-1", &["t-1", "t-2"])]),
        config_page(vec![config_row("cfg-1", &["t-2", "t-3"])]),
    );
    env.route(Method::Post, CONFIG_UPDATE, 200, json!("cfg-1"));
    let applied = run_apply(
        &env,
        &configs(),
        active_project(&["t-2", "t-3"]),
        State::new(),
    )
    .await;
    let item = result(&applied, "homepagePersonalizations.cfg-1");
    assert_eq!(item.outcome, Outcome::Updated);
    assert_eq!(item.written, ["thumbnails"]);
    assert!(item.unconfirmed.is_empty(), "{:?}", item.unconfirmed);
    assert!(item.skipped.is_empty(), "{:?}", item.skipped);
    assert!(item.error.is_none(), "{:?}", item.error);
    assert_eq!(
        applied
            .state
            .resource("homepagePersonalizations.cfg-1")
            .unwrap()
            .id,
        "cfg-1"
    );
    env.assert_writes(&[(
        Method::Post,
        "/universes/100/personalization/update",
        json!({"id": "cfg-1", "homepageThumbnailIds": ["t-2", "t-3"]}),
    )]);
    // The plan reads the list, and the confirmation reads it again, for the active status.
    let reads = env.gets(CONFIGS);
    assert_eq!(reads.len(), 2);
    for read in reads {
        assert!(read.url.ends_with("?status=Active"), "{}", read.url);
    }
}

#[tokio::test]
async fn the_order_of_the_thumbnails_is_part_of_their_value() {
    let env = Env::new("configs-order");
    env.route(
        Method::Get,
        CONFIGS,
        200,
        config_page(vec![config_row("cfg-1", &["t-1", "t-2"])]),
    );
    // The same thumbnails in another order are a change, and none in the project is unmanaged.
    let planned = run_plan(
        &env,
        &configs(),
        active_project(&["t-2", "t-1"]),
        &State::new(),
    )
    .await;
    let item = resource(&planned, "homepagePersonalizations.cfg-1");
    assert_eq!(item.action, Action::Update);
    assert_eq!(
        changes(item),
        [(
            "thumbnails",
            Some(&json!(["t-1", "t-2"])),
            &json!(["t-2", "t-1"])
        )]
    );
    let same = run_plan(
        &env,
        &configs(),
        active_project(&["t-1", "t-2"]),
        &State::new(),
    )
    .await;
    assert!(!same.has_changes(), "{:?}", same.resources);
    let unmanaged = run_plan(
        &env,
        &configs(),
        json!({"homepagePersonalizations": {"cfg-1": {}}}),
        &State::new(),
    )
    .await;
    assert!(!unmanaged.has_changes(), "{:?}", unmanaged.resources);
    env.assert_no_writes();
}

#[tokio::test]
async fn up_to_five_thumbnails_and_none_are_sent_as_they_are() {
    for (shown, expected) in [
        (
            vec!["a", "b", "c", "d", "e"],
            json!(["a", "b", "c", "d", "e"]),
        ),
        (vec![], json!([])),
    ] {
        let env = Env::new("configs-five");
        env.get_then(
            CONFIGS,
            config_page(vec![config_row("cfg-1", &["old"])]),
            config_page(vec![config_row("cfg-1", &shown)]),
        );
        env.route(Method::Post, CONFIG_UPDATE, 200, json!("cfg-1"));
        let applied = run_apply(&env, &configs(), active_project(&shown), State::new()).await;
        let item = result(&applied, "homepagePersonalizations.cfg-1");
        assert_eq!(item.outcome, Outcome::Updated, "{shown:?}");
        assert!(item.unconfirmed.is_empty(), "{:?}", item.unconfirmed);
        env.assert_writes(&[(
            Method::Post,
            "/personalization/update",
            json!({"id": "cfg-1", "homepageThumbnailIds": expected}),
        )]);
    }
}

#[tokio::test]
async fn a_configuration_with_the_thumbnails_the_project_lists_has_nothing_to_do() {
    let env = Env::new("configs-clean");
    env.route(
        Method::Get,
        CONFIGS,
        200,
        config_page(vec![config_row("cfg-1", &["t-1", "t-2"])]),
    );
    let planned = run_plan(
        &env,
        &configs(),
        active_project(&["t-1", "t-2"]),
        &State::new(),
    )
    .await;
    assert!(!planned.has_changes());
    assert_eq!(
        resource(&planned, "homepagePersonalizations.cfg-1").action,
        Action::None
    );
    let applied = run_apply(
        &env,
        &configs(),
        active_project(&["t-1", "t-2"]),
        State::new(),
    )
    .await;
    assert_eq!(
        result(&applied, "homepagePersonalizations.cfg-1").outcome,
        Outcome::Unchanged
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn a_configuration_that_is_not_the_active_one_is_not_an_item_and_nothing_is_sent() {
    let env = Env::new("configs-inactive");
    // Only the active configuration is listed, so a configuration that stopped being active is
    // not there, and a create would deactivate whatever is.
    env.route(
        Method::Get,
        CONFIGS,
        200,
        config_page(vec![config_row("cfg-2", &["t-1"])]),
    );
    env.route(Method::Post, CONFIG_UPDATE, 200, json!("cfg-1"));
    let project = active_project(&["t-1"]);
    let planned = run_plan(&env, &configs(), project.clone(), &State::new()).await;
    let item = resource(&planned, "homepagePersonalizations.cfg-1");
    assert_eq!(item.action, Action::None);
    assert_eq!(item.id, None);
    assert_eq!(item.skipped.len(), 1);
    assert_eq!(item.skipped[0].name, "(create)");
    assert_eq!(
        item.skipped[0].reason,
        "cfg-1 does not exist on Roblox, and rollout cannot create a homepagePersonalization"
    );
    assert!(!planned.has_changes());
    let applied = run_apply(&env, &configs(), project, State::new()).await;
    let item = result(&applied, "homepagePersonalizations.cfg-1");
    assert_eq!(item.outcome, Outcome::Unchanged);
    assert_eq!(item.skipped.len(), 1);
    assert!(
        applied
            .state
            .resource("homepagePersonalizations.cfg-1")
            .is_none()
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn an_update_roblox_refuses_fails_the_resource_and_records_nothing() {
    let env = Env::new("configs-refused");
    env.route(
        Method::Get,
        CONFIGS,
        200,
        config_page(vec![config_row("cfg-1", &["t-1"])]),
    );
    // The document lists a 404 for the update, with no body.
    env.transport
        .route_json(Method::Post, CONFIG_UPDATE, 404, json!(null));
    let applied = run_apply(&env, &configs(), active_project(&["t-2"]), State::new()).await;
    let item = result(&applied, "homepagePersonalizations.cfg-1");
    assert_eq!(item.outcome, Outcome::Failed);
    assert!(item.written.is_empty(), "{:?}", item.written);
    let error = item.error.as_deref().unwrap();
    assert!(error.contains("404"), "{error}");
    // An update that fails records nothing: rollout never comes to own, and later remove, an item
    // it did not manage to change.
    assert!(
        applied
            .state
            .resource("homepagePersonalizations.cfg-1")
            .is_none()
    );
    env.assert_writes(&[(
        Method::Post,
        "/personalization/update",
        json!({"id": "cfg-1", "homepageThumbnailIds": ["t-2"]}),
    )]);
}

#[tokio::test]
async fn a_configuration_removed_from_the_project_is_forgotten_and_nothing_is_sent() {
    let env = Env::new("configs-remove");
    env.route(
        Method::Get,
        CONFIGS,
        200,
        config_page(vec![config_row("cfg-1", &["t-1"])]),
    );
    let state = bound(&[("homepagePersonalizations.cfg-1", "cfg-1")]);
    let planned = run_plan(&env, &configs(), json!({}), &state).await;
    assert_eq!(
        resource(&planned, "homepagePersonalizations.cfg-1").action,
        Action::Remove
    );
    let applied = run_apply(&env, &configs(), json!({}), state).await;
    assert_eq!(
        result(&applied, "homepagePersonalizations.cfg-1").outcome,
        Outcome::Removed
    );
    assert!(
        applied
            .state
            .resource("homepagePersonalizations.cfg-1")
            .is_none()
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn the_homepage_kinds_send_only_the_key_and_no_cookie() {
    let env = Env::key_only("configs-key-only");
    env.get_then(
        CONFIGS,
        config_page(vec![config_row("cfg-1", &["t-1"])]),
        config_page(vec![config_row("cfg-1", &["t-2"])]),
    );
    env.route(
        Method::Get,
        THUMBNAILS,
        200,
        thumbnail_page(vec![thumbnail_row("t-1", 1_111, "Approved")], None),
    );
    env.route(Method::Post, CONFIG_UPDATE, 200, json!("cfg-1"));
    let project = json!({
        "homepageThumbnails": {"t-1": {}},
        "homepagePersonalizations": {"cfg-1": {"thumbnails": ["t-2"]}}
    });
    let applied = run_apply(&env, &everything(), project, State::new()).await;
    assert_eq!(
        result(&applied, "homepagePersonalizations.cfg-1").outcome,
        Outcome::Updated
    );
    let requests = env.transport.requests();
    assert!(requests.len() >= 4, "{requests:?}");
    for request in &requests {
        assert_eq!(header(request, "x-api-key"), Some(KEY), "{}", request.url);
        assert_eq!(header(request, "cookie"), None, "{}", request.url);
        assert!(!format!("{request:?}").contains(COOKIE), "{}", request.url);
    }
    env.assert_writes(&[(
        Method::Post,
        "/personalization/update",
        json!({"id": "cfg-1", "homepageThumbnailIds": ["t-2"]}),
    )]);
}

// ------------------------------------------------------------ Creator Store products

fn plugin_project() -> Value {
    json!({"creatorStoreProducts": {"plugin": {
        "published": true,
        "basePrice": {
            "currencyCode": "USD",
            "quantity": {"significand": 4_990_000_000u64, "exponent": -9}
        }
    }}})
}

fn plugin_state() -> State {
    bound(&[("creatorStoreProducts.plugin", "4242")])
}

#[tokio::test]
async fn a_bound_product_is_read_by_its_id_and_published_and_priced_in_one_patch() {
    let env = Env::new("product-plan");
    // Not yet on sale: unpublished, and free by the document's own example.
    env.route(Method::Get, PRODUCT, 200, product_body(false, 0, 0));
    let planned = run_plan(&env, &products(), plugin_project(), &plugin_state()).await;
    let item = resource(&planned, "creatorStoreProducts.plugin");
    assert_eq!(item.action, Action::Update);
    assert_eq!(item.id.as_deref(), Some("4242"));
    // The currency is already USD, so it is not a change, and it travels with the others. What a
    // change sends along is what is not a change itself: the other two parts of the price are
    // changes, and are in the call as such.
    assert_eq!(
        changes(item),
        [
            ("published", Some(&json!(false)), &json!(true)),
            (
                "basePrice.quantity.significand",
                Some(&json!(0)),
                &json!(4_990_000_000u64)
            ),
            ("basePrice.quantity.exponent", Some(&json!(0)), &json!(-9)),
        ]
    );
    assert!(item.skipped.is_empty(), "{:?}", item.skipped);
    assert_eq!(
        item.sent_with
            .iter()
            .map(|(index, along)| {
                (
                    *index,
                    along.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>(),
        [
            (1, vec!["basePrice.currencyCode"]),
            (2, vec!["basePrice.currencyCode"]),
        ]
    );
    assert!(
        item.sent_with
            .iter()
            .all(|(_, along)| along.iter().all(|s| s.from == crate::Origin::Project))
    );
    // One read, by the ID in the path, and nothing else.
    let requests = env.transport.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0].method, Method::Get);
    assert!(
        requests[0]
            .url
            .ends_with("/cloud/v2/creator-store-products/4242"),
        "{}",
        requests[0].url
    );
    env.assert_no_writes();

    let env = Env::new("product-apply");
    env.get_then(
        PRODUCT,
        product_body(false, 0, 0),
        product_body(true, 4_990_000_000, -9),
    );
    env.route(
        Method::Patch,
        PRODUCT,
        200,
        product_body(true, 4_990_000_000, -9),
    );
    let applied = run_apply(&env, &products(), plugin_project(), plugin_state()).await;
    let item = result(&applied, "creatorStoreProducts.plugin");
    assert_eq!(item.outcome, Outcome::Updated);
    assert_eq!(
        item.written,
        [
            "published",
            "basePrice.currencyCode",
            "basePrice.quantity.significand",
            "basePrice.quantity.exponent"
        ]
    );
    assert!(item.unconfirmed.is_empty(), "{:?}", item.unconfirmed);
    assert!(item.skipped.is_empty(), "{:?}", item.skipped);
    assert!(item.error.is_none(), "{:?}", item.error);
    assert_eq!(
        applied
            .state
            .resource("creatorStoreProducts.plugin")
            .unwrap()
            .id,
        "4242"
    );
    // One call, with the mask naming each field once, the price as one nested field, and every
    // number an integer.
    env.assert_writes(&[(
        Method::Patch,
        "/cloud/v2/creator-store-products/4242?updateMask=published%2CbasePrice",
        json!({
            "published": true,
            "basePrice": {
                "currencyCode": "USD",
                "quantity": {"significand": 4_990_000_000u64, "exponent": -9}
            }
        }),
    )]);
    let patch = &env.writes()[0];
    let price = &body_of(patch)["basePrice"]["quantity"];
    assert!(price["significand"].is_u64() && price["exponent"].is_i64());
    // The plan reads, and the confirmation reads again; both name the product.
    assert_eq!(env.gets(PRODUCT).len(), 2);
}

#[tokio::test]
async fn publishing_alone_names_only_the_flag_and_leaves_the_price_unsent() {
    let env = Env::new("product-publish");
    env.get_then(
        PRODUCT,
        product_body(false, 4_990_000_000, -9),
        product_body(true, 4_990_000_000, -9),
    );
    env.route(
        Method::Patch,
        PRODUCT,
        200,
        product_body(true, 4_990_000_000, -9),
    );
    let project = json!({"creatorStoreProducts": {"plugin": {"published": true}}});
    let applied = run_apply(&env, &products(), project, plugin_state()).await;
    let item = result(&applied, "creatorStoreProducts.plugin");
    assert_eq!(item.outcome, Outcome::Updated);
    assert_eq!(item.written, ["published"]);
    env.assert_writes(&[(
        Method::Patch,
        "/cloud/v2/creator-store-products/4242?updateMask=published",
        json!({"published": true}),
    )]);
}

#[tokio::test]
async fn one_part_of_the_price_changing_sends_all_three_from_the_project() {
    let env = Env::new("product-price");
    // Priced $4.99 and published; the project moves the price to $5.99 and the exponent is the
    // same, so the whole price still goes.
    env.get_then(
        PRODUCT,
        product_body(true, 4_990_000_000, -9),
        product_body(true, 5_990_000_000, -9),
    );
    env.route(
        Method::Patch,
        PRODUCT,
        200,
        product_body(true, 5_990_000_000, -9),
    );
    let project = json!({"creatorStoreProducts": {"plugin": {
        "basePrice": {
            "currencyCode": "USD",
            "quantity": {"significand": 5_990_000_000u64, "exponent": -9}
        }
    }}});
    let applied = run_apply(&env, &products(), project, plugin_state()).await;
    let item = result(&applied, "creatorStoreProducts.plugin");
    assert_eq!(item.outcome, Outcome::Updated);
    // The report names every property the call carried, the unchanged ones too.
    assert_eq!(
        item.written,
        [
            "basePrice.currencyCode",
            "basePrice.quantity.significand",
            "basePrice.quantity.exponent"
        ]
    );
    assert!(item.unconfirmed.is_empty(), "{:?}", item.unconfirmed);
    env.assert_writes(&[(
        Method::Patch,
        "/cloud/v2/creator-store-products/4242?updateMask=basePrice",
        json!({"basePrice": {
            "currencyCode": "USD",
            "quantity": {"significand": 5_990_000_000u64, "exponent": -9}
        }}),
    )]);
}

#[tokio::test]
async fn a_part_of_the_price_alone_is_skipped_with_the_reason_and_nothing_is_sent() {
    let env = Env::new("product-part");
    env.route(
        Method::Get,
        PRODUCT,
        200,
        product_body(true, 4_990_000_000, -9),
    );
    env.route(
        Method::Patch,
        PRODUCT,
        200,
        product_body(true, 5_990_000_000, -9),
    );
    let project = json!({"creatorStoreProducts": {"plugin": {
        "basePrice": {"quantity": {"significand": 5_990_000_000u64}}
    }}});
    let planned = run_plan(&env, &products(), project.clone(), &plugin_state()).await;
    let item = resource(&planned, "creatorStoreProducts.plugin");
    assert_eq!(item.action, Action::None);
    assert!(item.changes.is_empty(), "{:?}", item.changes);
    assert_eq!(item.skipped.len(), 1, "{:?}", item.skipped);
    assert_eq!(item.skipped[0].name, "basePrice.quantity.significand");
    assert_eq!(
        item.skipped[0].reason,
        "set `basePrice.currencyCode` in the project too: the two are written together, and writing this alone could clear it"
    );
    assert!(!planned.has_changes());
    let applied = run_apply(&env, &products(), project, plugin_state()).await;
    assert_ne!(
        result(&applied, "creatorStoreProducts.plugin").outcome,
        Outcome::Updated
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn a_product_with_the_values_the_project_sets_has_nothing_to_do() {
    let env = Env::new("product-clean");
    env.route(
        Method::Get,
        PRODUCT,
        200,
        product_body(true, 4_990_000_000, -9),
    );
    let planned = run_plan(&env, &products(), plugin_project(), &plugin_state()).await;
    assert!(!planned.has_changes());
    assert_eq!(
        resource(&planned, "creatorStoreProducts.plugin").action,
        Action::None
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn a_product_in_the_project_and_not_bound_cannot_be_created_and_nothing_is_sent() {
    let env = Env::new("product-unbound");
    let planned = run_plan(&env, &products(), plugin_project(), &State::new()).await;
    let item = resource(&planned, "creatorStoreProducts.plugin");
    // An unbound label of a kind with no `create` is a skip, not a create. The kind has no list,
    // so the reason points at `state bind`.
    assert_eq!(item.action, Action::None);
    assert_eq!(item.id, None);
    assert!(item.changes.is_empty());
    assert!(!planned.has_changes());
    assert_eq!(item.skipped.len(), 1);
    assert_eq!(item.skipped[0].name, "(create)");
    assert_eq!(
        item.skipped[0].reason,
        "rollout cannot create a creatorStoreProduct: adopt an existing one with rollout state bind creatorStoreProducts.plugin <id>"
    );
    assert!(env.transport.requests().is_empty());

    let applied = run_apply(&env, &products(), plugin_project(), State::new()).await;
    let item = result(&applied, "creatorStoreProducts.plugin");
    assert_eq!(item.outcome, Outcome::Unchanged);
    assert_eq!(item.skipped.len(), 1);
    assert_eq!(item.skipped[0].name, "(create)");
    assert_eq!(
        item.skipped[0].reason,
        "rollout cannot create a creatorStoreProduct: adopt an existing one with rollout state bind creatorStoreProducts.plugin <id>"
    );
    assert!(
        applied
            .state
            .resource("creatorStoreProducts.plugin")
            .is_none()
    );
    assert!(env.transport.requests().is_empty());
}

#[tokio::test]
async fn removing_a_product_from_the_project_unpublishes_it_and_drops_the_binding() {
    let env = Env::new("product-remove");
    // Roblox shows it unpublished once the call has been made.
    env.route(
        Method::Get,
        PRODUCT,
        200,
        product_body(false, 4_990_000_000, -9),
    );
    env.route(
        Method::Patch,
        PRODUCT,
        200,
        product_body(false, 4_990_000_000, -9),
    );
    let planned = run_plan(&env, &products(), json!({}), &plugin_state()).await;
    assert_eq!(
        resource(&planned, "creatorStoreProducts.plugin").action,
        Action::Remove
    );
    let applied = run_apply(&env, &products(), json!({}), plugin_state()).await;
    assert_eq!(
        result(&applied, "creatorStoreProducts.plugin").outcome,
        Outcome::Removed
    );
    assert!(
        applied
            .state
            .resource("creatorStoreProducts.plugin")
            .is_none()
    );
    env.assert_writes(&[(
        Method::Patch,
        "/cloud/v2/creator-store-products/4242?updateMask=published",
        json!({"published": false}),
    )]);
}

#[tokio::test]
async fn a_removal_the_read_does_not_confirm_keeps_the_binding_so_the_next_plan_offers_it_again() {
    let env = Env::new("product-remove-unconfirmed");
    // Roblox still shows it published after the call.
    env.route(
        Method::Get,
        PRODUCT,
        200,
        product_body(true, 4_990_000_000, -9),
    );
    env.route(
        Method::Patch,
        PRODUCT,
        200,
        product_body(true, 4_990_000_000, -9),
    );
    let applied = run_apply(&env, &products(), json!({}), plugin_state()).await;
    let item = result(&applied, "creatorStoreProducts.plugin");
    assert_ne!(item.outcome, Outcome::Removed, "{item:?}");
    assert!(
        applied
            .state
            .resource("creatorStoreProducts.plugin")
            .is_some()
    );
    env.assert_writes(&[(
        Method::Patch,
        "/cloud/v2/creator-store-products/4242?updateMask=published",
        json!({"published": false}),
    )]);
}

#[tokio::test]
async fn one_product_is_changed_and_another_taken_out_of_the_project_in_one_apply() {
    let env = Env::new("product-both");
    env.get_then(PRODUCT, product_body(false, 0, 0), product_body(true, 0, 0));
    env.route(Method::Patch, PRODUCT, 200, product_body(true, 0, 0));
    env.route(
        Method::Get,
        OTHER_PRODUCT,
        200,
        product_body(false, 4_990_000_000, -9),
    );
    env.route(
        Method::Patch,
        OTHER_PRODUCT,
        200,
        product_body(false, 4_990_000_000, -9),
    );
    let state = bound(&[
        ("creatorStoreProducts.plugin", "4242"),
        ("creatorStoreProducts.old", "4343"),
    ]);
    let project = json!({"creatorStoreProducts": {"plugin": {"published": true}}});
    let applied = run_apply(&env, &products(), project, state).await;
    assert_eq!(
        result(&applied, "creatorStoreProducts.plugin").outcome,
        Outcome::Updated
    );
    assert_eq!(
        result(&applied, "creatorStoreProducts.old").outcome,
        Outcome::Removed
    );
    assert!(
        applied
            .state
            .resource("creatorStoreProducts.plugin")
            .is_some()
    );
    assert!(applied.state.resource("creatorStoreProducts.old").is_none());
    // Every write, in order, with its body: the change first, then the removal.
    env.assert_writes(&[
        (
            Method::Patch,
            "/cloud/v2/creator-store-products/4242?updateMask=published",
            json!({"published": true}),
        ),
        (
            Method::Patch,
            "/cloud/v2/creator-store-products/4343?updateMask=published",
            json!({"published": false}),
        ),
    ]);
}

#[tokio::test]
async fn import_reads_the_bound_product_and_writes_what_the_project_can_set() {
    let env = Env::new("product-import");
    env.route(
        Method::Get,
        PRODUCT,
        200,
        product_body(true, 4_990_000_000, -9),
    );
    let state = plugin_state();
    let imported = run_import(&env, &products(), &state).await;
    // The asset, whether it can be bought, the seller and the restrictions are Roblox's, so they
    // are not written.
    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({"creatorStoreProducts": {"plugin": {
            "published": true,
            "basePrice": {
                "currencyCode": "USD",
                "quantity": {"significand": 4_990_000_000u64, "exponent": -9}
            }
        }}})
    );
    assert_eq!(
        imported.bindings,
        [Binding {
            address: "creatorStoreProducts.plugin".to_owned(),
            id: "4242".to_owned()
        }]
    );
    // Nothing can be discovered, and the kind says so once.
    let kind_skips: Vec<_> = imported
        .skipped
        .iter()
        .filter(|s| s.property.is_none())
        .collect();
    assert_eq!(kind_skips.len(), 1, "{:?}", imported.skipped);
    assert_eq!(kind_skips[0].address, "creatorStoreProducts");
    assert_eq!(
        kind_skips[0].reason,
        "Roblox cannot list these; rollout knows only the ones in its state. Adopt one with rollout state bind."
    );
    assert_eq!(env.gets(PRODUCT).len(), 1);
    env.assert_no_writes();

    // What import wrote is what a plan finds.
    let second = run_plan(
        &env,
        &products(),
        Value::Object(imported.sections.clone()),
        &state,
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
}

#[tokio::test]
async fn a_product_roblox_will_not_read_plans_nothing_and_sends_nothing() {
    let env = Env::new("product-unreadable");
    // A product that was never distributed is not found.
    env.route(
        Method::Get,
        PRODUCT,
        404,
        json!({"code": 5, "message": "creator store product not found"}),
    );
    env.route(Method::Patch, PRODUCT, 200, product_body(true, 0, 0));
    let planned = run_plan(&env, &products(), plugin_project(), &plugin_state()).await;
    let item = resource(&planned, "creatorStoreProducts.plugin");
    assert_eq!(item.action, Action::None);
    assert!(item.changes.is_empty(), "{:?}", item.changes);
    assert!(!item.skipped.is_empty());
    // Every writable property is skipped with Roblox's own words, and no read-only one is named.
    assert_eq!(
        item.skipped
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        [
            "published",
            "basePrice.currencyCode",
            "basePrice.quantity.significand",
            "basePrice.quantity.exponent"
        ]
    );
    for skipped in &item.skipped {
        assert_eq!(
            skipped.reason, "HTTP 404: creator store product not found",
            "{skipped:?}"
        );
    }
    assert!(!planned.has_changes());
    let applied = run_apply(&env, &products(), plugin_project(), plugin_state()).await;
    assert_ne!(
        result(&applied, "creatorStoreProducts.plugin").outcome,
        Outcome::Updated
    );
    env.assert_no_writes();
}

// ------------------------------------------------------------ credentials and scopes

#[test]
fn none_of_the_new_kinds_needs_a_cookie_and_the_scopes_come_from_the_spec() {
    let spec = Spec::embedded().unwrap();
    let all = everything();
    assert!(cookie_properties(&all, &spec, None).is_empty());
    assert!(cookie_writes(&all, &spec, None).is_empty());

    let reads = operations_used(&all, &spec);
    assert!(reads.iter().all(|read| read.known));
    assert!(
        reads.iter().all(|read| read.auth == AuthNeed::Key),
        "{reads:?}"
    );
    let used: Vec<&str> = reads.iter().map(|read| read.operation.as_str()).collect();
    assert_eq!(
        used,
        [
            "GET apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails",
            "GET apis/thumbnail-personalization-api/v1/universes/{universeId}/personalization",
            "GET apis/cloud/v2/creator-store-products/{creator_store_product_id}",
        ]
    );
    assert_eq!(
        scopes_needed(&reads),
        ["creator-store-product:read", "universe.thumbnail:read"]
    );

    let writes = write_operations_used(&all, &spec);
    assert!(writes.iter().all(|write| write.known));
    assert!(
        writes.iter().all(|write| write.auth == AuthNeed::Key),
        "{writes:?}"
    );
    let used: Vec<&str> = writes
        .iter()
        .map(|write| write.operation.as_str())
        .collect();
    assert_eq!(
        used,
        [
            "POST apis/thumbnail-personalization-api/v1/universes/{universeId}/personalization/update",
            "PATCH apis/cloud/v2/creator-store-products/{creator_store_product_id}",
        ]
    );
    assert_eq!(
        scopes_needed(&writes),
        ["creator-store-product:write", "universe.thumbnail:write"]
    );
}
