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

use rollout_http::testing::RoutedTransport;
use rollout_http::{HttpRequest, Method};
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

    /// Two pages of quotas: the second is asked for with the first one's token, so its route comes first.
    fn two_pages(&self) {
        self.transport.route_json(
            Method::Get,
            "pageToken=next2",
            200,
            json!({"assetQuotas": [quota("audio", "RATE_LIMIT_UPLOAD", "AUDIO", "1")]}),
        );
        self.transport.route_json(
            Method::Get,
            QUOTAS,
            200,
            json!({
                "assetQuotas": [
                    quota("image", "RATE_LIMIT_UPLOAD", "IMAGE", "7"),
                    quota("mesh", "RATE_LIMIT_UPLOAD", "MESH", "2"),
                ],
                "nextPageToken": "next2",
            }),
        );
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

/// A quota as the document's `AssetQuota` has it, every field.
fn quota(id: &str, quota_type: &str, asset_type: &str, usage: &str) -> Value {
    json!({
        "path": format!("users/123/asset-quotas/{id}"),
        "quotaType": quota_type,
        "assetType": asset_type,
        "usage": usage,
        "capacity": "100",
        "period": "MONTH",
        "usageResetTime": "2026-12-31T00:00:00Z",
    })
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
            "users/123/asset-quotas/image",
            "users/123/asset-quotas/mesh",
            "users/123/asset-quotas/audio"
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
            "path": "users/123/asset-quotas/odd",
            "quotaType": "RATE_LIMIT_UPLOAD",
            "assetType": 5,
            "usage": {"a": 1},
            "capacity": "100",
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
    for name in ["assetType", "usage", "period", "usageResetTime"] {
        assert!(
            matches!(value(quotas, 0, name), Observed::Unknown),
            "{name}: {:?}",
            value(quotas, 0, name)
        );
    }
    assert!(!plan.warnings.is_empty());
    env.assert_no_writes();
}

#[tokio::test]
async fn a_quota_with_no_path_is_skipped_with_a_warning_and_the_count_says_so() {
    let env = Env::new("no-path");
    env.owned_by_user();
    let mut bare = quota("x", "RATE_LIMIT_UPLOAD", "AUDIO", "1");
    bare.as_object_mut().unwrap().remove("path");
    env.transport.route_json(
        Method::Get,
        QUOTAS,
        200,
        json!({"assetQuotas": [quota("a", "RATE_LIMIT_UPLOAD", "IMAGE", "1"), bare]}),
    );
    let plan = run_plan(&env, &State::new(), &["assetQuotas"]).await;
    let quotas = of(&plan.observed, "assetQuotas");
    assert_eq!(quotas.failed, None);
    assert_eq!(quotas.total, 1);
    assert!(quotas.incomplete.is_some(), "{quotas:?}");
    assert!(!plan.warnings.is_empty());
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
                "users/123/asset-quotas/image"
            ),
            (
                "assetQuotas.meshRateLimitUpload",
                "users/123/asset-quotas/mesh"
            ),
            (
                "assetQuotas.audioRateLimitUpload",
                "users/123/asset-quotas/audio"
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
        "users/123/asset-quotas/audio",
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
    let spec = rollout_spec::Spec::embedded().unwrap();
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
