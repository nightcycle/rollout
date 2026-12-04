//! Tests for the config revision kind, through the engine, over the built-in definitions, and for the offset
//! paging it needs ("A list that pages by offset" in `docs/13`).
//!
//! A repository's revisions are Roblox's record of what was published: the plan shows the newest of each config
//! state binds and how many there are, and import binds the ones shown without writing any to the project. Nothing
//! writes a revision, so every test checks that no request that changes anything was sent. None of this has been
//! run against Roblox.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can
//! open a connection. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rollout_http::testing::RoutedTransport;
use rollout_http::{HttpRequest, Method};
use rollout_lenient::Warnings;
use rollout_resources::{Definition, Observed};
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, Outcome, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, import, no_parent_bound_reason};
use crate::observed::{Observation, observed_values};
use crate::plan::{Plan, PlanInput, plan};
use crate::reader::{ContextRead, EngineError, ReadContext, list_read};
use crate::testing::{RoutedClient, definition, routed_client};

const REVISIONS: &str = "/repositories/InExperienceConfig/revisions";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-config-revision-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The config and its revisions, in the order the engine is given them.
fn definitions() -> Vec<Definition> {
    vec![definition("config"), definition("configRevision")]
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

    /// A page of `repository`'s revisions, answered to the call that skips `skip` rows (the first page skips none
    /// and says no `Skip`). Routed ahead of the repository's other pages by the query it is asked with.
    fn page(&self, repository: &str, skip: u32, status: u16, body: Value) {
        let at = if skip == 0 {
            format!(
                "/repositories/{repository}/revisions?MaxPageSize=50&SortOrder=SORT_ORDER_DESCENDING"
            )
        } else {
            format!(
                "/repositories/{repository}/revisions?MaxPageSize=50&Skip={skip}&SortOrder=SORT_ORDER_DESCENDING"
            )
        };
        self.transport.route_json(Method::Get, &at, status, body);
    }

    /// Everything of `repository`'s history in one short page.
    fn history(&self, repository: &str, revisions: Vec<Value>) {
        self.page(repository, 0, 200, listing(revisions));
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    fn urls_of_revisions(&self) -> Vec<String> {
        self.requests()
            .into_iter()
            .filter(|r| r.url.contains("/revisions"))
            .map(|r| r.url)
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

/// One revision of a repository as Roblox lists it, every field the document's `RevisionResponse` has, with version
/// `n` made at 10:00 plus `n` minutes.
fn revision(n: u32) -> Value {
    json!({
        "revisionId": format!("revision-{n}"),
        "version": n,
        "time": format!("2026-12-01T10:{:02}:{:02}Z", (n / 60) % 24, n % 60),
        "publishedBy": "42",
        "message": format!("Published {n}"),
        "deploymentResult": "Success",
        "autoRestoreToVersion": -1,
        "changes": {"key": {"before": 1, "after": 2}},
    })
}

/// Revisions `first` to `last`.
fn run_of(first: u32, last: u32) -> Vec<Value> {
    (first..=last).map(revision).collect()
}

fn listing(revisions: Vec<Value>) -> Value {
    json!({ "revisions": revisions })
}

fn bound(configs: &[&str]) -> State {
    let mut state = State::new();
    for repository in configs {
        state.bind(&format!("configs.{repository}"), repository);
    }
    state
}

/// The published read of a config every test gives, so that the plan and import can read the config itself.
fn published(env: &Env, repository: &str) {
    env.transport.route_json(
        Method::Get,
        &format!("/repositories/{repository}"),
        200,
        json!({"entries": {}, "metadata": {"configVersion": 3}}),
    );
}

/// The published read of every config state binds, routed after the history so that the longer path is tried first:
/// a route is a substring of the URL, and the config's URL is the start of its revisions'.
fn published_for(env: &Env, state: &State) {
    for (_, bound) in state
        .resources
        .iter()
        .filter(|(address, _)| address.starts_with("configs."))
    {
        published(env, &bound.id);
    }
}

/// The project with an empty entry for each config state binds (a config left out would be planned for removal).
fn sections(state: &State) -> Map<String, Value> {
    let labels: Map<String, Value> = state
        .resources
        .keys()
        .filter_map(|address| address.strip_prefix("configs."))
        .map(|label| (label.to_owned(), json!({})))
        .collect();
    let mut sections = Map::new();
    sections.insert("configs".to_owned(), Value::Object(labels));
    sections
}

async fn run_plan(env: &Env, state: &State) -> Plan {
    try_plan(env, json!({}), state).await.unwrap()
}

async fn try_plan(env: &Env, project: Value, state: &State) -> Result<Plan, EngineError> {
    published_for(env, state);
    let defs = definitions();
    let mut sections = sections(state);
    for (key, value) in project.as_object().cloned().unwrap() {
        sections.insert(key, value);
    }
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
    for id in state
        .resources
        .iter()
        .filter(|(address, _)| address.starts_with("configs."))
        .map(|(_, bound)| bound.id.clone())
    {
        published(env, &id);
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

/// The addresses of the revisions state binds.
fn kept(state: &State) -> Vec<String> {
    state
        .resources
        .keys()
        .filter(|address| address.starts_with("configRevisions."))
        .cloned()
        .collect()
}

// -------------------------------------------------------------------------------- the plan

#[tokio::test]
async fn the_plan_shows_the_newest_five_of_a_configs_revisions_and_how_many_there_are() {
    let env = Env::new("newest-five");
    // Roblox's order is asked for and not trusted: this one answers the oldest first.
    env.history("InExperienceConfig", run_of(1, 7));
    env.history("LeaderboardsConfig", run_of(1, 2));
    let state = bound(&["InExperienceConfig", "LeaderboardsConfig"]);
    let plan = run_plan(&env, &state).await;

    assert_eq!(plan.observed.len(), 2);
    let first = &plan.observed[0];
    assert_eq!(first.section, "configRevisions");
    assert_eq!(first.kind, "configRevision");
    assert_eq!(
        first.place,
        Some(("repository".to_owned(), "InExperienceConfig".to_owned()))
    );
    assert_eq!(first.total, 7);
    assert_eq!(first.failed, None);
    assert_eq!(first.incomplete, None);
    assert_eq!(
        labels(first),
        [
            "revision7",
            "revision6",
            "revision5",
            "revision4",
            "revision3"
        ]
    );
    // Every one read is kept in the report, for import to tell what it no longer shows.
    assert_eq!(first.items.len(), 7);
    let second = &plan.observed[1];
    assert_eq!(
        second.place,
        Some(("repository".to_owned(), "LeaderboardsConfig".to_owned()))
    );
    assert_eq!(second.total, 2);
    // The first config has the labels `revision1` to `revision7`, so the second's are numbered.
    assert_eq!(labels(second), ["revision22", "revision12"]);
    // The config's own change (none) is all the plan has to say of the configs; the history is no change.
    assert!(
        plan.resources
            .iter()
            .all(|r| r.address.starts_with("configs.") && r.action == crate::plan::Action::None),
        "{:?}",
        plan.resources
    );
    assert!(!plan.has_changes());
    env.assert_no_writes();
}

#[tokio::test]
async fn a_revision_has_the_repository_and_its_revision_id_as_its_id_and_every_value_the_spec_gives()
 {
    let env = Env::new("values");
    env.history("InExperienceConfig", run_of(1, 3));
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    let newest = &seen.shown[0];
    // The ID names the repository and the revision, as pieces: what a restore call would take.
    assert_eq!(newest.id, "InExperienceConfig/revision-3");
    assert_eq!(newest.label, "revision3");
    let expected = [
        ("repository", json!("InExperienceConfig")),
        ("revisionId", json!("revision-3")),
        ("version", json!(3)),
        ("time", json!("2026-12-01T10:00:03Z")),
        ("publishedBy", json!("42")),
        ("message", json!("Published 3")),
        ("deploymentResult", json!("Success")),
        ("autoRestoreToVersion", json!(-1)),
    ];
    for (name, wanted) in expected {
        assert_eq!(
            value(seen, "revision3", name),
            &Observed::Known(wanted),
            "{name}"
        );
    }
    env.assert_no_writes();
}

#[tokio::test]
async fn the_list_is_asked_for_each_config_by_its_own_name_with_the_page_size_and_newest_first() {
    let env = Env::new("parameters");
    env.history("InExperienceConfig", run_of(1, 1));
    env.history("AntiCheatConfig", run_of(1, 1));
    run_plan(&env, &bound(&["InExperienceConfig", "AntiCheatConfig"])).await;
    let urls = env.urls_of_revisions();
    assert_eq!(urls.len(), 2, "{urls:?}");
    for (url, repository) in urls.iter().zip(["AntiCheatConfig", "InExperienceConfig"]) {
        assert!(
            url.ends_with(&format!(
                "/configs/universes/100/repositories/{repository}/revisions?MaxPageSize=50&SortOrder=SORT_ORDER_DESCENDING"
            )),
            "{url}"
        );
    }
    // Only the list of revisions, never a restore.
    assert!(urls.iter().all(|url| !url.contains("restore")));
    env.assert_no_writes();
}

#[tokio::test]
async fn revisions_are_ordered_by_the_instant_not_the_text_and_one_with_no_time_comes_last() {
    let env = Env::new("order");
    let mut no_time = revision(3);
    no_time.as_object_mut().unwrap().remove("time");
    env.history(
        "InExperienceConfig",
        vec![
            // 11:00 at +01:00 is 10:00 UTC, older than 10:30 UTC though it spells a later hour.
            json!({"revisionId": "a", "version": 1, "time": "2026-12-01T11:00:00+01:00", "autoRestoreToVersion": -1}),
            json!({"revisionId": "b", "version": 2, "time": "2026-12-01T10:30:00Z", "autoRestoreToVersion": -1}),
            no_time,
        ],
    );
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    assert_eq!(labels(&plan.observed[0]), ["b", "a", "revision3"]);
    // The one with no time is unknown in its time, and only there; a warning says so.
    assert_eq!(
        value(&plan.observed[0], "revision3", "time"),
        &Observed::Unknown
    );
    assert!(!plan.warnings.is_empty());
}

#[tokio::test]
async fn a_page_that_fails_fails_that_configs_history_and_no_other() {
    let env = Env::new("page-fails");
    let full: Vec<Value> = run_of(1, 50);
    env.page("InExperienceConfig", 50, 500, json!({"message": "boom"}));
    env.page("InExperienceConfig", 0, 200, listing(full));
    env.history("LeaderboardsConfig", run_of(1, 2));
    let state = bound(&["InExperienceConfig", "LeaderboardsConfig"]);
    let plan = run_plan(&env, &state).await;
    assert_eq!(plan.observed.len(), 2);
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
    assert_eq!(plan.observed[1].failed, None);
    assert_eq!(plan.observed[1].total, 2);
    env.assert_no_writes();
}

#[tokio::test]
async fn a_repository_with_nothing_published_says_so_and_the_plan_goes_on() {
    let env = Env::new("not-found");
    env.page(
        "InExperienceConfig",
        0,
        404,
        json!({"message": "Repository not found."}),
    );
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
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
async fn a_config_with_no_revisions_is_none_and_not_a_failure() {
    let env = Env::new("empty");
    // Roblox leaves an empty list out, or answers null.
    env.page("InExperienceConfig", 0, 200, json!({}));
    env.page("LeaderboardsConfig", 0, 200, json!({"revisions": null}));
    let state = bound(&["InExperienceConfig", "LeaderboardsConfig"]);
    let plan = run_plan(&env, &state).await;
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
    env.history(
        "InExperienceConfig",
        vec![
            json!({
                "revisionId": "bad",
                "version": "three",
                "time": "2026-12-01T10:01:00Z",
                "publishedBy": ["42"],
                "message": ["x"],
                "deploymentResult": "Success",
                "autoRestoreToVersion": -1,
            }),
            revision(2),
            // No revision ID: the row has no ID, and is skipped with a warning, as any row without one is.
            json!({"version": 9, "time": "2026-12-01T10:09:00Z"}),
        ],
    );
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    assert_eq!(seen.total, 2);
    assert_eq!(labels(seen), ["bad", "revision2"]);
    for name in ["version", "publishedBy", "message"] {
        assert_eq!(value(seen, "bad", name), &Observed::Unknown, "{name}");
    }
    assert_eq!(
        value(seen, "bad", "deploymentResult"),
        &Observed::Known(json!("Success"))
    );
    assert_eq!(
        value(seen, "bad", "time"),
        &Observed::Known(json!("2026-12-01T10:01:00Z"))
    );
    assert_eq!(
        value(seen, "revision2", "message"),
        &Observed::Known(json!("Published 2"))
    );
    assert!(plan.warnings.len() >= 4, "{:?}", plan.warnings);
    // The row with no ID is never shown as a whole count.
    assert!(seen.incomplete.is_some(), "{seen:?}");
    assert!(seen.lines()[0].contains("at least 2"), "{:?}", seen.lines());
    env.assert_no_writes();
}

#[tokio::test]
async fn a_publisher_message_and_deployment_result_left_out_are_not_set_and_not_unknown() {
    let env = Env::new("left-out");
    env.history(
        "InExperienceConfig",
        vec![json!({
            "revisionId": "x", "version": 1, "time": "2026-12-01T10:01:00Z",
            "publishedBy": null, "message": null, "autoRestoreToVersion": -1
        })],
    );
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    for name in ["publishedBy", "message", "deploymentResult"] {
        assert_eq!(value(seen, "x", name), &Observed::Absent, "{name}");
    }
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
}

#[tokio::test]
async fn a_config_state_does_not_bind_is_not_listed_and_with_none_nothing_is_asked() {
    let env = Env::new("none-bound");
    let plan = run_plan(&env, &State::new()).await;
    assert!(plan.observed.is_empty());
    assert!(env.requests().is_empty());
    // A binding that is not a config is no value either.
    let mut state = State::new();
    state.bind("passes.vip", "555");
    let plan = run_plan(&env, &state).await;
    assert!(plan.observed.is_empty());
    assert!(env.requests().is_empty());
}

#[tokio::test]
async fn a_revision_state_binds_is_neither_planned_for_removal_nor_a_new_label() {
    let env = Env::new("bound-revisions");
    env.history("InExperienceConfig", run_of(1, 2));
    let mut state = bound(&["InExperienceConfig"]);
    state.bind("configRevisions.shipped", "InExperienceConfig/revision-2");
    state.bind("configRevisions.gone", "InExperienceConfig/revision-99");
    let plan = run_plan(&env, &state).await;
    assert!(!plan.has_changes());
    assert_eq!(labels(&plan.observed[0]), ["shipped", "revision1"]);
    env.assert_no_writes();
}

#[tokio::test]
async fn the_project_does_not_name_a_revision_and_a_section_for_them_is_refused_before_anything_is_read()
 {
    let env = Env::new("refused");
    env.history("InExperienceConfig", run_of(1, 2));
    let state = bound(&["InExperienceConfig"]);
    for project in [
        json!({"configRevisions": {"first": {}}}),
        json!({"configRevisions": {"first": {"message": "x"}}}),
    ] {
        let error = try_plan(&env, project, &state)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("configRevisions: "), "{error}");
        assert!(error.contains("never writes it"), "{error}");
        assert!(
            error.contains("remove the section from rollout.yml"),
            "{error}"
        );
    }
    assert!(env.requests().is_empty(), "{:?}", env.requests());
    for project in [json!({}), json!({"configRevisions": {}})] {
        assert!(try_plan(&env, project, &state).await.is_ok());
    }
    env.assert_no_writes();
}

// ------------------------------------------------------------------------------------ apply

#[tokio::test]
async fn apply_does_not_list_revisions_and_sends_nothing_for_them() {
    let env = Env::new("apply");
    let defs = definitions();
    let mut state = bound(&["InExperienceConfig"]);
    state.bind("configRevisions.revision1", "InExperienceConfig/revision-1");
    published_for(&env, &state);
    let sections = sections(&state);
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
            .all(|r| r.address.starts_with("configs.") && r.outcome == Outcome::Unchanged),
        "{:?}",
        report.resources
    );
    assert_eq!(state.resources, before.resources);
    // The revisions are not listed by an apply.
    assert!(env.urls_of_revisions().is_empty());
    env.assert_no_writes();
}

// ----------------------------------------------------------------------- the report

#[tokio::test]
async fn the_report_says_how_many_there_are_and_the_values_that_are_set() {
    let env = Env::new("lines");
    env.history("InExperienceConfig", run_of(1, 7));
    env.history("LeaderboardsConfig", vec![]);
    let state = bound(&["InExperienceConfig", "LeaderboardsConfig"]);
    let plan = run_plan(&env, &state).await;
    let lines = plan.observed[0].lines();
    assert_eq!(
        lines[0],
        "  repository InExperienceConfig: 7 in all, the newest 5 shown"
    );
    assert_eq!(lines.len(), 6);
    // The repository is the place, and the revision ID is in the label, so the line leaves out the repository.
    assert_eq!(
        lines[1],
        "    revision7 (InExperienceConfig/revision-7): revisionId: revision-7, version: 7, time: 2026-12-01T10:00:07Z, publishedBy: 42, message: Published 7, deploymentResult: Success, autoRestoreToVersion: -1"
    );
    assert_eq!(
        plan.observed[1].lines(),
        ["  repository LeaderboardsConfig: none"]
    );
}

#[tokio::test]
async fn the_json_form_has_the_values_and_names_the_ones_that_could_not_be_read() {
    let env = Env::new("json");
    env.history(
        "InExperienceConfig",
        vec![json!({
            "revisionId": "r1", "version": [], "time": "2026-12-01T10:01:00Z", "autoRestoreToVersion": -1
        })],
    );
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let json = plan.to_json();
    let seen = &json["observed"][0];
    assert_eq!(seen["section"], "configRevisions");
    assert_eq!(
        seen["place"],
        json!({"property": "repository", "value": "InExperienceConfig"})
    );
    assert_eq!(seen["total"], 1);
    let item = &seen["shown"][0];
    assert_eq!(item["label"], "r1");
    assert_eq!(item["id"], "InExperienceConfig/r1");
    assert_eq!(item["values"]["time"], "2026-12-01T10:01:00Z");
    assert_eq!(item["values"]["message"], Value::Null);
    assert_eq!(item["unknown"], json!(["version"]));
}

#[test]
fn the_values_are_the_ids_state_binds_under_the_parents_section() {
    let defs = definitions();
    let mut state = bound(&["InExperienceConfig", "AntiCheatConfig"]);
    state.bind("configs.again", "InExperienceConfig");
    state.bind("passes.vip", "555");
    assert_eq!(
        observed_values(&defs, &defs[1], &state),
        Some(vec![
            "AntiCheatConfig".to_owned(),
            "InExperienceConfig".to_owned()
        ])
    );
    assert_eq!(observed_values(&defs, &defs[0], &state), None);
}

// ----------------------------------------------------------------------- long histories

/// `pages` full pages of fifty revisions of `repository`, and a last page of `last` revisions after them (none
/// for `None`: the history then ends at a full page).
fn long_history(env: &Env, repository: &str, pages: u32, last: Option<u32>) {
    for page in 0..pages {
        let first = page * 50 + 1;
        env.page(
            repository,
            page * 50,
            200,
            listing(run_of(first, first + 49)),
        );
    }
    if let Some(last) = last {
        let first = pages * 50 + 1;
        env.page(
            repository,
            pages * 50,
            200,
            listing(run_of(first, first + last - 1)),
        );
    } else {
        env.page(repository, pages * 50, 200, listing(vec![]));
    }
}

#[tokio::test]
async fn a_history_that_ends_in_a_short_page_is_read_in_full_and_counted_whole() {
    let env = Env::new("short-last");
    long_history(&env, "InExperienceConfig", 1, Some(20));
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    assert_eq!(seen.total, 70);
    assert_eq!(seen.incomplete, None);
    assert_eq!(
        seen.lines()[0],
        "  repository InExperienceConfig: 70 in all, the newest 5 shown"
    );
    // Two calls: the page of fifty, and the page of twenty that said it was the last.
    let urls = env.urls_of_revisions();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(!urls[0].contains("Skip"), "{urls:?}");
    assert!(urls[1].contains("MaxPageSize=50&Skip=50&"), "{urls:?}");
    env.assert_no_writes();
}

#[tokio::test]
async fn a_history_that_ends_at_a_full_page_ends_at_the_empty_page_after_it() {
    let env = Env::new("empty-last");
    long_history(&env, "InExperienceConfig", 2, None);
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    assert_eq!(seen.total, 100);
    assert_eq!(seen.incomplete, None);
    let urls = env.urls_of_revisions();
    assert_eq!(urls.len(), 3, "{urls:?}");
    assert!(urls[2].contains("Skip=100"), "{urls:?}");
}

#[tokio::test]
async fn a_history_longer_than_the_bound_reads_three_pages_and_says_at_least() {
    let env = Env::new("bounded");
    // A fourth page exists and is never asked for: no route, so a request for it would be seen as unmatched.
    long_history(&env, "InExperienceConfig", 3, Some(10));
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    assert_eq!(env.urls_of_revisions().len(), 3);
    assert_eq!(seen.total, 150);
    assert!(
        seen.incomplete
            .as_deref()
            .is_some_and(|why| why.contains("only the first 3 pages were read")),
        "{seen:?}"
    );
    let lines = seen.lines();
    assert!(
        lines[0].starts_with("  repository InExperienceConfig: at least 150 in all"),
        "{lines:?}"
    );
    assert!(lines[0].contains("of those read"), "{lines:?}");
    // The newest of what was read are shown: the oldest-first answer here makes them the last of the three pages.
    assert_eq!(labels(seen)[0], "revision150");
    env.assert_no_writes();
}

#[tokio::test]
async fn a_server_that_ignores_the_offset_fails_that_history_and_does_not_loop() {
    let env = Env::new("ignores-skip");
    // Every call is answered with the first page, whatever it skips.
    env.transport
        .route_json(Method::Get, REVISIONS, 200, listing(run_of(1, 50)));
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    assert!(
        seen.failed
            .as_deref()
            .is_some_and(|why| why.contains("brought no row not listed before")),
        "{seen:?}"
    );
    // The second call found it out: no third.
    assert_eq!(env.urls_of_revisions().len(), 2);
}

#[tokio::test]
async fn a_revision_published_between_two_pages_is_listed_once_and_none_is_lost() {
    let env = Env::new("shifted");
    // Newest first. After the first page was read a revision was published, so every row moved down by one: the
    // second page starts with the last row of the first. The two answers together are every revision, once.
    let first: Vec<Value> = (11..=60).rev().map(revision).collect();
    let second: Vec<Value> = (1..=11).rev().map(revision).collect();
    env.page("InExperienceConfig", 50, 200, listing(second));
    env.page("InExperienceConfig", 0, 200, listing(first));
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    assert_eq!(seen.failed, None);
    // 11 to 60 is fifty, and 1 to 11 adds ten new ones: sixty in all, the repeated row counted once.
    assert_eq!(seen.total, 60);
    assert_eq!(seen.incomplete, None);
    assert_eq!(labels(seen)[0], "revision60");
    assert!(
        seen.items
            .iter()
            .filter(|(label, _)| label == "revision11")
            .count()
            == 1
    );
}

// ----------------------------------------------------------------------- import

#[tokio::test]
async fn import_binds_only_the_revisions_shown_and_writes_none_of_them_to_the_project() {
    let env = Env::new("import");
    env.history("InExperienceConfig", run_of(1, 7));
    env.history("LeaderboardsConfig", run_of(1, 2));
    let state = bound(&["InExperienceConfig", "LeaderboardsConfig"]);
    let result = run_import(&env, &state).await;
    assert!(
        result.sections.get("configRevisions").is_none(),
        "{:?}",
        result.sections
    );
    let bindings: Vec<(&str, &str)> = result
        .bindings
        .iter()
        .filter(|b| b.address.starts_with("configRevisions."))
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert_eq!(bindings.len(), 7, "{bindings:?}");
    assert!(bindings.contains(&("configRevisions.revision7", "InExperienceConfig/revision-7")));
    // The two revisions of the first config that are not among the newest five are not bound; the second config's
    // two are, under labels the first's labels leave free (a label is numbered when another has it).
    let ids: Vec<&str> = bindings.iter().map(|(_, id)| *id).collect();
    assert!(!ids.contains(&"InExperienceConfig/revision-1"), "{ids:?}");
    assert!(!ids.contains(&"InExperienceConfig/revision-2"), "{ids:?}");
    assert!(ids.contains(&"LeaderboardsConfig/revision-2"), "{ids:?}");
    assert!(ids.contains(&"LeaderboardsConfig/revision-1"), "{ids:?}");
    assert_eq!(result.observed.len(), 2);
    assert_eq!(result.observed[0].shown.len(), 5);
    assert_eq!(result.observed[0].total, 7);
    env.assert_no_writes();
}

#[tokio::test]
async fn a_second_import_unbinds_a_revision_no_longer_shown_and_those_of_a_config_state_dropped() {
    let env = Env::new("stale");
    env.history("InExperienceConfig", run_of(1, 5));
    env.history("LeaderboardsConfig", run_of(1, 2));
    let mut state = bound(&["InExperienceConfig", "LeaderboardsConfig"]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept(&state).len(), 7);

    // A sixth revision is published: the newest five are 2 to 6, so 1 is let go. The other config is dropped.
    state.unbind("configs.LeaderboardsConfig");
    let env = Env::new("stale-again");
    env.history("InExperienceConfig", run_of(1, 6));
    let second = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &second);
    let kept = kept(&state);
    assert_eq!(kept.len(), 5, "{kept:?}");
    assert!(kept.contains(&"configRevisions.revision6".to_owned()));
    assert!(!kept.contains(&"configRevisions.revision1".to_owned()));
    env.assert_no_writes();
}

#[tokio::test]
async fn an_import_whose_read_of_a_config_was_not_whole_changes_nothing_for_that_config() {
    let env = Env::new("not-whole");
    env.history("InExperienceConfig", run_of(1, 3));
    let mut state = bound(&["InExperienceConfig"]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept(&state).len(), 3);

    // Three full pages: the read stops at the bound, and says it was not whole.
    let env = Env::new("not-whole-again");
    long_history(&env, "InExperienceConfig", 3, Some(5));
    let second = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &second);
    assert_eq!(kept(&state).len(), 3, "{:?}", kept(&state));
    assert!(
        second
            .skipped
            .iter()
            .any(|s| s.address == "configRevisions" && s.reason.contains("was not read in full")),
        "{:?}",
        second.skipped
    );
}

#[tokio::test]
async fn import_keeps_the_label_state_already_gives_a_revision() {
    let env = Env::new("import-label");
    env.history("InExperienceConfig", run_of(1, 2));
    let mut state = bound(&["InExperienceConfig"]);
    state.bind("configRevisions.shipped", "InExperienceConfig/revision-2");
    let result = run_import(&env, &state).await;
    let bound_here: Vec<&str> = result
        .bindings
        .iter()
        .filter(|b| b.address.starts_with("configRevisions."))
        .map(|b| b.address.as_str())
        .collect();
    assert_eq!(
        bound_here,
        ["configRevisions.shipped", "configRevisions.revision1"]
    );
}

#[tokio::test]
async fn revisions_of_two_configs_with_one_revision_id_are_two_items_and_get_two_labels() {
    let env = Env::new("same-id");
    env.history("InExperienceConfig", vec![revision(1)]);
    env.history("LeaderboardsConfig", vec![revision(1)]);
    let state = bound(&["InExperienceConfig", "LeaderboardsConfig"]);
    let result = run_import(&env, &state).await;
    let mut bound_here: Vec<(&str, &str)> = result
        .bindings
        .iter()
        .filter(|b| b.address.starts_with("configRevisions."))
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    bound_here.sort();
    assert_eq!(
        bound_here,
        [
            ("configRevisions.revision1", "InExperienceConfig/revision-1"),
            (
                "configRevisions.revision12",
                "LeaderboardsConfig/revision-1"
            ),
        ]
    );
}

#[tokio::test]
async fn import_with_no_config_bound_says_so_and_asks_nothing() {
    let env = Env::new("import-none");
    let result = run_import(&env, &State::new()).await;
    assert!(result.observed.is_empty());
    let skipped: Vec<_> = result
        .skipped
        .iter()
        .filter(|s| s.address == "configRevisions")
        .collect();
    assert_eq!(skipped.len(), 1);
    assert_eq!(
        skipped[0].reason,
        no_parent_bound_reason("configRevisions", "config")
    );
    assert!(env.urls_of_revisions().is_empty());
}

#[tokio::test]
async fn import_of_a_config_that_cannot_be_listed_binds_nothing_of_it_and_goes_on() {
    let env = Env::new("import-fails");
    env.page(
        "InExperienceConfig",
        0,
        403,
        json!({"message": "Forbidden"}),
    );
    env.history("LeaderboardsConfig", run_of(1, 2));
    let state = bound(&["InExperienceConfig", "LeaderboardsConfig"]);
    let result = run_import(&env, &state).await;
    let ids: Vec<&str> = result
        .bindings
        .iter()
        .filter(|b| b.address.starts_with("configRevisions."))
        .map(|b| b.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "LeaderboardsConfig/revision-2",
            "LeaderboardsConfig/revision-1"
        ]
    );
    assert!(
        result.skipped.iter().any(|s| s
            .reason
            .starts_with("could not be listed for repository InExperienceConfig: ")
            && s.reason.contains("403")),
        "{:?}",
        result.skipped
    );
    env.assert_no_writes();
}

// ----------------------------------------------------------------------- offset paging on its own

/// A list that is not the config's, made up: a list of the revisions with three to a page and no scope, no
/// parent and no report. Nothing of the config revision kind is used.
fn made_up(size: u32) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: note
section: notes
label:
  from: item:/revisionId
list:
  op: GET apis/creator-configs-public-api/v1/configs/universes/{{universeId}}/repositories/{{repository}}/revisions
  params: {{ universeId: $experience.id, repository: InExperienceConfig, MaxPageSize: {size} }}
  items: /revisions
  id: /revisionId
  page: {{ offset: Skip, size: MaxPageSize }}
properties:
  version:
    type: integer
    read: item:/version
    read-only: true
"
    ))
    .unwrap()
}

async fn read_made_up(env: &Env, definition: &Definition) -> Result<Vec<String>, EngineError> {
    let context = ReadContext {
        experience_id: "100",
        parent_id: None,
    };
    let mut warnings = Warnings::new();
    list_read(
        &env.client,
        definition,
        &context,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .map(|read| read.items.into_iter().map(|item| item.id).collect())
}

fn made_up_page(env: &Env, size: u32, skip: u32, rows: Vec<Value>) {
    let at = if skip == 0 {
        format!("{REVISIONS}?MaxPageSize={size}")
    } else {
        format!("{REVISIONS}?MaxPageSize={size}&Skip={skip}")
    };
    env.transport
        .route_json(Method::Get, &at, 200, listing(rows));
}

#[tokio::test]
async fn offset_paging_stops_at_a_page_shorter_than_the_size_asked_for() {
    let env = Env::new("offset-short");
    made_up_page(&env, 3, 6, run_of(7, 7));
    made_up_page(&env, 3, 3, run_of(4, 6));
    made_up_page(&env, 3, 0, run_of(1, 3));
    let ids = read_made_up(&env, &made_up(3)).await.unwrap();
    assert_eq!(
        ids,
        [
            "revision-1",
            "revision-2",
            "revision-3",
            "revision-4",
            "revision-5",
            "revision-6",
            "revision-7"
        ]
    );
    // Three calls, no fourth: the page of one was short.
    assert_eq!(env.requests().len(), 3);
}

#[tokio::test]
async fn offset_paging_stops_at_an_empty_page_when_the_last_full_page_was_the_end() {
    let env = Env::new("offset-empty");
    made_up_page(&env, 3, 6, vec![]);
    made_up_page(&env, 3, 3, run_of(4, 6));
    made_up_page(&env, 3, 0, run_of(1, 3));
    let ids = read_made_up(&env, &made_up(3)).await.unwrap();
    assert_eq!(ids.len(), 6);
    assert_eq!(env.requests().len(), 3);
    // A list that is empty from the first page is one call.
    let env = Env::new("offset-nothing");
    made_up_page(&env, 3, 0, vec![]);
    assert_eq!(read_made_up(&env, &made_up(3)).await.unwrap().len(), 0);
    assert_eq!(env.requests().len(), 1);
}

#[tokio::test]
async fn offset_paging_sends_the_size_every_time_and_the_offset_from_the_second_page() {
    let env = Env::new("offset-params");
    made_up_page(&env, 3, 6, vec![]);
    made_up_page(&env, 3, 3, run_of(4, 6));
    made_up_page(&env, 3, 0, run_of(1, 3));
    read_made_up(&env, &made_up(3)).await.unwrap();
    let queries: Vec<String> = env
        .requests()
        .into_iter()
        .map(|r| {
            r.url
                .split_once('?')
                .map(|(_, q)| q.to_owned())
                .unwrap_or_default()
        })
        .collect();
    assert_eq!(
        queries,
        [
            "MaxPageSize=3",
            "MaxPageSize=3&Skip=3",
            "MaxPageSize=3&Skip=6"
        ]
    );
    assert!(env.requests().iter().all(|r| r.method == Method::Get));
}

#[tokio::test]
async fn offset_paging_counts_the_rows_a_page_gave_not_the_rows_it_kept() {
    // A page that gave more than was asked for (a server that ignores the size) moves the offset by what it gave.
    let env = Env::new("offset-more");
    made_up_page(&env, 3, 5, vec![]);
    made_up_page(&env, 3, 0, run_of(1, 5));
    let ids = read_made_up(&env, &made_up(3)).await.unwrap();
    assert_eq!(ids.len(), 5);
    assert_eq!(env.requests().len(), 2);
}

#[tokio::test]
async fn offset_paging_fails_a_list_that_comes_round_instead_of_looping() {
    let env = Env::new("offset-ignored");
    env.transport
        .route_json(Method::Get, REVISIONS, 200, listing(run_of(1, 3)));
    let error = read_made_up(&env, &made_up(3)).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("brought no row not listed before"),
        "{error}"
    );
    assert!(env.requests().len() <= 2, "{}", env.requests().len());
}

#[tokio::test]
async fn offset_paging_lists_a_row_that_moved_between_two_pages_once() {
    let env = Env::new("offset-shift");
    // Something was added at the front between the calls: the second page begins with the first page's last row.
    made_up_page(&env, 3, 3, run_of(3, 4));
    made_up_page(&env, 3, 0, run_of(1, 3));
    let ids = read_made_up(&env, &made_up(3)).await.unwrap();
    assert_eq!(
        ids,
        ["revision-1", "revision-2", "revision-3", "revision-4"]
    );
}

#[tokio::test]
async fn offset_paging_fails_the_list_when_a_page_fails_and_never_calls_a_short_list_whole() {
    let env = Env::new("offset-fails");
    env.transport.route_json(
        Method::Get,
        &format!("{REVISIONS}?MaxPageSize=3&Skip=3"),
        500,
        json!({"message": "boom"}),
    );
    made_up_page(&env, 3, 0, run_of(1, 3));
    let error = read_made_up(&env, &made_up(3)).await.unwrap_err();
    assert!(error.to_string().contains("500"), "{error}");
}

#[tokio::test]
async fn offset_paging_marks_a_page_with_no_list_field_as_a_gap_and_stops() {
    // Roblox leaves an empty list out: the page ends the list, and proves nothing of what it did not show.
    let env = Env::new("offset-gap");
    env.transport.route_json(
        Method::Get,
        &format!("{REVISIONS}?MaxPageSize=3&Skip=3"),
        200,
        json!({}),
    );
    made_up_page(&env, 3, 0, run_of(1, 3));
    let definition = made_up(3);
    let context = ReadContext {
        experience_id: "100",
        parent_id: None,
    };
    let mut warnings = Warnings::new();
    let read = list_read(
        &env.client,
        &definition,
        &context,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    assert_eq!(read.items.len(), 3);
    assert!(read.gap.is_some());
    assert!(!read.complete);
}
