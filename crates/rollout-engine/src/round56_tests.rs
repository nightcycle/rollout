//! Round 56: the forty-sixth reading's findings. A kept winner is judged even when a running experiment holds its key (a
//! finished experiment's forget is held when the project would undo its winner), and nothing may change between the
//! reads that shaped a whole config call and the call: the last read of the config, made after the guard's survey and
//! after every wait, must equal the read the call's carried values were shaped from.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection or sleep. Each hold this round adds or changes has a test that runs the next plan and apply, with every
//! answer right and the project changed as the hold's own message advises (or not at all, where it says to run again), and
//! shows that the hold ends, that the run exits 0, and that Roblox ends with the values the project asks for.

use rbx_web::http::Method;
use rollout_state::State;
use serde_json::{Value, json};

use crate::apply::ApplyReport;
use crate::plan::{Action, HELD_WRITE_NOTE, Plan};
use crate::round43_tests::{
    COMPLETED, CONFIG, EXPERIMENTS, Env, LIST, RUNNING, both_bound, experiment_read, patch_draft,
    planned, row,
};
use crate::round48_tests::config_writes;
use crate::round55_tests::{
    EXPERIMENT_ADDRESS, IEC_ADDRESS, a_revision, answers_of, config_of,
    config_reads_before_the_overwrite, entries, forget_note, full, held_of, last_put, overwrites,
    plan_then_apply, published_to, real_rules,
};

// ---------------------------------------------------------------------------------------------------------------------
// Decision 1 (F1): a kept winner is judged even when a running experiment holds its key.
// ---------------------------------------------------------------------------------------------------------------------

const NOT_FOUND: fn() -> Value = || json!({"title": "Not Found", "status": 404});

fn project_with(winner_key_value: &str, probe: &str) -> Value {
    json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": winner_key_value, "probe": probe, "old": "x"},
           "conditionalRules": {"rules": real_rules(), "rulesOrder": ["r1"]}}}})
}

/// The finished experiment `exp-1` (its winner "2" at `rolloutTest`) and the running `exp-2` (a treatment "3" at the same
/// key, started in the Creator Hub), with the config holding the winner. The partial update of `probe` goes to Roblox
/// with `n` reads of the published config before it.
fn f1_env(name: &str, (n, d): (usize, usize)) -> Env {
    let env = Env::new(name);
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED), row("exp-2", RUNNING)], "total": 2}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    let mut second = experiment_read("exp-2", RUNNING, "rolloutTest");
    second["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"]
        [1]["configEntry"]["entryValue"] = json!("3");
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-2"),
        200,
        second,
    );
    env.route(Method::Get, "/revisions", 200, a_revision());
    // The draft: none before the partial call (three reads), the patch's touched entries after it.
    env.transport
        .route_json_times(Method::Get, &format!("{CONFIG}/draft"), 404, NOT_FOUND(), d);
    env.route(
        Method::Get,
        &format!("{CONFIG}/draft"),
        200,
        patch_draft("h2", &json!({"probe": "b"})),
    );
    env.transport
        .route_json_times(Method::Get, CONFIG, 200, config_of(entries("2")), n);
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(
            json!({"rolloutTest": "2", "probe": "b", "old": "x"}),
            real_rules(),
            json!(["r1"]),
            31,
        ),
    );
    env.route(
        Method::Patch,
        &format!("{CONFIG}/draft"),
        200,
        json!({"draftHash": "h2"}),
    );
    env.route(
        Method::Post,
        &format!("{CONFIG}/publish"),
        200,
        json!({"configVersion": 31}),
    );
    env
}

/// How many reads of the published config and of the draft come before the partial call in a clean run of `project`.
async fn f1_reads(project: Value) -> (usize, usize) {
    let env = f1_env("r56-f1-cal", (60, 60));
    let _ = plan_then_apply(&env, project, both_bound()).await;
    let (mut reads, mut drafts) = (0, 0);
    for request in env.requests() {
        if request.method == Method::Patch {
            break;
        }
        if request.method != Method::Get || !request.url.contains(CONFIG) {
            continue;
        }
        if request.url.contains("/draft") {
            drafts += 1;
        } else if !request.url.contains("/revisions") {
            reads += 1;
        }
    }
    (reads, drafts)
}

fn patches(env: &Env) -> Vec<Value> {
    env.requests()
        .into_iter()
        .filter(|r| r.method == Method::Patch && r.url.contains("InExperienceConfig/draft"))
        .filter_map(|r| match r.body {
            Some(rbx_web::http::Body::Json(v)) => Some(v),
            _ => None,
        })
        .collect()
}

fn forget_held(plan: &Plan) -> bool {
    planned(plan, EXPERIMENT_ADDRESS).action == Action::None
        && planned(plan, EXPERIMENT_ADDRESS)
            .notes
            .iter()
            .any(|n| n.name == HELD_WRITE_NOTE)
}

/// The reviewer's F1: A rolled out "2", B runs on the same key, and the project still has "1", takes A out and changes
/// `probe`. The plan and apply hold A's forget (the project would undo its winner), beside the running hold for the key;
/// `probe` is still written, and the winner is not undone.
#[tokio::test]
async fn r56_f1_a_running_experiment_on_the_same_key_does_not_let_a_finished_ones_forget_go() {
    let n = f1_reads(project_with("1", "b")).await;
    let env = f1_env("r56-f1-hold", n);
    let (p, report, after) = plan_then_apply(&env, project_with("1", "b"), both_bound()).await;
    assert!(forget_held(&p), "{:?}", planned(&p, EXPERIMENT_ADDRESS));
    let note = forget_note(&p).unwrap_or_default();
    assert!(note.contains("set rolloutTest to \"2\""), "{note}");
    assert!(
        after.resource(EXPERIMENT_ADDRESS).is_some(),
        "A is not forgotten: {:?}",
        report.resources
    );
    // The running experiment's hold stays, and the other entry goes in part.
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    let sent = patches(&env);
    assert_eq!(sent.len(), 1, "{:?}", env.writes());
    assert_eq!(
        sent[0].pointer("/entries/probe"),
        Some(&json!("b")),
        "{:?}",
        sent[0]
    );
    assert!(
        sent[0].pointer("/entries/rolloutTest").is_none(),
        "{:?}",
        sent[0]
    );
    assert!(published_to(&env, "InExperienceConfig"));
}

/// The hold's advice (set rolloutTest to "2") ends it: with B still running, the next plan and apply, every answer right,
/// forget A with no note, write `probe` in part, never touch the winner's key, and exit 0.
#[tokio::test]
async fn r56_f1_the_advice_ends_the_hold_while_the_running_experiment_still_holds_the_key() {
    let n = f1_reads(project_with("2", "b")).await;
    let env = f1_env("r56-f1-advice", n);
    let (p, report, after) = plan_then_apply(&env, project_with("2", "b"), both_bound()).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
    assert_eq!(forget_note(&p), None);
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    let sent = patches(&env);
    assert_eq!(sent.len(), 1, "{:?}", env.writes());
    assert_eq!(
        sent[0].pointer("/entries/probe"),
        Some(&json!("b")),
        "{:?}",
        sent[0]
    );
    assert!(
        sent[0].pointer("/entries/rolloutTest").is_none(),
        "{:?}",
        sent[0]
    );
    assert!(published_to(&env, "InExperienceConfig"));
}

/// The reviewer's control `r46_p1`: no other change, so the config's only change is held; the forget is held too (this
/// already held before the round, and still does).
#[tokio::test]
async fn r56_f1_control_with_no_other_change_the_forget_is_held() {
    let n = f1_reads(project_with("1", "a")).await;
    let env = f1_env("r56-f1-control", n);
    let (p, _, after) = plan_then_apply(&env, project_with("1", "a"), both_bound()).await;
    assert!(forget_held(&p), "{:?}", planned(&p, EXPERIMENT_ADDRESS));
    assert!(after.resource(EXPERIMENT_ADDRESS).is_some());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
}

/// The running experiment's own key is left alone and an unrelated finished experiment's key is not held: where the
/// project keeps the winner, nothing is held beside the running hold, so the forget goes (the same run as the advice).
#[tokio::test]
async fn r56_f1_a_project_that_keeps_the_winner_forgets_the_experiment_and_holds_nothing_for_it() {
    let n = f1_reads(project_with("2", "a")).await;
    let env = f1_env("r56-f1-keeps", n);
    let (p, report, after) = plan_then_apply(&env, project_with("2", "a"), both_bound()).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
    assert_eq!(forget_note(&p), None);
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 2 (F2): nothing changes between the reads that shaped a whole call and the call.
// ---------------------------------------------------------------------------------------------------------------------

/// What goes wrong at the guard, between the reads that shaped the call and the overwrite.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    /// Nothing: every answer is right and nothing changes.
    Clean,
    /// The guard's survey waits (the list shows no experiment where the state holds one), and a person publishes a rule.
    SurveyWait,
    /// The guard's survey is answered 429 once, and a person publishes a rule while it backs off.
    SurveyRetry,
    /// The guard's own read of the config answers an empty 200, and a person publishes a rule during its confirmation.
    GuardEmpty,
    /// The guard's own read of the config is answered 429 once, and a person publishes a rule while it backs off.
    GuardRetry,
}

fn f2_project(probe: &str) -> Value {
    json!({"configs": {"InExperienceConfig": {"entries": {"probe": probe, "old": "x"}}}})
}

fn config_state() -> State {
    crate::round43_tests::state()
}

fn f2_state(fault: Fault) -> State {
    if fault == Fault::SurveyWait {
        both_bound()
    } else {
        config_state()
    }
}

/// The config as Roblox has it until a person publishes a rule: two entries and the rule `r1`.
fn before_person() -> Value {
    full(
        json!({"probe": "a", "old": "x"}),
        real_rules(),
        json!(["r1"]),
        30,
    )
}

/// The same after a person published `r2`.
fn after_person() -> Value {
    full(
        json!({"probe": "a", "old": "x"}),
        json!({"r1": {"tokens": [{"operand": "x"}]}, "r2": {"tokens": [{"operand": "z"}]}}),
        json!(["r1", "r2"]),
        31,
    )
}

/// The routes of one scenario. `at` is the number of the guard's read of the config and `list_at` the number of the guard's
/// survey of the experiments, each counted over the run in a clean case; the fault falls at them.
fn f2_env(name: &str, fault: Fault, (at, list_at): (usize, usize)) -> Env {
    let env = if matches!(fault, Fault::SurveyRetry | Fault::GuardRetry) {
        let (client, transport, clock) = crate::testing::routed_client_retrying();
        Env {
            client,
            transport,
            clock,
            dir: crate::round43_tests::dir(name),
        }
    } else {
        Env::new(name)
    };
    config_writes(&env);
    env.route(Method::Get, "/revisions", 200, a_revision());
    let empty_list = json!({"experiments": [], "total": 0});
    let too_many = json!({"message": "Too many requests"});
    answers_of(
        &env,
        LIST,
        &|i| {
            if fault == Fault::SurveyRetry && i == list_at {
                (429, too_many.clone())
            } else {
                (200, empty_list.clone())
            }
        },
        list_at,
    );
    answers_of(
        &env,
        CONFIG,
        &|i| match fault {
            Fault::Clean => (200, before_person()),
            Fault::SurveyWait | Fault::SurveyRetry => (
                200,
                if i < at {
                    before_person()
                } else {
                    after_person()
                },
            ),
            Fault::GuardEmpty => match i {
                _ if i < at => (200, before_person()),
                _ if i == at => (
                    200,
                    json!({"metadata": {"configVersion": 30}, "entries": {}, "conditionalRules": null}),
                ),
                _ => (200, after_person()),
            },
            Fault::GuardRetry => match i {
                _ if i < at => (200, before_person()),
                _ if i == at => (429, too_many.clone()),
                _ => (200, after_person()),
            },
        },
        at,
    );
    env
}

/// The number of the guard's read of the config and of its survey of the experiments in a clean run: the last of each
/// before the overwrite.
async fn f2_calibrated(fault: Fault) -> (usize, usize) {
    let env = f2_env("r56-f2-cal", fault, (60, 60));
    let _ = plan_then_apply(&env, f2_project("b"), f2_state(fault)).await;
    let lists = env
        .requests()
        .into_iter()
        .take_while(|r| !(r.method == Method::Put && r.url.contains("draft:overwrite")))
        .filter(|r| r.method == Method::Get && r.url.contains("/experiments?"))
        .count();
    (config_reads_before_the_overwrite(&env), lists)
}

fn changed_hold(report: &ApplyReport) -> bool {
    held_of(report, IEC_ADDRESS)
        .iter()
        .any(|(_, reason)| reason.contains("changed on Roblox after rollout read it; run again"))
}

/// A person's rule published at the fault is not taken away: the call is held ("run again"), nothing is sent, and the next
/// plan and apply, with every answer right (the rule is there at every read), send the call with the rule kept and the
/// project's entry, and exit 0.
async fn the_rule_is_kept(name: &str, fault: Fault) {
    let at = f2_calibrated(fault).await;
    let env = f2_env(name, fault, at);
    let (_, report, after) = plan_then_apply(&env, f2_project("b"), f2_state(fault)).await;
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    assert!(
        !published_to(&env, "InExperienceConfig"),
        "{:?}",
        env.writes()
    );
    assert!(!report.succeeded(), "the hold fails the run");
    assert!(changed_hold(&report), "{:?}", held_of(&report, IEC_ADDRESS));
    // Run again, every answer right: the rule is on Roblox at every read.
    let (_, report, _) = plan_then_apply(&env, f2_project("b"), after).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    assert_eq!(overwrites(&env), 1, "{:?}", env.writes());
    let put = last_put(&env).unwrap_or_default();
    assert_eq!(put.pointer("/entries/probe"), Some(&json!("b")), "{put}");
    assert!(put.pointer("/conditionalRules/rules/r2").is_some(), "{put}");
    assert!(put.pointer("/conditionalRules/rules/r1").is_some(), "{put}");
    assert!(published_to(&env, "InExperienceConfig"));
}

/// The reviewer's `r46_f2`: the survey's confirmation wait of an empty list falls between the guard's read and the call.
#[tokio::test]
async fn r56_f2_a_rule_published_during_the_surveys_wait_is_kept() {
    the_rule_is_kept("r56-f2-survey-wait", Fault::SurveyWait).await;
}

/// The reviewer's `r46_f2b`: one 429 at the survey's list.
#[tokio::test]
async fn r56_f2_a_rule_published_while_the_survey_is_rate_limited_is_kept() {
    the_rule_is_kept("r56-f2-survey-429", Fault::SurveyRetry).await;
}

/// The reviewer's `r46_f2c`: one empty 200 at the guard's own read of the config, confirmed ten seconds later.
#[tokio::test]
async fn r56_f2_a_rule_published_during_the_guard_reads_confirmation_is_kept() {
    the_rule_is_kept("r56-f2-read-empty", Fault::GuardEmpty).await;
}

/// The reviewer's `r46_f2d`: one 429 at the guard's own read of the config.
#[tokio::test]
async fn r56_f2_a_rule_published_while_the_guards_read_is_rate_limited_is_kept() {
    the_rule_is_kept("r56-f2-read-429", Fault::GuardRetry).await;
}

/// A steady state: nothing changes at any read, so nothing is held and the call goes once, with the rules as they are.
#[tokio::test]
async fn r56_f2_a_steady_state_sends_the_call_with_no_false_hold() {
    let env = f2_env("r56-f2-steady", Fault::Clean, (60, 60));
    let (_, report, _) = plan_then_apply(&env, f2_project("b"), config_state()).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    assert_eq!(overwrites(&env), 1, "{:?}", env.writes());
    let put = last_put(&env).unwrap_or_default();
    assert_eq!(put.pointer("/entries/probe"), Some(&json!("b")), "{put}");
    assert!(put.pointer("/conditionalRules/rules/r1").is_some(), "{put}");
    assert!(put.pointer("/conditionalRules/rules/r2").is_none(), "{put}");
    assert!(held_of(&report, IEC_ADDRESS).is_empty());
    // The reads of the config before the overwrite: the plan's, then apply's judgement, the two that shaped the carried rules, and the last (four in apply).
    assert_eq!(config_reads_before_the_overwrite(&env), 5);
}

fn rules_only_project(rules: Value) -> Value {
    json!({"configs": {"InExperienceConfig": {"conditionalRules": {"rules": rules, "rulesOrder": ["r1"]}}}})
}

fn empty_entries(rules: Value, version: u64) -> Value {
    full(json!({}), rules, json!(["r1"]), version)
}

/// The carried entries read empty at both reads and are confirmed by a read made ten seconds later: what the call carries
/// from the two earlier reads (the rules) must not have changed during that wait. A person changes the rule during it: the
/// call is held, and the next run, every read showing the person's rule, sends it with the project's rules.
#[tokio::test]
async fn r56_f2_a_rule_changed_during_the_confirmation_of_empty_entries_holds_the_call() {
    let new_rules = json!({"r1": {"tokens": [{"operand": "q"}]}});
    let project = rules_only_project(json!({"r1": {"tokens": [{"operand": "y"}]}}));
    let calibrate = Env::new("r56-f2-carry-cal");
    config_writes(&calibrate);
    calibrate.route(Method::Get, "/revisions", 200, a_revision());
    calibrate.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [], "total": 0}),
    );
    calibrate.route(Method::Get, CONFIG, 200, empty_entries(real_rules(), 30));
    let _ = plan_then_apply(&calibrate, project.clone(), config_state()).await;
    let guard_read = config_reads_before_the_overwrite(&calibrate);
    let env = Env::new("r56-f2-carry");
    config_writes(&env);
    env.route(Method::Get, "/revisions", 200, a_revision());
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [], "total": 0}),
    );
    // The confirmation read comes just before the guard's.
    let wait_read = guard_read - 1;
    answers_of(
        &env,
        CONFIG,
        &|i| {
            if i < wait_read {
                (200, empty_entries(real_rules(), 30))
            } else {
                (200, empty_entries(new_rules.clone(), 31))
            }
        },
        wait_read,
    );
    let (_, report, after) = plan_then_apply(&env, project.clone(), config_state()).await;
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    assert!(!report.succeeded());
    assert!(changed_hold(&report), "{:?}", held_of(&report, IEC_ADDRESS));
    let (_, report, _) = plan_then_apply(&env, project, after).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    let put = last_put(&env).unwrap_or_default();
    assert_eq!(
        put.pointer("/conditionalRules/rules/r1/tokens/0/operand"),
        Some(&json!("y")),
        "{put}"
    );
}
