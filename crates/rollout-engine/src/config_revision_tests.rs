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

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{HttpRequest, Method};
use rbx_web::lenient::Warnings;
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

    /// The page of `repository`'s revisions: the one call the list makes, with the size asked for and nothing else.
    fn page(&self, repository: &str, status: u16, body: Value) {
        let at = format!("/repositories/{repository}/revisions?MaxPageSize=100");
        self.transport.route_json(Method::Get, &at, status, body);
    }

    /// Everything of `repository`'s history in one short page.
    fn history(&self, repository: &str, revisions: Vec<Value>) {
        self.page(repository, 200, listing(revisions));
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
            "inExperienceConfig7",
            "inExperienceConfig6",
            "inExperienceConfig5",
            "inExperienceConfig4",
            "inExperienceConfig3"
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
    // A label is the repository and the version, so the two configs' revisions never share one.
    assert_eq!(
        labels(second),
        ["leaderboardsConfig2", "leaderboardsConfig1"]
    );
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
    assert_eq!(newest.label, "inExperienceConfig3");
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
            value(seen, "inExperienceConfig3", name),
            &Observed::Known(wanted),
            "{name}"
        );
    }
    env.assert_no_writes();
}

#[tokio::test]
async fn the_list_is_asked_for_each_config_by_its_own_name_with_the_page_size_and_nothing_else() {
    let env = Env::new("parameters");
    env.history("InExperienceConfig", run_of(1, 1));
    env.history("AntiCheatConfig", run_of(1, 1));
    run_plan(&env, &bound(&["InExperienceConfig", "AntiCheatConfig"])).await;
    let urls = env.urls_of_revisions();
    assert_eq!(urls.len(), 2, "{urls:?}");
    for (url, repository) in urls.iter().zip(["AntiCheatConfig", "InExperienceConfig"]) {
        assert!(
            url.ends_with(&format!(
                "/configs/universes/100/repositories/{repository}/revisions?MaxPageSize=100"
            )),
            "{url}"
        );
    }
    // One call each, with no `Skip` (it does not page) and no `SortOrder` (it orders only the page).
    assert!(
        urls.iter()
            .all(|url| !url.contains("Skip") && !url.contains("SortOrder"))
    );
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
    assert_eq!(
        labels(&plan.observed[0]),
        [
            "inExperienceConfig2",
            "inExperienceConfig1",
            "inExperienceConfig3"
        ]
    );
    // The one with no time is unknown in its time, and only there; a warning says so.
    assert_eq!(
        value(&plan.observed[0], "inExperienceConfig3", "time"),
        &Observed::Unknown
    );
    assert!(!plan.warnings.is_empty());
}

#[tokio::test]
async fn a_page_that_fails_fails_that_configs_history_and_no_other() {
    let env = Env::new("page-fails");
    env.page("InExperienceConfig", 500, json!({"message": "boom"}));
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
    env.page("InExperienceConfig", 200, json!({}));
    env.page("LeaderboardsConfig", 200, json!({"revisions": null}));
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
    // The label is the repository and the version, and a version that is text is read as text for it, though as a
    // property it is unknown.
    assert_eq!(
        labels(seen),
        ["inExperienceConfigThree", "inExperienceConfig2"]
    );
    for name in ["version", "publishedBy", "message"] {
        assert_eq!(
            value(seen, "inExperienceConfigThree", name),
            &Observed::Unknown,
            "{name}"
        );
    }
    assert_eq!(
        value(seen, "inExperienceConfigThree", "deploymentResult"),
        &Observed::Known(json!("Success"))
    );
    assert_eq!(
        value(seen, "inExperienceConfigThree", "time"),
        &Observed::Known(json!("2026-12-01T10:01:00Z"))
    );
    assert_eq!(
        value(seen, "inExperienceConfig2", "message"),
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
        assert_eq!(
            value(seen, "inExperienceConfig1", name),
            &Observed::Absent,
            "{name}"
        );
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
    assert_eq!(
        labels(&plan.observed[0]),
        ["shipped", "inExperienceConfig1"]
    );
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
    state.bind(
        "configRevisions.inExperienceConfig1",
        "InExperienceConfig/revision-1",
    );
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
        "    inExperienceConfig7 (InExperienceConfig/revision-7): revisionId: revision-7, version: 7, time: 2026-12-01T10:00:07Z, publishedBy: 42, message: Published 7, deploymentResult: Success, autoRestoreToVersion: -1"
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
    assert_eq!(item["label"], "configRevision");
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

#[tokio::test]
async fn a_history_shorter_than_the_page_is_one_call_and_counted_whole() {
    let env = Env::new("short-page");
    env.history("InExperienceConfig", run_of(1, 70));
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    assert_eq!(seen.total, 70);
    assert_eq!(seen.incomplete, None);
    assert_eq!(
        seen.lines()[0],
        "  repository InExperienceConfig: 70 in all, the newest 5 shown"
    );
    // One call: the list has no page after the first (`Skip` does not page).
    let urls = env.urls_of_revisions();
    assert_eq!(urls.len(), 1, "{urls:?}");
    env.assert_no_writes();
}

#[tokio::test]
async fn a_full_page_is_not_a_whole_count_and_says_at_least_and_why() {
    let env = Env::new("full-page");
    env.history("InExperienceConfig", run_of(1, 100));
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    assert_eq!(seen.total, 100);
    assert!(
        seen.incomplete
            .as_deref()
            .is_some_and(|why| why.contains("100") && why.contains("one page")),
        "{seen:?}"
    );
    let lines = seen.lines();
    assert!(
        lines[0].starts_with("  repository InExperienceConfig: at least 100 in all ("),
        "{lines:?}"
    );
    assert!(
        lines[0].ends_with(", the newest 5 of those read shown"),
        "{lines:?}"
    );
    // The one call is all there is: no second page is asked for.
    assert_eq!(env.urls_of_revisions().len(), 1);
    env.assert_no_writes();
}

#[tokio::test]
async fn a_page_with_more_rows_than_asked_for_is_not_whole_either() {
    let env = Env::new("over-full");
    env.history("InExperienceConfig", run_of(1, 120));
    let plan = run_plan(&env, &bound(&["InExperienceConfig"])).await;
    let seen = &plan.observed[0];
    assert_eq!(seen.total, 120);
    assert!(seen.incomplete.is_some(), "{seen:?}");
    assert!(
        seen.lines()[0].contains("at least 120 in all"),
        "{:?}",
        seen.lines()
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
    assert!(bindings.contains(&(
        "configRevisions.inExperienceConfig7",
        "InExperienceConfig/revision-7"
    )));
    // The two revisions of the first config that are not among the newest five are not bound; the second config's
    // two are, under labels of their own repository.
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
    assert!(kept.contains(&"configRevisions.inExperienceConfig6".to_owned()));
    assert!(!kept.contains(&"configRevisions.inExperienceConfig1".to_owned()));
    env.assert_no_writes();
}

/// The version numbers of the revisions state binds, from their labels.
fn kept_versions(state: &State, config: &str) -> Vec<u32> {
    let prefix = format!("configRevisions.{config}");
    let mut versions: Vec<u32> = kept(state)
        .iter()
        .filter_map(|address| address.strip_prefix(&prefix)?.parse().ok())
        .collect();
    versions.sort_unstable();
    versions
}

#[tokio::test]
async fn a_full_page_of_a_config_binds_the_newest_five_and_lets_go_of_the_older_ones() {
    let env = Env::new("not-whole");
    env.history("InExperienceConfig", run_of(1, 3));
    let mut state = bound(&["InExperienceConfig"]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept(&state).len(), 3);

    // A full page, newest first as Roblox answers (docs/09, the probe of 2026-12-04): there may be more than the
    // call can reach, so the count is "at least", but the first rows read are the newest there are, so the
    // five shown are the ones state keeps and the older ones go.
    let env = Env::new("not-whole-again");
    env.page(
        "InExperienceConfig",
        200,
        listing(run_of(1, 100).into_iter().rev().collect()),
    );
    let second = run_import(&env, &state).await;
    assert_eq!(second.observed[0].total, 100);
    assert!(second.observed[0].incomplete.is_some());
    crate::import::apply_to_state(&mut state, &second);
    assert_eq!(
        kept_versions(&state, "inExperienceConfig"),
        [96, 97, 98, 99, 100],
        "{:?}",
        kept(&state)
    );
    // The count still says it is not the whole.
    assert!(
        second.observed[0].lines()[0].contains("at least 100"),
        "{:?}",
        second.observed[0].lines()
    );
}

#[tokio::test]
async fn a_config_at_a_hundred_revisions_and_a_config_state_dropped_leave_state_with_the_newest_five_only()
 {
    let env = Env::new("hundred-dropped");
    env.history("InExperienceConfig", run_of(1, 3));
    env.history("DataStoresConfig", run_of(1, 2));
    let mut state = bound(&["InExperienceConfig", "DataStoresConfig"]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept(&state).len(), 5);

    state.unbind("configs.DataStoresConfig");
    let env = Env::new("hundred-dropped-again");
    env.page(
        "InExperienceConfig",
        200,
        listing(run_of(1, 100).into_iter().rev().collect()),
    );
    let second = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &second);
    assert_eq!(
        kept_versions(&state, "inExperienceConfig"),
        [96, 97, 98, 99, 100]
    );
    assert!(
        kept_versions(&state, "dataStoresConfig").is_empty(),
        "{:?}",
        kept(&state)
    );
    assert_eq!(kept(&state).len(), 5, "{:?}", kept(&state));
}

#[tokio::test]
async fn a_full_page_with_a_row_that_has_no_revision_id_is_not_known_and_changes_nothing() {
    let env = Env::new("not-known");
    env.history("InExperienceConfig", run_of(1, 3));
    let mut state = bound(&["InExperienceConfig"]);
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);

    let mut rows: Vec<Value> = run_of(1, 100).into_iter().rev().collect();
    rows[40] = json!({"version": 41});
    let env = Env::new("not-known-again");
    env.page("InExperienceConfig", 200, listing(rows));
    let second = run_import(&env, &state).await;
    assert!(second.unbound.is_empty(), "{:?}", second.unbound);
    assert!(
        second
            .bindings
            .iter()
            .all(|b| !b.address.starts_with("configRevisions.")),
        "{:?}",
        second.bindings
    );
    crate::import::apply_to_state(&mut state, &second);
    assert_eq!(kept_versions(&state, "inExperienceConfig"), [1, 2, 3]);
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
        [
            "configRevisions.shipped",
            "configRevisions.inExperienceConfig1"
        ]
    );
}

#[tokio::test]
async fn revisions_of_two_configs_with_one_revision_id_are_two_items_with_two_labels_of_their_own()
{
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
            (
                "configRevisions.inExperienceConfig1",
                "InExperienceConfig/revision-1"
            ),
            (
                "configRevisions.leaderboardsConfig1",
                "LeaderboardsConfig/revision-1"
            ),
        ]
    );
}

#[tokio::test]
async fn two_revisions_of_one_config_with_one_version_are_numbered() {
    let env = Env::new("same-version");
    let mut twin = revision(3);
    twin["revisionId"] = json!("twin");
    twin["time"] = json!("2026-12-01T09:00:00Z");
    env.history("InExperienceConfig", vec![revision(3), twin]);
    let result = run_import(&env, &bound(&["InExperienceConfig"])).await;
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
            (
                "configRevisions.inExperienceConfig3",
                "InExperienceConfig/revision-3"
            ),
            (
                "configRevisions.inExperienceConfig32",
                "InExperienceConfig/twin"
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
    env.page("InExperienceConfig", 403, json!({"message": "Forbidden"}));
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

// ----------------------------------------------------------------------- labels that stay

/// A revision as seen live on 2026-12-04: `revisionId` a string made only of digits.
fn numeric(n: u32) -> Value {
    let mut r = revision(n);
    r["revisionId"] = json!(n.to_string());
    r
}

fn numeric_run(first: u32, last: u32) -> Vec<Value> {
    (first..=last).rev().map(numeric).collect()
}

fn revision_bindings(state: &State) -> Vec<(String, String)> {
    state
        .resources
        .iter()
        .filter(|(address, _)| address.starts_with("configRevisions."))
        .map(|(address, bound)| (address.clone(), bound.id.clone()))
        .collect()
}

// A revision's label is its repository and its version, so a label names one revision however many are published
// later, and one import let go of is never given to another revision.
#[tokio::test]
async fn labels_are_made_of_the_repository_and_the_version_and_never_move_to_another_revision() {
    let mut state = bound(&["InExperienceConfig"]);

    let env = Env::new("labels-a");
    env.history("InExperienceConfig", numeric_run(1, 7));
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(
        state
            .resource("configRevisions.inExperienceConfig3")
            .map(|b| b.id.clone()),
        Some("InExperienceConfig/3".to_owned())
    );
    let before = revision_bindings(&state);
    assert_eq!(before.len(), 5, "{before:?}");

    // Revision 8 is published: 3 is let go, and the others keep the labels they had.
    let env = Env::new("labels-b");
    env.history("InExperienceConfig", numeric_run(1, 8));
    let second = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &second);
    assert!(
        state
            .resource("configRevisions.inExperienceConfig3")
            .is_none()
    );
    for (address, id) in before.iter().filter(|(_, id)| id != "InExperienceConfig/3") {
        assert_eq!(
            state.resource(address).map(|b| b.id.as_str()),
            Some(id.as_str()),
            "{address} kept its revision"
        );
    }

    // Revision 9 is published: the label that named 3 is not given to 9.
    let env = Env::new("labels-c");
    env.history("InExperienceConfig", numeric_run(1, 9));
    let third = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &third);
    assert!(
        state
            .resource("configRevisions.inExperienceConfig3")
            .is_none()
    );
    assert_eq!(
        state
            .resource("configRevisions.inExperienceConfig9")
            .map(|b| b.id.clone()),
        Some("InExperienceConfig/9".to_owned())
    );
    env.assert_no_writes();
}

// ----------------------------------------------------------------------- a gap is not none

#[tokio::test]
async fn a_missing_or_null_list_is_not_a_whole_none_in_the_plan_and_import_changes_nothing_for_it()
{
    let mut state = bound(&["InExperienceConfig"]);
    let env = Env::new("gap-a");
    env.history("InExperienceConfig", run_of(1, 3));
    let first = run_import(&env, &state).await;
    crate::import::apply_to_state(&mut state, &first);
    assert_eq!(kept(&state).len(), 3);

    for body in [json!({}), json!({"revisions": null})] {
        let env = Env::new("gap-plan");
        env.page("InExperienceConfig", 200, body.clone());
        let plan = run_plan(&env, &state).await;
        let seen = &plan.observed[0];
        assert!(seen.incomplete.is_some(), "{body}: {seen:?}");
        assert!(
            seen.lines()[0].starts_with("  repository InExperienceConfig: none read ("),
            "{body}: {:?}",
            seen.lines()
        );
        assert!(
            seen.lines()[0].contains("could not be read in full"),
            "{body}: {:?}",
            seen.lines()
        );
    }

    let env = Env::new("gap-import");
    env.page("InExperienceConfig", 200, json!({}));
    let second = run_import(&env, &state).await;
    assert!(second.unbound.is_empty(), "{:?}", second.unbound);
    assert!(
        second
            .skipped
            .iter()
            .any(|s| s.address == "configRevisions" && s.reason.contains("was not read in full")),
        "{:?}",
        second.skipped
    );
    crate::import::apply_to_state(&mut state, &second);
    assert_eq!(kept(&state).len(), 3, "{:?}", kept(&state));
}

// ----------------------------------------------------------------------- offset paging on its own

/// A list that is not the config's, made up: a list of the revisions with `size` to a page and no scope, no parent
/// and no report, that pages by offset and reads its total from `/total`. Nothing of the config revision kind is
/// used. (Roblox's own list of revisions does not page by offset: `Skip` does not page there.)
fn made_up(size: u32) -> Definition {
    made_up_with(size, "{ offset: Skip, size: MaxPageSize, total: /total }")
}

fn made_up_with(size: u32, page: &str) -> Definition {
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
  page: {page}
properties:
  version:
    type: integer
    read: item:/version
    read-only: true
"
    ))
    .unwrap()
}

async fn read_whole(
    env: &Env,
    definition: &Definition,
) -> Result<crate::reader::ListRead, EngineError> {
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
}

fn ids_of(read: &crate::reader::ListRead) -> Vec<String> {
    read.items.iter().map(|item| item.id.clone()).collect()
}

async fn read_made_up(env: &Env, definition: &Definition) -> Result<Vec<String>, EngineError> {
    read_whole(env, definition).await.map(|read| ids_of(&read))
}

/// The page that skips `skip` rows (the first skips none and says no `Skip`), with the total the response gives.
fn made_up_page(env: &Env, size: u32, skip: u32, total: Value, rows: Vec<Value>) {
    let at = if skip == 0 {
        format!("{REVISIONS}?MaxPageSize={size}")
    } else {
        format!("{REVISIONS}?MaxPageSize={size}&Skip={skip}")
    };
    env.transport.route_json(
        Method::Get,
        &at,
        200,
        json!({ "revisions": rows, "total": total }),
    );
}

#[tokio::test]
async fn offset_paging_is_whole_when_the_rows_read_reach_the_total() {
    let env = Env::new("offset-total");
    made_up_page(&env, 3, 6, json!(7), run_of(7, 7));
    made_up_page(&env, 3, 3, json!(7), run_of(4, 6));
    made_up_page(&env, 3, 0, json!(7), run_of(1, 3));
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert_eq!(
        ids_of(&read),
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
    assert!(read.complete);
    assert!(read.shows_absent("revision-8"));
    assert_eq!(env.requests().len(), 3);
}

#[tokio::test]
async fn offset_paging_stops_at_the_total_and_does_not_ask_for_the_page_after_it() {
    let env = Env::new("offset-exact");
    // No route for Skip=6: a request for it would be seen as unmatched.
    made_up_page(&env, 3, 3, json!(6), run_of(4, 6));
    made_up_page(&env, 3, 0, json!(6), run_of(1, 3));
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert_eq!(read.items.len(), 6);
    assert!(read.complete);
    assert_eq!(env.requests().len(), 2);
    assert!(env.transport.unmatched().is_empty());
    // A list that is empty from the first page is one call.
    let env = Env::new("offset-nothing");
    made_up_page(&env, 3, 0, json!(0), vec![]);
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert!(read.items.is_empty());
    assert!(read.complete);
    assert_eq!(env.requests().len(), 1);
}

#[tokio::test]
async fn offset_paging_sends_the_size_every_time_and_the_offset_from_the_second_page() {
    let env = Env::new("offset-params");
    made_up_page(&env, 3, 3, json!(6), run_of(4, 6));
    made_up_page(&env, 3, 0, json!(6), run_of(1, 3));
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
    assert_eq!(queries, ["MaxPageSize=3", "MaxPageSize=3&Skip=3"]);
    assert!(env.requests().iter().all(|r| r.method == Method::Get));
}

#[tokio::test]
async fn offset_paging_counts_the_rows_a_page_gave_not_the_rows_it_kept() {
    // A page that gave more than was asked for (a server that ignores the size) moves the offset by what it gave.
    let env = Env::new("offset-more");
    made_up_page(&env, 3, 5, json!(7), run_of(6, 7));
    made_up_page(&env, 3, 0, json!(7), run_of(1, 5));
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert_eq!(read.items.len(), 7);
    assert!(read.complete);
    assert_eq!(env.requests().len(), 2);
}

// A server that caps the page below the size asked for: its first page is short before the total is reached. The
// list is not whole, so no item is shown absent.
#[tokio::test]
async fn offset_paging_does_not_call_a_capped_list_whole() {
    let env = Env::new("offset-capped");
    // Asked for 3 a page; the server caps at 2, and says there are 4.
    made_up_page(&env, 3, 2, json!(4), run_of(3, 4));
    made_up_page(&env, 3, 0, json!(4), run_of(1, 2));
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert!(!read.complete);
    assert!(!read.shows_absent("revision-3"), "revision-3 is on Roblox");
    assert_eq!(read.items.len(), 2);
    assert_eq!(env.requests().len(), 1);
}

#[tokio::test]
async fn offset_paging_does_not_call_a_list_whole_that_ends_in_an_empty_page_before_its_total() {
    let env = Env::new("offset-empty-early");
    made_up_page(&env, 3, 3, json!(9), vec![]);
    made_up_page(&env, 3, 0, json!(9), run_of(1, 3));
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert!(!read.complete);
    assert_eq!(read.items.len(), 3);
}

#[tokio::test]
async fn offset_paging_stops_at_a_page_that_brings_no_new_row_and_does_not_call_the_list_whole() {
    let env = Env::new("offset-ignored");
    // Every call is answered with the first page, whatever it skips.
    env.transport.route_json(
        Method::Get,
        REVISIONS,
        200,
        json!({"revisions": run_of(1, 3), "total": 9}),
    );
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert!(!read.complete);
    assert_eq!(read.items.len(), 3);
    assert!(read.row_ids.len() == 3);
    assert!(!read.shows_absent("revision-8"));
    // The second call found it out: no third.
    assert_eq!(env.requests().len(), 2, "{:?}", env.requests());
}

#[tokio::test]
async fn offset_paging_does_not_call_a_list_whole_whose_total_changed_between_pages() {
    let env = Env::new("offset-total-moves");
    made_up_page(&env, 3, 3, json!(7), run_of(4, 6));
    made_up_page(&env, 3, 0, json!(6), run_of(1, 3));
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert!(!read.complete);
    // The rows of both pages are still read, but the list is not shown to be whole at 6 or at 7.
    assert_eq!(read.items.len(), 6);
    assert!(!read.shows_absent("revision-7"));
    assert_eq!(env.requests().len(), 2);
}

#[tokio::test]
async fn offset_paging_does_not_call_a_list_whole_whose_total_is_missing_or_damaged() {
    for (name, total) in [
        ("missing", None),
        ("null", Some(Value::Null)),
        ("text", Some(json!("3"))),
        ("negative", Some(json!(-3))),
        ("fraction", Some(json!(3.5))),
        ("boolean", Some(json!(true))),
        ("list", Some(json!([3]))),
    ] {
        let env = Env::new(&format!("offset-total-{name}"));
        let mut body = json!({ "revisions": run_of(1, 3) });
        if let Some(total) = total {
            body["total"] = total;
        }
        env.transport.route_json(Method::Get, REVISIONS, 200, body);
        let read = read_whole(&env, &made_up(3)).await.unwrap();
        assert!(!read.complete, "{name}");
        assert_eq!(read.items.len(), 3, "{name}");
        assert!(!read.shows_absent("revision-4"), "{name}");
        // The read stops: with no total it cannot know how many pages there are.
        assert_eq!(env.requests().len(), 1, "{name}");
    }
}

#[tokio::test]
async fn offset_paging_lists_a_row_that_moved_between_two_pages_once() {
    let env = Env::new("offset-shift");
    // Something was added at the front between the calls: the second page begins with the first page's last row.
    made_up_page(&env, 3, 3, json!(4), run_of(3, 4));
    made_up_page(&env, 3, 0, json!(4), run_of(1, 3));
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert_eq!(
        ids_of(&read),
        ["revision-1", "revision-2", "revision-3", "revision-4"]
    );
    assert!(read.complete);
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
    made_up_page(&env, 3, 0, json!(6), run_of(1, 3));
    let error = read_made_up(&env, &made_up(3)).await.unwrap_err();
    assert!(error.to_string().contains("500"), "{error}");
}

#[tokio::test]
async fn offset_paging_marks_a_page_with_no_list_field_as_a_gap_and_stops() {
    // Roblox leaves an empty list out: the page proves nothing of what it did not show.
    let env = Env::new("offset-gap");
    env.transport.route_json(
        Method::Get,
        &format!("{REVISIONS}?MaxPageSize=3&Skip=3"),
        200,
        json!({"total": 6}),
    );
    made_up_page(&env, 3, 0, json!(6), run_of(1, 3));
    let read = read_whole(&env, &made_up(3)).await.unwrap();
    assert_eq!(read.items.len(), 3);
    assert!(read.gap.is_some());
    assert!(!read.complete);
}

// ----------------------------------------------------------------------- one page on its own

#[tokio::test]
async fn a_one_page_list_is_one_call_with_the_size_and_whole_when_the_page_is_short() {
    let env = Env::new("one-page-short");
    env.transport.route_json(
        Method::Get,
        &format!("{REVISIONS}?MaxPageSize=3"),
        200,
        listing(run_of(1, 2)),
    );
    let definition = made_up_with(3, "{ size: MaxPageSize }");
    let read = read_whole(&env, &definition).await.unwrap();
    assert_eq!(read.items.len(), 2);
    assert!(read.complete);
    assert!(read.shows_absent("revision-3"));
    assert_eq!(env.requests().len(), 1);
}

#[tokio::test]
async fn a_one_page_list_with_a_full_page_is_not_whole_and_shows_nothing_absent() {
    let env = Env::new("one-page-full");
    env.transport.route_json(
        Method::Get,
        &format!("{REVISIONS}?MaxPageSize=3"),
        200,
        listing(run_of(1, 3)),
    );
    let definition = made_up_with(3, "{ size: MaxPageSize }");
    let read = read_whole(&env, &definition).await.unwrap();
    assert_eq!(read.items.len(), 3);
    assert!(!read.complete);
    assert!(!read.shows_absent("revision-4"));
    assert_eq!(env.requests().len(), 1);
}

#[tokio::test]
async fn a_one_page_list_that_has_no_list_field_is_a_gap() {
    let env = Env::new("one-page-gap");
    env.transport.route_json(
        Method::Get,
        &format!("{REVISIONS}?MaxPageSize=3"),
        200,
        json!({}),
    );
    let definition = made_up_with(3, "{ size: MaxPageSize }");
    let read = read_whole(&env, &definition).await.unwrap();
    assert!(read.items.is_empty());
    assert!(read.gap.is_some());
    assert!(!read.complete);
}

// ----------------------------------------------------------------------- what a report says of them

/// The config revision definition with its `page` replaced, and the config before it.
fn revisions_paged_as(page: &str) -> Vec<Definition> {
    let text = include_str!("../../../resources/config-revision.yml")
        .replace("page: { size: MaxPageSize }", &format!("page: {page}"));
    vec![
        definition("config"),
        Definition::from_yaml_str(&text).unwrap(),
    ]
}

async fn observe_one(env: &Env, defs: &[Definition]) -> Observation {
    let mut warnings = Warnings::new();
    let seen = crate::observed::observe_kind(
        &env.client,
        defs,
        &defs[1],
        &bound(&["InExperienceConfig"]),
        "100",
        &mut warnings,
    )
    .await;
    seen.into_iter().next().unwrap()
}

#[tokio::test]
async fn a_report_of_an_offset_list_that_is_not_whole_says_at_least_and_why() {
    let defs = revisions_paged_as("{ offset: Skip, size: MaxPageSize, total: /total }");
    let env = Env::new("report-capped");
    // The server caps the page at 40 of the 100 asked for, and says there are 90.
    env.transport.route_json(
        Method::Get,
        &format!("{REVISIONS}?MaxPageSize=100"),
        200,
        json!({"revisions": run_of(1, 40), "total": 90}),
    );
    let seen = observe_one(&env, &defs).await;
    assert_eq!(seen.total, 40);
    let why = seen.incomplete.clone().unwrap();
    assert!(why.contains("90") && why.contains("40"), "{why}");
    assert!(
        seen.lines()[0].starts_with("  repository InExperienceConfig: at least 40 in all ("),
        "{:?}",
        seen.lines()
    );
}

#[tokio::test]
async fn a_report_of_an_offset_list_with_no_total_says_so() {
    let defs = revisions_paged_as("{ offset: Skip, size: MaxPageSize, total: /total }");
    let env = Env::new("report-no-total");
    env.transport.route_json(
        Method::Get,
        &format!("{REVISIONS}?MaxPageSize=100"),
        200,
        listing(run_of(1, 40)),
    );
    let seen = observe_one(&env, &defs).await;
    let why = seen.incomplete.clone().unwrap();
    assert!(why.contains("total"), "{why}");
    assert!(
        seen.lines()[0].contains("at least 40 in all"),
        "{:?}",
        seen.lines()
    );
}

#[tokio::test]
async fn a_report_whose_list_field_is_missing_is_not_a_whole_none() {
    let env = Env::new("report-gap");
    // No `revisions` at all: Roblox leaves an empty list out, and so does a body that lost it.
    env.page("InExperienceConfig", 200, json!({}));
    let seen = observe_one(&env, &definitions()).await;
    assert_eq!(seen.total, 0);
    let why = seen.incomplete.clone().unwrap();
    assert!(why.contains("/revisions"), "{why}");
    assert_eq!(
        seen.lines()[0].split(" (").next().unwrap(),
        "  repository InExperienceConfig: none read"
    );
}
