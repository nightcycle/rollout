//! Tests for the asset upload quota report (`docs/14` section 12), through the engine, over the built-in
//! definitions: `assetQuota`, a kind that is only observed and read on request, whose list is addressed by the user
//! that owns the experience. The owner comes from the universe read (`user: users/123`) through a context value
//! that removes the prefix `users/` (`strip-prefix`, "Context values" in `docs/13`).
//!
//! Nothing writes, so every test checks that no request that changes anything was sent. None of this has been run
//! against Roblox: the answers here are made from the pinned document.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can
//! open a connection. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{HttpRequest, Method};
use rollout_resources::{Definition, Observed};
use rollout_state::State;
use serde_json::{Map, Value, json};

use crate::import::{ImportInput, ImportOptions, ImportResult, import_in_project};
use crate::observed::Observation;
use crate::plan::{Plan, PlanInput, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const UNIVERSE: &str = "/cloud/v2/universes/100";
const QUOTAS: &str = "/cloud/v2/users/123/asset-quotas";
const MEDIA: &str = "/v2/games/100/media";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-a/test-scratch/asset-quota")
        .join(unique);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn definitions() -> Vec<Definition> {
    ["experience", "videoThumbnail", "assetQuota"]
        .iter()
        .map(|kind| definition(kind))
        .collect()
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

    /// The universe, as the Cloud API answers for the owner it has.
    fn universe(&self, body: Value) {
        self.transport.route_json(Method::Get, UNIVERSE, 200, body);
    }

    fn owned_by_user(&self) {
        self.universe(json!({"path": "universes/100", "user": "users/123"}));
    }

    fn media(&self) {
        self.transport
            .route_json(Method::Get, MEDIA, 200, json!({"data": [video(1)]}));
    }

    /// Two pages of quotas: the second is asked for with the first one's token, so its route comes first. The items
    /// are made as Roblox made them live: no `path`, and `usage` and `usageResetTime` only where something is used.
    fn two_pages(&self) {
        self.transport.route_json(
            Method::Get,
            "pageToken=next2",
            200,
            json!({"assetQuotas": [live("AUDIO", "RATE_LIMIT_UPLOAD", "100", "MONTH")]}),
        );
        self.transport.route_json(
            Method::Get,
            QUOTAS,
            200,
            json!({
                "assetQuotas": [
                    used("IMAGE", "RATE_LIMIT_UPLOAD", "7"),
                    live("MESH", "RATE_LIMIT_UPLOAD", "100", "MONTH"),
                ],
                "nextPageToken": "next2",
            }),
        );
    }

    /// The answer the sandbox owner's quotas gave on 2026-12-06: six items, one page, no `nextPageToken`.
    fn live_answer(&self) {
        let items: Vec<Value> = LIVE.iter().map(|(a, q, c, p)| live(a, q, c, p)).collect();
        self.transport
            .route_json(Method::Get, QUOTAS, 200, json!({ "assetQuotas": items }));
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    fn urls(&self) -> Vec<String> {
        self.requests().into_iter().map(|r| r.url).collect()
    }

    fn asked_for(&self, part: &str) -> Vec<String> {
        self.urls()
            .into_iter()
            .filter(|u| u.contains(part))
            .collect()
    }

    /// Nothing was sent that changes anything.
    fn assert_only_reads(&self) {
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
    }

    /// Nothing was sent that changes anything, and no request fell outside the routes.
    fn assert_no_writes(&self) {
        self.assert_only_reads();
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

/// The six quotas the sandbox owner's list gave live: asset type, quota type, capacity and period.
const LIVE: [(&str, &str, &str, &str); 6] = [
    ("AUDIO", "RATE_LIMIT_UPLOAD", "100", "MONTH"),
    ("VIDEO", "RATE_LIMIT_UPLOAD", "20", "DAY"),
    (
        "DECAL",
        "RATE_LIMIT_CREATOR_STORE_DISTRIBUTE",
        "10",
        "MONTH",
    ),
    (
        "MESH_PART",
        "RATE_LIMIT_CREATOR_STORE_DISTRIBUTE",
        "10",
        "MONTH",
    ),
    (
        "MODEL",
        "RATE_LIMIT_CREATOR_STORE_DISTRIBUTE",
        "10",
        "MONTH",
    ),
    (
        "PLUGIN",
        "RATE_LIMIT_CREATOR_STORE_DISTRIBUTE",
        "2",
        "MONTH",
    ),
];

/// A quota as Roblox sent it live: four fields. No `path`, and no `usage` or `usageResetTime`, which it leaves out
/// where nothing is used.
fn live(asset_type: &str, quota_type: &str, capacity: &str, period: &str) -> Value {
    json!({
        "quotaType": quota_type,
        "assetType": asset_type,
        "capacity": capacity,
        "period": period,
    })
}

/// A quota that has something used, so it carries `usage` and `usageResetTime` as well (the document's other fields).
fn used(asset_type: &str, quota_type: &str, usage: &str) -> Value {
    let mut item = live(asset_type, quota_type, "100", "MONTH");
    item["usage"] = json!(usage);
    item["usageResetTime"] = json!("2026-12-31T00:00:00Z");
    item
}

fn video(n: u64) -> Value {
    json!({
        "assetType": "YouTubeVideo",
        "videoHash": format!("hash{n}"),
        "videoTitle": format!("Trailer {n}"),
        "approved": true,
        "altText": format!("video {n}"),
        "videoId": format!("vid{n}"),
    })
}

/// The sections of a project that asks for reports (`observe`), as `Project::resolved_sections` gives them.
fn asking(names: &[&str]) -> Map<String, Value> {
    let mut sections = Map::new();
    sections.insert("observe".to_owned(), json!(names));
    sections
}

async fn run_plan(env: &Env, state: &State, names: &[&str]) -> Plan {
    let defs = definitions();
    let sections = asking(names);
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
    .unwrap()
}

async fn run_import(env: &Env, state: &State, names: &[&str]) -> ImportResult {
    let defs = definitions();
    import_in_project(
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
        &asking(names),
    )
    .await
    .unwrap()
}

fn of<'a>(observed: &'a [Observation], section: &str) -> &'a Observation {
    observed.iter().find(|o| o.section == section).unwrap()
}

fn value<'a>(observation: &'a Observation, index: usize, name: &str) -> &'a Observed {
    &observation.shown[index]
        .values
        .iter()
        .find(|(n, _)| n == name)
        .unwrap()
        .1
}

fn known(v: Value) -> Observed {
    Observed::Known(v)
}

// ------------------------------------------------------------------------- a user-owned experience

#[tokio::test]
async fn a_user_owned_experience_lists_its_owners_quotas_over_two_pages() {
    let env = Env::new("two-pages");
    env.owned_by_user();
    env.two_pages();
    let plan = run_plan(&env, &State::new(), &["assetQuotas"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    assert_eq!(quotas.kind, "assetQuota");
    assert_eq!(quotas.failed, None);
    assert_eq!(quotas.incomplete, None, "{quotas:?}");
    assert_eq!(quotas.total, 3);
    assert_eq!(quotas.lines()[0], "  assetQuotas: 3 in all");
    let ids: Vec<&str> = quotas.shown.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "IMAGE/RATE_LIMIT_UPLOAD/MONTH",
            "MESH/RATE_LIMIT_UPLOAD/MONTH",
            "AUDIO/RATE_LIMIT_UPLOAD/MONTH"
        ]
    );
    // The label is made of the asset type and the quota type.
    assert_eq!(quotas.shown[0].label, "imageRateLimitUpload");
    assert_eq!(quotas.shown[2].label, "audioRateLimitUpload");
    for (name, wanted) in [
        ("quotaType", json!("rateLimitUpload")),
        ("assetType", json!("image")),
        ("usage", json!("7")),
        ("capacity", json!("100")),
        ("period", json!("month")),
        ("usageResetTime", json!("2026-12-31T00:00:00Z")),
    ] {
        assert_eq!(value(quotas, 0, name), &known(wanted), "{name}");
    }
    // An item without them has them not set, and says nothing.
    assert_eq!(value(quotas, 1, "usage"), &Observed::Absent);
    assert_eq!(value(quotas, 1, "usageResetTime"), &Observed::Absent);
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    // The user's ID is the owner's path without `users/`, and the list is asked for 100 at a time, then with
    // the token the first page gave.
    let calls = env.asked_for("asset-quotas");
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].contains(QUOTAS) && calls[0].contains("maxPageSize=100"));
    assert!(!calls[0].contains("pageToken"), "{}", calls[0]);
    assert!(calls[1].contains("pageToken=next2"), "{}", calls[1]);
    // The universe is read once, for the owner.
    assert_eq!(env.asked_for(UNIVERSE).len(), 1);
    env.assert_no_writes();
}

#[tokio::test]
async fn a_group_owned_experience_gives_its_reason_and_the_rest_of_the_plan_still_runs() {
    let env = Env::new("group");
    env.universe(json!({"path": "universes/100", "group": "groups/9"}));
    env.media();
    let plan = run_plan(&env, &State::new(), &["assetQuotas", "videoThumbnails"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    assert_eq!(quotas.total, 0);
    let why = quotas.failed.as_deref().unwrap();
    assert_eq!(
        why,
        "context value `user` could not be read: the field `/user` is not in the response",
    );
    assert!(quotas.lines()[0].contains("could not be listed"));
    // The quota list is not asked for: there is no user to ask for.
    assert!(env.asked_for("asset-quotas").is_empty());
    // The other report is read as usual.
    let videos = of(&plan.observed, "videoThumbnails");
    assert_eq!(videos.failed, None);
    assert_eq!(videos.total, 1);
    env.assert_no_writes();
}

#[tokio::test]
async fn an_owner_that_does_not_start_with_the_prefix_cannot_be_read_and_the_reason_names_it() {
    let env = Env::new("no-prefix");
    env.universe(json!({"path": "universes/100", "user": "123"}));
    let plan = run_plan(&env, &State::new(), &["assetQuotas"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    let why = quotas.failed.as_deref().unwrap();
    assert!(why.contains("does not start with `users/`"), "{why}");
    assert!(env.asked_for("asset-quotas").is_empty());
    assert!(!plan.warnings.is_empty());
    env.assert_no_writes();
}

#[tokio::test]
async fn a_universe_that_cannot_be_read_takes_the_list_with_it() {
    let env = Env::new("universe-fails");
    env.transport.route_json(
        Method::Get,
        UNIVERSE,
        403,
        json!({"code": "PERMISSION_DENIED", "message": "no"}),
    );
    let plan = run_plan(&env, &State::new(), &["assetQuotas"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    assert!(quotas.failed.is_some(), "{quotas:?}");
    assert!(env.asked_for("asset-quotas").is_empty());
    env.assert_no_writes();
}

#[tokio::test]
async fn a_quota_with_a_field_missing_or_mistyped_makes_only_that_value_unknown() {
    let env = Env::new("lenient");
    env.owned_by_user();
    env.transport.route_json(
        Method::Get,
        QUOTAS,
        200,
        json!({"assetQuotas": [{
            "quotaType": "RATE_LIMIT_UPLOAD",
            "assetType": 5,
            "usage": {"a": 1},
            "capacity": "100",
            "period": "MONTH",
        }]}),
    );
    let plan = run_plan(&env, &State::new(), &["assetQuotas"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    assert_eq!(quotas.failed, None);
    assert_eq!(quotas.total, 1);
    assert_eq!(value(quotas, 0, "capacity"), &known(json!("100")));
    assert_eq!(
        value(quotas, 0, "quotaType"),
        &known(json!("rateLimitUpload"))
    );
    for name in ["assetType", "usage"] {
        assert!(
            matches!(value(quotas, 0, name), Observed::Unknown),
            "{name}: {:?}",
            value(quotas, 0, name)
        );
    }
    // The field Roblox leaves out is not set, which is not a damaged one.
    assert_eq!(value(quotas, 0, "usageResetTime"), &Observed::Absent);
    assert!(!plan.warnings.is_empty());
    env.assert_no_writes();
}

#[tokio::test]
async fn the_live_answer_of_six_quotas_with_no_path_is_read_whole_and_without_a_warning() {
    let env = Env::new("live");
    env.owned_by_user();
    env.live_answer();
    let plan = run_plan(&env, &State::new(), &["assetQuotas"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    assert_eq!(quotas.failed, None);
    assert_eq!(quotas.incomplete, None, "{quotas:?}");
    assert_eq!(quotas.total, 6);
    assert_eq!(quotas.lines()[0], "  assetQuotas: 6 in all");
    let ids: Vec<&str> = quotas.shown.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "AUDIO/RATE_LIMIT_UPLOAD/MONTH",
            "VIDEO/RATE_LIMIT_UPLOAD/DAY",
            "DECAL/RATE_LIMIT_CREATOR_STORE_DISTRIBUTE/MONTH",
            "MESH_PART/RATE_LIMIT_CREATOR_STORE_DISTRIBUTE/MONTH",
            "MODEL/RATE_LIMIT_CREATOR_STORE_DISTRIBUTE/MONTH",
            "PLUGIN/RATE_LIMIT_CREATOR_STORE_DISTRIBUTE/MONTH",
        ]
    );
    let labels: Vec<&str> = quotas.shown.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "audioRateLimitUpload",
            "videoRateLimitUpload",
            "decalRateLimitCreatorStoreDistribute",
            "meshPartRateLimitCreatorStoreDistribute",
            "modelRateLimitCreatorStoreDistribute",
            "pluginRateLimitCreatorStoreDistribute",
        ]
    );
    assert_eq!(value(quotas, 1, "period"), &known(json!("day")));
    assert_eq!(value(quotas, 1, "capacity"), &known(json!("20")));
    // Left out by Roblox where nothing is used: not set, and no warning.
    for index in 0..6 {
        assert_eq!(value(quotas, index, "usage"), &Observed::Absent);
        assert_eq!(value(quotas, index, "usageResetTime"), &Observed::Absent);
    }
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    assert_eq!(env.asked_for("asset-quotas").len(), 1);
    env.assert_no_writes();
}

#[tokio::test]
async fn one_limit_over_two_periods_is_two_quotas_in_the_plan_and_in_import() {
    // A daily and a monthly limit on the same uploads: the period is part of the ID, so both are listed.
    let env = Env::new("two-periods");
    env.owned_by_user();
    env.transport.route_json(
        Method::Get,
        QUOTAS,
        200,
        json!({"assetQuotas": [
            live("IMAGE", "RATE_LIMIT_UPLOAD", "100", "MONTH"),
            live("IMAGE", "RATE_LIMIT_UPLOAD", "5", "DAY"),
        ]}),
    );
    let plan = run_plan(&env, &State::new(), &["assetQuotas"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    assert_eq!(quotas.total, 2);
    assert_eq!(quotas.incomplete, None, "{quotas:?}");
    let ids: Vec<&str> = quotas.shown.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "IMAGE/RATE_LIMIT_UPLOAD/MONTH",
            "IMAGE/RATE_LIMIT_UPLOAD/DAY"
        ]
    );
    // The label is the two types, so the second is numbered, as any label that is taken is.
    let labels: Vec<&str> = quotas.shown.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["imageRateLimitUpload", "imageRateLimitUpload2"]);
    assert_eq!(value(quotas, 0, "capacity"), &known(json!("100")));
    assert_eq!(value(quotas, 0, "period"), &known(json!("month")));
    assert_eq!(value(quotas, 1, "capacity"), &known(json!("5")));
    assert_eq!(value(quotas, 1, "period"), &known(json!("day")));
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    env.assert_no_writes();

    // Import binds the same two, under the same labels.
    let env = Env::new("two-periods-import");
    env.owned_by_user();
    env.transport.route_json(
        Method::Get,
        QUOTAS,
        200,
        json!({"assetQuotas": [
            live("IMAGE", "RATE_LIMIT_UPLOAD", "100", "MONTH"),
            live("IMAGE", "RATE_LIMIT_UPLOAD", "5", "DAY"),
        ]}),
    );
    let result = run_import(&env, &State::new(), &["assetQuotas"]).await;
    let bound: Vec<(&str, &str)> = result
        .bindings
        .iter()
        .filter(|b| b.address.starts_with("assetQuotas."))
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert_eq!(
        bound,
        [
            (
                "assetQuotas.imageRateLimitUpload",
                "IMAGE/RATE_LIMIT_UPLOAD/MONTH"
            ),
            (
                "assetQuotas.imageRateLimitUpload2",
                "IMAGE/RATE_LIMIT_UPLOAD/DAY"
            ),
        ]
    );
    env.assert_only_reads();
}

#[tokio::test]
async fn a_repeated_triple_is_the_row_already_listed_and_the_first_one_is_kept() {
    // The reader's rule for any list: a row with the ID of one already listed is that row again, whatever else it
    // holds (only the list's `where` and `except` fields could tell two rows of one ID apart, and this list has
    // none). The first is kept, the later one is dropped with no warning, and the count does not include it.
    let env = Env::new("repeat");
    env.owned_by_user();
    env.transport.route_json(
        Method::Get,
        QUOTAS,
        200,
        json!({"assetQuotas": [
            live("AUDIO", "RATE_LIMIT_UPLOAD", "100", "MONTH"),
            live("AUDIO", "RATE_LIMIT_UPLOAD", "100", "MONTH"),
            live("IMAGE", "RATE_LIMIT_UPLOAD", "100", "MONTH"),
            live("IMAGE", "RATE_LIMIT_UPLOAD", "5", "MONTH"),
        ]}),
    );
    let plan = run_plan(&env, &State::new(), &["assetQuotas"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    assert_eq!(quotas.total, 2);
    let ids: Vec<&str> = quotas.shown.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "AUDIO/RATE_LIMIT_UPLOAD/MONTH",
            "IMAGE/RATE_LIMIT_UPLOAD/MONTH"
        ]
    );
    assert_eq!(value(quotas, 1, "capacity"), &known(json!("100")));
    assert_eq!(quotas.incomplete, None, "{quotas:?}");
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    env.assert_no_writes();
}

#[tokio::test]
async fn a_damaged_item_is_skipped_with_a_warning_and_the_rest_is_read() {
    let env = Env::new("damaged");
    env.owned_by_user();
    let mut no_asset = live("AUDIO", "RATE_LIMIT_UPLOAD", "100", "MONTH");
    no_asset.as_object_mut().unwrap().remove("assetType");
    let mut no_period = live("PLUGIN", "RATE_LIMIT_UPLOAD", "2", "MONTH");
    no_period.as_object_mut().unwrap().remove("period");
    let mut bad_quota = live("VIDEO", "RATE_LIMIT_UPLOAD", "20", "DAY");
    // A whole number is text for an ID piece, so the mistyped one is an object.
    bad_quota["quotaType"] = json!({"a": 1});
    env.transport.route_json(
        Method::Get,
        QUOTAS,
        200,
        json!({"assetQuotas": [
            live("DECAL", "RATE_LIMIT_UPLOAD", "10", "MONTH"),
            no_asset,
            bad_quota,
            no_period,
            live("MODEL", "RATE_LIMIT_UPLOAD", "10", "MONTH"),
        ]}),
    );
    let plan = run_plan(&env, &State::new(), &["assetQuotas"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    assert_eq!(quotas.failed, None);
    assert_eq!(quotas.total, 2);
    let ids: Vec<&str> = quotas.shown.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "DECAL/RATE_LIMIT_UPLOAD/MONTH",
            "MODEL/RATE_LIMIT_UPLOAD/MONTH"
        ]
    );
    assert!(quotas.incomplete.is_some(), "{quotas:?}");
    assert!(
        quotas.lines()[0].contains("at least 2 in all"),
        "{:?}",
        quotas.lines()
    );
    assert!(!plan.warnings.is_empty());
    env.assert_no_writes();
}

// --------------------------------------------------------------------------------- on request only

#[tokio::test]
async fn a_project_that_does_not_name_the_section_sends_no_request_for_it() {
    for (name, asked) in [("none", Vec::new()), ("other", vec!["videoThumbnails"])] {
        let env = Env::new(&format!("not-asked-{name}"));
        env.owned_by_user();
        env.two_pages();
        env.media();
        let plan = run_plan(&env, &State::new(), &asked).await;
        assert!(
            plan.observed.iter().all(|o| o.section != "assetQuotas"),
            "{name}"
        );
        assert!(env.asked_for("asset-quotas").is_empty(), "{name}");
        // The universe is read for nothing else here either.
        assert!(env.asked_for(UNIVERSE).is_empty(), "{name}");
        env.assert_only_reads();
    }
}

// ------------------------------------------------------------------------------------------ import

#[tokio::test]
async fn import_binds_the_quotas_the_plan_shows_and_writes_none_of_them_to_the_project() {
    let env = Env::new("import");
    env.owned_by_user();
    env.two_pages();
    let result = run_import(&env, &State::new(), &["assetQuotas"]).await;
    assert!(result.sections.get("assetQuotas").is_none());
    let bound: Vec<(&str, &str)> = result
        .bindings
        .iter()
        .filter(|b| b.address.starts_with("assetQuotas."))
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert_eq!(
        bound,
        [
            (
                "assetQuotas.imageRateLimitUpload",
                "IMAGE/RATE_LIMIT_UPLOAD/MONTH"
            ),
            (
                "assetQuotas.meshRateLimitUpload",
                "MESH/RATE_LIMIT_UPLOAD/MONTH"
            ),
            (
                "assetQuotas.audioRateLimitUpload",
                "AUDIO/RATE_LIMIT_UPLOAD/MONTH"
            ),
        ]
    );
    assert_eq!(of(&result.observed, "assetQuotas").total, 3);
    env.assert_only_reads();
}

#[tokio::test]
async fn import_of_a_group_owned_experience_binds_nothing_and_says_why() {
    let env = Env::new("import-group");
    env.universe(json!({"path": "universes/100", "group": "groups/9"}));
    let result = run_import(&env, &State::new(), &["assetQuotas"]).await;
    assert!(
        result
            .bindings
            .iter()
            .all(|b| !b.address.starts_with("assetQuotas.")),
        "{:?}",
        result.bindings
    );
    assert!(result.sections.get("assetQuotas").is_none());
    let quotas = of(&result.observed, "assetQuotas");
    assert!(quotas.failed.is_some(), "{quotas:?}");
    env.assert_only_reads();
}

#[tokio::test]
async fn import_that_does_not_ask_lets_go_of_the_bindings_and_reads_nothing_for_it() {
    let env = Env::new("import-not-asked");
    env.owned_by_user();
    env.two_pages();
    let mut state = State::new();
    state.bind(
        "assetQuotas.audioRateLimitUpload",
        "AUDIO/RATE_LIMIT_UPLOAD/MONTH",
    );
    let result = run_import(&env, &state, &[]).await;
    assert!(
        result
            .unbound
            .contains(&"assetQuotas.audioRateLimitUpload".to_owned()),
        "{:?}",
        result.unbound
    );
    assert!(env.asked_for("asset-quotas").is_empty());
    env.assert_only_reads();
}

// ------------------------------------------------------------------------------------------- doctor

/// `rollout doctor` lists the read scopes of every operation the built-in definitions use, whether or not the
/// project observes a report, so the kind must add no scope that no other kind already needs.
#[test]
fn the_report_adds_no_read_scope_to_the_list_doctor_gives() {
    use crate::doctor::{operations_used, scopes_needed};
    let spec = rbx_web::spec::Spec::embedded().unwrap();
    let all = rollout_resources::builtin().unwrap();
    let without: Vec<Definition> = all
        .iter()
        .filter(|d| d.kind != "assetQuota")
        .cloned()
        .collect();
    assert_eq!(all.len(), without.len() + 1);
    assert_eq!(
        scopes_needed(&operations_used(&all, &spec)),
        scopes_needed(&operations_used(&without, &spec)),
    );
    // On its own, the report needs the scope of the quota list; the universe read it addresses the list with is
    // the one the experience reads, and the spec names no scope for it.
    let own: Vec<Definition> = all.into_iter().filter(|d| d.kind == "assetQuota").collect();
    let uses = operations_used(&own, &spec);
    let operations: Vec<&str> = uses.iter().map(|u| u.operation.as_str()).collect();
    assert_eq!(
        operations,
        [
            "GET apis/cloud/v2/users/{user_id}/asset-quotas",
            "GET apis/cloud/v2/universes/{universeId}"
        ],
        "{uses:?}"
    );
    assert_eq!(scopes_needed(&uses), ["asset:read"], "{uses:?}");
}

fn counted(ordered: bool, incomplete: bool) -> Observation {
    use crate::observed::ObservedItem;
    Observation {
        section: "assetQuotas".to_owned(),
        kind: "assetQuota".to_owned(),
        place: None,
        total: 7,
        shown: (0..2)
            .map(|n| ObservedItem {
                label: format!("q{n}"),
                id: n.to_string(),
                values: Vec::new(),
            })
            .collect(),
        items: Vec::new(),
        failed: None,
        incomplete: incomplete.then(|| "why".to_owned()),
        newest_known: false,
        ordered,
    }
}

#[test]
fn a_kind_with_no_sort_shows_the_first_not_the_newest() {
    // The built-in definition has no `observed.sort`, so the items are in Roblox's order.
    let quota = definition("assetQuota");
    assert!(quota.observed.as_ref().unwrap().sort.is_none());
    assert_eq!(
        counted(false, false).lines()[0],
        "  assetQuotas: 7 in all, the first 2 shown"
    );
    assert_eq!(
        counted(false, true).lines()[0],
        "  assetQuotas: at least 7 in all (why), the first 2 of those read shown"
    );
    // A kind with a `sort` keeps "newest".
    assert_eq!(
        counted(true, false).lines()[0],
        "  assetQuotas: 7 in all, the newest 2 shown"
    );
}

/// The plan's own report for the built-in kind says "first" when it has more than it shows.
#[test]
fn the_built_in_quota_kind_has_no_sort_and_the_version_kind_has_one() {
    assert!(definition("assetVersion").observed.unwrap().sort.is_some());
}
