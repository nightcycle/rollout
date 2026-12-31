//! Round 54: the forty-fourth reading's findings. A finished experiment is forgotten only after every config it could have
//! published to was read and judged; a missing winner key is confirmed by a later read before it holds; an experiment write
//! the plan offered and apply skipped on its read just before the call fails the run; the confirmation re-read's 404 is
//! checked against the revision list.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection or sleep.

use std::time::Duration;

use rbx_web::http::{Body, Method};
use rollout_state::{MemoryStore, State};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, apply_plan};
use crate::plan::{Action, HELD_WRITE_NOTE, Plan};
use crate::round43_tests::{
    COMPLETED, CONFIG, DRAFT_STATE, EXPERIMENTS, Env, LIST, RUNNING, both_bound,
    completing_project, defs, experiment_read, no_experiment, planned, row, run_plan, sections,
};
use crate::round48_tests::config_writes;

const DS: &str = "/configs/universes/100/repositories/DataStoresConfig";
const IEC_ADDRESS: &str = "configs.InExperienceConfig";
const DS_ADDRESS: &str = "configs.DataStoresConfig";
const EXPERIMENT_ADDRESS: &str = "experiments.greeting";

fn full(entries: Value, rules: Value, order: Value) -> Value {
    json!({"metadata": {"configVersion": 30}, "entries": entries,
           "conditionalRules": {"rules": rules, "rulesOrder": order}})
}

fn empty_answer() -> Value {
    json!({"entries": {}, "conditionalRules": null})
}

fn not_found() -> Value {
    json!({"title": "Not Found", "status": 404, "detail": "has no published config"})
}

fn real_rules() -> Value {
    json!({"r1": {"tokens": [{"operand": "x"}]}})
}

fn a_revision() -> Value {
    json!({"revisions": [{"repository": "x", "revisionId": "77", "version": 3, "time": "2026-12-04T10:00:00Z"}]})
}

fn body_of(env: &Env, method: Method, fragment: &str) -> Option<Value> {
    env.requests()
        .into_iter()
        .find(|r| r.method == method && r.url.contains(fragment))
        .and_then(|r| match r.body {
            Some(Body::Json(v)) => Some(v),
            _ => None,
        })
}

fn published_to(env: &Env, repository: &str) -> bool {
    env.writes()
        .iter()
        .any(|w| w.contains(&format!("{repository}/publish")))
}

fn ten_seconds(env: &Env) -> usize {
    env.clock
        .sleeps()
        .iter()
        .filter(|d| **d == Duration::from_secs(10))
        .count()
}

fn ds_writes(env: &Env) {
    env.route(Method::Get, &format!("{DS}/draft"), 404, not_found());
    env.route(
        Method::Put,
        &format!("{DS}/draft:overwrite"),
        200,
        json!({"draftHash": "h3"}),
    );
    env.route(
        Method::Post,
        &format!("{DS}/publish"),
        200,
        json!({"configVersion": 31}),
    );
}

fn ds_state() -> State {
    let mut state = State::new();
    state.bind(DS_ADDRESS, "DataStoresConfig");
    state
}

fn ds_project() -> Value {
    json!({"configs": {"DataStoresConfig": {"entries": {"k": "b"}}}})
}

fn kept_winner_routes(env: &Env) {
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED)], "total": 1}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
}

/// The CLI's flow: a plan, then `apply_plan` of that very plan, over one transport.
async fn plan_then_apply(env: &Env, project: Value, st: State) -> (Plan, ApplyReport, State) {
    let planned = run_plan(env, project.clone(), &st).await;
    let defs = defs();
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
    let mut state = st;
    let mut version = None;
    let report = apply_plan(
        &env.client,
        &input,
        &planned,
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    (planned, report, state)
}

/// Route the published reads of `path` in order: read `i` (1-based) answers `answer(i)`, and read `total + 1` on.
fn answers_of(env: &Env, path: &str, answer: &dyn Fn(usize) -> (u16, Value), total: usize) {
    for i in 1..=total {
        let (status, body) = answer(i);
        env.transport
            .route_json_times(Method::Get, path, status, body, 1);
    }
    let (status, body) = answer(total + 1);
    env.route(Method::Get, path, status, body);
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 4 (L1): the confirmation re-read's own 404 is checked against `absent-only-if`.
// ---------------------------------------------------------------------------------------------------------------------

/// `DataStoresConfig`, bound and published (its revision list shows a revision). The plan's read answers an empty 200 and
/// its confirmation a 404: the revision list is asked, shows a revision, and the 404 is not believed. No create is offered
/// or made.
#[tokio::test]
async fn r54_l1_an_empty_answer_then_a_404_is_checked_against_the_revision_list() {
    let env = Env::new("r54-l1");
    env.route(Method::Get, "/revisions", 200, a_revision());
    ds_writes(&env);
    no_experiment(&env);
    answers_of(
        &env,
        DS,
        &|i| match i {
            1 | 3 => (200, empty_answer()),
            2 | 4 => (404, not_found()),
            _ => (
                200,
                full(json!({"k": "a", "j": "c"}), real_rules(), json!(["r1"])),
            ),
        },
        4,
    );
    let (planned_run, report, _) = plan_then_apply(&env, ds_project(), ds_state()).await;
    let p = planned(&planned_run, DS_ADDRESS);
    assert_ne!(p.action, Action::Create, "{:?}", p.skipped);
    assert!(env.gets("/revisions") >= 1);
    assert!(!planned_run.held_record_notes().is_empty());
    assert!(
        !published_to(&env, "DataStoresConfig"),
        "{:?}",
        env.writes()
    );
    assert!(
        body_of(&env, Method::Put, "DataStoresConfig/draft:overwrite").is_none(),
        "{:?}",
        env.writes()
    );
    let _ = report;
}

/// The confirmation's 404 that the revision list agrees with (a repository never published) is believed: the create is made.
#[tokio::test]
async fn r54_l1_an_empty_answer_then_a_404_the_revision_list_agrees_with_is_believed() {
    let env = Env::new("r54-l1-true");
    env.route(Method::Get, "/revisions", 404, not_found());
    ds_writes(&env);
    no_experiment(&env);
    answers_of(
        &env,
        DS,
        &|i| match i {
            1 | 3 => (200, empty_answer()),
            _ => (404, not_found()),
        },
        4,
    );
    let (planned_run, report, _) = plan_then_apply(&env, ds_project(), State::new()).await;
    assert_eq!(planned(&planned_run, DS_ADDRESS).action, Action::Create);
    assert!(env.gets("/revisions") >= 1);
    assert!(published_to(&env, "DataStoresConfig"), "{:?}", env.writes());
    assert!(report.succeeded());
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 2 (F2): a missing winner key is confirmed by a later read before it holds.
// ---------------------------------------------------------------------------------------------------------------------

fn deleted_key_config() -> Value {
    // `rolloutTest` (where the winner "2" was published) was removed by a person; the rest is there.
    full(
        json!({"probe": "a", "old": "x"}),
        real_rules(),
        json!(["r1"]),
    )
}

fn with_key_config() -> Value {
    full(
        json!({"rolloutTest": "2", "probe": "a", "old": "x"}),
        real_rules(),
        json!(["r1"]),
    )
}

fn rules_only(with_experiment: bool) -> Value {
    let config = json!({"conditionalRules": {"rules": {"r1": {"tokens": [{"operand": "y"}]}}, "rulesOrder": ["r1"]}});
    if with_experiment {
        let mut p = completing_project("2");
        p["configs"]["InExperienceConfig"] = config;
        p
    } else {
        json!({"configs": {"InExperienceConfig": config}})
    }
}

/// How many reads of the published config were made before the first overwrite.
fn config_reads_before_the_overwrite(env: &Env) -> usize {
    let mut reads = 0;
    for request in env.requests() {
        if request.method == Method::Put
            && request.url.contains("InExperienceConfig/draft:overwrite")
        {
            break;
        }
        if request.method == Method::Get
            && request.url.contains(CONFIG)
            && !request.url.contains("/draft")
            && !request.url.contains("/revisions")
        {
            reads += 1;
        }
    }
    reads
}

/// No wrong answer: a person deleted the winner's key, every read lacks it, the project manages the rules only. The guard
/// reads again after the wait, finds the key missing again, and the whole call goes without it (it takes nothing away).
#[tokio::test]
async fn r54_f2_a_rules_only_project_sends_once_a_winner_key_is_missing_at_both_reads() {
    let env = Env::new("r54-f2");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(Method::Get, "/revisions", 200, a_revision());
    env.route(Method::Get, CONFIG, 200, deleted_key_config());
    let (p, report, _) = plan_then_apply(&env, rules_only(true), both_bound()).await;
    let config = planned(&p, IEC_ADDRESS);
    assert_eq!(config.action, Action::Update);
    let put = body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite")
        .unwrap_or_else(|| panic!("the call is made: {:?}", env.writes()));
    assert!(put.pointer("/entries/rolloutTest").is_none(), "{put}");
    assert_eq!(put.pointer("/entries/probe"), Some(&json!("a")), "{put}");
    assert_eq!(
        put.pointer("/conditionalRules/rules/r1/tokens/0/operand"),
        Some(&json!("y")),
        "{put}"
    );
    assert!(published_to(&env, "InExperienceConfig"));
    assert!(report.succeeded());
    assert!(ten_seconds(&env) >= 1);
}

/// The later read shows the key the first one lacked: the call is held whole (it is not reshaped), nothing is sent, and the
/// run fails with `N held`.
#[tokio::test]
async fn r54_f2_a_later_read_that_shows_the_key_holds_the_call() {
    // Calibrate: how many reads of the config come before the overwrite when the key is missing at every read.
    let env = Env::new("r54-f2-calibrate");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(Method::Get, "/revisions", 200, a_revision());
    env.route(Method::Get, CONFIG, 200, deleted_key_config());
    let _ = plan_then_apply(&env, rules_only(true), both_bound()).await;
    let reads = config_reads_before_the_overwrite(&env);
    assert!(reads >= 3, "{reads}");
    // The last of those reads is the confirmation: it shows the key.
    let env = Env::new("r54-f2-shows");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(Method::Get, "/revisions", 200, a_revision());
    answers_of(
        &env,
        CONFIG,
        &|i| {
            if i < reads {
                (200, deleted_key_config())
            } else {
                (200, with_key_config())
            }
        },
        reads,
    );
    let (_, report, _) = plan_then_apply(&env, rules_only(true), both_bound()).await;
    assert!(
        body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite").is_none(),
        "{:?}",
        env.writes()
    );
    assert!(!published_to(&env, "InExperienceConfig"));
    assert!(!report.succeeded());
    let result = report
        .resources
        .iter()
        .find(|r| r.address == IEC_ADDRESS)
        .unwrap();
    assert!(
        result
            .held
            .iter()
            .any(|h| h.reason.contains("seconds later")),
        "{:?}",
        result.held
    );
}

/// A confirmation read that cannot be read holds the call too.
#[tokio::test]
async fn r54_f2_a_confirmation_that_cannot_be_read_holds_the_call() {
    let env = Env::new("r54-f2-calibrate-2");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(Method::Get, "/revisions", 200, a_revision());
    env.route(Method::Get, CONFIG, 200, deleted_key_config());
    let _ = plan_then_apply(&env, rules_only(true), both_bound()).await;
    let reads = config_reads_before_the_overwrite(&env);
    let env = Env::new("r54-f2-unreadable");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(Method::Get, "/revisions", 200, a_revision());
    answers_of(
        &env,
        CONFIG,
        &|i| {
            if i < reads {
                (200, deleted_key_config())
            } else {
                (500, json!({"message": "internal"}))
            }
        },
        reads,
    );
    let (_, report, _) = plan_then_apply(&env, rules_only(true), both_bound()).await;
    assert!(
        body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite").is_none(),
        "{:?}",
        env.writes()
    );
    assert!(!report.succeeded());
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 1 (F1): a finished experiment is forgotten only after every config is read and judged.
// ---------------------------------------------------------------------------------------------------------------------

fn winner_config() -> Value {
    full(
        json!({"rolloutTest": "2", "probe": "a", "old": "x"}),
        real_rules(),
        json!(["r1"]),
    )
}

fn stale_project_without_experiment() -> Value {
    json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "1", "probe": "a", "old": "x"}}}})
}

fn keeping_project_without_experiment() -> Value {
    json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "2", "probe": "a", "old": "x"}}}})
}

fn leaving_out_project_without_experiment() -> Value {
    json!({"configs": {"InExperienceConfig": {"entries": {"probe": "a", "old": "x"}}}})
}

fn forget_of(plan: &Plan) -> &crate::plan::ResourcePlan {
    planned(plan, EXPERIMENT_ADDRESS)
}

fn wrong_answers() -> [(&'static str, (u16, Value)); 3] {
    [
        ("404", (404, not_found())),
        ("5xx", (500, json!({"message": "internal"}))),
        ("429", (429, json!({"message": "too many requests"}))),
    ]
}

/// One wrong answer at the config's read in the plan leaves the forget held (the project's value contradicts the winner,
/// whatever that read said), and the next run, every answer right, holds the config change and the forget too.
#[tokio::test]
async fn r54_f1_one_wrong_config_read_does_not_let_the_forget_go() {
    for (name, wrong) in wrong_answers() {
        let env = Env::new("r54-f1-one");
        config_writes(&env);
        kept_winner_routes(&env);
        env.route(Method::Get, "/revisions", 200, a_revision());
        let w = wrong.clone();
        answers_of(
            &env,
            CONFIG,
            &move |i| {
                if i <= 1 {
                    w.clone()
                } else {
                    (200, winner_config())
                }
            },
            1,
        );
        let (p1, first, after) =
            plan_then_apply(&env, stale_project_without_experiment(), both_bound()).await;
        assert!(
            after.resource(EXPERIMENT_ADDRESS).is_some(),
            "{name}: forgotten; notes {:?}",
            p1.held_record_notes()
        );
        assert_eq!(forget_of(&p1).action, Action::None, "{name}");
        assert!(
            forget_of(&p1)
                .notes
                .iter()
                .any(|n| n.name == HELD_WRITE_NOTE),
            "{name}"
        );
        let _ = first;
        let (p2, second, after) =
            plan_then_apply(&env, stale_project_without_experiment(), after).await;
        assert!(after.resource(EXPERIMENT_ADDRESS).is_some(), "{name}");
        assert!(!p2.held_record_notes().is_empty(), "{name}");
        assert!(
            body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite").is_none(),
            "{name}: {:?}",
            env.writes()
        );
        assert!(!published_to(&env, "InExperienceConfig"), "{name}");
        let _ = second;
    }
}

/// Every read of the config in the run is wrong (a 404 the revision list contradicts, a 5xx, a 429): the config could not be
/// read or was doubted, so the forget is held, with the reason, and nothing is sent. A project that sets no value for the
/// key is held the same, since the config was not read and judged.
#[tokio::test]
async fn r54_f1_a_config_that_cannot_be_read_holds_the_forget() {
    for (name, wrong) in wrong_answers() {
        for (project_name, project) in [
            ("stale", stale_project_without_experiment()),
            ("keeping", keeping_project_without_experiment()),
            ("leaving out", leaving_out_project_without_experiment()),
        ] {
            let env = Env::new("r54-f1-all");
            config_writes(&env);
            kept_winner_routes(&env);
            env.route(Method::Get, "/revisions", 200, a_revision());
            env.route(Method::Get, CONFIG, wrong.0, wrong.1.clone());
            let (p, report, after) = plan_then_apply(&env, project, both_bound()).await;
            assert!(
                after.resource(EXPERIMENT_ADDRESS).is_some(),
                "{name} {project_name}: forgotten; notes {:?}",
                p.held_record_notes()
            );
            assert_eq!(forget_of(&p).action, Action::None, "{name} {project_name}");
            let note = forget_of(&p)
                .notes
                .iter()
                .find(|n| n.name == HELD_WRITE_NOTE)
                .unwrap_or_else(|| panic!("{name} {project_name}: no note"));
            assert!(
                note.text.contains("exp-1") && note.text.contains("configs.InExperienceConfig"),
                "{name} {project_name}: {}",
                note.text
            );
            assert!(
                !published_to(&env, "InExperienceConfig"),
                "{name} {project_name}: {:?}",
                env.writes()
            );
            let _ = report;
        }
    }
}

/// With every answer right, a project that holds the winner's value forgets the experiment, as before, with exit 0 and no
/// note; so does one that leaves the key out where the config has no value for it (the key is gone on Roblox).
#[tokio::test]
async fn r54_f1_a_clean_run_forgets_the_experiment() {
    for (name, project, live) in [
        (
            "keeping",
            keeping_project_without_experiment(),
            winner_config(),
        ),
        (
            "leaving out, the key gone",
            leaving_out_project_without_experiment(),
            deleted_key_config(),
        ),
    ] {
        let env = Env::new("r54-f1-clean");
        config_writes(&env);
        kept_winner_routes(&env);
        env.route(Method::Get, "/revisions", 200, a_revision());
        env.route(Method::Get, CONFIG, 200, live);
        let (p, report, after) = plan_then_apply(&env, project, both_bound()).await;
        assert!(
            p.held_record_notes().is_empty(),
            "{name}: {:?}",
            p.held_record_notes()
        );
        assert!(after.resource(EXPERIMENT_ADDRESS).is_none(), "{name}");
        assert!(report.succeeded(), "{name}");
    }
}

/// The plan read the config and judged it, and apply's read of the config just before the forget is wrong: the forget is
/// held at apply, and the run fails.
#[tokio::test]
async fn r54_f1_at_apply_a_config_that_cannot_be_read_holds_the_forget() {
    // Calibrate: how many reads of the config a clean run makes before the forget goes.
    let env = Env::new("r54-f1-apply-calibrate");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(Method::Get, "/revisions", 200, a_revision());
    env.route(Method::Get, CONFIG, 200, winner_config());
    let (p, _, _) = plan_then_apply(&env, keeping_project_without_experiment(), both_bound()).await;
    assert!(p.held_record_notes().is_empty());
    let plan_reads = {
        let env = Env::new("r54-f1-apply-plan-only");
        config_writes(&env);
        kept_winner_routes(&env);
        env.route(Method::Get, "/revisions", 200, a_revision());
        env.route(Method::Get, CONFIG, 200, winner_config());
        let _ = run_plan(&env, keeping_project_without_experiment(), &both_bound()).await;
        env.gets(CONFIG) - env.gets(&format!("{CONFIG}/draft")) - env.gets("/revisions")
    };
    for (name, wrong) in wrong_answers() {
        let env = Env::new("r54-f1-apply");
        config_writes(&env);
        kept_winner_routes(&env);
        env.route(Method::Get, "/revisions", 200, a_revision());
        let w = wrong.clone();
        answers_of(
            &env,
            CONFIG,
            &move |i| {
                if i > plan_reads {
                    w.clone()
                } else {
                    (200, winner_config())
                }
            },
            plan_reads,
        );
        let (p, report, after) =
            plan_then_apply(&env, keeping_project_without_experiment(), both_bound()).await;
        assert_eq!(forget_of(&p).action, Action::Remove, "{name}");
        assert!(
            after.resource(EXPERIMENT_ADDRESS).is_some(),
            "{name}: forgotten"
        );
        assert!(!report.succeeded(), "{name}");
        let result = report
            .resources
            .iter()
            .find(|r| r.address == EXPERIMENT_ADDRESS)
            .unwrap();
        assert_eq!(result.held.len(), 1, "{name}: {:?}", result.held);
        assert!(
            result.held[0].reason.contains("configs.InExperienceConfig"),
            "{name}: {:?}",
            result.held
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 3 (F3): an experiment write the plan offered and apply skipped on its read just before the call fails the run.
// ---------------------------------------------------------------------------------------------------------------------

fn completing_run_project() -> Value {
    let mut project = completing_project("2");
    project.as_object_mut().unwrap().remove("configs");
    project
}

fn bound_experiment() -> State {
    let mut st = State::new();
    st.bind(EXPERIMENT_ADDRESS, "exp-1");
    st
}

/// A completion the plan offered, skipped at apply because the read just before the call answered 404 or failed: held,
/// exit 1, `1 held`.
#[tokio::test]
async fn r54_f3_a_skipped_completion_fails_the_run() {
    for (name, wrong) in [
        ("404", (404, json!({"message": "not found"}))),
        ("5xx", (500, json!({"message": "internal"}))),
        ("429", (429, json!({"message": "too many requests"}))),
    ] {
        let env = Env::new("r54-f3");
        env.route(
            Method::Get,
            LIST,
            200,
            json!({"experiments": [row("exp-1", RUNNING)], "total": 1}),
        );
        let path = format!("{EXPERIMENTS}/experiments/exp-1");
        let w = wrong.clone();
        answers_of(
            &env,
            &path,
            &move |i| {
                if i == 2 {
                    w.clone()
                } else {
                    (200, experiment_read("exp-1", RUNNING, "rolloutTest"))
                }
            },
            2,
        );
        env.route(
            Method::Post,
            &format!("{EXPERIMENTS}/experiments/exp-1:complete"),
            200,
            json!({"operation": {"operationId": "op-c", "done": true}}),
        );
        let (p, report, _) =
            plan_then_apply(&env, completing_run_project(), bound_experiment()).await;
        assert_eq!(
            planned(&p, EXPERIMENT_ADDRESS).action,
            Action::Update,
            "{name}"
        );
        assert!(
            !env.writes().iter().any(|w| w.contains(":complete")),
            "{name}"
        );
        assert!(
            !report.succeeded(),
            "{name}: the run exits 1: {:?} {:?}",
            report
                .resources
                .iter()
                .map(|r| (
                    r.address.clone(),
                    r.skipped.clone(),
                    r.held.clone(),
                    r.notes.clone()
                ))
                .collect::<Vec<_>>(),
            env.requests()
                .iter()
                .map(|r| format!("{} {}", r.method, r.url))
                .collect::<Vec<_>>()
        );
        let result = report
            .resources
            .iter()
            .find(|r| r.address == EXPERIMENT_ADDRESS)
            .unwrap();
        assert_eq!(result.held.len(), 1, "{name}: {:?}", result.held);
        assert_eq!(result.held[0].name, "state", "{name}");
    }
}

/// An update of a draft the plan offered, skipped at apply because the read just before the call answered 404: held too.
#[tokio::test]
async fn r54_f3_a_skipped_update_fails_the_run() {
    let env = Env::new("r54-f3-update");
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", DRAFT_STATE)], "total": 1}),
    );
    let path = format!("{EXPERIMENTS}/experiments/exp-1");
    answers_of(
        &env,
        &path,
        &|i| {
            if i == 2 {
                (404, json!({"message": "not found"}))
            } else {
                (200, experiment_read("exp-1", DRAFT_STATE, "rolloutTest"))
            }
        },
        2,
    );
    env.route(
        Method::Patch,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        json!({"operation": {"operationId": "op-u", "done": true}}),
    );
    let mut project = completing_run_project();
    project["experiments"]["greeting"]
        .as_object_mut()
        .unwrap()
        .remove("state");
    project["experiments"]["greeting"]
        .as_object_mut()
        .unwrap()
        .remove("completeWith");
    project["experiments"]["greeting"]["exposurePercent"] = json!(30);
    let (p, report, _) = plan_then_apply(&env, project, bound_experiment()).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Update);
    assert!(
        !env.writes().iter().any(|w| w.starts_with("PATCH")),
        "{:?}",
        env.writes()
    );
    assert!(!report.succeeded());
    let result = report
        .resources
        .iter()
        .find(|r| r.address == EXPERIMENT_ADDRESS)
        .unwrap();
    assert!(!result.held.is_empty());
}
