//! Round 55: the forty-fifth reading's findings. A finished experiment's forget is judged by what the live config holds (a
//! winner counts only where the config holds it, and a project that carries `entries` cannot undo one); the ten-second
//! confirmation of a missing winner key cannot lose a change made during it; every experiment write the plan offered and
//! apply skipped fails the run.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection or sleep. Each hold this round adds or changes has a test that runs the next plan and apply, with every answer
//! right and the project changed as the hold's own message advises (or not at all, where it says to run again), and shows
//! that the hold ends, that the run exits 0, and that Roblox ends with the values the project asks for.

use rbx_web::http::{Body, Method};
use rollout_state::{MemoryStore, State};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, apply_plan};
use crate::plan::{Action, HELD_WRITE_NOTE, Plan};
use crate::round43_tests::{
    COMPLETED, CONFIG, DRAFT_STATE, EXPERIMENTS, Env, LIST, RUNNING, both_bound,
    completing_project, defs, experiment_read, planned, row, run_plan, sections,
};
use crate::round48_tests::config_writes;

pub(crate) const IEC_ADDRESS: &str = "configs.InExperienceConfig";
pub(crate) const EXPERIMENT_ADDRESS: &str = "experiments.greeting";

pub(crate) fn full(entries: Value, rules: Value, order: Value, version: u64) -> Value {
    json!({"metadata": {"configVersion": version}, "entries": entries,
           "conditionalRules": {"rules": rules, "rulesOrder": order}})
}

pub(crate) fn real_rules() -> Value {
    json!({"r1": {"tokens": [{"operand": "x"}]}})
}

fn changed_rules() -> Value {
    json!({"r1": {"tokens": [{"operand": "y"}]}})
}

pub(crate) fn a_revision() -> Value {
    json!({"revisions": [{"repository": "x", "revisionId": "77", "version": 3, "time": "2026-12-04T10:00:00Z"}]})
}

pub(crate) fn config_of(entries: Value) -> Value {
    full(entries, real_rules(), json!(["r1"]), 30)
}

pub(crate) fn last_put(env: &Env) -> Option<Value> {
    env.requests()
        .into_iter()
        .filter(|r| r.method == Method::Put && r.url.contains("InExperienceConfig/draft:overwrite"))
        .next_back()
        .and_then(|r| match r.body {
            Some(Body::Json(v)) => Some(v),
            _ => None,
        })
}

pub(crate) fn published_to(env: &Env, repository: &str) -> bool {
    env.writes()
        .iter()
        .any(|w| w.contains(&format!("{repository}/publish")))
}

pub(crate) fn overwrites(env: &Env) -> usize {
    env.writes()
        .iter()
        .filter(|w| w.contains("draft:overwrite"))
        .count()
}

/// The completed experiment `exp-1`, as Roblox lists and reads it.
pub(crate) fn completed_routes(env: &Env, read: Value) {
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
        read,
    );
}

/// An experiment with a baseline and two treatments on the same key, "2" and "3".
fn three_variant_read() -> Value {
    let mut read = experiment_read("exp-1", COMPLETED, "rolloutTest");
    read["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"] = json!([
        {"variantMeta": {"label": "control", "isBaseline": true, "weight": 34, "variantId": "9001"},
         "configEntry": {"key": "rolloutTest"}},
        {"variantMeta": {"label": "two", "isBaseline": false, "weight": 33, "variantId": "9002"},
         "configEntry": {"key": "rolloutTest", "entryValue": "2"}},
        {"variantMeta": {"label": "three", "isBaseline": false, "weight": 33, "variantId": "9003"},
         "configEntry": {"key": "rolloutTest", "entryValue": "3"}}
    ]);
    read
}

/// The CLI's flow: a plan, then `apply_plan` of that very plan, over one transport.
pub(crate) async fn plan_then_apply(
    env: &Env,
    project: Value,
    st: State,
) -> (Plan, ApplyReport, State) {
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

pub(crate) fn forget_note(plan: &Plan) -> Option<String> {
    planned(plan, EXPERIMENT_ADDRESS)
        .notes
        .iter()
        .find(|n| n.name == HELD_WRITE_NOTE)
        .map(|n| n.text.clone())
}

/// Route the reads of `path` in order: read `i` (1-based) answers `answer(i)`, and read `total + 1` on.
pub(crate) fn answers_of(
    env: &Env,
    path: &str,
    answer: &dyn Fn(usize) -> (u16, Value),
    total: usize,
) {
    for i in 1..=total {
        let (status, body) = answer(i);
        env.transport
            .route_json_times(Method::Get, path, status, body, 1);
    }
    let (status, body) = answer(total + 1);
    env.route(Method::Get, path, status, body);
}

fn experiment_reads(env: &Env) -> usize {
    env.requests()
        .iter()
        .filter(|r| r.method == Method::Get && r.url.contains("/experiments/exp-1"))
        .count()
}

fn bound_experiment() -> State {
    let mut st = State::new();
    st.bind(EXPERIMENT_ADDRESS, "exp-1");
    st
}

fn project_entries(value: &str) -> Value {
    json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": value, "probe": "a", "old": "x"},
           "conditionalRules": {"rules": real_rules(), "rulesOrder": ["r1"]}}}})
}

fn rules_only(rules: Value) -> Value {
    json!({"configs": {"InExperienceConfig": {"conditionalRules": {"rules": rules, "rulesOrder": ["r1"]}}}})
}

pub(crate) fn entries(value: &str) -> Value {
    json!({"rolloutTest": value, "probe": "a", "old": "x"})
}

fn routes_for(env: &Env, read: Value, live: Value) {
    config_writes(env);
    completed_routes(env, read);
    env.route(Method::Get, "/revisions", 200, a_revision());
    env.route(Method::Get, CONFIG, 200, live);
}

/// A plan and apply with every answer right: the forget is offered, it is not held, the run exits 0, the experiment is no
/// longer in the state, and nothing was written to the config.
async fn forgotten_untouched(env: &Env, project: Value) {
    let (p, report, after) = plan_then_apply(env, project, both_bound()).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
    assert_eq!(forget_note(&p), None);
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    assert_eq!(overwrites(env), 0, "{:?}", env.writes());
    assert!(!published_to(env, "InExperienceConfig"));
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 1 (F1): a winner is undone only where the config holds it.
// ---------------------------------------------------------------------------------------------------------------------

/// The baseline won (or no variant was rolled out): the config keeps "1", and the project keeps "1". The completion put
/// nothing at the key that the config holds, so there is nothing to keep, and the forget goes.
#[tokio::test]
async fn r55_f1_a_baseline_winner_the_config_does_not_hold_lets_the_forget_go() {
    let env = Env::new("r55-f1-baseline");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        config_of(entries("1")),
    );
    forgotten_untouched(&env, project_entries("1")).await;
}

/// The project that asks for "2" where the config holds "1" is no undoing of a winner either: nothing holds "2" on Roblox.
/// The config is written as the project says, and the forget goes in the same run.
#[tokio::test]
async fn r55_f1_a_project_value_over_a_value_no_completion_rolled_out_is_not_held() {
    let env = Env::new("r55-f1-baseline-ask");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        config_of(entries("1")),
    );
    let (p, report, after) = plan_then_apply(&env, project_entries("2"), both_bound()).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
    assert_eq!(forget_note(&p), None);
    assert_eq!(planned(&p, IEC_ADDRESS).action, Action::Update);
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    assert_eq!(
        last_put(&env).and_then(|b| b.pointer("/entries/rolloutTest").cloned()),
        Some(json!("2"))
    );
}

/// Two treatments, "2" and "3": the config holds the winner, and the project keeps what the config holds, whichever it is.
/// The other treatment is no winner, and holds nothing.
#[tokio::test]
async fn r55_f1_two_treatments_let_the_forget_go_whichever_the_config_holds() {
    for held in ["2", "3"] {
        let env = Env::new("r55-f1-two");
        routes_for(&env, three_variant_read(), config_of(entries(held)));
        forgotten_untouched(&env, project_entries(held)).await;
    }
}

/// Two treatments, the config holds "2", the project says "3": that undoes the winner, and the forget and the change are
/// held, whatever the other treatment is. The note names the value the config holds. Doing what the note says (keep "2")
/// ends the hold: the next run forgets the experiment, exits 0 and publishes nothing, and the config keeps "2" and every
/// other entry.
#[tokio::test]
async fn r55_f1_two_treatments_the_project_undoing_the_held_one_holds_and_the_advice_ends_it() {
    let env = Env::new("r55-f1-two-undone");
    routes_for(&env, three_variant_read(), config_of(entries("2")));
    let (p, _, after) = plan_then_apply(&env, project_entries("3"), both_bound()).await;
    let note = forget_note(&p).unwrap_or_default();
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::None);
    assert!(
        note.contains("rolloutTest = \"2\"") && !note.contains("= \"3\""),
        "{note}"
    );
    assert!(after.resource(EXPERIMENT_ADDRESS).is_some());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    // The advice: "set rolloutTest to "2" in the project's configs".
    assert!(note.contains("set rolloutTest to \"2\""), "{note}");
    let (p, report, after) = plan_then_apply(&env, project_entries("2"), after).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
    assert_eq!(forget_note(&p), None);
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    assert!(!published_to(&env, "InExperienceConfig"));
}

/// One winner, the config holds it, the project says another value: held, with the note's way out ending the hold in the
/// next run, with the config unchanged (the project's other entries are what Roblox has).
#[tokio::test]
async fn r55_f1_a_project_undoing_the_winner_still_holds_the_forget_and_the_advice_ends_it() {
    let env = Env::new("r55-f1-undone");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        config_of(entries("2")),
    );
    let (p, _, after) = plan_then_apply(&env, project_entries("1"), both_bound()).await;
    let note = forget_note(&p).unwrap_or_default();
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::None);
    assert!(note.contains("set rolloutTest to \"2\""), "{note}");
    assert!(after.resource(EXPERIMENT_ADDRESS).is_some());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    let (p, report, after) = plan_then_apply(&env, project_entries("2"), after).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
}

/// A project that leaves the key out asks for the winner to go: held while the config holds it. The advice (set the key
/// to the winner) ends it.
#[tokio::test]
async fn r55_f1_a_project_leaving_the_key_out_holds_while_the_config_holds_the_winner() {
    let env = Env::new("r55-f1-left-out");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        config_of(entries("2")),
    );
    let project = json!({"configs": {"InExperienceConfig": {"entries": {"probe": "a", "old": "x"},
                          "conditionalRules": {"rules": real_rules(), "rulesOrder": ["r1"]}}}});
    let (p, _, after) = plan_then_apply(&env, project, both_bound()).await;
    let note = forget_note(&p).unwrap_or_default();
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::None);
    assert!(note.contains("no entry for it for rolloutTest"), "{note}");
    assert!(after.resource(EXPERIMENT_ADDRESS).is_some());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    let (_, report, after) = plan_then_apply(&env, project_entries("2"), after).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
}

/// Two experiments on the same key one after the other: exp-1 rolled out "2", exp-2 "3", which the config holds and the
/// project keeps. Both are taken out, and both go in the one run: the config does not hold exp-1's value.
#[tokio::test]
async fn r55_f1_an_earlier_experiment_on_the_same_key_is_forgotten_with_the_later_one() {
    let env = Env::new("r55-f1-later");
    config_writes(&env);
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED), row("exp-2", COMPLETED)], "total": 2}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    let mut second = experiment_read("exp-2", COMPLETED, "rolloutTest");
    second["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"]
        [1]["configEntry"]["entryValue"] = json!("3");
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-2"),
        200,
        second,
    );
    env.route(Method::Get, "/revisions", 200, a_revision());
    env.route(Method::Get, CONFIG, 200, config_of(entries("3")));
    let mut st = both_bound();
    st.bind("experiments.second", "exp-2");
    let (p, report, after) = plan_then_apply(&env, project_entries("3"), st).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
    assert_eq!(forget_note(&p), None);
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    assert!(after.resource("experiments.second").is_none());
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
}

/// The live case of "An experiment's whole life" (life10): the completion rolled out "2", the config holds it, and the
/// project keeps it. The forget goes.
#[tokio::test]
async fn r55_f1_the_project_keeping_the_winner_forgets_the_experiment() {
    let env = Env::new("r55-f1-kept");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        config_of(entries("2")),
    );
    forgotten_untouched(&env, project_entries("2")).await;
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 2 (F3): a project that carries the entries cannot undo a winner.
// ---------------------------------------------------------------------------------------------------------------------

/// A project that manages the config for its rules only (no `entries`): its whole call carries the entries as Roblox has
/// them, so the winner is never undone, and the forget goes at once with no note and nothing written.
#[tokio::test]
async fn r55_f3_a_rules_only_project_forgets_the_experiment_at_once() {
    let env = Env::new("r55-f3-rules-only");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        config_of(entries("2")),
    );
    forgotten_untouched(&env, rules_only(real_rules())).await;
}

/// The same project with a change to its rules: the forget goes, the config is written with every entry as Roblox has it
/// (the winner "2" and the other entries), and the run exits 0. Nothing offers to take an entry away.
#[tokio::test]
async fn r55_f3_a_rules_only_project_that_changes_its_rules_forgets_and_carries_every_entry() {
    let env = Env::new("r55-f3-rules-change");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        config_of(entries("2")),
    );
    let (p, report, after) = plan_then_apply(&env, rules_only(changed_rules()), both_bound()).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
    assert_eq!(forget_note(&p), None);
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    let put = last_put(&env).unwrap_or_default();
    assert_eq!(put.pointer("/entries"), Some(&entries("2")), "{put}");
    assert!(published_to(&env, "InExperienceConfig"));
}

/// The same, with the winner's key deleted on Roblox and another entry kept: a rules-only project's forget goes whatever
/// the config holds.
#[tokio::test]
async fn r55_f3_a_rules_only_project_forgets_when_the_config_lacks_the_winner_key() {
    let env = Env::new("r55-f3-lacks");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        config_of(json!({"probe": "a", "old": "x"})),
    );
    forgotten_untouched(&env, rules_only(real_rules())).await;
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 3 (F2): the wait cannot lose a change made during it.
// ---------------------------------------------------------------------------------------------------------------------

fn deleted_key(version: u64) -> Value {
    full(
        json!({"probe": "a", "old": "x"}),
        real_rules(),
        json!(["r1"]),
        version,
    )
}

fn deleted_key_and_new_entry() -> Value {
    full(
        json!({"probe": "a", "old": "x", "added": "z"}),
        real_rules(),
        json!(["r1"]),
        30,
    )
}

fn rules_only_with_experiment() -> Value {
    let mut p = completing_project("2");
    p["configs"]["InExperienceConfig"] =
        json!({"conditionalRules": {"rules": changed_rules(), "rulesOrder": ["r1"]}});
    p
}

pub(crate) fn config_reads_before_the_overwrite(env: &Env) -> usize {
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

/// How many reads of the config come before the overwrite in a clean run of the rules-only project with the experiment.
async fn calibrated_reads() -> usize {
    let env = Env::new("r55-f2-cal");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        deleted_key(30),
    );
    let _ = plan_then_apply(&env, rules_only_with_experiment(), both_bound()).await;
    config_reads_before_the_overwrite(&env)
}

/// A person deletes the winner's key and publishes another entry within the ten seconds of the confirmation: the later
/// read shows the entry, the body was shaped from the earlier read, and the overwrite would take the entry away. The call
/// is held ("run again") and nothing is sent. The next run, with every answer right, sends the call with the new entry
/// kept, and exits 0.
#[tokio::test]
async fn r55_f2_an_entry_published_during_the_wait_holds_the_call_and_the_next_run_keeps_it() {
    let reads = calibrated_reads().await;
    let env = Env::new("r55-f2-entry");
    config_writes(&env);
    completed_routes(&env, experiment_read("exp-1", COMPLETED, "rolloutTest"));
    env.route(Method::Get, "/revisions", 200, a_revision());
    answers_of(
        &env,
        CONFIG,
        &|i| {
            if i < reads {
                (200, deleted_key(30))
            } else {
                (200, deleted_key_and_new_entry())
            }
        },
        reads,
    );
    let (p, report, after) =
        plan_then_apply(&env, rules_only_with_experiment(), both_bound()).await;
    assert_eq!(planned(&p, IEC_ADDRESS).action, Action::Update);
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    assert!(!report.succeeded(), "the hold fails the run");
    let held = held_of(&report, IEC_ADDRESS);
    assert!(
        held.iter().any(
            |(_, reason)| reason.contains("changed on Roblox after rollout read it; run again")
        ),
        "{held:?}"
    );
    // Run again, every answer right: the config reads as the person left it at every read.
    let (_, report, _) = plan_then_apply(&env, rules_only_with_experiment(), after).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    let put = last_put(&env).unwrap_or_default();
    assert_eq!(put.pointer("/entries/added"), Some(&json!("z")), "{put}");
    assert_eq!(put.pointer("/entries/probe"), Some(&json!("a")), "{put}");
    assert!(put.pointer("/entries/rolloutTest").is_none(), "{put}");
    assert!(published_to(&env, "InExperienceConfig"));
}

/// Only the version differs at the later read (another publish that changed nothing the call carries): the call is held
/// too, and the next run, which reads the same version at every read, goes.
#[tokio::test]
async fn r55_f2_a_version_that_moved_during_the_wait_holds_the_call() {
    let reads = calibrated_reads().await;
    let env = Env::new("r55-f2-version");
    config_writes(&env);
    completed_routes(&env, experiment_read("exp-1", COMPLETED, "rolloutTest"));
    env.route(Method::Get, "/revisions", 200, a_revision());
    answers_of(
        &env,
        CONFIG,
        &|i| {
            if i < reads {
                (200, deleted_key(30))
            } else {
                (200, deleted_key(31))
            }
        },
        reads,
    );
    let (_, report, after) =
        plan_then_apply(&env, rules_only_with_experiment(), both_bound()).await;
    assert_eq!(overwrites(&env), 0, "{:?}", env.writes());
    assert!(!report.succeeded());
    let (_, report, _) = plan_then_apply(&env, rules_only_with_experiment(), after).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    assert_eq!(overwrites(&env), 1, "{:?}", env.writes());
    let put = last_put(&env).unwrap_or_default();
    assert_eq!(put.pointer("/entries/probe"), Some(&json!("a")), "{put}");
}

/// Two reads that agree (the key missing at both, nothing else changed) still send: the confirmation of a deleted key is
/// unchanged by the new check.
#[tokio::test]
async fn r55_f2_two_reads_that_agree_still_send_without_the_key() {
    let env = Env::new("r55-f2-agree");
    routes_for(
        &env,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
        deleted_key(30),
    );
    let (_, report, _) = plan_then_apply(&env, rules_only_with_experiment(), both_bound()).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    assert_eq!(overwrites(&env), 1);
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 4 (F4): every skipped experiment write the plan offered fails the run.
// ---------------------------------------------------------------------------------------------------------------------

fn wrong_answers() -> [(&'static str, (u16, Value)); 2] {
    [
        ("5xx", (500, json!({"message": "internal"}))),
        ("429", (429, json!({"message": "too many requests"}))),
    ]
}

pub(crate) fn held_of<'a>(report: &'a ApplyReport, address: &str) -> Vec<(&'a str, &'a str)> {
    report
        .resources
        .iter()
        .find(|r| r.address == address)
        .map(|r| {
            r.held
                .iter()
                .map(|h| (h.name.as_str(), h.reason.as_str()))
                .collect()
        })
        .unwrap_or_default()
}

/// How many reads of `exp-1` the plan makes for `project` when Roblox lists it in `state`.
async fn plan_reads_of(state: &str, project: Value) -> usize {
    let env = Env::new("r55-f4-cal");
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", state)], "total": 1}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", state, "rolloutTest"),
    );
    let _ = run_plan(&env, project, &bound_experiment()).await;
    experiment_reads(&env)
}

/// (a) The discard of a draft the plan offered, whose read at apply could not be read: held, exit 1, nothing deleted. Run
/// again with every answer right: the discard is made, and the run exits 0.
#[tokio::test]
async fn r55_f4_a_discard_skipped_on_a_failed_read_fails_the_run_and_the_next_run_discards() {
    let plan_reads = plan_reads_of(DRAFT_STATE, json!({})).await;
    for (name, wrong) in wrong_answers() {
        let env = Env::new("r55-f4-discard");
        env.route(
            Method::Get,
            LIST,
            200,
            json!({"experiments": [row("exp-1", DRAFT_STATE)], "total": 1}),
        );
        let w = wrong.clone();
        answers_of(
            &env,
            &format!("{EXPERIMENTS}/experiments/exp-1"),
            &move |i| {
                if i == plan_reads + 1 {
                    w.clone()
                } else {
                    (200, experiment_read("exp-1", DRAFT_STATE, "rolloutTest"))
                }
            },
            plan_reads + 1,
        );
        env.route(
            Method::Delete,
            &format!("{EXPERIMENTS}/experiments/exp-1"),
            200,
            json!({"operation": {"operationId": "op-d", "done": true}}),
        );
        let (p, report, after) = plan_then_apply(&env, json!({}), bound_experiment()).await;
        assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
        assert!(
            !env.writes().iter().any(|w| w.starts_with("DELETE")),
            "{name}"
        );
        assert!(!report.succeeded(), "{name}: the run exits 1");
        let held = held_of(&report, EXPERIMENT_ADDRESS);
        assert_eq!(held.len(), 1, "{name}: {held:?}");
        assert_eq!(held[0].0, "(remove)", "{name}");
        assert!(after.resource(EXPERIMENT_ADDRESS).is_some(), "{name}");
        // Run again: every answer is right.
        let (_, report, after) = plan_then_apply(&env, json!({}), after).await;
        assert!(report.succeeded(), "{name}: {:?}", report.resources);
        assert!(
            env.writes().iter().any(|w| w.starts_with("DELETE")),
            "{name}"
        );
        assert!(after.resource(EXPERIMENT_ADDRESS).is_none(), "{name}");
    }
}

/// A discard whose read at apply answers 404 forgets the draft (Roblox no longer has it): no hold, exit 0, as before.
#[tokio::test]
async fn r55_f4_a_discard_whose_read_answers_404_still_forgets_the_draft() {
    let plan_reads = plan_reads_of(DRAFT_STATE, json!({})).await;
    let env = Env::new("r55-f4-discard-404");
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", DRAFT_STATE)], "total": 1}),
    );
    answers_of(
        &env,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        &move |i| {
            if i == plan_reads + 1 {
                (404, json!({"message": "not found"}))
            } else {
                (200, experiment_read("exp-1", DRAFT_STATE, "rolloutTest"))
            }
        },
        plan_reads + 1,
    );
    let (_, report, after) = plan_then_apply(&env, json!({}), bound_experiment()).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
    assert!(!env.writes().iter().any(|w| w.starts_with("DELETE")));
}

fn completing_run_project() -> Value {
    let mut project = completing_project("2");
    if let Some(map) = project.as_object_mut() {
        map.remove("configs");
    }
    project
}

fn starting_run_project() -> Value {
    let mut project = completing_run_project();
    project["experiments"]["greeting"]["state"] = json!("running");
    if let Some(map) = project["experiments"]["greeting"].as_object_mut() {
        map.remove("completeWith");
    }
    project
}

/// (b) A completion or a start the plan offered, skipped on its own call's guard read (the read just before the call,
/// after the kind's guard read): held, exit 1, nothing sent. Run again with every answer right: the call is made.
#[tokio::test]
async fn r55_f4_a_move_skipped_on_its_own_guard_read_fails_the_run_and_the_next_run_makes_it() {
    for (from, project, call) in [
        (RUNNING, completing_run_project(), ":complete"),
        (DRAFT_STATE, starting_run_project(), ":start"),
    ] {
        let plan_reads = plan_reads_of(from, project.clone()).await;
        for (name, wrong) in [
            ("5xx", (500, json!({"message": "internal"}))),
            ("429", (429, json!({"message": "too many requests"}))),
            ("404", (404, json!({"message": "not found"}))),
        ] {
            let env = Env::new("r55-f4-move");
            env.route(
                Method::Get,
                LIST,
                200,
                json!({"experiments": [row("exp-1", from)], "total": 1}),
            );
            let w = wrong.clone();
            // The plan's reads, one by apply's kind guard, and the next is the call's own guard read.
            let at = plan_reads + 2;
            answers_of(
                &env,
                &format!("{EXPERIMENTS}/experiments/exp-1"),
                &move |i| {
                    if i == at {
                        w.clone()
                    } else {
                        (200, experiment_read("exp-1", from, "rolloutTest"))
                    }
                },
                at,
            );
            for verb in [":complete", ":start"] {
                env.route(
                    Method::Post,
                    &format!("{EXPERIMENTS}/experiments/exp-1{verb}"),
                    200,
                    json!({"operation": {"operationId": "op-c", "done": true}}),
                );
            }
            let (p, report, after) =
                plan_then_apply(&env, project.clone(), bound_experiment()).await;
            assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Update);
            assert!(
                !env.writes().iter().any(|w| w.contains(call)),
                "{call} {name}"
            );
            assert!(!report.succeeded(), "{call} {name}: the run exits 1");
            let held = held_of(&report, EXPERIMENT_ADDRESS);
            assert_eq!(held.len(), 1, "{call} {name}: {held:?}");
            assert_eq!(held[0].0, "state", "{call} {name}");
            // Run again.
            let (_, report, _) = plan_then_apply(&env, project.clone(), after).await;
            assert!(report.succeeded(), "{call} {name}: {:?}", report.resources);
            assert!(
                env.writes().iter().any(|w| w.contains(call)),
                "{call} {name}: {:?}",
                env.writes()
            );
        }
    }
}

/// (b) A start after a create: the experiment is made, and the read just before the start cannot be read. Held, exit 1;
/// the experiment is bound. Run again (a draft is listed and read): the start is made, exit 0.
#[tokio::test]
async fn r55_f4_a_start_after_a_create_skipped_on_its_guard_read_fails_the_run_and_the_next_run_starts()
 {
    let env = Env::new("r55-f4-create-start");
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [], "total": 0}),
    );
    let made = json!({"operation": {"operationId": "op-create", "done": true, "experiment": {"id": "exp-1"}}});
    env.route(
        Method::Post,
        &format!("{EXPERIMENTS}/experiments"),
        200,
        made.clone(),
    );
    env.route(Method::Get, "/operations/op-create", 200, made);
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        500,
        json!({"message": "internal"}),
    );
    let project = starting_run_project();
    let (p, report, after) = plan_then_apply(&env, project.clone(), State::new()).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Create);
    assert!(
        !env.writes().iter().any(|w| w.contains(":start")),
        "{:?}",
        env.writes()
    );
    assert!(
        after.resource(EXPERIMENT_ADDRESS).is_some(),
        "the create bound it"
    );
    let held = held_of(&report, EXPERIMENT_ADDRESS);
    assert!(!report.succeeded(), "exit 1: {:?}", report.resources);
    assert!(held.iter().any(|(name, _)| *name == "state"), "{held:?}");
    // Run again: Roblox lists and reads the draft.
    let env = Env::new("r55-f4-create-start-again");
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", DRAFT_STATE)], "total": 1}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", DRAFT_STATE, "rolloutTest"),
    );
    env.route(
        Method::Post,
        &format!("{EXPERIMENTS}/experiments/exp-1:start"),
        200,
        json!({"operation": {"operationId": "op-s", "done": true}}),
    );
    let (_, report, _) = plan_then_apply(&env, project, after).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(env.writes().iter().any(|w| w.contains(":start")));
}

/// (c) The forget the plan offered, held at apply because the judgement before the config's own write could not read the
/// experiment list: held, exit 1, the experiment still bound. Run again (every answer right): the forget goes, exit 0.
#[tokio::test]
async fn r55_f4_a_forget_held_by_the_judgement_before_a_config_write_fails_the_run_and_the_next_run_forgets()
 {
    let project = json!({"configs": {"InExperienceConfig": {"entries": entries("2"),
                          "conditionalRules": {"rules": changed_rules(), "rulesOrder": ["r1"]}}}});
    let list_reads = {
        let env = Env::new("r55-f4c-cal");
        routes_for(
            &env,
            experiment_read("exp-1", COMPLETED, "rolloutTest"),
            config_of(entries("2")),
        );
        let _ = run_plan(&env, project.clone(), &both_bound()).await;
        env.gets("/experiments?maxPageSize")
    };
    let env = Env::new("r55-f4c");
    config_writes(&env);
    answers_of(
        &env,
        LIST,
        &move |i| {
            if i == list_reads + 1 {
                (500, json!({"message": "internal"}))
            } else {
                (
                    200,
                    json!({"experiments": [row("exp-1", COMPLETED)], "total": 1}),
                )
            }
        },
        list_reads + 1,
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    env.route(Method::Get, "/revisions", 200, a_revision());
    env.route(Method::Get, CONFIG, 200, config_of(entries("2")));
    let (p, report, after) = plan_then_apply(&env, project.clone(), both_bound()).await;
    assert_eq!(planned(&p, EXPERIMENT_ADDRESS).action, Action::Remove);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_some());
    assert!(!report.succeeded(), "exit 1: {:?}", report.resources);
    assert!(
        held_of(&report, EXPERIMENT_ADDRESS)
            .iter()
            .any(|(name, _)| *name == "(remove)"),
        "{:?}",
        held_of(&report, EXPERIMENT_ADDRESS)
    );
    // Run again: the list answers.
    let (_, report, after) = plan_then_apply(&env, project, after).await;
    assert!(report.succeeded(), "{:?}", report.resources);
    assert!(after.resource(EXPERIMENT_ADDRESS).is_none());
}
