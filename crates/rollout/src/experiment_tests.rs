#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Round 42: the CLI's apply of an experiment that is created and started in one run fits in 512 KB of stack, and
//! a finished experiment taken out of the project reads as forgotten in the plan and in the apply. Every request
//! goes to a `RoutedTransport`: nothing here opens a connection.

use std::io::Cursor;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{HttpRequest, Method};
use serde_json::{Value, json};

use super::apply_tests::Project;
use super::run_with_input_and_patches;

const EXPERIMENTS: &str = "https://apis.roblox.com/creator-configs-public-api/v1/experimentation/universes/100/experiments";
const OPERATIONS: &str = "https://apis.roblox.com/creator-configs-public-api/v1/experimentation/universes/100/operations";
const NOW: u64 = 1_800_000_000;

fn lookup(name: &str) -> Option<String> {
    match name {
        "ROLLOUT_API_KEY" => Some("fake-experiment-key-never-real".to_owned()),
        _ => None,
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

/// What the project says of the experiment, as YAML (a flow mapping is JSON).
fn greeting(state: &str) -> String {
    let mut one = json!({
        "name": "GreetingTest",
        "exposurePercent": 20,
        "durationSeconds": 1_209_600,
        "productType": "inGameConfigs",
        "universeGoalMetric": "day1Retention",
        "inGameConfigVariants": variants(),
    });
    if !state.is_empty() {
        one["state"] = json!(state);
    }
    format!("experiments:\n  greeting: {one}\n")
}

/// What Roblox answers for the experiment in `state`.
fn experiment(state: &str) -> Value {
    json!({
        "id": "exp-1",
        "name": "GreetingTest",
        "state": state,
        "exposurePercent": 20,
        "durationSeconds": 1_209_600,
        "operationalStatus": "OPERATIONAL_STATUS_READY",
        "experimentConfiguration": {
            "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS",
            "inGameConfigExperimentConfiguration": {"variants": variants()}
        },
        "universeMetricConfiguration": {"goalMetric": "UNIVERSE_EXPERIMENT_METRIC_DAY_1_RETENTION"}
    })
}

fn pending(id: &str) -> Value {
    json!({"operation": {"operationId": id, "status": "OPERATION_STATUS_PENDING", "done": false}})
}

fn finished(id: &str, experiment: Value) -> Value {
    json!({"operation": {"operationId": id, "done": true, "experiment": experiment}})
}

fn operation(transport: &RoutedTransport, method: Method, url: &str, id: &str, done_with: Value) {
    transport.route_json(method, url, 200, pending(id));
    transport.route_json(
        Method::Get,
        &format!("{OPERATIONS}/{id}"),
        200,
        finished(id, done_with),
    );
}

/// The routes of a create of `exp-1` and its start, the start's first: the create's URL is a prefix of it.
fn create_then_start() -> RoutedTransport {
    let transport = RoutedTransport::new();
    operation(
        &transport,
        Method::Post,
        &format!("{EXPERIMENTS}/exp-1:start"),
        "op-start",
        json!({"id": "exp-1"}),
    );
    operation(
        &transport,
        Method::Post,
        EXPERIMENTS,
        "op-create",
        experiment("EXPERIMENT_STATE_DRAFT"),
    );
    transport.route_json(
        Method::Get,
        &format!("{EXPERIMENTS}?maxPageSize=100"),
        200,
        json!({"experiments": [], "total": 0}),
    );
    // The guard of the start reads the draft once; every read after it sees the experiment running.
    transport.route_json_times(
        Method::Get,
        &format!("{EXPERIMENTS}/exp-1"),
        200,
        json!({"experiment": experiment("EXPERIMENT_STATE_DRAFT")}),
        1,
    );
    transport.route_json(
        Method::Get,
        &format!("{EXPERIMENTS}/exp-1"),
        200,
        json!({"experiment": experiment("EXPERIMENT_STATE_RUNNING")}),
    );
    transport
}

struct Run {
    code: i32,
    out: String,
    err: String,
    requests: Vec<HttpRequest>,
    unmatched: usize,
}

fn run(project: &Project, command: &[&str], transport: &RoutedTransport) -> Run {
    let mut argv = vec![
        "rollout",
        command[0],
        "--project",
        project.0.to_str().unwrap(),
    ];
    argv.extend_from_slice(&command[1..]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let clock = FakeClock::new();
    clock.set_wall(NOW);
    let code = crate::apply_tests::runtime().block_on(run_with_input_and_patches(
        argv.into_iter().map(str::to_owned),
        &lookup,
        transport.clone(),
        clock,
        &mut Cursor::new(""),
        &mut out,
        &mut err,
        None,
        &|| NOW,
    ));
    Run {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
        requests: transport.requests(),
        unmatched: transport.unmatched().len(),
    }
}

fn writes(run: &Run) -> Vec<String> {
    run.requests
        .iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| {
            let path = r.url.split("/experimentation").nth(1).unwrap_or(&r.url);
            format!("{} {path}", r.method)
        })
        .collect()
}

/// Runs `body` on a thread with `kb` KB of stack. An overflow aborts the whole test binary, which is the failure
/// this guards against; a panic in `body` is passed on.
fn on_stack<R: Send + 'static>(kb: usize, body: impl FnOnce() -> R + Send + 'static) -> R {
    let handle = std::thread::Builder::new()
        .name("small-stack".to_owned())
        .stack_size(kb * 1024)
        .spawn(body)
        .expect("the thread starts");
    match handle.join() {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// `rollout apply --yes` of an experiment created and started in one run, on a 512 KB stack. Before the apply
/// path's futures were boxed, the debug build overflowed 1 MB on the main thread of the binary on Windows after
/// the start and before the report, and this test overflowed its 512 KB thread and aborted the test binary.
#[test]
fn the_apply_of_an_experiment_created_and_started_in_one_run_fits_in_512_kb_of_stack() {
    let run = on_stack(512, || {
        let project = Project::with(&greeting("running"));
        run(
            &project,
            &["apply", "--env", "production", "--yes"],
            &create_then_start(),
        )
    });
    assert_eq!(run.code, 0, "{}\n{}", run.out, run.err);
    assert_eq!(
        writes(&run),
        [
            "POST /universes/100/experiments",
            "POST /universes/100/experiments/exp-1:start"
        ],
        "{}",
        run.out
    );
    assert_eq!(run.unmatched, 0, "{}", run.out);
    assert!(
        run.out.contains("experiments.greeting: created (id exp-1)"),
        "{}",
        run.out
    );
    assert!(run.out.contains("1 created"), "{}", run.out);
}

fn forgotten_routes() -> RoutedTransport {
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        &format!("{EXPERIMENTS}?maxPageSize=100"),
        200,
        json!({"experiments": [{
            "id": "exp-1", "name": "GreetingTest", "state": "EXPERIMENT_STATE_COMPLETED",
            "createdTime": "2026-12-04T10:00:00Z", "durationSeconds": 1_209_600,
            "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS"
        }], "total": 1}),
    );
    transport.route_json(
        Method::Get,
        &format!("{EXPERIMENTS}/exp-1"),
        200,
        json!({"experiment": experiment("EXPERIMENT_STATE_COMPLETED")}),
    );
    transport
}

fn discarded_routes() -> RoutedTransport {
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        &format!("{EXPERIMENTS}?maxPageSize=100"),
        200,
        json!({"experiments": [{
            "id": "exp-1", "name": "GreetingTest", "state": "EXPERIMENT_STATE_DRAFT",
            "createdTime": "2026-12-04T10:00:00Z", "durationSeconds": 1_209_600,
            "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS"
        }], "total": 1}),
    );
    transport.route_json(
        Method::Get,
        &format!("{EXPERIMENTS}/exp-1"),
        200,
        json!({"experiment": experiment("EXPERIMENT_STATE_DRAFT")}),
    );
    transport
}

const RETAINED: &str = "a discarded experiment's record is retained";

/// A forget is not a discard: the plan does not print the discard's caution, in the text or in `--json`.
#[test]
fn the_plan_of_a_forgotten_experiment_does_not_print_the_discards_caution() {
    let project = Project::with("experiments: {}\n");
    project.bind(&[("experiments.greeting", "exp-1")]);
    let text = run(
        &project,
        &["plan", "--env", "production"],
        &forgotten_routes(),
    );
    assert_eq!(text.code, 0, "{}\n{}", text.out, text.err);
    assert!(
        text.out.contains("- experiments.greeting (remove)"),
        "{}",
        text.out
    );
    assert!(
        text.out.contains("applying this only forgets"),
        "{}",
        text.out
    );
    assert!(!text.out.contains("caution:"), "{}", text.out);
    assert!(!text.out.contains(RETAINED), "{}", text.out);

    let json_run = run(
        &project,
        &["plan", "--env", "production", "--json"],
        &forgotten_routes(),
    );
    let value: Value = serde_json::from_str(json_run.out.trim()).unwrap();
    let first = &value["resources"][1];
    assert_eq!(first["address"], "experiments.greeting");
    assert!(first.get("caution").is_none(), "{first}");
}

/// A discard of a draft still says what Roblox keeps.
#[test]
fn the_plan_of_a_discarded_draft_still_prints_the_caution() {
    let project = Project::with("experiments: {}\n");
    project.bind(&[("experiments.greeting", "exp-1")]);
    let text = run(
        &project,
        &["plan", "--env", "production"],
        &discarded_routes(),
    );
    assert!(text.out.contains(RETAINED), "{}", text.out);
    let json_run = run(
        &project,
        &["plan", "--env", "production", "--json"],
        &discarded_routes(),
    );
    let value: Value = serde_json::from_str(json_run.out.trim()).unwrap();
    assert!(
        value["resources"][1]["caution"]
            .as_str()
            .is_some_and(|c| c.contains(RETAINED)),
        "{value}"
    );
}

/// Apply says `forgotten`, not `removed`, and the summary counts it with the removals and says so.
#[test]
fn the_apply_of_a_forgotten_experiment_says_forgotten_and_the_summary_counts_it() {
    let project = Project::with("experiments: {}\n");
    project.bind(&[("experiments.greeting", "exp-1")]);
    let result = run(
        &project,
        &["apply", "--env", "production", "--yes"],
        &forgotten_routes(),
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(writes(&result).is_empty(), "{:?}", writes(&result));
    assert!(
        result.out.contains("experiments.greeting: forgotten\n"),
        "{}",
        result.out
    );
    assert!(!result.out.contains("greeting: removed"), "{}", result.out);
    assert!(
        result
            .out
            .contains("Apply complete: 0 created, 0 replaced, 0 updated, 1 removed (1 only forgotten), 0 skipped, 0 failed."),
        "{}",
        result.out
    );
}

/// A discarded draft is still `removed`, with the plain count.
#[test]
fn the_apply_of_a_discarded_draft_still_says_removed() {
    let project = Project::with("experiments: {}\n");
    project.bind(&[("experiments.greeting", "exp-1")]);
    let transport = discarded_routes();
    transport.route_json(
        Method::Delete,
        &format!("{EXPERIMENTS}/exp-1"),
        200,
        pending("op-discard"),
    );
    transport.route_json(
        Method::Get,
        "/operations/op-discard",
        200,
        finished("op-discard", json!({"id": "exp-1"})),
    );
    let result = run(
        &project,
        &["apply", "--env", "production", "--yes"],
        &transport,
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        result.out.contains("experiments.greeting: removed\n"),
        "{}",
        result.out
    );
    assert!(result.out.contains(", 1 removed, "), "{}", result.out);
}
