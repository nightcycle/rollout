//! Tests for the experiment kind, through the engine, over the built-in definition: the list by offset with its
//! total, a create, an update and a discard that each wait for their operation, and the guard that writes nothing
//! but a draft ("A write that waits for the item's state" in `docs/13`).
//!
//! None of this has been run against Roblox. Every client is over a `RoutedTransport` with a `FakeClock` and every
//! store is a memory store: nothing here can open a connection or sleep. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, apply_to_state, import};
use crate::plan::{Action, Plan, PlanInput};
use crate::reader::{ContextRead, ReadContext, Shortfall, list_read};
use crate::testing::{RoutedClient, definition, plan, routed_client_with_clock};

const BASE: &str = "/experimentation/universes/100";
const LIST: &str = "/experimentation/universes/100/experiments?maxPageSize=100";
const DRAFT: &str = "EXPERIMENT_STATE_DRAFT";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-experiment-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn definitions() -> Vec<Definition> {
    vec![definition("experiment")]
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
    clock: FakeClock,
    dir: PathBuf,
}

impl Env {
    fn new(name: &str) -> Self {
        let (client, transport, clock) = routed_client_with_clock();
        Self {
            client,
            transport,
            clock,
            dir: dir(name),
        }
    }

    fn get(&self, fragment: &str, status: u16, body: Value) {
        self.transport
            .route_json(Method::Get, fragment, status, body);
    }

    fn get_times(&self, fragment: &str, status: u16, body: Value, times: usize) {
        self.transport
            .route_json_times(Method::Get, fragment, status, body, times);
    }

    fn send(&self, method: Method, fragment: &str, body: Value) {
        self.transport.route_json(method, fragment, 200, body);
    }

    fn send_times(&self, method: Method, fragment: &str, body: Value, times: usize) {
        self.transport
            .route_json_times(method, fragment, 200, body, times);
    }

    /// The list, in one page, with the total it says it has.
    fn list(&self, rows: Vec<Value>, total: usize) {
        self.get(LIST, 200, json!({"experiments": rows, "total": total}));
    }

    fn read(&self, id: &str, body: Value) {
        self.get(&format!("{BASE}/experiments/{id}"), 200, body);
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    /// `METHOD path` of each request that changes something, in order, with the path after `/experimentation`.
    fn writes(&self) -> Vec<String> {
        self.requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .map(|r| {
                let path = r.url.split("/experimentation").nth(1).unwrap_or(&r.url);
                format!("{} {path}", r.method)
            })
            .collect()
    }

    /// `METHOD path` of every request, in order.
    fn sequence(&self) -> Vec<String> {
        self.requests()
            .into_iter()
            .map(|r| {
                let path = r
                    .url
                    .split("/experimentation/universes/100")
                    .nth(1)
                    .unwrap_or(&r.url);
                format!("{} {path}", r.method)
            })
            .collect()
    }

    fn assert_no_writes(&self) {
        let writes = self.writes();
        assert!(
            writes.is_empty(),
            "requests that change something: {writes:?}"
        );
        self.assert_matched();
    }

    fn assert_matched(&self) {
        let unmatched: Vec<String> = self
            .transport
            .unmatched()
            .iter()
            .map(|r| format!("{} {}", r.method, r.url))
            .collect();
        assert!(unmatched.is_empty(), "matched no route: {unmatched:?}");
    }

    /// The JSON body of the request that changes something at `index`.
    fn body_of(&self, method: Method, containing: &str) -> Value {
        let request = self
            .requests()
            .into_iter()
            .find(|r| r.method == method && r.url.contains(containing))
            .unwrap_or_else(|| panic!("no {method} {containing}"));
        match request.body.as_ref().unwrap() {
            Body::Json(value) => value.clone(),
            other => panic!("expected JSON, found {other:?}"),
        }
    }

    fn slept(&self) -> Vec<u64> {
        self.clock.sleeps().iter().map(Duration::as_secs).collect()
    }
}

fn variants() -> Value {
    json!([
        {
            "variantMeta": {"label": "control", "isBaseline": true, "weight": 50},
            "configEntry": {"key": "welcome", "entryValue": "Hello"}
        },
        {
            "variantMeta": {"label": "friendly", "isBaseline": false, "weight": 50},
            "configEntry": {"key": "welcome", "entryValue": "Hi there!"}
        }
    ])
}

fn targeting() -> Value {
    json!([
        {"operand": {"attributeReference": "level"}},
        {"operand": {"literalValue": {"integerValue": 10}}},
        {"operator": "OPERATOR_GTE"}
    ])
}

/// What the project says of the first draft.
fn greeting() -> Value {
    json!({
        "name": "GreetingTest",
        "description": "Which greeting keeps players",
        "exposurePercent": 20,
        "durationSeconds": 1_209_600,
        "productType": "inGameConfigs",
        "universeGoalMetric": "day1Retention",
        "inGameConfigVariants": variants(),
        "targetingRule": targeting(),
    })
}

/// What the project says of the second draft: less of it.
fn layout() -> Value {
    json!({
        "name": "LayoutTest",
        "exposurePercent": 10,
        "durationSeconds": 1_209_600,
        "productType": "inGameConfigs",
        "universeGoalMetric": "averageSessionTime",
        "inGameConfigVariants": [
            {
                "variantMeta": {"label": "base", "isBaseline": true, "weight": 70},
                "configEntry": {"key": "layout", "entryValue": 1}
            },
            {
                "variantMeta": {"label": "wide", "isBaseline": false, "weight": 30},
                "configEntry": {"key": "layout", "entryValue": 2}
            }
        ]
    })
}

/// What `GET .../experiments/{id}` answers: the experiment in the state, with the project's values for `which`.
fn body(id: &str, state: &str, which: &Value) -> Value {
    let mut experiment = json!({
        "id": id,
        "name": which["name"],
        "state": state,
        "exposurePercent": which["exposurePercent"],
        "durationSeconds": which["durationSeconds"],
        "experimentConfiguration": {
            "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS",
            "inGameConfigExperimentConfiguration": {"variants": which["inGameConfigVariants"]}
        },
        "universeMetricConfiguration": {"goalMetric": if which["universeGoalMetric"] == "day1Retention" {
            "UNIVERSE_EXPERIMENT_METRIC_DAY_1_RETENTION"
        } else {
            "UNIVERSE_EXPERIMENT_METRIC_AVERAGE_SESSION_TIME"
        }}
    });
    if let Some(description) = which.get("description") {
        experiment["description"] = description.clone();
    }
    if let Some(rule) = which.get("targetingRule") {
        experiment["targetingCriteria"] = json!({"rule": {"tokens": rule}});
    }
    json!({"experiment": experiment})
}

/// One row of the list, with the fields the document lists.
fn row(id: &str, name: &str, state: &str) -> Value {
    json!({
        "id": id, "name": name, "state": state, "createdTime": "2026-12-04T10:00:00Z",
        "durationSeconds": 1_209_600, "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS"
    })
}

/// An operation as Roblox answers one: not done, done with the experiment, or done with an error.
fn pending(id: &str) -> Value {
    json!({"operation": {"operationId": id, "status": "OPERATION_STATUS_PENDING", "done": false}})
}

fn finished(id: &str, experiment: Value) -> Value {
    json!({"operation": {"operationId": id, "done": true, "experiment": experiment}})
}

fn failed(id: &str, message: &str) -> Value {
    json!({"operation": {
        "operationId": id, "done": true,
        "error": {"errorType": "EXPERIMENT_API_ERROR_TYPE_MUST_HAVE_EXACTLY_ONE_BASELINE_VARIANT", "errorMessage": message}
    }})
}

fn bound(pairs: &[(&str, &str)]) -> State {
    let mut state = State::new();
    for (label, id) in pairs {
        state.bind(&format!("experiments.{label}"), id);
    }
    state
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    let defs = definitions();
    let sections = sections(project);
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

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply(env: &Env, project: Value, state: State) -> Applied {
    let defs = definitions();
    let sections = sections(project);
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
            written_at: "2026-12-04T00:00:00Z",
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

fn result<'a>(applied: &'a Applied, address: &str) -> &'a ResourceResult {
    applied
        .report
        .resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

fn resource<'a>(plan: &'a Plan, address: &str) -> &'a crate::plan::ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

async fn run_import(env: &Env, state: &State) -> ImportResult {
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

/// `n` rows of the list with IDs `exp-<first>` to `exp-<first + n - 1>`.
fn rows(first: usize, n: usize) -> Vec<Value> {
    (first..first + n)
        .map(|i| row(&format!("exp-{i}"), &format!("Experiment {i}"), DRAFT))
        .collect()
}

async fn read_list(env: &Env) -> crate::reader::ListRead {
    let defs = definitions();
    let mut warnings = rbx_web::lenient::Warnings::new();
    list_read(
        &env.client,
        &defs[0],
        &ReadContext {
            experience_id: "100",
            parent_id: None,
        },
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap()
}

// ------------------------------------------------------------------------------ the list

#[tokio::test]
async fn a_list_that_reaches_its_total_is_whole_and_takes_one_call() {
    let env = Env::new("whole");
    env.list(rows(1, 3), 3);
    let read = read_list(&env).await;
    assert!(read.complete);
    assert_eq!(read.items.len(), 3);
    assert_eq!(read.shortfalls, []);
    // The size asked for is the largest the other lists use, and no offset is sent for the first page.
    assert_eq!(env.sequence(), ["GET /experiments?maxPageSize=100"]);
}

#[tokio::test]
async fn a_list_longer_than_a_page_is_followed_by_offset_until_the_total() {
    let env = Env::new("two-pages");
    env.get_times(
        LIST,
        200,
        json!({"experiments": rows(1, 100), "total": 130}),
        1,
    );
    env.get(
        &format!("{LIST}&skip=100"),
        200,
        json!({"experiments": rows(101, 30), "total": 130}),
    );
    let read = read_list(&env).await;
    assert!(read.complete, "{:?}", read.shortfalls);
    assert_eq!(read.items.len(), 130);
    assert_eq!(
        env.sequence(),
        [
            "GET /experiments?maxPageSize=100",
            "GET /experiments?maxPageSize=100&skip=100"
        ]
    );
    env.assert_matched();
}

#[tokio::test]
async fn a_list_short_of_its_total_is_not_whole_and_a_page_with_nothing_new_ends_it() {
    // A page of two rows when five are said to be there: a server that caps its pages below what was asked for.
    let env = Env::new("short");
    env.list(rows(1, 2), 5);
    let read = read_list(&env).await;
    assert!(!read.complete);
    assert_eq!(read.items.len(), 2);
    assert!(
        matches!(read.shortfalls.as_slice(), [(_, Shortfall::Unproven(why))] if why.contains("5")),
        "{:?}",
        read.shortfalls
    );
    assert_eq!(env.sequence(), ["GET /experiments?maxPageSize=100"]);

    // A server that ignores `skip` answers the first page again: the read stops at the page with nothing new.
    let env = Env::new("ignored");
    env.get(
        LIST,
        200,
        json!({"experiments": rows(1, 100), "total": 250}),
    );
    let read = read_list(&env).await;
    assert!(!read.complete);
    assert_eq!(read.items.len(), 100);
    assert_eq!(env.sequence().len(), 2, "{:?}", env.sequence());
    assert!(env.sequence()[1].contains("skip=100"));
    assert!(!read.shortfalls.is_empty());
}

#[tokio::test]
async fn a_list_short_of_its_total_holds_a_bound_experiment_it_does_not_show_as_unknown_not_gone() {
    // The list shows one of two bound experiments and says five exist: the other may be on a page not read, so the
    // plan neither forgets it nor plans anything for it (its own read still says what it is).
    let env = Env::new("not-whole");
    env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 5);
    env.read("exp-1", body("exp-1", DRAFT, &greeting()));
    env.read("exp-2", body("exp-2", DRAFT, &layout()));
    let state = bound(&[("greeting", "exp-1"), ("layout", "exp-2")]);
    let planned = run_plan(
        &env,
        json!({"experiments": {"greeting": greeting(), "layout": layout()}}),
        &state,
    )
    .await;
    assert_eq!(
        resource(&planned, "experiments.greeting").action,
        Action::None
    );
    assert_eq!(
        resource(&planned, "experiments.layout").action,
        Action::None
    );
    env.assert_no_writes();
}

// -------------------------------------------------------------------- plan, apply and import

fn two_drafts() -> Value {
    json!({"experiments": {"greeting": greeting(), "layout": layout()}})
}

#[tokio::test]
async fn a_project_with_two_new_drafts_plans_two_creates_and_sends_nothing() {
    let env = Env::new("plan-two");
    env.list(vec![], 0);
    let planned = run_plan(&env, two_drafts(), &State::new()).await;
    for label in ["greeting", "layout"] {
        let one = resource(&planned, &format!("experiments.{label}"));
        assert_eq!(one.action, Action::Create);
        assert!(one.skipped.is_empty(), "{:?}", one.skipped);
    }
    env.assert_no_writes();
}

#[tokio::test]
async fn two_drafts_are_created_each_waiting_for_its_operation_and_bound_by_the_id_it_finished_with()
 {
    let env = Env::new("create-two");
    env.list(vec![], 0);
    // The first create is answered with an operation that is not done, the second with one that is not either.
    env.send_times(
        Method::Post,
        &format!("{BASE}/experiments"),
        pending("op-1"),
        1,
    );
    env.send(
        Method::Post,
        &format!("{BASE}/experiments"),
        pending("op-2"),
    );
    // The first poll is not done; the next is. The ID is only in the finished operation.
    env.get_times(&format!("{BASE}/operations/op-1"), 200, pending("op-1"), 1);
    env.get(
        &format!("{BASE}/operations/op-1"),
        200,
        finished(
            "op-1",
            body("exp-1", DRAFT, &greeting())["experiment"].clone(),
        ),
    );
    env.get(
        &format!("{BASE}/operations/op-2"),
        200,
        finished(
            "op-2",
            body("exp-2", DRAFT, &layout())["experiment"].clone(),
        ),
    );
    env.read("exp-1", body("exp-1", DRAFT, &greeting()));
    env.read("exp-2", body("exp-2", DRAFT, &layout()));
    let applied = run_apply(&env, two_drafts(), State::new()).await;
    assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
    for (label, id) in [("greeting", "exp-1"), ("layout", "exp-2")] {
        let address = format!("experiments.{label}");
        let one = result(&applied, &address);
        assert_eq!(one.outcome, Outcome::Created, "{one:?}");
        assert!(one.unconfirmed.is_empty(), "{:?}", one.unconfirmed);
        assert_eq!(applied.state.resource(&address).unwrap().id, id);
    }
    assert_eq!(
        env.writes(),
        [
            "POST /universes/100/experiments",
            "POST /universes/100/experiments"
        ]
    );
    // What was sent: the project's values at the fields Roblox reads them from.
    let first = env.body_of(Method::Post, "/experiments");
    assert_eq!(first["name"], json!("GreetingTest"));
    assert_eq!(first["exposurePercent"], json!(20));
    assert_eq!(first["durationSeconds"], json!(1_209_600));
    assert_eq!(
        first["universeGoalMetric"],
        json!("UNIVERSE_EXPERIMENT_METRIC_DAY_1_RETENTION")
    );
    assert_eq!(
        first["experimentConfiguration"],
        json!({
            "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS",
            "inGameConfigExperimentConfiguration": {"variants": variants()}
        })
    );
    assert_eq!(
        first["targetingCriteria"],
        json!({"rule": {"tokens": targeting()}})
    );
    // The first operation was polled twice (after 1 second, then 2), and the second once: the clock slept 1, 2, 1.
    assert_eq!(env.slept(), [1, 2, 1]);
    let polls = env
        .sequence()
        .iter()
        .filter(|s| s.contains("/operations/"))
        .count();
    assert_eq!(polls, 3);
    env.assert_matched();
}

#[tokio::test]
async fn a_create_whose_own_answer_is_done_makes_no_poll() {
    let env = Env::new("create-done");
    env.list(vec![], 0);
    env.send(
        Method::Post,
        &format!("{BASE}/experiments"),
        finished(
            "op-1",
            body("exp-1", DRAFT, &greeting())["experiment"].clone(),
        ),
    );
    env.read("exp-1", body("exp-1", DRAFT, &greeting()));
    let applied = run_apply(
        &env,
        json!({"experiments": {"greeting": greeting()}}),
        State::new(),
    )
    .await;
    assert_eq!(
        result(&applied, "experiments.greeting").outcome,
        Outcome::Created
    );
    assert_eq!(
        applied.state.resource("experiments.greeting").unwrap().id,
        "exp-1"
    );
    assert!(env.sequence().iter().all(|s| !s.contains("/operations/")));
    assert!(env.slept().is_empty());
}

#[tokio::test]
async fn a_create_whose_operation_fails_is_a_failed_write_with_roblox_s_reason_and_binds_nothing() {
    let env = Env::new("create-fails");
    env.list(vec![], 0);
    env.send(
        Method::Post,
        &format!("{BASE}/experiments"),
        pending("op-1"),
    );
    env.get(
        &format!("{BASE}/operations/op-1"),
        200,
        failed("op-1", "Exactly one variant must be the baseline"),
    );
    let applied = run_apply(
        &env,
        json!({"experiments": {"greeting": greeting()}}),
        State::new(),
    )
    .await;
    let one = result(&applied, "experiments.greeting");
    assert_eq!(one.outcome, Outcome::Failed);
    let error = one.error.as_deref().unwrap();
    assert!(error.contains("operation op-1 failed"), "{error}");
    assert!(
        error.contains("Exactly one variant must be the baseline"),
        "{error}"
    );
    assert!(
        error.contains("MUST_HAVE_EXACTLY_ONE_BASELINE_VARIANT"),
        "{error}"
    );
    assert!(applied.state.resource("experiments.greeting").is_none());
    assert_eq!(env.writes(), ["POST /universes/100/experiments"]);
}

#[tokio::test]
async fn a_create_whose_operation_never_finishes_fails_after_five_minutes_and_binds_nothing() {
    let env = Env::new("create-never");
    env.list(vec![], 0);
    env.send(
        Method::Post,
        &format!("{BASE}/experiments"),
        pending("op-1"),
    );
    env.get(&format!("{BASE}/operations/op-1"), 200, pending("op-1"));
    let applied = run_apply(
        &env,
        json!({"experiments": {"greeting": greeting()}}),
        State::new(),
    )
    .await;
    let one = result(&applied, "experiments.greeting");
    assert_eq!(one.outcome, Outcome::Failed);
    let error = one.error.as_deref().unwrap();
    assert!(
        error.contains("operation op-1 had not finished after 5 minutes"),
        "{error}"
    );
    assert!(applied.state.resource("experiments.greeting").is_none());
    let slept = env.slept();
    assert_eq!(&slept[..4], [1, 2, 4, 8]);
    assert_eq!(slept.iter().sum::<u64>(), 300);
    assert_eq!(env.writes(), ["POST /universes/100/experiments"]);
}

#[tokio::test]
async fn a_finished_create_with_no_id_is_a_failure_that_binds_nothing() {
    let env = Env::new("create-no-id");
    env.list(vec![], 0);
    env.send(
        Method::Post,
        &format!("{BASE}/experiments"),
        pending("op-1"),
    );
    env.get(
        &format!("{BASE}/operations/op-1"),
        200,
        json!({"operation": {"operationId": "op-1", "done": true}}),
    );
    let applied = run_apply(
        &env,
        json!({"experiments": {"greeting": greeting()}}),
        State::new(),
    )
    .await;
    let one = result(&applied, "experiments.greeting");
    assert_eq!(one.outcome, Outcome::Failed);
    assert!(
        one.error
            .as_deref()
            .unwrap()
            .contains("no usable ID at `/operation/experiment/id`"),
        "{:?}",
        one.error
    );
    assert!(applied.state.resource("experiments.greeting").is_none());
}

// ------------------------------------------------------------------------------ what a failed create leaves

#[tokio::test]
async fn a_create_whose_operation_failed_leaves_no_mark_and_the_next_plan_offers_it_again() {
    let env = Env::new("create-fails-no-mark");
    env.list(vec![], 0);
    env.send(
        Method::Post,
        &format!("{BASE}/experiments"),
        pending("op-1"),
    );
    env.get(
        &format!("{BASE}/operations/op-1"),
        200,
        failed("op-1", "The name is not valid"),
    );
    let applied = run_apply(
        &env,
        json!({"experiments": {"greeting": greeting()}}),
        State::new(),
    )
    .await;
    let one = result(&applied, "experiments.greeting");
    assert_eq!(one.outcome, Outcome::Failed);
    let error = one.error.as_deref().unwrap();
    assert!(
        error.contains("Roblox said the create failed, so nothing was made"),
        "{error}"
    );
    assert!(error.contains("the next plan offers it again"), "{error}");
    assert!(!applied.state.is_pending("experiments.greeting"));
    // The next plan, over that state, offers the create again and is not held.
    let again = Env::new("create-fails-no-mark-again");
    again.list(vec![], 0);
    let next = run_plan(
        &again,
        json!({"experiments": {"greeting": greeting()}}),
        &applied.state,
    )
    .await;
    let rp = resource(&next, "experiments.greeting");
    assert_eq!(rp.action, Action::Create);
}

#[tokio::test]
async fn a_create_roblox_refused_outright_leaves_no_mark() {
    let env = Env::new("create-refused");
    env.list(vec![], 0);
    env.transport.route_json(
        Method::Post,
        &format!("{BASE}/experiments"),
        400,
        json!({"message": "not valid"}),
    );
    let applied = run_apply(
        &env,
        json!({"experiments": {"greeting": greeting()}}),
        State::new(),
    )
    .await;
    assert_eq!(
        result(&applied, "experiments.greeting").outcome,
        Outcome::Failed
    );
    assert!(!applied.state.is_pending("experiments.greeting"));
}

#[tokio::test]
async fn a_create_whose_outcome_is_not_known_keeps_its_mark() {
    // No answer to the create: a server error that does not pass.
    let env = Env::new("create-unanswered");
    env.list(vec![], 0);
    env.transport.route_json(
        Method::Post,
        &format!("{BASE}/experiments"),
        500,
        json!({"message": "oops"}),
    );
    let applied = run_apply(
        &env,
        json!({"experiments": {"greeting": greeting()}}),
        State::new(),
    )
    .await;
    assert!(applied.state.is_pending("experiments.greeting"));

    // The operation never finishes.
    let env = Env::new("create-never-keeps");
    env.list(vec![], 0);
    env.send(
        Method::Post,
        &format!("{BASE}/experiments"),
        pending("op-1"),
    );
    env.get(&format!("{BASE}/operations/op-1"), 200, pending("op-1"));
    let applied = run_apply(
        &env,
        json!({"experiments": {"greeting": greeting()}}),
        State::new(),
    )
    .await;
    assert!(applied.state.is_pending("experiments.greeting"));

    // The operation finished with no ID and no failure.
    let env = Env::new("create-no-id-keeps");
    env.list(vec![], 0);
    env.send(
        Method::Post,
        &format!("{BASE}/experiments"),
        pending("op-1"),
    );
    env.get(
        &format!("{BASE}/operations/op-1"),
        200,
        json!({"operation": {"operationId": "op-1", "done": true}}),
    );
    let applied = run_apply(
        &env,
        json!({"experiments": {"greeting": greeting()}}),
        State::new(),
    )
    .await;
    assert!(applied.state.is_pending("experiments.greeting"));
}

fn renamed() -> Value {
    let mut project = greeting();
    project["name"] = json!("GreetingTestV2");
    project["exposurePercent"] = json!(30);
    project
}

fn project_of(one: Value) -> Value {
    json!({"experiments": {"greeting": one}})
}

#[tokio::test]
async fn an_update_sends_the_whole_body_waits_for_its_operation_and_is_confirmed_by_a_read() {
    let env = Env::new("update");
    env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
    // The plan reads the draft, the guard reads it again before the call, and the read that confirms sees the change.
    env.get_times(
        &format!("{BASE}/experiments/exp-1"),
        200,
        body("exp-1", DRAFT, &greeting()),
        2,
    );
    env.read("exp-1", body("exp-1", DRAFT, &renamed()));
    env.send(
        Method::Patch,
        &format!("{BASE}/experiments/exp-1"),
        pending("op-7"),
    );
    env.get_times(&format!("{BASE}/operations/op-7"), 200, pending("op-7"), 1);
    env.get(
        &format!("{BASE}/operations/op-7"),
        200,
        finished(
            "op-7",
            body("exp-1", DRAFT, &renamed())["experiment"].clone(),
        ),
    );
    let state = bound(&[("greeting", "exp-1")]);
    let applied = run_apply(&env, project_of(renamed()), state).await;
    let one = result(&applied, "experiments.greeting");
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    // The call is the whole body, so every property it carries is written, the project's two and the six it took from Roblox.
    assert_eq!(
        one.written,
        [
            "name",
            "description",
            "exposurePercent",
            "durationSeconds",
            "productType",
            "universeGoalMetric",
            "inGameConfigVariants",
            "targetingRule"
        ]
    );
    assert!(one.unconfirmed.is_empty(), "{:?}", one.unconfirmed);
    assert_eq!(env.writes(), ["PATCH /universes/100/experiments/exp-1"]);
    // The document says the PATCH replaces the mutable fields: everything is sent, the project's value where it says
    // one, and Roblox's own where it does not (here, nothing is left out that the experiment has).
    let sent = env.body_of(Method::Patch, "/experiments/exp-1");
    assert_eq!(sent["name"], json!("GreetingTestV2"));
    assert_eq!(sent["exposurePercent"], json!(30));
    assert_eq!(sent["description"], json!("Which greeting keeps players"));
    assert_eq!(sent["durationSeconds"], json!(1_209_600));
    assert_eq!(
        sent["universeGoalMetric"],
        json!("UNIVERSE_EXPERIMENT_METRIC_DAY_1_RETENTION")
    );
    assert_eq!(
        sent["experimentConfiguration"],
        json!({
            "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS",
            "inGameConfigExperimentConfiguration": {"variants": variants()}
        })
    );
    assert_eq!(
        sent["targetingCriteria"],
        json!({"rule": {"tokens": targeting()}})
    );
    assert!(sent.get("state").is_none() && sent.get("id").is_none());
    assert_eq!(env.slept(), [1, 2]);
    env.assert_matched();
}

#[tokio::test]
async fn an_update_carries_what_the_project_leaves_unset_from_what_roblox_has() {
    // The project sets only the name: the rest of the body is read from the draft, so nothing is cleared.
    let env = Env::new("update-live");
    env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
    env.get_times(
        &format!("{BASE}/experiments/exp-1"),
        200,
        body("exp-1", DRAFT, &greeting()),
        2,
    );
    env.read("exp-1", body("exp-1", DRAFT, &renamed()));
    env.send(
        Method::Patch,
        &format!("{BASE}/experiments/exp-1"),
        finished(
            "op-7",
            body("exp-1", DRAFT, &renamed())["experiment"].clone(),
        ),
    );
    let only_the_name = json!({"name": "GreetingTestV2"});
    let applied = run_apply(
        &env,
        project_of(only_the_name),
        bound(&[("greeting", "exp-1")]),
    )
    .await;
    assert_eq!(
        result(&applied, "experiments.greeting").outcome,
        Outcome::Updated
    );
    let sent = env.body_of(Method::Patch, "/experiments/exp-1");
    assert_eq!(sent["name"], json!("GreetingTestV2"));
    assert_eq!(sent["exposurePercent"], json!(20));
    assert_eq!(sent["durationSeconds"], json!(1_209_600));
    assert_eq!(
        sent["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"],
        variants()
    );
    assert_eq!(sent["targetingCriteria"]["rule"]["tokens"], targeting());
    // What the experiment does not have is left out, not sent as nothing.
    assert!(
        sent["experimentConfiguration"]
            .get("matchmakingExperimentConfiguration")
            .is_none()
    );
}

#[tokio::test]
async fn an_update_whose_operation_fails_or_never_finishes_is_a_failed_resource() {
    for (name, poll, expected) in [
        (
            "update-fails",
            failed("op-7", "Weights unbalanced"),
            "operation op-7 failed",
        ),
        (
            "update-never",
            pending("op-7"),
            "had not finished after 5 minutes",
        ),
    ] {
        let env = Env::new(name);
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            body("exp-1", DRAFT, &greeting()),
            2,
        );
        env.read("exp-1", body("exp-1", DRAFT, &greeting()));
        env.send(
            Method::Patch,
            &format!("{BASE}/experiments/exp-1"),
            pending("op-7"),
        );
        env.get(&format!("{BASE}/operations/op-7"), 200, poll);
        let applied = run_apply(&env, project_of(renamed()), bound(&[("greeting", "exp-1")])).await;
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.outcome, Outcome::Failed, "{name}: {one:?}");
        assert!(
            one.error.as_deref().unwrap().contains(expected),
            "{name}: {:?}",
            one.error
        );
        // The binding stays: the experiment is still there.
        assert_eq!(
            applied.state.resource("experiments.greeting").unwrap().id,
            "exp-1"
        );
    }
}

fn nothing() -> Value {
    json!({"experiments": {}})
}

#[tokio::test]
async fn a_discard_waits_for_its_operation_and_state_forgets_the_experiment_once_it_is_done() {
    let env = Env::new("discard");
    env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
    env.read("exp-1", body("exp-1", DRAFT, &greeting()));
    env.send(
        Method::Delete,
        &format!("{BASE}/experiments/exp-1"),
        pending("op-9"),
    );
    env.get_times(&format!("{BASE}/operations/op-9"), 200, pending("op-9"), 1);
    let mut gone = body("exp-1", "EXPERIMENT_STATE_DELETED", &greeting())["experiment"].clone();
    gone["state"] = json!("EXPERIMENT_STATE_DELETED");
    env.get(
        &format!("{BASE}/operations/op-9"),
        200,
        finished("op-9", gone),
    );
    let state = bound(&[("greeting", "exp-1")]);
    let planned = run_plan(&env, nothing(), &state).await;
    assert_eq!(
        resource(&planned, "experiments.greeting").action,
        Action::Remove
    );
    let applied = run_apply(&env, nothing(), state).await;
    assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
    assert_eq!(
        result(&applied, "experiments.greeting").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("experiments.greeting").is_none());
    assert_eq!(env.writes(), ["DELETE /universes/100/experiments/exp-1"]);
    // The operation was polled until it was done, after the DELETE.
    let seq = env.sequence();
    let delete = seq.iter().position(|s| s.starts_with("DELETE")).unwrap();
    let polls: Vec<usize> = seq
        .iter()
        .enumerate()
        .filter(|(_, s)| s.contains("/operations/op-9"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(polls.len(), 2, "{seq:?}");
    assert!(polls.iter().all(|i| *i > delete));
    assert_eq!(env.slept(), [1, 2]);
    env.assert_matched();
}

#[tokio::test]
async fn a_discard_whose_operation_fails_or_never_finishes_keeps_the_experiment_bound() {
    for (name, poll, expected) in [
        (
            "discard-fails",
            failed("op-9", "Not allowed"),
            "operation op-9 failed",
        ),
        (
            "discard-never",
            pending("op-9"),
            "had not finished after 5 minutes. The item may still be on Roblox: its label stays bound",
        ),
    ] {
        let env = Env::new(name);
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.read("exp-1", body("exp-1", DRAFT, &greeting()));
        env.send(
            Method::Delete,
            &format!("{BASE}/experiments/exp-1"),
            pending("op-9"),
        );
        env.get(&format!("{BASE}/operations/op-9"), 200, poll);
        let applied = run_apply(&env, nothing(), bound(&[("greeting", "exp-1")])).await;
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.outcome, Outcome::Failed, "{name}: {one:?}");
        assert!(
            one.error.as_deref().unwrap().contains(expected),
            "{name}: {:?}",
            one.error
        );
        assert_eq!(
            applied.state.resource("experiments.greeting").unwrap().id,
            "exp-1",
            "{name}"
        );
        assert_eq!(env.writes(), ["DELETE /universes/100/experiments/exp-1"]);
    }
}

#[tokio::test]
async fn a_discard_of_an_experiment_roblox_no_longer_has_is_forgotten_after_one_delete() {
    // The read says 404: there is nothing to hold, and the removal finds it gone, as for any kind.
    let env = Env::new("discard-gone");
    env.list(vec![], 0);
    env.get(
        &format!("{BASE}/experiments/exp-1"),
        404,
        json!({"message": "not found"}),
    );
    env.send(
        Method::Delete,
        &format!("{BASE}/experiments/exp-1"),
        json!({}),
    );
    let state = bound(&[("greeting", "exp-1")]);
    let planned = run_plan(&env, nothing(), &state).await;
    assert_eq!(
        resource(&planned, "experiments.greeting").action,
        Action::Remove
    );
}

// ------------------------------------------------------------------------- only drafts are written

/// The states that are held. A `deleted` record is not one of them: it is gone, not held (`gone-when`, in `round38`).
const NOT_DRAFTS: [(&str, &str); 4] = [
    ("EXPERIMENT_STATE_SCHEDULED", "scheduled"),
    ("EXPERIMENT_STATE_RUNNING", "running"),
    ("EXPERIMENT_STATE_COMPLETED", "completed"),
    ("EXPERIMENT_STATE_CANCELLED", "cancelled"),
];

#[tokio::test]
async fn an_update_of_an_experiment_that_is_not_a_draft_is_held_with_the_reason_and_nothing_is_sent()
 {
    for (wire, name) in NOT_DRAFTS {
        let env = Env::new(&format!("held-update-{name}"));
        env.list(vec![row("exp-1", "GreetingTest", wire)], 1);
        env.read("exp-1", body("exp-1", wire, &greeting()));
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, project_of(renamed()), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None, "{name}");
        assert!(one.changes.is_empty(), "{name}");
        let skipped: Vec<&str> = one.skipped.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(skipped, ["name", "exposurePercent"], "{name}");
        for held in &one.skipped {
            assert!(
                held.reason.starts_with(&format!(
                    "held: state is {name}, and rollout writes only while it is draft"
                )),
                "{name}: {}",
                held.reason
            );
        }
        let applied = run_apply(&env, project_of(renamed()), state).await;
        assert!(applied.report.succeeded(), "{name}");
        let one = result(&applied, "experiments.greeting");
        // The plan already holds it, so apply has nothing to try and reports the plan's holds.
        assert_eq!(one.outcome, Outcome::Unchanged, "{name}: {one:?}");
        assert_eq!(one.skipped.len(), 2, "{name}: {one:?}");
        assert!(one.written.is_empty(), "{name}");
        assert_eq!(
            applied.state.resource("experiments.greeting").unwrap().id,
            "exp-1"
        );
        env.assert_no_writes();
    }
}

#[tokio::test]
async fn a_held_experiment_that_the_project_leaves_as_it_is_says_its_state_in_a_note() {
    let env = Env::new("held-note");
    env.list(
        vec![row("exp-1", "GreetingTest", "EXPERIMENT_STATE_RUNNING")],
        1,
    );
    env.read(
        "exp-1",
        body("exp-1", "EXPERIMENT_STATE_RUNNING", &greeting()),
    );
    let state = bound(&[("greeting", "exp-1")]);
    let planned = run_plan(&env, project_of(greeting()), &state).await;
    let one = resource(&planned, "experiments.greeting");
    assert_eq!(one.action, Action::None);
    assert!(one.skipped.is_empty());
    assert_eq!(one.notes.len(), 1, "{:?}", one.notes);
    assert_eq!(one.notes[0].name, "state");
    assert!(
        one.notes[0].text.starts_with("held: state is running"),
        "{}",
        one.notes[0].text
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn a_discard_of_an_experiment_that_has_not_finished_is_held_and_it_stays_bound() {
    // A completed or a cancelled one is finished, and taking it out of the project only forgets it (round 41).
    for (wire, name) in NOT_DRAFTS.into_iter().take(2) {
        let env = Env::new(&format!("held-discard-{name}"));
        env.list(vec![row("exp-1", "GreetingTest", wire)], 1);
        env.read("exp-1", body("exp-1", wire, &greeting()));
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, nothing(), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None, "{name}");
        assert_eq!(one.skipped.len(), 1, "{name}");
        assert_eq!(one.skipped[0].name, "(remove)");
        assert!(
            one.skipped[0].reason.starts_with(&format!(
                "held: state is {name}, and rollout writes only while it is draft"
            )),
            "{name}: {}",
            one.skipped[0].reason
        );
        let applied = run_apply(&env, nothing(), state).await;
        assert!(applied.report.succeeded(), "{name}");
        assert_eq!(
            result(&applied, "experiments.greeting").outcome,
            Outcome::Unchanged,
            "{name}"
        );
        assert_eq!(
            applied.state.resource("experiments.greeting").unwrap().id,
            "exp-1",
            "{name}"
        );
        env.assert_no_writes();
    }
}

#[tokio::test]
async fn a_write_is_held_when_the_state_cannot_be_read_and_nothing_is_sent() {
    // The read answers 500, or has no state, or has a state the definition does not know: three ways a state is unknown.
    let mut no_state = body("exp-1", DRAFT, &greeting());
    no_state["experiment"]
        .as_object_mut()
        .unwrap()
        .remove("state");
    let mut odd_state = body("exp-1", DRAFT, &greeting());
    odd_state["experiment"]["state"] = json!("EXPERIMENT_STATE_SOMETHING_NEW");
    let reads: [(&str, u16, Value); 3] = [
        ("unreadable", 500, json!({"message": "unavailable"})),
        ("missing", 200, no_state),
        ("odd", 200, odd_state),
    ];
    for (name, status, answer) in reads {
        // An update.
        let env = Env::new(&format!("unread-update-{name}"));
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.get(&format!("{BASE}/experiments/exp-1"), status, answer.clone());
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, project_of(renamed()), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None, "{name}");
        assert!(one.changes.is_empty(), "{name}");
        assert!(!one.skipped.is_empty(), "{name}");
        let applied = run_apply(&env, project_of(renamed()), state).await;
        assert_eq!(
            result(&applied, "experiments.greeting").outcome,
            Outcome::Unchanged,
            "{name}"
        );
        env.assert_no_writes();

        // A discard.
        let env = Env::new(&format!("unread-discard-{name}"));
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.get(&format!("{BASE}/experiments/exp-1"), status, answer);
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, nothing(), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None, "{name}");
        assert_eq!(one.skipped[0].name, "(remove)", "{name}");
        assert!(
            one.skipped[0]
                .reason
                .starts_with("held: state could not be read")
                || one.skipped[0].reason.starts_with("held: state is not set"),
            "{name}: {}",
            one.skipped[0].reason
        );
        let applied = run_apply(&env, nothing(), state).await;
        assert_eq!(
            result(&applied, "experiments.greeting").outcome,
            Outcome::Unchanged,
            "{name}"
        );
        assert_eq!(
            applied.state.resource("experiments.greeting").unwrap().id,
            "exp-1"
        );
        env.assert_no_writes();
    }
}

#[tokio::test]
async fn an_experiment_that_left_the_draft_state_after_the_plan_is_not_written() {
    // The plan sees a draft. The guard reads again just before the call and sees it running.
    let env = Env::new("raced-update");
    env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
    env.get_times(
        &format!("{BASE}/experiments/exp-1"),
        200,
        body("exp-1", DRAFT, &greeting()),
        1,
    );
    env.read(
        "exp-1",
        body("exp-1", "EXPERIMENT_STATE_RUNNING", &greeting()),
    );
    let applied = run_apply(&env, project_of(renamed()), bound(&[("greeting", "exp-1")])).await;
    let one = result(&applied, "experiments.greeting");
    assert_eq!(one.outcome, Outcome::Skipped, "{one:?}");
    assert!(
        one.skipped
            .iter()
            .all(|s| s.reason.starts_with("held: state is running")),
        "{:?}",
        one.skipped
    );
    env.assert_no_writes();

    let env = Env::new("raced-discard");
    env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
    env.get_times(
        &format!("{BASE}/experiments/exp-1"),
        200,
        body("exp-1", DRAFT, &greeting()),
        1,
    );
    env.read(
        "exp-1",
        body("exp-1", "EXPERIMENT_STATE_SCHEDULED", &greeting()),
    );
    let applied = run_apply(&env, nothing(), bound(&[("greeting", "exp-1")])).await;
    let one = result(&applied, "experiments.greeting");
    assert_eq!(one.outcome, Outcome::Skipped, "{one:?}");
    assert_eq!(one.skipped[0].name, "(remove)");
    assert!(
        one.skipped[0]
            .reason
            .starts_with("held: state is scheduled")
    );
    assert_eq!(
        applied.state.resource("experiments.greeting").unwrap().id,
        "exp-1"
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn a_project_with_a_draft_and_a_running_experiment_writes_the_draft_and_only_reports_the_other()
 {
    let env = Env::new("mixed");
    env.list(
        vec![
            row("exp-1", "GreetingTest", DRAFT),
            row("exp-2", "LayoutTest", "EXPERIMENT_STATE_RUNNING"),
        ],
        2,
    );
    env.get_times(
        &format!("{BASE}/experiments/exp-1"),
        200,
        body("exp-1", DRAFT, &greeting()),
        2,
    );
    env.read("exp-1", body("exp-1", DRAFT, &renamed()));
    env.read(
        "exp-2",
        body("exp-2", "EXPERIMENT_STATE_RUNNING", &layout()),
    );
    env.send(
        Method::Patch,
        &format!("{BASE}/experiments/exp-1"),
        finished(
            "op-7",
            body("exp-1", DRAFT, &renamed())["experiment"].clone(),
        ),
    );
    let mut other = layout();
    other["exposurePercent"] = json!(90);
    let project = json!({"experiments": {"greeting": renamed(), "layout": other}});
    let applied = run_apply(
        &env,
        project,
        bound(&[("greeting", "exp-1"), ("layout", "exp-2")]),
    )
    .await;
    assert_eq!(
        result(&applied, "experiments.greeting").outcome,
        Outcome::Updated
    );
    assert_eq!(
        result(&applied, "experiments.layout").outcome,
        Outcome::Unchanged
    );
    assert!(!result(&applied, "experiments.layout").skipped.is_empty());
    assert_eq!(env.writes(), ["PATCH /universes/100/experiments/exp-1"]);
}

// --------------------------------------------------------------------------------------- import

#[tokio::test]
async fn import_binds_what_the_list_shows_writes_it_to_the_project_and_leaves_discarded_records_out()
 {
    let env = Env::new("import");
    env.list(
        vec![
            row("exp-1", "GreetingTest", DRAFT),
            row("exp-2", "LayoutTest", DRAFT),
            row("exp-3", "Old test", "EXPERIMENT_STATE_RUNNING"),
            row("exp-4", "Discarded test", "EXPERIMENT_STATE_DELETED"),
        ],
        4,
    );
    env.read("exp-1", body("exp-1", DRAFT, &greeting()));
    env.read("exp-2", body("exp-2", DRAFT, &layout()));
    env.read(
        "exp-3",
        body("exp-3", "EXPERIMENT_STATE_RUNNING", &layout()),
    );
    let imported = run_import(&env, &State::new()).await;
    // A discarded record is not an experiment of the project: it is not bound, and nothing is written for it.
    let mut addresses: Vec<&str> = imported
        .bindings
        .iter()
        .map(|b| b.address.as_str())
        .collect();
    addresses.sort_unstable();
    assert_eq!(
        addresses,
        [
            "experiments.greetingTest",
            "experiments.layoutTest",
            "experiments.oldTest"
        ]
    );
    let ids: Vec<&str> = imported.bindings.iter().map(|b| b.id.as_str()).collect();
    assert!(!ids.contains(&"exp-4"), "{ids:?}");
    let written = imported.sections["experiments"].as_object().unwrap();
    assert_eq!(written.len(), 3);
    let greeting_written = &written["greetingTest"];
    assert_eq!(greeting_written["name"], json!("GreetingTest"));
    assert_eq!(greeting_written["exposurePercent"], json!(20));
    assert_eq!(greeting_written["productType"], json!("inGameConfigs"));
    assert_eq!(
        greeting_written["universeGoalMetric"],
        json!("day1Retention")
    );
    assert_eq!(greeting_written["inGameConfigVariants"], variants());
    assert_eq!(greeting_written["targetingRule"], targeting());
    // The state is the lifecycle the project declares, so it is written as Roblox has it for an experiment that has
    // been moved: a running experiment is bound and written like the drafts, with `state: running`; every later write
    // to it other than a move of its lifecycle is held. A draft is what an experiment is until it is moved, so import
    // leaves its `state` out (round 41).
    assert!(
        greeting_written.get("state").is_none(),
        "{greeting_written:?}"
    );
    assert_eq!(written["oldTest"]["state"], json!("running"));
    assert_eq!(written["oldTest"]["name"], json!("LayoutTest"));
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    env.assert_no_writes();
}

#[tokio::test]
async fn after_an_import_the_plan_has_nothing_to_change_and_an_edit_of_the_running_one_is_held() {
    let env = Env::new("import-plan");
    env.list(
        vec![
            row("exp-1", "GreetingTest", DRAFT),
            row("exp-3", "Old test", "EXPERIMENT_STATE_RUNNING"),
        ],
        2,
    );
    env.read("exp-1", body("exp-1", DRAFT, &greeting()));
    env.read(
        "exp-3",
        body("exp-3", "EXPERIMENT_STATE_RUNNING", &layout()),
    );
    let imported = run_import(&env, &State::new()).await;
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let project = json!({"experiments": imported.sections["experiments"].clone()});
    let planned = run_plan(&env, project.clone(), &state).await;
    for one in &planned.resources {
        assert_eq!(
            one.action,
            Action::None,
            "{}: {:?}",
            one.address,
            one.skipped
        );
        assert!(one.skipped.is_empty(), "{}: {:?}", one.address, one.skipped);
    }
    // Editing the running experiment in the project is held, with its state.
    let mut edited = project;
    edited["experiments"]["oldTest"]["exposurePercent"] = json!(99);
    let planned = run_plan(&env, edited, &state).await;
    let held = resource(&planned, "experiments.oldTest");
    assert_eq!(held.action, Action::None);
    assert_eq!(held.skipped[0].name, "exposurePercent");
    assert!(held.skipped[0].reason.starts_with("held: state is running"));
    env.assert_no_writes();
}

// ------------------------------------------------------------------------- a draft left alone

#[tokio::test]
async fn the_plan_reads_the_state_of_a_draft_it_leaves_alone_without_asking_for_a_change() {
    let env = Env::new("draft-clean");
    env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
    env.read("exp-1", body("exp-1", DRAFT, &greeting()));
    let planned = run_plan(
        &env,
        project_of(greeting()),
        &bound(&[("greeting", "exp-1")]),
    )
    .await;
    let one = resource(&planned, "experiments.greeting");
    assert_eq!(one.action, Action::None);
    assert!(one.skipped.is_empty() && one.notes.is_empty() && one.changes.is_empty());
    env.assert_no_writes();
}

// ------------------------------------------------------------------------------ what Roblox checks first

/// A project whose control names no value, and whose config key is one the project's own `configs` publishes.
fn control_without_value() -> Value {
    let mut project = greeting();
    project["inGameConfigVariants"] = json!([
        {
            "variantMeta": {"label": "control", "isBaseline": true, "weight": 50},
            "configEntry": {"key": "rolloutTest"}
        },
        {
            "variantMeta": {"label": "friendly", "isBaseline": false, "weight": 50},
            "configEntry": {"key": "rolloutTest", "entryValue": "Hi there!"}
        }
    ]);
    project["name"] = json!("rolloutTestA");
    project["durationSeconds"] = json!(1_209_600);
    project
}

#[tokio::test]
async fn an_apply_with_a_new_config_key_and_an_experiment_that_uses_it_publishes_the_config_first()
{
    let env = Env::new("config-first");
    let config = "/configs/universes/100/repositories/InExperienceConfig".to_owned();
    // The repository has nothing published: its read answers 404 and the plan creates it.
    env.get(&config, 404, json!({"message": "not found"}));
    env.send(
        Method::Put,
        &format!("{config}/draft:overwrite"),
        json!({"draftHash": "h1"}),
    );
    env.send(Method::Post, &format!("{config}/publish"), json!({}));
    env.list(vec![], 0);
    env.send(
        Method::Post,
        &format!("{BASE}/experiments"),
        pending("op-1"),
    );
    let project = control_without_value();
    env.get(
        &format!("{BASE}/operations/op-1"),
        200,
        finished("op-1", json!({"id": "exp-1"})),
    );
    let defs = vec![definition("config"), definition("experiment")];
    let sections = sections(json!({
        "configs": {"InExperienceConfig": {"entries": {"rolloutTest": "x"}}},
        "experiments": {"greeting": project}
    }));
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
            written_at: "2026-12-04T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let store = MemoryStore::new();
    let mut state = State::new();
    let mut version = None;
    let report = apply(&env.client, &input, &mut state, &mut version, &store)
        .await
        .unwrap();
    let outcomes: Vec<(String, Outcome)> = report
        .resources
        .iter()
        .map(|r| (r.address.clone(), r.outcome))
        .collect();
    assert!(
        outcomes.iter().all(|(_, o)| *o == Outcome::Created),
        "{outcomes:?} {:?}",
        report
            .resources
            .iter()
            .map(|r| r.error.clone())
            .collect::<Vec<_>>()
    );
    let writes = env.writes();
    assert_eq!(writes.len(), 3, "{writes:?}");
    assert!(
        writes[0].contains("InExperienceConfig/draft:overwrite"),
        "{writes:?}"
    );
    assert!(
        writes[1].contains("InExperienceConfig/publish"),
        "{writes:?}"
    );
    assert!(writes[2].contains("/experiments"), "{writes:?}");
    // The control was sent with no value.
    let sent = env.body_of(Method::Post, "/experiments");
    let control =
        &sent["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"][0];
    assert!(
        control["configEntry"].get("entryValue").is_none(),
        "{control}"
    );
}

#[tokio::test]
async fn a_name_roblox_would_refuse_stops_the_plan_and_the_apply_before_anything_is_sent() {
    for (name, text) in [
        (json!("rollout test A"), "' ' at position 8"),
        (json!("9lives"), "first character must be a letter"),
        (json!("a".repeat(101)), "at most 100 characters"),
    ] {
        let env = Env::new("bad-name");
        env.list(vec![], 0);
        let mut project = control_without_value();
        project["name"] = name;
        let defs = definitions();
        let sections = sections(json!({"experiments": {"greeting": project}}));
        let error = plan(
            &env.client,
            &PlanInput {
                definitions: &defs,
                sections: &sections,
                state: &State::new(),
                universe: "100",
                project_dir: &env.dir,
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("experiments.greeting.name"), "{error}");
        assert!(error.contains(text), "{error}");
        assert!(error.contains("Roblox's message, 2026-12-04"), "{error}");
        env.assert_no_writes();
    }
}

#[tokio::test]
async fn a_duration_or_an_exposure_out_of_range_stops_the_plan_before_anything_is_sent() {
    for (property, value, text) in [
        ("durationSeconds", json!(86_400), "at least 1209600"),
        ("durationSeconds", json!(5_184_001), "at most 5184000"),
        ("exposurePercent", json!(101), "at most 100"),
        ("exposurePercent", json!(-1), "at least 0"),
    ] {
        let env = Env::new("bad-number");
        env.list(vec![], 0);
        let mut project = control_without_value();
        project[property] = value;
        let defs = definitions();
        let sections = sections(json!({"experiments": {"greeting": project}}));
        let error = plan(
            &env.client,
            &PlanInput {
                definitions: &defs,
                sections: &sections,
                state: &State::new(),
                universe: "100",
                project_dir: &env.dir,
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(
            error.contains(&format!("experiments.greeting.{property}")),
            "{error}"
        );
        assert!(error.contains(text), "{error}");
        env.assert_no_writes();
    }
}

#[tokio::test]
async fn a_name_and_a_duration_roblox_took_plan_a_create() {
    let env = Env::new("good-values");
    env.list(vec![], 0);
    let next = run_plan(
        &env,
        json!({"experiments": {"greeting": control_without_value()}}),
        &State::new(),
    )
    .await;
    assert_eq!(
        resource(&next, "experiments.greeting").action,
        Action::Create
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn variants_read_back_with_the_empty_fields_roblox_adds_are_no_change() {
    let env = Env::new("empty-fields");
    let project = control_without_value();
    let mut read = body("exp-1", DRAFT, &project);
    read["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"] = json!([
        {"variantMeta": {"variantId": "", "label": "control", "isBaseline": true, "weight": 50},
         "configEntry": {"key": "rolloutTest", "entryValue": null, "description": ""}},
        {"variantMeta": {"variantId": "", "label": "friendly", "isBaseline": false, "weight": 50},
         "configEntry": {"key": "rolloutTest", "entryValue": "Hi there!", "description": ""}}
    ]);
    env.list(vec![row("exp-1", "rolloutTestA", DRAFT)], 1);
    env.read("exp-1", read);
    let next = run_plan(
        &env,
        json!({"experiments": {"greeting": project}}),
        &bound(&[("greeting", "exp-1")]),
    )
    .await;
    let rp = resource(&next, "experiments.greeting");
    assert_eq!(rp.action, Action::None, "{:?}", rp.changes);
    assert!(rp.changes.is_empty());
    env.assert_no_writes();
}

// ------------------------------------------------------------------ round 38: what the thirty-third reading found

mod round38 {
    use super::*;

    const STARTING: &str = "OPERATIONAL_STATUS_STARTING";
    const DELETED: &str = "EXPERIMENT_STATE_DELETED";

    fn with_status(state: &str, status: &str) -> Value {
        let mut read = body("exp-1", state, &greeting());
        read["experiment"]["operationalStatus"] = json!(status);
        read
    }

    // ---- finding 1: the guard reads operationalStatus too

    #[tokio::test]
    async fn a_draft_whose_start_is_in_flight_is_held_by_the_plan_and_the_apply_for_an_edit() {
        let env = Env::new("r38-starting-edit");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.read("exp-1", with_status(DRAFT, STARTING));
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, project_of(renamed()), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None);
        assert!(!one.skipped.is_empty());
        assert!(
            one.skipped[0]
                .reason
                .starts_with("held: operationalStatus is starting"),
            "{}",
            one.skipped[0].reason
        );
        let applied = run_apply(&env, project_of(renamed()), state).await;
        assert!(applied.report.succeeded());
        assert!(env.writes().is_empty(), "{:?}", env.writes());
    }

    #[tokio::test]
    async fn a_draft_whose_start_is_in_flight_is_held_by_the_plan_and_the_apply_for_a_discard() {
        let env = Env::new("r38-starting-discard");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.read("exp-1", with_status(DRAFT, STARTING));
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, nothing(), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None);
        assert_eq!(one.skipped[0].name, "(remove)");
        assert!(
            one.skipped[0]
                .reason
                .starts_with("held: operationalStatus is starting"),
            "{}",
            one.skipped[0].reason
        );
        let applied = run_apply(&env, nothing(), state).await;
        assert!(env.writes().is_empty(), "{:?}", env.writes());
        assert_eq!(
            applied.state.resource("experiments.greeting").unwrap().id,
            "exp-1"
        );
    }

    #[tokio::test]
    async fn a_start_that_begins_after_the_plan_is_held_by_the_apply() {
        let env = Env::new("r38-raced-starting");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            body("exp-1", DRAFT, &greeting()),
            1,
        );
        env.read("exp-1", with_status(DRAFT, STARTING));
        let applied = run_apply(&env, project_of(renamed()), bound(&[("greeting", "exp-1")])).await;
        assert_eq!(
            result(&applied, "experiments.greeting").outcome,
            Outcome::Skipped
        );
        assert!(env.writes().is_empty(), "{:?}", env.writes());
    }

    #[tokio::test]
    async fn a_draft_that_is_ready_or_has_no_status_is_written() {
        for status in [Some("OPERATIONAL_STATUS_READY"), None] {
            let env = Env::new("r38-ready");
            env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
            let mut read = body("exp-1", DRAFT, &greeting());
            if let Some(status) = status {
                read["experiment"]["operationalStatus"] = json!(status);
            }
            env.read("exp-1", read.clone());
            env.send(
                Method::Patch,
                &format!("{BASE}/experiments/exp-1"),
                finished("op-7", read["experiment"].clone()),
            );
            let planned = run_plan(
                &env,
                project_of(renamed()),
                &bound(&[("greeting", "exp-1")]),
            )
            .await;
            assert_eq!(
                resource(&planned, "experiments.greeting").action,
                Action::Update,
                "{status:?}"
            );
            let applied =
                run_apply(&env, project_of(renamed()), bound(&[("greeting", "exp-1")])).await;
            assert_eq!(
                env.writes(),
                ["PATCH /universes/100/experiments/exp-1"],
                "{status:?}"
            );
            assert!(applied.report.succeeded());
        }
    }

    // ---- finding 2: an item that is gone is gone

    #[tokio::test]
    async fn a_removal_whose_read_says_404_is_forgotten_in_one_apply() {
        let env = Env::new("r38-404");
        env.list(vec![], 0);
        env.get(
            &format!("{BASE}/experiments/exp-1"),
            404,
            json!({"message": "not found"}),
        );
        env.send(
            Method::Delete,
            &format!("{BASE}/experiments/exp-1"),
            json!({}),
        );
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, nothing(), &state).await;
        assert_eq!(
            resource(&planned, "experiments.greeting").action,
            Action::Remove
        );
        let applied = run_apply(&env, nothing(), state).await;
        assert!(applied.report.succeeded());
        assert!(
            applied.state.resource("experiments.greeting").is_none(),
            "the label is still bound"
        );
        let again = run_plan(&env, nothing(), &applied.state).await;
        assert!(!again.has_changes());
    }

    #[tokio::test]
    async fn a_discard_that_finished_after_the_wait_is_forgotten_by_the_next_run() {
        let env = Env::new("r38-late-1");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.read("exp-1", body("exp-1", DRAFT, &greeting()));
        env.send(
            Method::Delete,
            &format!("{BASE}/experiments/exp-1"),
            pending("op-9"),
        );
        env.get(&format!("{BASE}/operations/op-9"), 200, pending("op-9"));
        let first = run_apply(&env, nothing(), bound(&[("greeting", "exp-1")])).await;
        assert_eq!(
            result(&first, "experiments.greeting").outcome,
            Outcome::Failed
        );
        assert!(first.state.resource("experiments.greeting").is_some());

        // The discard finished after the wait: the read shows the record Roblox keeps.
        let env = Env::new("r38-late-2");
        env.list(vec![], 0);
        env.read("exp-1", body("exp-1", DELETED, &greeting()));
        let planned = run_plan(&env, nothing(), &first.state).await;
        assert_eq!(
            resource(&planned, "experiments.greeting").action,
            Action::Remove
        );
        let second = run_apply(&env, nothing(), first.state.clone()).await;
        assert!(second.report.succeeded());
        assert!(second.state.resource("experiments.greeting").is_none());
        assert!(env.writes().is_empty(), "{:?}", env.writes());
        let third = run_plan(&env, nothing(), &second.state).await;
        assert!(!third.has_changes());
    }

    #[tokio::test]
    async fn a_label_the_project_names_that_is_bound_to_a_deleted_record_is_said_to_be_gone() {
        let env = Env::new("r38-deleted-in-project");
        env.list(vec![], 0);
        env.read("exp-1", body("exp-1", DELETED, &greeting()));
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, project_of(renamed()), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None);
        assert!(!one.skipped.is_empty());
        assert!(
            one.skipped[0].reason.contains("Roblox no longer has"),
            "{}",
            one.skipped[0].reason
        );
        // A person has to settle it: it is a note, so the unattended job stops, and it says how.
        let notes = planned.held_record_notes();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("rollout state unbind experiments.greeting"));
        let applied = run_apply(&env, project_of(renamed()), state).await;
        assert!(env.writes().is_empty(), "{:?}", env.writes());
        assert!(applied.state.resource("experiments.greeting").is_some());
    }

    #[tokio::test]
    async fn an_update_of_an_experiment_whose_read_says_404_is_not_sent() {
        let env = Env::new("r38-404-update");
        env.list(vec![], 0);
        env.get(
            &format!("{BASE}/experiments/exp-1"),
            404,
            json!({"message": "not found"}),
        );
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, project_of(renamed()), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert!(
            one.skipped
                .iter()
                .all(|s| s.reason.contains("Roblox no longer has")),
            "{:?}",
            one.skipped
        );
        assert!(!one.skipped.is_empty());
        let applied = run_apply(&env, project_of(renamed()), state).await;
        assert!(env.writes().is_empty(), "{:?}", env.writes());
        assert!(applied.state.resource("experiments.greeting").is_some());
    }

    // ---- finding 3: the whole PATCH carries fresh values

    #[tokio::test]
    async fn the_whole_patch_sends_the_values_the_guard_read_for_what_the_project_leaves_out() {
        let env = Env::new("r38-stale-whole");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        // The plan's read.
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            body("exp-1", DRAFT, &greeting()),
            1,
        );
        // Every read after it: a colleague set the duration to 21 days in the Creator Hub.
        let mut edited = greeting();
        edited["durationSeconds"] = json!(1_814_400);
        env.read("exp-1", body("exp-1", DRAFT, &edited));
        env.send(
            Method::Patch,
            &format!("{BASE}/experiments/exp-1"),
            finished("op-7", body("exp-1", DRAFT, &edited)["experiment"].clone()),
        );
        let mut project = greeting();
        project.as_object_mut().unwrap().remove("durationSeconds");
        project["name"] = json!("GreetingTestV2");
        let applied = run_apply(&env, project_of(project), bound(&[("greeting", "exp-1")])).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        let sent = env.body_of(Method::Patch, "/experiments/exp-1");
        assert_eq!(sent["durationSeconds"], json!(1_814_400), "{sent}");
    }

    // ---- finding 4: a hold is a note

    #[tokio::test]
    async fn a_held_update_and_a_held_removal_are_notes_of_the_plan() {
        let env = Env::new("r38-note-update");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.read(
            "exp-1",
            body("exp-1", "EXPERIMENT_STATE_RUNNING", &greeting()),
        );
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, project_of(renamed()), &state).await;
        let notes = planned.held_record_notes();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with("experiments.greeting: held: state is running"),
            "{notes:?}"
        );

        let env = Env::new("r38-note-remove");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.read(
            "exp-1",
            body("exp-1", "EXPERIMENT_STATE_RUNNING", &greeting()),
        );
        let planned = run_plan(&env, nothing(), &state).await;
        let notes = planned.held_record_notes();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with("experiments.greeting: held: state is running"),
            "{notes:?}"
        );
    }

    #[tokio::test]
    async fn an_item_left_alone_that_is_not_a_draft_is_no_note_for_the_job() {
        let env = Env::new("r38-note-none");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.read(
            "exp-1",
            body("exp-1", "EXPERIMENT_STATE_RUNNING", &greeting()),
        );
        let planned = run_plan(
            &env,
            project_of(greeting()),
            &bound(&[("greeting", "exp-1")]),
        )
        .await;
        assert!(planned.held_record_notes().is_empty());
    }
}

// ---- round 39: the thirty-fourth reading's findings

mod round39 {
    use super::*;

    const RUNNING: &str = "EXPERIMENT_STATE_RUNNING";

    /// The read of a running experiment rollout made as a draft and a person started: Roblox gave each variant its ID.
    fn started(project: &Value) -> Value {
        let mut read = body("exp-1", RUNNING, project);
        read["experiment"]["operationalStatus"] = json!("OPERATIONAL_STATUS_READY");
        read["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"] = json!([
            {"variantMeta": {"variantId": "9001", "label": "control", "isBaseline": true, "weight": 50},
             "configEntry": {"key": "rolloutTest", "entryValue": null, "description": ""}},
            {"variantMeta": {"variantId": "9002", "label": "friendly", "isBaseline": false, "weight": 50},
             "configEntry": {"key": "rolloutTest", "entryValue": "Hi there!", "description": ""}}
        ]);
        read
    }

    // Decision 1: a field the plan read as unset, and that Roblox has by the time of the call, goes in the whole PATCH.
    #[tokio::test]
    async fn a_field_set_after_the_plan_is_sent_in_the_whole_patch() {
        let env = Env::new("r39-appeared");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        let mut at_plan = greeting();
        at_plan.as_object_mut().unwrap().remove("description");
        at_plan.as_object_mut().unwrap().remove("targetingRule");
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            body("exp-1", DRAFT, &at_plan),
            1,
        );
        // Every read after the plan's: a colleague added a description and a targeting rule in the Creator Hub.
        let later = greeting();
        env.read("exp-1", body("exp-1", DRAFT, &later));
        env.send(
            Method::Patch,
            &format!("{BASE}/experiments/exp-1"),
            finished("op-7", body("exp-1", DRAFT, &later)["experiment"].clone()),
        );
        let project = json!({"name": "GreetingTestV2"});
        let applied = run_apply(&env, project_of(project), bound(&[("greeting", "exp-1")])).await;
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
        let sent = env.body_of(Method::Patch, "/experiments/exp-1");
        assert_eq!(sent["description"], later["description"], "{sent}");
        assert_eq!(
            sent["targetingCriteria"]["rule"]["tokens"],
            targeting(),
            "{sent}"
        );
        assert_eq!(sent["exposurePercent"], json!(20));
    }

    // Decision 1: a field the fresh read cannot give is not guessed: the update is held.
    #[tokio::test]
    async fn a_field_the_fresh_read_cannot_give_holds_the_whole_patch() {
        let env = Env::new("r39-unreadable");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        let mut at_plan = greeting();
        at_plan.as_object_mut().unwrap().remove("description");
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            body("exp-1", DRAFT, &at_plan),
            1,
        );
        // After the plan, the description reads as an object, which a text field cannot be.
        let mut later = body("exp-1", DRAFT, &greeting());
        later["experiment"]["description"] = json!({"unexpected": true});
        env.read("exp-1", later);
        env.send(
            Method::Patch,
            &format!("{BASE}/experiments/exp-1"),
            finished(
                "op-7",
                body("exp-1", DRAFT, &greeting())["experiment"].clone(),
            ),
        );
        let project = json!({"name": "GreetingTestV2"});
        let applied = run_apply(&env, project_of(project), bound(&[("greeting", "exp-1")])).await;
        let one = result(&applied, "experiments.greeting");
        assert_ne!(one.outcome, Outcome::Updated, "{one:?}");
        assert!(
            env.writes().iter().all(|w| !w.starts_with("PATCH")),
            "{:?}",
            env.writes()
        );
    }

    // Decision 2: the IDs Roblox gave a started experiment's variants are no change, and no note.
    #[tokio::test]
    async fn a_started_experiment_rollout_made_and_the_project_leaves_is_no_change_and_no_note() {
        let env = Env::new("r39-started");
        let project = control_without_value();
        env.list(vec![row("exp-1", "rolloutTestA", RUNNING)], 1);
        env.read("exp-1", started(&project));
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, json!({"experiments": {"greeting": project}}), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert!(one.skipped.is_empty(), "{:?}", one.skipped);
        assert!(one.changes.is_empty(), "{:?}", one.changes);
        assert!(planned.held_record_notes().is_empty());
        assert!(!planned.has_changes());
        env.assert_no_writes();
    }

    // Decision 2: an edit of that started experiment is still a held write, with its note.
    #[tokio::test]
    async fn an_edit_of_a_started_experiment_is_still_a_held_write_and_a_note() {
        let env = Env::new("r39-started-edit");
        let project = control_without_value();
        let mut edited = project.clone();
        edited["inGameConfigVariants"][1]["variantMeta"]["weight"] = json!(40);
        env.list(vec![row("exp-1", "rolloutTestA", RUNNING)], 1);
        env.read("exp-1", started(&project));
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, json!({"experiments": {"greeting": edited}}), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.skipped.len(), 1, "{:?}", one.skipped);
        assert_eq!(one.skipped[0].name, "inGameConfigVariants");
        let notes = planned.held_record_notes();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with("experiments.greeting: held: state is running"),
            "{notes:?}"
        );
        env.assert_no_writes();
    }

    // Decision 4: a name the rule refuses that Roblox already has, and the project says as Roblox has it, is not sent,
    // so it is not judged.
    #[tokio::test]
    async fn a_value_equal_to_what_roblox_has_is_not_judged_by_the_rule() {
        let env = Env::new("r39-equal");
        let mut running = layout();
        running["name"] = json!("Old test");
        env.list(vec![row("exp-3", "Old test", RUNNING)], 1);
        env.read("exp-3", body("exp-3", RUNNING, &running));
        let state = bound(&[("old", "exp-3")]);
        let planned = run_plan(&env, json!({"experiments": {"old": running}}), &state).await;
        assert!(!planned.has_changes());
        env.assert_no_writes();
    }

    // Decision 4: a value that differs from Roblox's, and that the rule refuses, still stops the plan.
    #[tokio::test]
    async fn a_value_that_would_be_sent_and_the_rule_refuses_still_stops_the_plan() {
        let env = Env::new("r39-differs");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.read("exp-1", body("exp-1", DRAFT, &greeting()));
        let mut project = greeting();
        project["name"] = json!("Greeting test");
        let defs = definitions();
        let sections = sections(project_of(project));
        let error = plan(
            &env.client,
            &PlanInput {
                definitions: &defs,
                sections: &sections,
                state: &bound(&[("greeting", "exp-1")]),
                universe: "100",
                project_dir: &env.dir,
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("experiments.greeting.name"), "{error}");
        assert!(error.contains("Roblox's message, 2026-12-04"), "{error}");
        env.assert_no_writes();
    }

    // Decision 4: import writes the name as Roblox has it, and says that the rule refuses it.
    #[tokio::test]
    async fn import_of_a_value_the_rule_refuses_writes_it_as_roblox_has_it_and_says_so() {
        let env = Env::new("r39-import-name");
        let mut running = layout();
        running["name"] = json!("Old test");
        env.list(
            vec![
                row("exp-1", "GreetingTest", DRAFT),
                row("exp-3", "Old test", RUNNING),
            ],
            2,
        );
        env.read("exp-1", body("exp-1", DRAFT, &greeting()));
        env.read("exp-3", body("exp-3", RUNNING, &running));
        let imported = run_import(&env, &State::new()).await;
        let written = imported.sections["experiments"].as_object().unwrap();
        assert_eq!(written["oldTest"]["name"], json!("Old test"));
        let notes: Vec<_> = imported
            .notes
            .iter()
            .filter(|n| n.property == "name")
            .collect();
        assert_eq!(notes.len(), 1, "{:?}", imported.notes);
        assert_eq!(notes[0].address, "experiments.oldTest");
        assert!(notes[0].text.contains("refuses"), "{}", notes[0].text);
        assert!(
            notes[0].text.contains("Roblox's message, 2026-12-04"),
            "{}",
            notes[0].text
        );
        // A name the rule takes draws no note.
        assert!(
            imported
                .notes
                .iter()
                .all(|n| n.address != "experiments.greetingTest")
        );
    }
}

// The 404 rule of the guard does not apply to a kind whose removal says `not-found-is-not-gone`.
mod round39_ad {
    use super::*;

    async fn run(patched: bool) -> (Plan, Vec<String>, State) {
        let env = Env::new(if patched {
            "r39-ad-patched"
        } else {
            "r39-ad-plain"
        });
        let patch = json!({"only-when": {"property": "status", "is": ["paused"], "text": "only a paused campaign is edited from CI"}});
        let all = if patched {
            rollout_resources::builtin_with_patches(&[("adCampaign", &patch)]).unwrap()
        } else {
            rollout_resources::builtin_with_patches(&[]).unwrap()
        };
        let defs: Vec<Definition> = all.into_iter().filter(|d| d.kind == "adCampaign").collect();
        env.get(
            "/ads-management/v1/campaigns/555",
            404,
            json!({"message": "not found"}),
        );
        env.transport.route_json(
            Method::Patch,
            "/ads-management/v1/campaigns/555",
            404,
            json!({"message": "not found"}),
        );
        env.get(
            "/ads-management/v1/campaigns?",
            200,
            json!({"campaigns": []}),
        );
        let mut state = State::new();
        state.bind("adCampaigns.summer", "555");
        let sections = sections(json!({}));
        let planned = plan(
            &env.client,
            &PlanInput {
                definitions: &defs,
                sections: &sections,
                state: &state,
                universe: "100",
                project_dir: &env.dir,
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await
        .unwrap();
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
                written_at: "2026-12-04T00:00:00Z",
                lock_owner: "me",
                now: 1_000,
                lock_seconds: 600,
            },
        };
        let store = MemoryStore::new();
        let mut after = state.clone();
        let mut version = None;
        apply(&env.client, &input, &mut after, &mut version, &store)
            .await
            .unwrap();
        let writes: Vec<String> = env
            .transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .map(|r| format!("{} {}", r.method, r.url))
            .collect();
        (planned, writes, after)
    }

    #[tokio::test]
    async fn a_guard_from_a_patch_still_sends_the_cancel_when_the_read_says_404() {
        let (planned, writes, after) = run(true).await;
        let rp = planned
            .resources
            .iter()
            .find(|r| r.address == "adCampaigns.summer")
            .unwrap();
        assert_eq!(rp.action, Action::Remove, "{:?}", rp.notes);
        assert_eq!(writes.len(), 1, "{writes:?}");
        // The cancel was answered 404, which for a campaign is not "gone": it stays bound.
        assert!(after.resource("adCampaigns.summer").is_some());

        let (_, plain_writes, plain_after) = run(false).await;
        assert_eq!(plain_writes, writes);
        assert!(plain_after.resource("adCampaigns.summer").is_some());
    }
}

// ---- the lifecycle: start, schedule and complete, chosen by the value of `state`

mod lifecycle {
    use super::*;

    const RUNNING: &str = "EXPERIMENT_STATE_RUNNING";
    const SCHEDULED: &str = "EXPERIMENT_STATE_SCHEDULED";
    const COMPLETED: &str = "EXPERIMENT_STATE_COMPLETED";
    const CANCELLED: &str = "EXPERIMENT_STATE_CANCELLED";
    const READY: &str = "OPERATIONAL_STATUS_READY";
    const START: &str = "POST /universes/100/experiments/exp-1:start";
    const SCHEDULE: &str = "POST /universes/100/experiments/exp-1:schedule";
    const COMPLETE: &str = "POST /universes/100/experiments/exp-1:complete";
    const AT: &str = "2027-01-15T12:00:00Z";

    /// What the project says of the experiment, with the lifecycle it declares.
    fn declared(state: &str) -> Value {
        let mut one = greeting();
        one["state"] = json!(state);
        project_of(one)
    }

    fn declared_with(state: &str, more: Value) -> Value {
        let mut project = declared(state);
        for (key, value) in more.as_object().cloned().unwrap_or_default() {
            project["experiments"]["greeting"][key] = value;
        }
        project
    }

    /// What Roblox reads of the experiment in a state, at rest (the operational status ready) or as given.
    pub(super) fn read_in(state: &str, status: Option<&str>) -> Value {
        let mut read = body("exp-1", state, &greeting());
        if let Some(status) = status {
            read["experiment"]["operationalStatus"] = json!(status);
        }
        read
    }

    /// The variants as Roblox reads them once the experiment runs: each has its ID, which the project never writes.
    pub(super) fn with_ids(mut read: Value, ids: [&str; 2]) -> Value {
        let variants = &mut read["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]
            ["variants"];
        for (index, id) in ids.iter().enumerate() {
            variants[index]["variantMeta"]["variantId"] = json!(id);
        }
        read
    }

    fn running() -> Value {
        with_ids(read_in(RUNNING, Some(READY)), ["9001", "9002"])
    }

    /// The operation a move starts, finished at once.
    fn done(env: &Env, call: &str, operation: &str) {
        env.send(
            Method::Post,
            &format!("{BASE}/experiments/exp-1:{call}"),
            pending(operation),
        );
        env.get(
            &format!("{BASE}/operations/{operation}"),
            200,
            finished(operation, json!({"id": "exp-1"})),
        );
    }

    async fn plan_of(env: &Env, project: Value) -> Plan {
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        run_plan(env, project, &bound(&[("greeting", "exp-1")])).await
    }

    #[tokio::test]
    async fn a_draft_is_started_by_the_start_call_which_is_waited_for() {
        let env = Env::new("lc-start");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        // Drafts at rest for the plan, the apply's own plan, the kind's guard and the guard of the call; then the read
        // that confirms.
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            read_in(DRAFT, Some(READY)),
            4,
        );
        env.read("exp-1", running());
        done(&env, "start", "op-start");
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, declared("running"), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Update);
        assert_eq!(one.changes.len(), 1, "{one:?}");
        assert_eq!(one.changes[0].name, "state");
        assert_eq!(one.changes[0].to, json!("running"));
        assert!(one.skipped.is_empty() && one.notes.is_empty(), "{one:?}");
        assert!(env.writes().is_empty());
        let applied = run_apply(&env, declared("running"), state).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
        assert_eq!(one.written, ["state"]);
        assert!(one.unconfirmed.is_empty(), "{:?}", one.unconfirmed);
        assert_eq!(env.writes(), [START]);
        // The call has no body, and the operation it answers with was polled until it was done.
        let start = env
            .requests()
            .into_iter()
            .find(|r| r.method == Method::Post)
            .unwrap();
        assert!(start.body.is_none(), "{:?}", start.body);
        assert!(
            env.sequence()
                .iter()
                .any(|s| s == "GET /operations/op-start")
        );
        env.assert_matched();
    }

    /// `n` reads of the experiment as it is, and then every read as it is after the move.
    fn reads(env: &Env, before: Value, n: usize, after: Value) {
        env.get_times(&format!("{BASE}/experiments/exp-1"), 200, before, n);
        env.read("exp-1", after);
    }

    #[tokio::test]
    async fn a_draft_is_scheduled_by_the_schedule_call_with_the_start_time_in_its_body() {
        let env = Env::new("lc-schedule");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        let mut after = read_in(SCHEDULED, Some(READY));
        after["experiment"]["scheduledTime"] = json!(AT);
        reads(&env, read_in(DRAFT, Some(READY)), 4, after);
        done(&env, "schedule", "op-schedule");
        let project = declared_with("scheduled", json!({"scheduledStartTime": AT}));
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, project.clone(), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Update);
        // The time goes with the move and is no change of its own.
        assert_eq!(one.changes.len(), 1, "{one:?}");
        assert_eq!(one.changes[0].name, "state");
        assert_eq!(one.sent_with.len(), 1, "{:?}", one.sent_with);
        assert_eq!(one.sent_with[0].1[0].name, "scheduledStartTime");
        assert_eq!(one.sent_with[0].1[0].value, json!(AT));
        let applied = run_apply(&env, project, state).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
        assert!(one.unconfirmed.is_empty(), "{:?}", one.unconfirmed);
        assert_eq!(env.writes(), [SCHEDULE]);
        assert_eq!(
            env.body_of(Method::Post, ":schedule"),
            json!({"scheduledStartTime": AT})
        );
        assert!(
            env.sequence()
                .iter()
                .any(|s| s == "GET /operations/op-schedule")
        );
        env.assert_matched();
    }

    #[tokio::test]
    async fn a_schedule_with_no_start_time_is_held_with_the_reason_and_nothing_is_sent() {
        let env = Env::new("lc-schedule-no-time");
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let planned = plan_of(&env, declared("scheduled")).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None);
        assert_eq!(one.skipped.len(), 1, "{:?}", one.skipped);
        assert_eq!(one.skipped[0].name, "state");
        assert!(
            one.skipped[0]
                .reason
                .contains("`scheduledStartTime` is needed"),
            "{}",
            one.skipped[0].reason
        );
        assert_eq!(one.notes.len(), 1, "{:?}", one.notes);
        assert_eq!(one.notes[0].name, "(held write)");
        assert_eq!(planned.held_record_notes().len(), 1);
        let env = Env::new("lc-schedule-no-time-apply");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let applied = run_apply(&env, declared("scheduled"), bound(&[("greeting", "exp-1")])).await;
        assert_eq!(
            result(&applied, "experiments.greeting").outcome,
            Outcome::Unchanged
        );
        env.assert_no_writes();
    }

    #[tokio::test]
    async fn a_start_time_the_project_sets_with_no_state_asks_for_nothing() {
        let env = Env::new("lc-time-alone");
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let mut one = greeting();
        one["scheduledStartTime"] = json!(AT);
        let planned = plan_of(&env, project_of(one)).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None);
        assert!(one.changes.is_empty() && one.skipped.is_empty(), "{one:?}");
        assert!(one.notes.is_empty(), "{:?}", one.notes);
        env.assert_no_writes();
    }

    #[tokio::test]
    async fn a_running_experiment_is_completed_with_the_variant_the_project_names_by_label() {
        let env = Env::new("lc-complete");
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        reads(&env, running(), 4, read_in(COMPLETED, Some(READY)));
        done(&env, "complete", "op-complete");
        let project = declared_with("completed", json!({"completeWith": "friendly"}));
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, project.clone(), &state).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Update);
        assert_eq!(one.changes.len(), 1, "{one:?}");
        assert_eq!(one.changes[0].from, Some(json!("running")));
        assert_eq!(one.changes[0].to, json!("completed"));
        // The plan says which variant ID the label stands for.
        assert_eq!(one.sent_with[0].1[0].name, "completeWith");
        assert_eq!(one.sent_with[0].1[0].value, json!("9002"));
        let applied = run_apply(&env, project, state).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
        assert!(one.unconfirmed.is_empty(), "{:?}", one.unconfirmed);
        assert_eq!(env.writes(), [COMPLETE]);
        assert_eq!(
            env.body_of(Method::Post, ":complete"),
            json!({"variantId": "9002"})
        );
        env.assert_matched();
    }

    #[tokio::test]
    async fn a_completion_that_names_no_variant_stops_the_experiment_with_no_winner() {
        let env = Env::new("lc-complete-none");
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        reads(&env, running(), 4, read_in(COMPLETED, Some(READY)));
        done(&env, "complete", "op-complete");
        let applied = run_apply(&env, declared("completed"), bound(&[("greeting", "exp-1")])).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        assert_eq!(env.writes(), [COMPLETE]);
        assert_eq!(env.body_of(Method::Post, ":complete"), json!({}));
    }

    #[tokio::test]
    async fn a_label_that_is_not_among_the_variants_holds_the_completion_with_a_note() {
        let env = Env::new("lc-complete-missing");
        env.read("exp-1", running());
        let project = declared_with("completed", json!({"completeWith": "grumpy"}));
        let planned = plan_of(&env, project.clone()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None);
        assert_eq!(one.skipped.len(), 1, "{:?}", one.skipped);
        assert!(
            one.skipped[0]
                .reason
                .contains("`grumpy` is not one of the labels")
                && one.skipped[0].reason.contains("control, friendly"),
            "{}",
            one.skipped[0].reason
        );
        assert_eq!(one.notes.len(), 1, "{:?}", one.notes);
        assert_eq!(one.notes[0].name, "(held write)");
        let env = Env::new("lc-complete-missing-apply");
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        env.read("exp-1", running());
        let applied = run_apply(&env, project, bound(&[("greeting", "exp-1")])).await;
        assert_eq!(
            result(&applied, "experiments.greeting").outcome,
            Outcome::Unchanged
        );
        env.assert_no_writes();
    }

    #[tokio::test]
    async fn a_variant_with_no_id_holds_the_completion_with_a_note() {
        let env = Env::new("lc-complete-no-id");
        // A running experiment whose read still gives the variants no ID.
        env.read(
            "exp-1",
            with_ids(read_in(RUNNING, Some(READY)), ["9001", ""]),
        );
        let project = declared_with("completed", json!({"completeWith": "friendly"}));
        let planned = plan_of(&env, project).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None);
        assert!(
            one.skipped[0]
                .reason
                .contains("labelled `friendly` has no value at /variantMeta/variantId"),
            "{}",
            one.skipped[0].reason
        );
        assert_eq!(one.notes[0].name, "(held write)");
        env.assert_no_writes();
    }

    /// What a case says when Roblox is past the state the project asks for.
    const MOVED_ON: &str = "moved on";

    /// Every move from a state that does not allow it: held with the reason, in the plan and in the apply, and
    /// nothing is sent.
    #[tokio::test]
    async fn a_move_the_state_does_not_allow_is_held_with_the_reason_and_nothing_is_sent() {
        let timed = json!({"scheduledStartTime": AT});
        let cases: Vec<(&str, &str, Value, &str)> = vec![
            // (live state, its name, what the project says, what the hold says rollout allows)
            (
                SCHEDULED,
                "scheduled",
                declared("running"),
                "only from a draft",
            ),
            (RUNNING, "running", declared("running"), ""),
            // A state Roblox has moved past is information, not a held write (round 41).
            (
                RUNNING,
                "running",
                declared_with("scheduled", timed.clone()),
                MOVED_ON,
            ),
            (COMPLETED, "completed", declared("running"), MOVED_ON),
            (
                COMPLETED,
                "completed",
                declared_with("scheduled", timed.clone()),
                MOVED_ON,
            ),
            (CANCELLED, "cancelled", declared("running"), MOVED_ON),
            (
                DRAFT,
                "draft",
                declared("completed"),
                "only while it is running",
            ),
            (
                SCHEDULED,
                "scheduled",
                declared("completed"),
                "only while it is running",
            ),
            (COMPLETED, "completed", declared("completed"), ""),
            (
                CANCELLED,
                "cancelled",
                declared("completed"),
                "only while it is running",
            ),
            // Roblox is past a draft in every other state, and nothing returns an experiment to one.
            (RUNNING, "running", declared("draft"), MOVED_ON),
            (COMPLETED, "completed", declared("draft"), MOVED_ON),
            (SCHEDULED, "scheduled", declared("draft"), MOVED_ON),
        ];
        for (index, (wire, name, project, says)) in cases.into_iter().enumerate() {
            let env = Env::new(&format!("lc-held-{index}"));
            env.list(vec![row("exp-1", "GreetingTest", wire)], 1);
            env.read(
                "exp-1",
                with_ids(read_in(wire, Some(READY)), ["9001", "9002"]),
            );
            let state = bound(&[("greeting", "exp-1")]);
            let planned = run_plan(&env, project.clone(), &state).await;
            let one = resource(&planned, "experiments.greeting");
            if says == MOVED_ON {
                // Roblox is past the state the project says: no change, no skip, and information in a note that no job
                // stops on.
                assert_eq!(one.action, Action::None, "{index} {name}");
                assert!(
                    one.changes.is_empty() && one.skipped.is_empty(),
                    "{index}: {one:?}"
                );
                assert_eq!(one.notes.len(), 1, "{index}: {:?}", one.notes);
                assert_eq!(one.notes[0].name, "state");
                assert!(one.notes[0].text.starts_with("Roblox has moved on to "));
                assert!(planned.held_record_notes().is_empty(), "{index}");
            } else if says.is_empty() {
                // The experiment is in the state the project says: no change, and no note.
                assert_eq!(one.action, Action::None, "{index}");
                assert!(
                    one.changes.is_empty() && one.skipped.is_empty() && one.notes.is_empty(),
                    "{index}: {one:?}"
                );
            } else {
                assert_eq!(one.action, Action::None, "{index} {name}");
                assert_eq!(one.skipped.len(), 1, "{index} {name}: {one:?}");
                assert_eq!(one.skipped[0].name, "state");
                assert!(
                    one.skipped[0].reason.contains(says),
                    "{index} {name}: {}",
                    one.skipped[0].reason
                );
                assert!(
                    one.skipped[0].reason.starts_with("held: "),
                    "{index}: {}",
                    one.skipped[0].reason
                );
                assert!(
                    one.notes.iter().any(|n| n.name == "(held write)"),
                    "{index}: {:?}",
                    one.notes
                );
            }
            let applied = run_apply(&env, project, state).await;
            assert!(applied.report.succeeded(), "{index}");
            env.assert_no_writes();
        }
    }

    #[tokio::test]
    async fn a_start_in_flight_holds_every_move_until_it_is_done() {
        for status in [
            "OPERATIONAL_STATUS_STARTING",
            "OPERATIONAL_STATUS_SCHEDULING",
            "OPERATIONAL_STATUS_STOPPING",
        ] {
            let env = Env::new(&format!("lc-flight-{status}"));
            env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
            env.read("exp-1", read_in(DRAFT, Some(status)));
            let state = bound(&[("greeting", "exp-1")]);
            let planned = run_plan(&env, declared("running"), &state).await;
            let one = resource(&planned, "experiments.greeting");
            assert_eq!(one.action, Action::None, "{status}");
            assert!(
                one.skipped[0]
                    .reason
                    .starts_with("held: rollout starts an experiment only while no operation is in flight on it, and its operational status is "),
                "{status}: {}",
                one.skipped[0].reason
            );
            let applied = run_apply(&env, declared("running"), state).await;
            assert!(applied.report.succeeded());
            env.assert_no_writes();
        }
    }

    #[tokio::test]
    async fn an_experiment_that_started_after_the_plan_is_not_started_again() {
        let env = Env::new("lc-late");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        // The plan sees a draft; by the time of the apply's own read a person has started it.
        reads(&env, read_in(DRAFT, Some(READY)), 1, running());
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, declared("running"), &state).await;
        assert_eq!(
            resource(&planned, "experiments.greeting").action,
            Action::Update
        );
        let applied = run_apply(&env, declared("running"), state).await;
        assert!(applied.report.succeeded());
        env.assert_no_writes();
    }

    #[tokio::test]
    async fn an_experiment_with_a_state_in_flight_after_the_plan_is_held_by_the_call_s_own_guard() {
        let env = Env::new("lc-late-status");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        // Ready for the apply's plan and the kind's guard; the start's own guard finds the status changed.
        reads(
            &env,
            read_in(DRAFT, Some(READY)),
            2,
            read_in(DRAFT, Some("OPERATIONAL_STATUS_STARTING")),
        );
        let applied = run_apply(&env, declared("running"), bound(&[("greeting", "exp-1")])).await;
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.skipped.len(), 1, "{one:?}");
        assert!(
            one.skipped[0]
                .reason
                .contains("operational status is starting"),
            "{one:?}"
        );
        env.assert_no_writes();
    }

    #[tokio::test]
    async fn an_experiment_created_in_the_apply_is_started_in_the_same_apply_after_the_create() {
        let env = Env::new("lc-create-start");
        env.list(vec![], 0);
        // The start's route goes first: the create's URL is the start of its own.
        done(&env, "start", "op-start");
        env.send(
            Method::Post,
            &format!("{BASE}/experiments"),
            pending("op-create"),
        );
        env.get(
            &format!("{BASE}/operations/op-create"),
            200,
            finished(
                "op-create",
                body("exp-1", DRAFT, &greeting())["experiment"].clone(),
            ),
        );
        // The start's guard reads the new experiment, a draft at rest; then reads show it running.
        reads(&env, read_in(DRAFT, Some(READY)), 2, running());
        let applied = run_apply(&env, declared("running"), State::new()).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.outcome, Outcome::Created, "{one:?}");
        assert_eq!(
            applied.state.resource("experiments.greeting").unwrap().id,
            "exp-1"
        );
        // The create is made and waited for first, and the start after it, waited for in turn.
        assert_eq!(env.writes(), ["POST /universes/100/experiments", START]);
        let sequence = env.sequence();
        let create_poll = sequence
            .iter()
            .position(|s| s == "GET /operations/op-create")
            .unwrap();
        let start = sequence.iter().position(|s| s.ends_with(":start")).unwrap();
        let start_poll = sequence
            .iter()
            .position(|s| s == "GET /operations/op-start")
            .unwrap();
        assert!(create_poll < start && start < start_poll, "{sequence:?}");
        // The create did not carry the lifecycle: it is a draft until the start.
        let created = env.body_of(Method::Post, "/experiments");
        assert!(created.get("state").is_none(), "{created}");
        env.assert_matched();
    }

    #[tokio::test]
    async fn an_edit_of_a_draft_is_made_before_its_start() {
        let env = Env::new("lc-edit-start");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        // Drafts at rest while the plan, the kind's guard, the edit and the start's guard read; the guard of the
        // start is read just before the start, after the edit's operation is done (asserted below), not once for the
        // run before the edit.
        reads(&env, read_in(DRAFT, Some(READY)), 7, running());
        env.send(
            Method::Patch,
            &format!("{BASE}/experiments/exp-1"),
            pending("op-edit"),
        );
        env.get(
            &format!("{BASE}/operations/op-edit"),
            200,
            finished("op-edit", json!({"id": "exp-1"})),
        );
        done(&env, "start", "op-start");
        let mut one = renamed();
        one["state"] = json!("running");
        let applied = run_apply(&env, project_of(one), bound(&[("greeting", "exp-1")])).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        assert_eq!(
            env.writes(),
            ["PATCH /universes/100/experiments/exp-1", START]
        );
        let sequence = env.sequence();
        let edit_poll = sequence
            .iter()
            .position(|s| s == "GET /operations/op-edit")
            .unwrap();
        let start = sequence.iter().position(|s| s.ends_with(":start")).unwrap();
        assert!(edit_poll < start, "{sequence:?}");
        // The start's guard is a read of the experiment between the edit's poll and the start.
        assert!(
            sequence[edit_poll..start]
                .iter()
                .any(|s| s == "GET /experiments/exp-1"),
            "{sequence:?}"
        );
    }

    #[tokio::test]
    async fn an_edit_of_a_running_experiment_is_still_held_and_holds_the_move_beside_it() {
        let env = Env::new("lc-edit-held");
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        env.read("exp-1", running());
        let mut one = renamed();
        one["state"] = json!("completed");
        let planned = plan_of(&env, project_of(one)).await;
        let planned_one = resource(&planned, "experiments.greeting");
        // The rename and the exposure are held, and the completion waits for them (round 40): nothing is planned.
        assert_eq!(planned_one.action, Action::None);
        assert!(planned_one.changes.is_empty(), "{planned_one:?}");
        let held: Vec<&str> = planned_one
            .skipped
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(held, ["name", "exposurePercent", "state"]);
        assert!(
            planned_one.skipped[0]
                .reason
                .starts_with("held: state is running")
        );
        assert!(
            planned_one.skipped[2]
                .reason
                .contains("the changes to name and exposurePercent were not made"),
            "{}",
            planned_one.skipped[2].reason
        );
    }

    #[tokio::test]
    async fn the_start_time_and_the_variant_are_imported_with_the_state_of_a_scheduled_and_a_completed_experiment()
     {
        let env = Env::new("lc-import");
        env.list(
            vec![
                row("exp-1", "GreetingTest", RUNNING),
                row("exp-2", "LayoutTest", COMPLETED),
                row("exp-3", "SoonTest", SCHEDULED),
                row("exp-4", "CancelledTest", CANCELLED),
            ],
            4,
        );
        env.read("exp-1", running());
        env.read("exp-2", body("exp-2", COMPLETED, &layout()));
        let mut soon = body("exp-3", SCHEDULED, &layout());
        soon["experiment"]["scheduledTime"] = json!(AT);
        env.read("exp-3", soon);
        env.read("exp-4", body("exp-4", CANCELLED, &layout()));
        let imported = run_import(&env, &State::new()).await;
        let written = imported.sections["experiments"].as_object().unwrap();
        assert_eq!(written["greetingTest"]["state"], json!("running"));
        assert_eq!(written["layoutTest"]["state"], json!("completed"));
        assert_eq!(written["soonTest"]["state"], json!("scheduled"));
        assert_eq!(written["soonTest"]["scheduledStartTime"], json!(AT));
        // Nothing is imported for the completion's variant, which Roblox does not read back, and a state the project
        // cannot set (cancelled) is left out, with the reason.
        assert!(written["layoutTest"].get("completeWith").is_none());
        assert!(
            written["cancelledTest"].get("state").is_none(),
            "{:?}",
            written["cancelledTest"]
        );
        assert!(
            imported
                .skipped
                .iter()
                .any(|s| s.property.as_deref() == Some("state")),
            "{:?}",
            imported.skipped
        );
        env.assert_no_writes();
    }

    #[tokio::test]
    async fn a_completed_experiment_the_project_leaves_as_it_is_is_no_change_and_no_note() {
        for (wire, name) in [
            (COMPLETED, "completed"),
            (RUNNING, "running"),
            (SCHEDULED, "scheduled"),
        ] {
            let env = Env::new(&format!("lc-leave-{name}"));
            env.read(
                "exp-1",
                with_ids(read_in(wire, Some(READY)), ["9001", "9002"]),
            );
            let planned = plan_of(&env, declared(name)).await;
            let one = resource(&planned, "experiments.greeting");
            assert_eq!(one.action, Action::None, "{name}");
            assert!(
                one.changes.is_empty() && one.skipped.is_empty() && one.notes.is_empty(),
                "{name}: {one:?}"
            );
            assert!(planned.held_record_notes().is_empty(), "{name}");
            env.assert_no_writes();
        }
    }

    #[tokio::test]
    async fn a_label_with_no_state_asks_for_nothing_and_an_experiment_with_no_state_stays_as_it_is()
    {
        let env = Env::new("lc-label-alone");
        env.read("exp-1", running());
        let mut one = greeting();
        one["completeWith"] = json!("friendly");
        let planned = plan_of(&env, project_of(one)).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None);
        assert!(one.changes.is_empty() && one.skipped.is_empty(), "{one:?}");
        env.assert_no_writes();
    }
}

/// Round 40: the calls the lifecycle sent that nobody asked for (findings 1, 2, 3, 5 and 9 of the thirty-fifth reading),
/// and an operation that says a system error.
mod round40 {
    use super::*;

    const RUNNING: &str = "EXPERIMENT_STATE_RUNNING";
    const READY: &str = "OPERATIONAL_STATUS_READY";
    const AT: &str = "2027-01-15T12:00:00Z";
    const CREATE: &str = "POST /universes/100/experiments";
    const START: &str = "POST /universes/100/experiments/exp-1:start";
    const SCHEDULE: &str = "POST /universes/100/experiments/exp-1:schedule";
    const PATCH: &str = "PATCH /universes/100/experiments/exp-1";

    pub(super) fn read_in(state: &str, status: Option<&str>) -> Value {
        let mut read = body("exp-1", state, &greeting());
        if let Some(status) = status {
            read["experiment"]["operationalStatus"] = json!(status);
        }
        read
    }

    pub(super) fn with_ids(mut read: Value, ids: &[&str]) -> Value {
        let variants = &mut read["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]
            ["variants"];
        for (index, id) in ids.iter().enumerate() {
            variants[index]["variantMeta"]["variantId"] = json!(id);
        }
        read
    }

    /// The operation a call starts, finished at once.
    fn done(env: &Env, call: &str, operation: &str) {
        env.send(
            Method::Post,
            &format!("{BASE}/experiments/exp-1:{call}"),
            pending(operation),
        );
        env.get(
            &format!("{BASE}/operations/{operation}"),
            200,
            finished(operation, json!({"id": "exp-1"})),
        );
    }

    /// Routes for a create of exp-1 that finishes at once. After the routes of the moves: the create's URL is a
    /// prefix of theirs.
    fn create_routes(env: &Env) {
        env.send(
            Method::Post,
            &format!("{BASE}/experiments"),
            pending("op-create"),
        );
        env.get(
            &format!("{BASE}/operations/op-create"),
            200,
            finished(
                "op-create",
                body("exp-1", DRAFT, &greeting())["experiment"].clone(),
            ),
        );
    }

    pub(super) fn new_project(more: Value) -> Value {
        let mut one = greeting();
        for (key, value) in more.as_object().cloned().unwrap_or_default() {
            one[key] = value;
        }
        project_of(one)
    }

    fn edit_routes(env: &Env) {
        env.send(
            Method::Patch,
            &format!("{BASE}/experiments/exp-1"),
            pending("op-edit"),
        );
        env.get(
            &format!("{BASE}/operations/op-edit"),
            200,
            finished("op-edit", json!({"id": "exp-1"})),
        );
    }

    fn change_names(one: &crate::plan::ResourcePlan) -> Vec<&str> {
        one.changes.iter().map(|c| c.name.as_str()).collect()
    }

    /// Finding 1: a new experiment with a start time and no `state` asks for a draft, and nothing else is sent.
    #[tokio::test]
    async fn a_create_with_a_start_time_and_no_state_is_a_draft_and_nothing_else_is_sent() {
        let env = Env::new("r40-time-alone");
        env.list(vec![], 0);
        create_routes(&env);
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let project = new_project(json!({"scheduledStartTime": AT}));
        let planned = run_plan(&env, project.clone(), &State::new()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Create);
        assert!(
            !change_names(one).contains(&"scheduledStartTime"),
            "{one:?}"
        );
        assert!(one.skipped.is_empty() && one.notes.is_empty(), "{one:?}");
        let applied = run_apply(&env, project, State::new()).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        assert_eq!(
            result(&applied, "experiments.greeting").outcome,
            Outcome::Created
        );
        assert_eq!(env.writes(), [CREATE]);
    }

    /// Finding 1, with `state: completed` and a leftover time: the completion is held (a new experiment is a draft),
    /// the time is nothing, and only the create goes. The plan and the apply say the same.
    #[tokio::test]
    async fn a_create_with_state_completed_and_a_start_time_holds_the_completion_and_sends_the_create_only()
     {
        let env = Env::new("r40-completed-time");
        env.list(vec![], 0);
        create_routes(&env);
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let project = new_project(json!({"state": "completed", "scheduledStartTime": AT}));
        let planned = run_plan(&env, project.clone(), &State::new()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Create);
        assert!(!change_names(one).contains(&"state"), "{one:?}");
        assert!(
            !change_names(one).contains(&"scheduledStartTime"),
            "{one:?}"
        );
        assert_eq!(one.skipped.len(), 1, "{one:?}");
        assert_eq!(one.skipped[0].name, "state");
        assert!(
            one.skipped[0].reason.contains(
                "rollout completes an experiment only while it is running, and this one is draft"
            ),
            "{}",
            one.skipped[0].reason
        );
        assert!(
            one.notes.iter().any(|n| n.name == "(held write)"),
            "{one:?}"
        );
        assert_eq!(planned.held_record_notes().len(), 1);
        let applied = run_apply(&env, project, State::new()).await;
        let two = result(&applied, "experiments.greeting");
        assert_eq!(two.outcome, Outcome::Created, "{two:?}");
        assert_eq!(two.skipped, one.skipped);
        assert_eq!(env.writes(), [CREATE]);
    }

    /// Finding 9: `state: scheduled` with no time is held with its sentence and a note; the create still goes.
    #[tokio::test]
    async fn a_create_with_state_scheduled_and_no_time_holds_the_schedule_in_the_plan_and_the_apply()
     {
        let env = Env::new("r40-scheduled-no-time");
        env.list(vec![], 0);
        create_routes(&env);
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let project = new_project(json!({"state": "scheduled"}));
        let planned = run_plan(&env, project.clone(), &State::new()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Create);
        assert!(!change_names(one).contains(&"state"), "{one:?}");
        assert_eq!(one.skipped.len(), 1, "{one:?}");
        assert_eq!(one.skipped[0].name, "state");
        assert!(
            one.skipped[0]
                .reason
                .contains("`scheduledStartTime` is needed"),
            "{}",
            one.skipped[0].reason
        );
        assert!(
            one.notes.iter().any(|n| n.name == "(held write)"),
            "{one:?}"
        );
        let applied = run_apply(&env, project, State::new()).await;
        let two = result(&applied, "experiments.greeting");
        assert_eq!(two.outcome, Outcome::Created, "{two:?}");
        assert_eq!(two.skipped, one.skipped);
        assert_eq!(env.writes(), [CREATE]);
    }

    /// Finding 9: `state: draft` for a new experiment is what it is: no change, no skip, no note, no call.
    #[tokio::test]
    async fn a_create_with_state_draft_is_a_plain_create_with_no_skip_and_no_note() {
        let env = Env::new("r40-draft");
        env.list(vec![], 0);
        create_routes(&env);
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let project = new_project(json!({"state": "draft"}));
        let planned = run_plan(&env, project.clone(), &State::new()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Create);
        assert!(!change_names(one).contains(&"state"), "{one:?}");
        assert!(one.skipped.is_empty() && one.notes.is_empty(), "{one:?}");
        let applied = run_apply(&env, project, State::new()).await;
        let two = result(&applied, "experiments.greeting");
        assert_eq!(two.outcome, Outcome::Created, "{two:?}");
        assert!(two.skipped.is_empty(), "{two:?}");
        assert_eq!(env.writes(), [CREATE]);
    }

    /// Finding 9: `state: deleted` is held with the definition's sentence, and the create goes.
    #[tokio::test]
    async fn a_create_with_state_deleted_holds_it_with_the_sentence_and_a_note() {
        let env = Env::new("r40-deleted");
        env.list(vec![], 0);
        create_routes(&env);
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let project = new_project(json!({"state": "deleted"}));
        let planned = run_plan(&env, project.clone(), &State::new()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Create);
        assert!(!change_names(one).contains(&"state"), "{one:?}");
        assert_eq!(one.skipped.len(), 1, "{one:?}");
        assert!(
            one.skipped[0]
                .reason
                .contains("take the experiment out of the project"),
            "{}",
            one.skipped[0].reason
        );
        assert!(
            one.notes.iter().any(|n| n.name == "(held write)"),
            "{one:?}"
        );
        let applied = run_apply(&env, project, State::new()).await;
        let two = result(&applied, "experiments.greeting");
        assert_eq!(two.skipped, one.skipped);
        assert_eq!(env.writes(), [CREATE]);
    }

    /// A schedule on a create still goes, with the time in its body: the plan lists the move, not the time.
    #[tokio::test]
    async fn a_create_with_state_scheduled_and_a_time_schedules_it_after_the_create() {
        let env = Env::new("r40-scheduled-time");
        env.list(vec![], 0);
        done(&env, "schedule", "op-schedule");
        create_routes(&env);
        let mut after = read_in("EXPERIMENT_STATE_SCHEDULED", Some(READY));
        after["experiment"]["scheduledTime"] = json!(AT);
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            read_in(DRAFT, Some(READY)),
            1,
        );
        env.read("exp-1", after);
        let project = new_project(json!({"state": "scheduled", "scheduledStartTime": AT}));
        let planned = run_plan(&env, project.clone(), &State::new()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Create);
        assert!(change_names(one).contains(&"state"), "{one:?}");
        assert!(
            !change_names(one).contains(&"scheduledStartTime"),
            "{one:?}"
        );
        assert!(one.skipped.is_empty() && one.notes.is_empty(), "{one:?}");
        let applied = run_apply(&env, project, State::new()).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        assert_eq!(env.writes(), [CREATE, SCHEDULE]);
        assert_eq!(
            env.body_of(Method::Post, ":schedule"),
            json!({"scheduledStartTime": AT})
        );
    }

    /// Finding 2: a create with `state: running` and a start time sends the create and the start only.
    #[tokio::test]
    async fn a_create_with_state_running_and_a_start_time_sends_the_create_and_the_start_only() {
        let env = Env::new("r40-create-start-time");
        env.list(vec![], 0);
        done(&env, "start", "op-start");
        done(&env, "schedule", "op-schedule");
        create_routes(&env);
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            read_in(DRAFT, Some(READY)),
            1,
        );
        env.read(
            "exp-1",
            with_ids(read_in(RUNNING, Some(READY)), &["9001", "9002"]),
        );
        let project = new_project(json!({"state": "running", "scheduledStartTime": AT}));
        let applied = run_apply(&env, project, State::new()).await;
        assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
        assert_eq!(env.writes(), [CREATE, START]);
    }

    /// Finding 2: the start's guard is read after the edit's operation is done, not before the edit: after the edit
    /// every read says an update is in flight, and the start is held by its own guard.
    #[tokio::test]
    async fn the_guard_of_a_start_is_read_after_the_edit_before_it_is_waited_for() {
        let env = Env::new("r40-guard-after-edit");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        edit_routes(&env);
        done(&env, "start", "op-start");
        let mut one = renamed();
        one["state"] = json!("running");
        let project = project_of(one);
        // How many reads precede the edit is found with a first run over the same routes; after the edit, the
        // experiment reads as one with an update in flight.
        let probe = Env::new("r40-guard-after-edit-probe");
        probe.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        edit_routes(&probe);
        done(&probe, "start", "op-start");
        probe.read("exp-1", read_in(DRAFT, Some(READY)));
        let _ = run_apply(&probe, project.clone(), bound(&[("greeting", "exp-1")])).await;
        let seq = probe.sequence();
        let patch_at = seq.iter().position(|s| s.starts_with("PATCH")).unwrap();
        let before = seq[..patch_at]
            .iter()
            .filter(|s| *s == "GET /experiments/exp-1")
            .count();
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            read_in(DRAFT, Some(READY)),
            before,
        );
        env.read("exp-1", read_in(DRAFT, Some("OPERATIONAL_STATUS_UPDATING")));
        let applied = run_apply(&env, project, bound(&[("greeting", "exp-1")])).await;
        let two = result(&applied, "experiments.greeting");
        assert_eq!(env.writes(), [PATCH], "{two:?}");
        assert!(
            two.skipped
                .iter()
                .any(|s| s.name == "state" && s.reason.contains("operational status is updating")),
            "{two:?}"
        );
    }

    /// Finding 3: an edit held at the apply (a field the whole call carries cannot be read) holds the start, and the
    /// item fails, so the run is not a success.
    #[tokio::test]
    async fn a_held_edit_holds_the_start_of_the_draft_it_edits_and_the_item_fails() {
        let env = Env::new("r40-edit-held");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        edit_routes(&env);
        done(&env, "start", "op-start");
        let mut at_plan = greeting();
        at_plan.as_object_mut().unwrap().remove("description");
        let draft = |which: &Value| {
            let mut read = body("exp-1", DRAFT, which);
            read["experiment"]["operationalStatus"] = json!(READY);
            read
        };
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            draft(&at_plan),
            1,
        );
        // Every later read: the description reads as something a text field cannot be.
        let mut later = draft(&at_plan);
        later["experiment"]["description"] = json!({"unexpected": true});
        env.read("exp-1", later);
        let mut one = at_plan.clone();
        one["inGameConfigVariants"][1]["configEntry"]["entryValue"] = json!("Welcome back!");
        one["state"] = json!("running");
        let applied = run_apply(&env, project_of(one), bound(&[("greeting", "exp-1")])).await;
        let two = result(&applied, "experiments.greeting");
        assert!(env.writes().is_empty(), "{:?} {two:?}", env.writes());
        assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
        assert!(!applied.report.succeeded());
        let error = two.error.as_deref().unwrap_or_default();
        assert!(
            error.contains("not sent") && error.contains("state"),
            "{error}"
        );
        assert!(
            two.skipped.iter().any(|s| s.name == "state"
                && s.reason.contains("was not made")
                && s.reason.contains("inGameConfigVariants")),
            "{:?}",
            two.skipped
        );
    }

    /// Finding 3: a read of the kind's guard that gives no state holds the edit, and the start with it.
    #[tokio::test]
    async fn a_damaged_guard_read_holds_the_edit_and_the_start_and_the_item_fails() {
        let env = Env::new("r40-guard-damaged");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        edit_routes(&env);
        done(&env, "start", "op-start");
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            read_in(DRAFT, Some(READY)),
            1,
        );
        // The damaged read has no variants, so it is read once more after the wait (round 53, "A read that answers empty"): the
        // damage stays for the answer and its confirmation.
        env.get_times(
            &format!("{BASE}/experiments/exp-1"),
            200,
            json!({"experiment": {"id": "exp-1"}}),
            2,
        );
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let mut one = greeting();
        one["exposurePercent"] = json!(50);
        one["state"] = json!("running");
        let applied = run_apply(&env, project_of(one), bound(&[("greeting", "exp-1")])).await;
        let two = result(&applied, "experiments.greeting");
        assert!(env.writes().is_empty(), "{:?} {two:?}", env.writes());
        assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
        assert!(!applied.report.succeeded());
    }

    /// Finding 3, at the plan: an edit the plan skips (a field its call must carry cannot be read) holds the start
    /// too, with a note, and nothing is planned.
    #[tokio::test]
    async fn the_plan_holds_the_start_when_an_edit_of_the_item_is_skipped() {
        let env = Env::new("r40-plan-edit-skipped");
        let mut at_plan = greeting();
        at_plan.as_object_mut().unwrap().remove("description");
        let mut read = body("exp-1", DRAFT, &at_plan);
        read["experiment"]["operationalStatus"] = json!(READY);
        read["experiment"]["description"] = json!({"unexpected": true});
        env.read("exp-1", read);
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        let mut one = at_plan.clone();
        one["exposurePercent"] = json!(50);
        one["state"] = json!("running");
        let planned = run_plan(&env, project_of(one), &bound(&[("greeting", "exp-1")])).await;
        let two = resource(&planned, "experiments.greeting");
        assert_eq!(two.action, Action::None, "{two:?}");
        assert!(
            two.skipped
                .iter()
                .any(|s| s.name == "state" && s.reason.contains("was not made")),
            "{two:?}"
        );
        assert!(
            two.notes.iter().any(|n| n.name == "(held write)"),
            "{two:?}"
        );
        env.assert_no_writes();
    }

    /// Finding 3: an edit Roblox refuses ends the item's calls, and the start is not sent.
    #[tokio::test]
    async fn an_edit_whose_operation_fails_holds_the_start() {
        let env = Env::new("r40-edit-fails");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.send(
            Method::Patch,
            &format!("{BASE}/experiments/exp-1"),
            pending("op-edit"),
        );
        env.get(
            &format!("{BASE}/operations/op-edit"),
            200,
            failed("op-edit", "The exposure is not valid"),
        );
        done(&env, "start", "op-start");
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let mut one = renamed();
        one["state"] = json!("running");
        let applied = run_apply(&env, project_of(one), bound(&[("greeting", "exp-1")])).await;
        let two = result(&applied, "experiments.greeting");
        assert_eq!(env.writes(), [PATCH]);
        assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
        assert!(!applied.report.succeeded());
    }

    /// Finding 5: two variants that share a label hold the completion, with a note naming the label and the lists.
    #[tokio::test]
    async fn a_label_two_variants_share_holds_the_completion_with_a_note() {
        let env = Env::new("r40-dup-label");
        let mut live = with_ids(read_in(RUNNING, Some(READY)), &["9001", "9002"]);
        let variants = &mut live["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]
            ["variants"];
        let mut third = variants[1].clone();
        third["variantMeta"]["variantId"] = json!("9003");
        third["configEntry"]["entryValue"] = json!("Yo!");
        variants.as_array_mut().unwrap().push(third);
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        env.read("exp-1", live.clone());
        done(&env, "complete", "op-complete");
        let mut one = greeting();
        one["inGameConfigVariants"] = live["experiment"]["experimentConfiguration"]
            ["inGameConfigExperimentConfiguration"]["variants"]
            .clone();
        one["state"] = json!("completed");
        one["completeWith"] = json!("friendly");
        let project = project_of(one);
        let state = bound(&[("greeting", "exp-1")]);
        let planned = run_plan(&env, project.clone(), &state).await;
        let two = resource(&planned, "experiments.greeting");
        assert_eq!(two.action, Action::None, "{two:?}");
        assert_eq!(two.skipped.len(), 1, "{two:?}");
        assert!(
            two.skipped[0].reason.contains("`friendly`")
                && two.skipped[0].reason.contains("more than one")
                && two.skipped[0].reason.contains("inGameConfigVariants"),
            "{}",
            two.skipped[0].reason
        );
        assert!(
            two.notes.iter().any(|n| n.name == "(held write)"),
            "{two:?}"
        );
        let applied = run_apply(&env, project, state).await;
        assert!(env.writes().is_empty(), "{:?}", env.writes());
        assert!(applied.report.succeeded());
    }

    /// An operation as Roblox answers one that finished with a system error (the live run of 2026-12-04).
    fn system_error(id: &str) -> Value {
        json!({"operation": {
            "operationId": id, "done": true,
            "error": {
                "errorType": "EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR",
                "errorMessage": "An internal system error occurred. Please try again later."
            }
        }})
    }

    /// The live run: a create whose operation says a system error may have made the experiment, so its mark stays.
    #[tokio::test]
    async fn a_create_whose_operation_says_a_system_error_keeps_its_mark_and_is_not_offered_again()
    {
        let env = Env::new("r40-create-system-error");
        env.list(vec![], 0);
        env.send(
            Method::Post,
            &format!("{BASE}/experiments"),
            pending("op-create"),
        );
        env.get(
            &format!("{BASE}/operations/op-create"),
            200,
            system_error("op-create"),
        );
        let project = json!({"experiments": {"greeting": greeting()}});
        let applied = run_apply(&env, project.clone(), State::new()).await;
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.outcome, Outcome::Failed);
        assert!(!applied.report.succeeded());
        let error = one.error.as_deref().unwrap();
        assert!(
            error.contains("An internal system error occurred")
                && error.contains("not known")
                && !error.contains("the next plan offers it again"),
            "{error}"
        );
        assert!(applied.state.is_pending("experiments.greeting"));
        // The next plan holds the create, and does not offer it again.
        let again = Env::new("r40-create-system-error-again");
        again.list(vec![], 0);
        let next = run_plan(&again, project, &applied.state).await;
        let held = resource(&next, "experiments.greeting");
        assert_eq!(held.action, Action::None, "{held:?}");
        assert!(held.is_held_for_pending_create(), "{held:?}");
    }

    /// The live run: a start whose operation says a system error is of unknown outcome, not a failure of the start.
    #[tokio::test]
    async fn a_start_whose_operation_says_a_system_error_is_of_unknown_outcome() {
        let env = Env::new("r40-start-system-error");
        env.list(vec![row("exp-1", "GreetingTest", DRAFT)], 1);
        env.send(
            Method::Post,
            &format!("{BASE}/experiments/exp-1:start"),
            pending("op-start"),
        );
        env.get(
            &format!("{BASE}/operations/op-start"),
            200,
            system_error("op-start"),
        );
        env.read("exp-1", read_in(DRAFT, Some(READY)));
        let mut one = greeting();
        one["state"] = json!("running");
        let applied = run_apply(&env, project_of(one), bound(&[("greeting", "exp-1")])).await;
        let two = result(&applied, "experiments.greeting");
        assert_eq!(env.writes(), [START]);
        // The exit is not a success, and the report says what is known: the outcome is not.
        assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
        assert!(!applied.report.succeeded());
        let error = two.error.as_deref().unwrap();
        assert!(
            error.contains("An internal system error occurred")
                && error.contains("outcome is not known")
                && error.contains("the next plan reads what happened"),
            "{error}"
        );
        assert!(!error.contains("failed:"), "{error}");
    }

    /// An error that says nothing about Roblox's own trouble is still a failure that made nothing: a create's mark is
    /// cleared.
    #[tokio::test]
    async fn a_create_whose_operation_says_a_validation_error_still_leaves_no_mark() {
        let env = Env::new("r40-create-validation");
        env.list(vec![], 0);
        env.send(
            Method::Post,
            &format!("{BASE}/experiments"),
            pending("op-create"),
        );
        env.get(
            &format!("{BASE}/operations/op-create"),
            200,
            json!({"operation": {
                "operationId": "op-create", "done": true,
                "error": {
                    "errorType": "EXPERIMENT_API_ERROR_TYPE_INVALID_DURATION",
                    "errorMessage": "must be between 14 and 60 days"
                }
            }}),
        );
        let applied = run_apply(
            &env,
            json!({"experiments": {"greeting": greeting()}}),
            State::new(),
        )
        .await;
        let one = result(&applied, "experiments.greeting");
        assert_eq!(one.outcome, Outcome::Failed);
        assert!(
            one.error
                .as_deref()
                .unwrap()
                .contains("the next plan offers it again")
        );
        assert!(!applied.state.is_pending("experiments.greeting"));
    }
}

// ---- round 41: what the plan says of a completion, a state the experiment has moved past, a new start time, a
// finished experiment taken out of the project, and a guard worded as its call

mod round41 {
    use super::*;

    const RUNNING: &str = "EXPERIMENT_STATE_RUNNING";
    const SCHEDULED: &str = "EXPERIMENT_STATE_SCHEDULED";
    const COMPLETED: &str = "EXPERIMENT_STATE_COMPLETED";
    const CANCELLED: &str = "EXPERIMENT_STATE_CANCELLED";
    const READY: &str = "OPERATIONAL_STATUS_READY";
    const AT: &str = "2027-01-15T12:00:00Z";
    const CONFIG: &str = "/configs/universes/100/repositories/InExperienceConfig";
    const COMPLETE: &str = "POST /universes/100/experiments/exp-1:complete";

    pub(super) fn read_in(state: &str) -> Value {
        let mut read = body("exp-1", state, &greeting());
        read["experiment"]["operationalStatus"] = json!(READY);
        let variants = &mut read["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]
            ["variants"];
        for (index, id) in ["9001", "9002"].iter().enumerate() {
            variants[index]["variantMeta"]["variantId"] = json!(id);
        }
        read
    }

    fn declared(state: &str, more: Value) -> Value {
        let mut one = greeting();
        one["state"] = json!(state);
        for (key, value) in more.as_object().cloned().unwrap_or_default() {
            one[key] = value;
        }
        project_of(one)
    }

    fn defs() -> Vec<Definition> {
        vec![definition("config"), definition("experiment")]
    }

    fn bound_both() -> State {
        let mut state = bound(&[("greeting", "exp-1")]);
        state.bind("configs.InExperienceConfig", "InExperienceConfig");
        state
    }

    /// The experiment's project and a project with the config repository holding `entries` (or none).
    fn with_config(mut project: Value, entries: Option<Value>) -> Value {
        if let Some(entries) = entries {
            project["configs"] = json!({"InExperienceConfig": {"entries": entries}});
        }
        project
    }

    /// The plan of both kinds, with Roblox's published config holding `welcome: "Hello"`.
    async fn plan_both(env: &Env, project: Value, state: &State) -> Plan {
        env.get(
            CONFIG,
            200,
            json!({"entries": {"welcome": "Hello"}, "conditionalRules": {"rules": {}, "rulesOrder": []}, "metadata": {"configVersion": 3}}),
        );
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        let defs = defs();
        let sections = sections(project);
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

    // ---- decision 2: a completion says what it does to the config

    #[tokio::test]
    async fn a_completion_the_projects_configs_would_undo_is_held_and_names_the_key_and_the_value()
    {
        let env = Env::new("r41-undo");
        env.read("exp-1", read_in(RUNNING));
        let project = with_config(
            declared("completed", json!({"completeWith": "friendly"})),
            Some(json!({"welcome": "Hello"})),
        );
        let planned = plan_both(&env, project, &bound_both()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None, "{one:?}");
        assert!(one.changes.is_empty(), "{one:?}");
        assert_eq!(one.skipped.len(), 1, "{:?}", one.skipped);
        let reason = &one.skipped[0].reason;
        for part in [
            "welcome",
            "\"Hi there!\"",
            "InExperienceConfig",
            "\"Hello\"",
            "same change",
        ] {
            assert!(reason.contains(part), "{part}: {reason}");
        }
        assert_eq!(one.notes.len(), 1, "{:?}", one.notes);
        assert_eq!(one.notes[0].name, "(held write)");
        assert_eq!(planned.held_record_notes().len(), 1);
        env.assert_no_writes();
    }

    #[tokio::test]
    async fn a_config_with_no_entry_for_the_key_holds_the_completion_too() {
        let env = Env::new("r41-no-entry");
        env.read("exp-1", read_in(RUNNING));
        let project = with_config(
            declared("completed", json!({"completeWith": "friendly"})),
            Some(json!({"other": 1})),
        );
        let planned = plan_both(&env, project, &bound_both()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None, "{one:?}");
        assert!(one.skipped[0].reason.contains("no entry"), "{one:?}");
        assert_eq!(one.notes[0].name, "(held write)");
    }

    #[tokio::test]
    async fn a_completion_whose_value_the_project_already_holds_goes_and_says_what_it_publishes() {
        let env = Env::new("r41-same");
        env.read("exp-1", read_in(RUNNING));
        let project = with_config(
            declared("completed", json!({"completeWith": "friendly"})),
            Some(json!({"welcome": "Hi there!"})),
        );
        let planned = plan_both(&env, project, &bound_both()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Update, "{one:?}");
        assert_eq!(one.changes.len(), 1, "{one:?}");
        assert!(one.skipped.is_empty(), "{:?}", one.skipped);
        assert_eq!(one.notes.len(), 1, "{:?}", one.notes);
        assert_ne!(one.notes[0].name, "(held write)");
        assert!(
            one.notes[0].text.contains("welcome") && one.notes[0].text.contains("\"Hi there!\""),
            "{:?}",
            one.notes
        );
        assert!(planned.held_record_notes().is_empty());
        // The config change in the same run is an ordinary update of the repository.
        let config = resource(&planned, "configs.InExperienceConfig");
        assert_eq!(config.action, Action::Update, "{config:?}");
    }

    #[tokio::test]
    async fn a_project_that_does_not_manage_the_repository_is_not_held_and_the_plan_names_the_key_and_value()
     {
        let env = Env::new("r41-unmanaged");
        env.read("exp-1", read_in(RUNNING));
        let project = declared("completed", json!({"completeWith": "friendly"}));
        let planned = plan_both(&env, project, &bound(&[("greeting", "exp-1")])).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Update, "{one:?}");
        assert!(one.skipped.is_empty(), "{:?}", one.skipped);
        assert_eq!(one.notes.len(), 1, "{:?}", one.notes);
        assert!(
            one.notes[0].text.contains("welcome")
                && one.notes[0].text.contains("\"Hi there!\"")
                && one.notes[0].text.contains("does not manage"),
            "{:?}",
            one.notes
        );
        assert!(planned.held_record_notes().is_empty());
    }

    #[tokio::test]
    async fn a_completion_with_no_winner_publishes_nothing_and_says_nothing_of_the_config() {
        let env = Env::new("r41-no-winner");
        env.read("exp-1", read_in(RUNNING));
        let project = with_config(
            declared("completed", json!({})),
            Some(json!({"welcome": "Hello"})),
        );
        let planned = plan_both(&env, project, &bound_both()).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::Update, "{one:?}");
        assert!(one.skipped.is_empty() && one.notes.is_empty(), "{one:?}");
    }

    // ---- decision 3: a state the experiment has moved past

    #[tokio::test]
    async fn a_state_roblox_has_moved_past_is_information_and_not_a_held_write() {
        for (live, asks, said) in [
            (RUNNING, "scheduled", "running"),
            (COMPLETED, "running", "completed"),
            (CANCELLED, "scheduled", "cancelled"),
            (COMPLETED, "scheduled", "completed"),
        ] {
            let env = Env::new("r41-past");
            env.read("exp-1", read_in(live));
            let project = declared(asks, json!({"scheduledStartTime": AT}));
            env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
            let planned = run_plan(&env, project, &bound(&[("greeting", "exp-1")])).await;
            let one = resource(&planned, "experiments.greeting");
            assert_eq!(one.action, Action::None, "{live} {asks}: {one:?}");
            assert!(one.changes.is_empty(), "{live} {asks}: {one:?}");
            assert!(one.skipped.is_empty(), "{live} {asks}: {:?}", one.skipped);
            assert_eq!(one.notes.len(), 1, "{live} {asks}: {:?}", one.notes);
            assert_eq!(one.notes[0].name, "state");
            assert!(
                one.notes[0]
                    .text
                    .contains(&format!("Roblox has moved on to {said}"))
                    && one.notes[0]
                        .text
                        .contains(&format!("`{asks}` asks for nothing")),
                "{:?}",
                one.notes
            );
            assert!(planned.held_record_notes().is_empty(), "{live} {asks}");
            env.assert_no_writes();
        }
    }

    #[tokio::test]
    async fn a_state_that_is_not_later_than_the_projects_is_still_a_held_write() {
        // `completed` against Roblox's `cancelled` is the same step; `running` against `scheduled` is behind.
        for (live, asks) in [(CANCELLED, "completed"), (SCHEDULED, "running")] {
            let env = Env::new("r41-not-past");
            env.read("exp-1", read_in(live));
            env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
            let planned = run_plan(
                &env,
                declared(asks, json!({})),
                &bound(&[("greeting", "exp-1")]),
            )
            .await;
            let one = resource(&planned, "experiments.greeting");
            assert_eq!(one.action, Action::None, "{live} {asks}: {one:?}");
            assert_eq!(one.skipped.len(), 1, "{live} {asks}: {one:?}");
            assert!(
                one.notes.iter().any(|n| n.name == "(held write)"),
                "{live} {asks}: {:?}",
                one.notes
            );
            assert_eq!(planned.held_record_notes().len(), 1, "{live} {asks}");
        }
    }

    #[tokio::test]
    async fn import_leaves_state_out_for_a_draft_and_writes_it_for_the_others() {
        let env = Env::new("r41-import");
        env.list(
            vec![
                row("exp-1", "GreetingTest", DRAFT),
                row("exp-2", "LayoutTest", RUNNING),
            ],
            2,
        );
        env.read("exp-1", read_in(DRAFT));
        env.read("exp-2", body("exp-2", RUNNING, &layout()));
        let imported = run_import(&env, &State::new()).await;
        let written = imported.sections["experiments"].as_object().unwrap();
        assert!(
            written["greetingTest"].get("state").is_none(),
            "{:?}",
            written["greetingTest"]
        );
        assert_eq!(written["layoutTest"]["state"], json!("running"));
    }

    // ---- decision 4: a new start time for a scheduled experiment

    fn scheduled_read() -> Value {
        let mut read = read_in(SCHEDULED);
        read["experiment"]["scheduledTime"] = json!(AT);
        read
    }

    #[tokio::test]
    async fn a_new_start_time_for_a_scheduled_experiment_is_a_held_write() {
        let env = Env::new("r41-time-moved");
        env.read("exp-1", scheduled_read());
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        let project = declared(
            "scheduled",
            json!({"scheduledStartTime": "2027-02-01T12:00:00Z"}),
        );
        let planned = run_plan(&env, project, &bound(&[("greeting", "exp-1")])).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None, "{one:?}");
        assert_eq!(one.skipped.len(), 1, "{:?}", one.skipped);
        assert_eq!(one.skipped[0].name, "scheduledStartTime");
        assert!(
            one.skipped[0].reason.contains("does not move a scheduled")
                && one.skipped[0].reason.contains(AT),
            "{}",
            one.skipped[0].reason
        );
        assert!(
            one.notes.iter().any(|n| n.name == "(held write)"),
            "{:?}",
            one.notes
        );
        assert_eq!(planned.held_record_notes().len(), 1);
        env.assert_no_writes();
    }

    #[tokio::test]
    async fn the_same_start_time_written_another_way_is_no_change_and_no_note() {
        let env = Env::new("r41-time-same");
        env.read("exp-1", scheduled_read());
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        let project = declared(
            "scheduled",
            json!({"scheduledStartTime": "2027-01-15T14:00:00+02:00"}),
        );
        let planned = run_plan(&env, project, &bound(&[("greeting", "exp-1")])).await;
        let one = resource(&planned, "experiments.greeting");
        assert_eq!(one.action, Action::None, "{one:?}");
        assert!(one.skipped.is_empty() && one.notes.is_empty(), "{one:?}");
    }

    #[tokio::test]
    async fn once_roblox_has_moved_past_scheduled_the_start_time_is_not_compared() {
        let env = Env::new("r41-time-past");
        env.read("exp-1", read_in(RUNNING));
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        let project = declared(
            "scheduled",
            json!({"scheduledStartTime": "2027-02-01T12:00:00Z"}),
        );
        let planned = run_plan(&env, project, &bound(&[("greeting", "exp-1")])).await;
        let one = resource(&planned, "experiments.greeting");
        assert!(one.skipped.is_empty(), "{:?}", one.skipped);
        assert!(
            one.notes.iter().all(|n| n.name != "(held write)"),
            "{:?}",
            one.notes
        );
        assert!(planned.held_record_notes().is_empty());
    }

    // ---- decision 5: a finished experiment taken out of the project is forgotten

    #[tokio::test]
    async fn a_completed_or_cancelled_experiment_taken_out_of_the_project_is_forgotten_with_nothing_sent()
     {
        for live in [COMPLETED, CANCELLED] {
            let env = Env::new("r41-forget");
            env.list(vec![row("exp-1", "GreetingTest", live)], 1);
            env.read("exp-1", read_in(live));
            let state = bound(&[("greeting", "exp-1")]);
            let planned = run_plan(&env, nothing(), &state).await;
            let one = resource(&planned, "experiments.greeting");
            assert_eq!(one.action, Action::Remove, "{live}: {one:?}");
            assert!(one.skipped.is_empty(), "{live}: {:?}", one.skipped);
            assert_eq!(one.notes.len(), 1, "{live}: {:?}", one.notes);
            assert_eq!(one.notes[0].name, "(forget)");
            assert!(
                one.notes[0].text.contains("keeps exp-1")
                    && one.notes[0].text.contains("stops managing"),
                "{:?}",
                one.notes
            );
            assert!(planned.held_record_notes().is_empty(), "{live}");
            let applied = run_apply(&env, nothing(), state).await;
            assert!(
                applied.report.succeeded(),
                "{live}: {:?}",
                applied.report.resources
            );
            assert_eq!(
                result(&applied, "experiments.greeting").outcome,
                Outcome::Forgotten,
                "{live}"
            );
            assert!(
                applied.state.resource("experiments.greeting").is_none(),
                "{live}"
            );
            assert!(env.writes().is_empty(), "{live}: {:?}", env.writes());
            assert!(
                applied.report.warnings.is_empty(),
                "{live}: {:?}",
                applied.report.warnings
            );
        }
    }

    #[tokio::test]
    async fn a_scheduled_or_running_experiment_taken_out_of_the_project_is_still_held_with_a_note()
    {
        for live in [SCHEDULED, RUNNING] {
            let env = Env::new("r41-not-forgotten");
            env.list(vec![row("exp-1", "GreetingTest", live)], 1);
            env.read("exp-1", read_in(live));
            let state = bound(&[("greeting", "exp-1")]);
            let planned = run_plan(&env, nothing(), &state).await;
            let one = resource(&planned, "experiments.greeting");
            assert_eq!(one.action, Action::None, "{live}: {one:?}");
            assert_eq!(one.skipped[0].name, "(remove)");
            assert_eq!(planned.held_record_notes().len(), 1, "{live}");
            let applied = run_apply(&env, nothing(), state).await;
            assert!(
                applied.state.resource("experiments.greeting").is_some(),
                "{live}"
            );
            assert!(env.writes().is_empty(), "{live}: {:?}", env.writes());
        }
    }

    // ---- decision 6: a call's guard speaks of its call

    #[tokio::test]
    async fn a_guard_that_holds_a_call_speaks_of_the_call() {
        let env = Env::new("r41-guard-words");
        env.read("exp-1", read_in(SCHEDULED));
        env.list(vec![row("exp-1", "GreetingTest", RUNNING)], 1);
        let planned = run_plan(
            &env,
            declared("running", json!({})),
            &bound(&[("greeting", "exp-1")]),
        )
        .await;
        let one = resource(&planned, "experiments.greeting");
        let reason = &one.skipped[0].reason;
        assert!(
            reason.starts_with(
                "held: rollout starts an experiment only from a draft, and this one is scheduled: "
            ),
            "{reason}"
        );
        assert!(!reason.contains("rollout writes only while"), "{reason}");
        let _ = COMPLETE;
    }
}

/// Round 42: the debug build of `rollout apply` of an experiment that is created and started overflowed the
/// main thread's 1 MB stack on Windows. The engine's part of it has to fit in 512 KB.
mod round42 {
    use super::*;

    /// A thread with 512 KB of stack: half what the main thread of the binary has on Windows.
    const STACK: usize = 512 * 1024;

    /// The apply of `a_create_with_state_running_and_a_start_time_sends_the_create_and_the_start_only`, on a thread
    /// of a set stack size, under a runtime of its own that polls on that thread. Before the apply path's
    /// futures were boxed this overflowed the stack and aborted the whole test binary (a debug build: it passed
    /// with `RUST_MIN_STACK=655360` and not with `524288`).
    #[test]
    fn the_apply_of_a_create_then_start_fits_in_512_kb_of_stack() {
        let thread = std::thread::Builder::new()
            .name("small-stack".to_owned())
            .stack_size(STACK)
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| error.to_string())?;
                runtime.block_on(async {
                    let env = Env::new("r42-create-start-small-stack");
                    env.list(vec![], 0);
                    env.send(
                        Method::Post,
                        &format!("{BASE}/experiments/exp-1:start"),
                        pending("op-start"),
                    );
                    env.get(
                        &format!("{BASE}/operations/op-start"),
                        200,
                        finished("op-start", json!({"id": "exp-1"})),
                    );
                    env.send(
                        Method::Post,
                        &format!("{BASE}/experiments"),
                        pending("op-create"),
                    );
                    env.get(
                        &format!("{BASE}/operations/op-create"),
                        200,
                        finished(
                            "op-create",
                            body("exp-1", DRAFT, &greeting())["experiment"].clone(),
                        ),
                    );
                    env.get_times(
                        &format!("{BASE}/experiments/exp-1"),
                        200,
                        round40::read_in(DRAFT, Some("OPERATIONAL_STATUS_READY")),
                        1,
                    );
                    env.read(
                        "exp-1",
                        round40::with_ids(
                            round40::read_in(
                                "EXPERIMENT_STATE_RUNNING",
                                Some("OPERATIONAL_STATUS_READY"),
                            ),
                            &["9001", "9002"],
                        ),
                    );
                    let project = round40::new_project(
                        json!({"state": "running", "scheduledStartTime": "2027-01-15T12:00:00Z"}),
                    );
                    let applied = run_apply(&env, project, State::new()).await;
                    Ok::<_, String>((applied.report.succeeded(), env.writes()))
                })
            });
        let joined = thread
            .map_err(|error| error.to_string())
            .and_then(|handle| handle.join().map_err(|_| "the thread panicked".to_owned()));
        let (succeeded, writes) = joined.and_then(|inner| inner).unwrap_or_default();
        assert!(succeeded, "the apply did not succeed: {writes:?}");
        assert_eq!(
            writes,
            [
                "POST /universes/100/experiments",
                "POST /universes/100/experiments/exp-1:start"
            ]
        );
    }
}
