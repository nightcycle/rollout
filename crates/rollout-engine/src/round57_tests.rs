//! Round 57: the forty-seventh reading's findings. The body of a whole config call is checked against the last read of the
//! config: every value in it that did not come from the project (a carried property, a key held for a kept winner, a key
//! carried as Roblox has it) must equal what that read shows, or the call is held; and a completion in the same plan counts
//! for the earlier winners at its key (judged against the value the completion publishes, which the config will hold once
//! it goes), so the example job's advice no longer loops ("A winner a completion rolled out" and "The guard before every
//! config write" in `docs/13`).
//!
//! Every client is over the stateful model of Roblox in `round57_sim` with a `FakeClock`, and every store is a memory
//! store: nothing here can open a connection or sleep. Each hold this round adds or changes has a test that runs the next
//! plan and apply, with every answer right and the project changed as the hold's own message advises (or not at all, where
//! it says to run again), and shows that the hold ends, that the run exits 0, and that Roblox ends with the values the
//! project asks for.

use rollout_state::State;
use serde_json::{Value, json};

use crate::apply::ApplyReport;
use crate::plan::{Action, HELD_WRITE_NOTE, Plan};
use crate::round57_sim::{
    COMPLETED, DRAFT, Exp, IEC, KEY, RUNNING, Sim, SimState, apply_of, bound, client, describe,
    iec, plan_of, report_of, respond, retrying_client, sim_with,
};

const AT_A: &str = "experiments.a";

// ---------------------------------------------------------------------------------------------------------------------
// Decision 1 (F1): the body of a whole call is checked against the last read.
// ---------------------------------------------------------------------------------------------------------------------

fn rules() -> Value {
    json!({"rules": {"r1": {"tokens": [{"operand": "x"}]}}, "rulesOrder": ["r1"]})
}

/// A project that manages the entries and both rule properties, so nothing is carried.
fn both(entries: Value) -> Value {
    json!({"configs": {IEC: {"entries": entries, "conditionalRules": rules()}}})
}

/// A project that manages the entries only, so the rules are carried as Roblox has them.
fn entries_only(entries: Value) -> Value {
    json!({"configs": {IEC: {"entries": entries}}})
}

/// A project that manages the rules only, so the entries are carried as Roblox has them.
fn rules_only(operand: &str) -> Value {
    json!({"configs": {IEC: {"conditionalRules": {"rules": {"r1": {"tokens": [{"operand": operand}]}}, "rulesOrder": ["r1"]}}}})
}

/// A finished experiment `a` that rolled out "2" at the key, which the config holds, with its probe and an entry.
fn with_winner() -> (Sim, State) {
    let sim = sim_with(
        iec(json!({KEY: "2", "probe": "a", "old": "x"})),
        vec![Exp::new("exp-1", "TestA", COMPLETED, "2")],
    );
    (sim, bound(&[("a", "exp-1")]))
}

/// A person sets the key to "5" in the Creator Hub.
fn person_sets_key(s: &mut SimState) {
    s.publish_entry(KEY, json!("5"));
}

fn held_by_a(plan: &Plan) -> bool {
    plan.resources.iter().any(|r| {
        r.address == "configs.InExperienceConfig"
            && r.notes
                .iter()
                .any(|n| n.name == HELD_WRITE_NOTE && n.text.contains("rolled out its winner"))
    })
}

/// The plan, then the apply of that plan with the model set as `setup` says just after the plan (the counts of reads start
/// at the apply).
async fn plan_then_apply(
    sim: &Sim,
    project: &Value,
    st: &mut State,
    setup: impl FnOnce(&mut SimState),
) -> (Plan, ApplyReport) {
    let c = client(sim);
    let planned = plan_of(&c, project, st).await;
    sim.with(|s| {
        s.reset();
        setup(s);
    });
    let report = apply_of(&c, project, &planned, st).await;
    (planned, report)
}

fn held_message(report: &ApplyReport) -> String {
    report
        .resources
        .iter()
        .flat_map(|r| {
            r.error
                .iter()
                .cloned()
                .chain(r.skipped.iter().map(|k| k.reason.clone()))
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// The next run, every answer right and the project as it was: the hold is over, the run exits 0, and Roblox ends with the
/// values the project asks for (`probe` "b", the entry `old`, the rule `r1`), the winner's key not rolled back to a value a
/// person did not set.
async fn next_run_ends_it(sim: &Sim, project: &Value, st: &mut State) {
    let (planned, report) = plan_then_apply(sim, project, st, |_| {}).await;
    assert!(
        report.succeeded(),
        "{}\n{}",
        describe(&planned),
        report_of(&report)
    );
    let entries = sim.entries();
    assert_eq!(entries.get("probe"), Some(&json!("b")), "{entries:?}");
    assert_eq!(entries.get("old"), Some(&json!("x")), "{entries:?}");
    assert_eq!(sim.rules().len(), 1, "no rule is taken away");
}

/// The reviewer's `r47_f1`: the project manages the entries and both rule properties (nothing is carried), still has "1"
/// at the key A rolled "2" out at, and changes `probe`. The plan holds the key and offers the whole call with the key as
/// Roblox has it ("2"). A person sets the key to "5" while the guard surveys: the body would put the judgement's "2" over
/// it. The call is held.
#[tokio::test]
async fn r57_f1_a_held_key_changed_during_the_guards_survey_is_not_overwritten_when_both_are_managed()
 {
    let (sim, mut st) = with_winner();
    let project = both(json!({KEY: "1", "probe": "b", "old": "x"}));
    let (planned, report) = plan_then_apply(&sim, &project, &mut st, |s| {
        // The judgement's survey is the first list read, the guard's the second.
        s.on_list_read = Some(|s, n| {
            if n == 2 {
                person_sets_key(s);
            }
            None
        });
    })
    .await;
    assert!(held_by_a(&planned), "{}", describe(&planned));
    assert!(!report.succeeded(), "{}", report_of(&report));
    let why = held_message(&report);
    assert!(
        why.contains("changed on Roblox after rollout read it"),
        "{why}"
    );
    assert_eq!(sim.key(), Some(json!("5")), "the person's value stands");
    assert_eq!(sim.overwrites(), 0);
    // The next run, with every answer right, ends it.
    next_run_ends_it(&sim, &project, &mut st).await;
}

/// The reviewer's `r47_f1b`: the project manages the entries only (the rules are carried), and one carried read is
/// rate-limited once; a person sets the key to "5" during the backoff. Every later read shows "5" and agrees, but the body
/// sends the judgement's "2" for the held key. The call is held.
#[tokio::test]
async fn r57_f1b_a_held_key_changed_during_a_429_backoff_is_not_overwritten() {
    let (sim, mut st) = with_winner();
    let project = entries_only(json!({KEY: "1", "probe": "b", "old": "x"}));
    let c = retrying_client(&sim);
    let planned = plan_of(&c, &project, &st).await;
    assert!(held_by_a(&planned), "{}", describe(&planned));
    sim.with(|s| {
        s.reset();
        // The config reads of apply: the judgement's (1), the first carried read (2, answered 429), its retry (3), the second
        // carried read (4), the guard's (5).
        s.on_cfg_read = Some(|s, n| match n {
            2 => Some(respond(429, &json!({"message": "Too many requests"}))),
            3 => {
                person_sets_key(s);
                None
            }
            _ => None,
        });
    });
    let report = apply_of(&c, &project, &planned, &mut st).await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    assert!(held_message(&report).contains("changed on Roblox after rollout read it"));
    assert_eq!(sim.key(), Some(json!("5")), "the person's value stands");
    assert_eq!(sim.overwrites(), 0);
    next_run_ends_it(&sim, &project, &mut st).await;
}

/// The reviewer's `r47_f1c`: as above with no 429: the person's change lands between the judgement's read and the first
/// carried read, so every read after it agrees, and the body still sends the judgement's "2". The call is held.
#[tokio::test]
async fn r57_f1c_a_held_key_changed_between_the_judgement_and_the_carried_reads_is_not_overwritten()
{
    let (sim, mut st) = with_winner();
    let project = entries_only(json!({KEY: "1", "probe": "b", "old": "x"}));
    let (_, report) = plan_then_apply(&sim, &project, &mut st, |s| {
        s.on_cfg_read = Some(|s, n| {
            if n == 2 {
                person_sets_key(s);
            }
            None
        });
    })
    .await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    assert!(held_message(&report).contains("changed on Roblox after rollout read it"));
    assert_eq!(sim.key(), Some(json!("5")), "the person's value stands");
    assert_eq!(sim.overwrites(), 0);
    next_run_ends_it(&sim, &project, &mut st).await;
}

/// The reviewer's control `r47_p1`: a rules-only project (the entries are carried, so the basis has the key): the same
/// change during the survey held the call before the round and still does.
#[tokio::test]
async fn r57_f1_control_a_rules_only_project_whose_carried_key_changed_is_held() {
    let (sim, mut st) = with_winner();
    let project = rules_only("y");
    let (_, report) = plan_then_apply(&sim, &project, &mut st, |s| {
        s.on_list_read = Some(|s, n| {
            if n == 2 {
                person_sets_key(s);
            }
            None
        });
    })
    .await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    assert_eq!(sim.key(), Some(json!("5")));
    assert_eq!(sim.overwrites(), 0);
    let (planned, report) = plan_then_apply(&sim, &project, &mut st, |_| {}).await;
    assert!(
        report.succeeded(),
        "{}\n{}",
        describe(&planned),
        report_of(&report)
    );
    assert_eq!(
        sim.rules().get("r1"),
        Some(&json!({"tokens": [{"operand": "y"}]}))
    );
    assert_eq!(
        sim.key(),
        Some(json!("5")),
        "the carried entries go as Roblox has them"
    );
}

/// A key a running experiment holds, that a person changes after the judgement: the experiment starts (a person starts it
/// in the Creator Hub) and the key is changed while the guard surveys, in a project that carries the entries. The call is
/// held, and once the experiment is completed in the Creator Hub the next run, every answer right, sends the rules.
#[tokio::test]
async fn r57_f1_a_key_a_running_experiment_holds_that_a_person_changed_is_not_overwritten() {
    let sim = sim_with(
        iec(json!({KEY: "1", "probe": "a", "old": "x"})),
        vec![Exp::new("exp-2", "TestB", DRAFT, "3")],
    );
    let mut st = bound(&[]);
    let project = rules_only("y");
    let (_, report) = plan_then_apply(&sim, &project, &mut st, |s| {
        // The guard's survey is the second list read; the experiment starts and a person changes its key during it.
        s.on_list_read = Some(|s, n| {
            if n == 2 {
                s.exps[0].state = RUNNING.to_owned();
                person_sets_key(s);
            }
            None
        });
    })
    .await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    assert_eq!(sim.key(), Some(json!("5")), "the person's value stands");
    assert_eq!(
        sim.rules().get("r1"),
        Some(&json!({"tokens": [{"operand": "x"}]}))
    );
    // The experiment ends with no winner: nothing holds the key, and the next run sends the rules.
    sim.with(|s| s.exps[0].state = COMPLETED.to_owned());
    let (planned, report) = plan_then_apply(&sim, &project, &mut st, |_| {}).await;
    assert!(
        report.succeeded(),
        "{}\n{}",
        describe(&planned),
        report_of(&report)
    );
    assert_eq!(
        sim.rules().get("r1"),
        Some(&json!({"tokens": [{"operand": "y"}]}))
    );
    assert_eq!(sim.key(), Some(json!("5")));
}

/// No false hold: with every answer right and nothing changing during the run, a project that manages both, one that
/// manages the entries only, and one that manages the rules only each send their whole call, with the winner's key as
/// Roblox has it where the project would undo it, and exit 0.
#[tokio::test]
async fn r57_f1_steady_state_sends_the_whole_call_for_each_way_of_managing_the_config() {
    for (name, project) in [
        ("both", both(json!({KEY: "1", "probe": "b", "old": "x"}))),
        (
            "entries",
            entries_only(json!({KEY: "1", "probe": "b", "old": "x"})),
        ),
    ] {
        let (sim, mut st) = with_winner();
        let (planned, report) = plan_then_apply(&sim, &project, &mut st, |_| {}).await;
        assert!(held_by_a(&planned), "{name}: {}", describe(&planned));
        assert!(report.succeeded(), "{name}: {}", report_of(&report));
        assert_eq!(sim.overwrites(), 1, "{name}");
        assert_eq!(sim.key(), Some(json!("2")), "{name}: the winner stands");
        assert_eq!(sim.entries().get("probe"), Some(&json!("b")), "{name}");
        assert_eq!(sim.rules().len(), 1, "{name}");
    }
    // Rules only: the entries are carried as Roblox has them, the winner among them.
    let (sim, mut st) = with_winner();
    let (planned, report) = plan_then_apply(&sim, &rules_only("y"), &mut st, |_| {}).await;
    assert!(
        report.succeeded(),
        "{}\n{}",
        describe(&planned),
        report_of(&report)
    );
    assert_eq!(sim.overwrites(), 1);
    assert_eq!(sim.key(), Some(json!("2")));
    assert_eq!(sim.entries().get("probe"), Some(&json!("a")));
    assert_eq!(
        sim.rules().get("r1"),
        Some(&json!({"tokens": [{"operand": "y"}]}))
    );
    // And with no winner held at all, a project that asks for new values for the entries.
    let sim = sim_with(iec(json!({KEY: "1", "probe": "a", "old": "x"})), vec![]);
    let mut st = bound(&[]);
    let project = both(json!({KEY: "1", "probe": "b", "old": "x"}));
    let (planned, report) = plan_then_apply(&sim, &project, &mut st, |_| {}).await;
    assert!(
        report.succeeded(),
        "{}\n{}",
        describe(&planned),
        report_of(&report)
    );
    assert_eq!(sim.entries().get("probe"), Some(&json!("b")));
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 2 (F2): a completion in the same plan counts for an earlier winner at its key.
// ---------------------------------------------------------------------------------------------------------------------

/// A has completed and rolled out "2", the config keeps "2", and the project still names A (completed with `other`). B
/// runs on the same key (treatment "3"), managed by the project.
fn two_on_one_key() -> (Sim, State, Exp, Exp) {
    let a = Exp::new("exp-1", "TestA", COMPLETED, "2");
    let b = Exp::new("exp-2", "TestB", RUNNING, "3");
    let sim = sim_with(
        iec(json!({KEY: "2", "probe": "a", "old": "x"})),
        vec![a.clone(), b.clone()],
    );
    (sim, bound(&[("a", "exp-1"), ("b", "exp-2")]), a, b)
}

fn project_of(
    a: Option<&Exp>,
    b: &Exp,
    (b_state, b_with): (&str, Option<&str>),
    key: &str,
) -> Value {
    let mut project = entries_only(json!({KEY: key, "probe": "a", "old": "x"}));
    let mut experiments = serde_json::Map::new();
    if let Some(a) = a {
        experiments.insert("a".to_owned(), a.project("completed", Some("other")));
    }
    experiments.insert("b".to_owned(), b.project(b_state, b_with));
    project["experiments"] = Value::Object(experiments);
    project
}

/// The example deploy job: plan, stop on a plan that has a note a person must read (`held_record_notes`), else apply.
/// `Err` has the notes it stopped on.
async fn job_run(sim: &Sim, project: &Value, st: &mut State) -> Result<ApplyReport, Vec<String>> {
    let c = client(sim);
    let planned = plan_of(&c, project, st).await;
    let notes = planned.held_record_notes();
    if !notes.is_empty() {
        return Err(notes);
    }
    Ok(apply_of(&c, project, &planned, st).await)
}

fn in_state(st: &State, address: &str) -> bool {
    st.resource(address).is_some()
}

/// The reviewer's `r47_p2`: the project completes B with `other` (which publishes "3") and sets the key to "3", as the
/// documents advise, with A still in the project. The plan holds nothing and the apply completes B and ends with the key at
/// "3": A's winner is judged against the "3" the completion publishes, not the "2" the plan read.
#[tokio::test]
async fn r57_f2_completing_a_second_experiment_with_the_key_at_its_value_holds_nothing() {
    let (sim, mut st, a, b) = two_on_one_key();
    let steady = project_of(Some(&a), &b, ("running", None), "2");
    let report = job_run(&sim, &steady, &mut st).await;
    assert!(report.is_ok_and(|r| r.succeeded()), "the steady run");
    let project = project_of(Some(&a), &b, ("completed", Some("other")), "3");
    let c = client(&sim);
    let planned = plan_of(&c, &project, &st).await;
    assert_eq!(
        planned.held_record_notes(),
        Vec::<String>::new(),
        "{}",
        describe(&planned)
    );
    let report = apply_of(&c, &project, &planned, &mut st).await;
    assert!(
        report.succeeded(),
        "{}\n{}",
        describe(&planned),
        report_of(&report)
    );
    assert_eq!(sim.key(), Some(json!("3")));
    assert_eq!(sim.with(|s| s.exps[1].state.clone()), COMPLETED);
    // Nothing is rolled back and nothing is taken away.
    assert_eq!(sim.entries().get("old"), Some(&json!("x")));
    assert_eq!(sim.rules().len(), 1);
}

/// The loop test: the example job played from the project the documents leave, until the goal (B completed, the key at
/// "3", A forgotten) or a note. It stops on any note, so a note that the project must answer ends the test; it must reach
/// the goal in three runs.
#[tokio::test]
async fn r57_f2_the_example_job_reaches_the_goal_within_three_runs() {
    let (sim, mut st, a, b) = two_on_one_key();
    let steady = project_of(Some(&a), &b, ("running", None), "2");
    assert!(
        job_run(&sim, &steady, &mut st)
            .await
            .is_ok_and(|r| r.succeeded())
    );
    // The project: B completed with `other`, and the key at B's winner.
    let mut project = project_of(Some(&a), &b, ("completed", Some("other")), "3");
    let mut runs = 0;
    while runs < 3 {
        runs += 1;
        match job_run(&sim, &project, &mut st).await {
            Err(notes) => panic!("run {runs} stopped on a note: {notes:?}"),
            Ok(report) => assert!(report.succeeded(), "run {runs}: {}", report_of(&report)),
        }
        let done = sim.key() == Some(json!("3"))
            && sim.with(|s| s.exps[1].state.clone()) == COMPLETED
            && !in_state(&st, AT_A);
        if done {
            break;
        }
        // A's winner is no longer what the config holds: the project lets A go.
        project = project_of(None, &b, ("completed", Some("other")), "3");
    }
    assert!(runs <= 3, "{runs} runs");
    assert_eq!(sim.key(), Some(json!("3")));
    assert_eq!(sim.with(|s| s.exps[1].state.clone()), COMPLETED);
    assert!(!in_state(&st, AT_A), "A is forgotten after {runs} runs");
    assert!(in_state(&st, "experiments.b"));
    assert_eq!(sim.entries().get("old"), Some(&json!("x")));
    assert_eq!(sim.rules().len(), 1);
}

/// A's forget goes in the same run as B's completion: the project takes A out, completes B with `other` and sets the key to
/// "3" in one change. A's winner is judged against the "3" B's completion publishes, so its forget is not held.
#[tokio::test]
async fn r57_f2_a_forget_goes_in_the_run_that_completes_the_second_experiment() {
    let (sim, mut st, a, b) = two_on_one_key();
    let steady = project_of(Some(&a), &b, ("running", None), "2");
    assert!(
        job_run(&sim, &steady, &mut st)
            .await
            .is_ok_and(|r| r.succeeded())
    );
    let project = project_of(None, &b, ("completed", Some("other")), "3");
    let c = client(&sim);
    let planned = plan_of(&c, &project, &st).await;
    assert_eq!(
        planned.held_record_notes(),
        Vec::<String>::new(),
        "{}",
        describe(&planned)
    );
    let a_plan = planned.resources.iter().find(|r| r.address == AT_A);
    assert!(
        a_plan.is_some_and(|r| r.action == Action::Remove),
        "{}",
        describe(&planned)
    );
    let report = apply_of(&c, &project, &planned, &mut st).await;
    assert!(
        report.succeeded(),
        "{}\n{}",
        describe(&planned),
        report_of(&report)
    );
    assert_eq!(sim.key(), Some(json!("3")));
    assert!(!in_state(&st, AT_A), "A is forgotten in the same run");
}

/// Control: the project completes B and sets the key to a third value. The completion's own hold stays (the next deploy
/// would put "4" back and roll B's winner back), and its advice (put "3" in the same change) ends it: the next run
/// completes B with the key at "3", and exits 0.
#[tokio::test]
async fn r57_f2_control_a_third_value_holds_and_the_advice_ends_it() {
    let (sim, mut st, a, b) = two_on_one_key();
    let steady = project_of(Some(&a), &b, ("running", None), "2");
    assert!(
        job_run(&sim, &steady, &mut st)
            .await
            .is_ok_and(|r| r.succeeded())
    );
    let project = project_of(Some(&a), &b, ("completed", Some("other")), "4");
    let notes = match job_run(&sim, &project, &mut st).await {
        Err(notes) => notes,
        Ok(report) => panic!("the job did not stop: {}", report_of(&report)),
    };
    let text = notes.join(" | ");
    assert!(text.contains("put \"3\" at"), "{text}");
    assert_eq!(sim.key(), Some(json!("2")), "nothing was sent");
    let project = project_of(Some(&a), &b, ("completed", Some("other")), "3");
    match job_run(&sim, &project, &mut st).await {
        Err(notes) => panic!("the advice did not end the hold: {notes:?}"),
        Ok(report) => assert!(report.succeeded(), "{}", report_of(&report)),
    }
    assert_eq!(sim.key(), Some(json!("3")));
    assert_eq!(sim.with(|s| s.exps[1].state.clone()), COMPLETED);
}

/// A completion with no value of its own (B's `control` variant) publishes nothing, so A's winner is judged as before: a
/// project that sets the key to "3" would undo it, and the plan holds the key, advising "2"; with "2" the next run, every
/// answer right, completes B, keeps A's winner, and exits 0.
#[tokio::test]
async fn r57_f2_control_a_completion_with_no_value_of_its_own_leaves_the_winner_judged_as_before() {
    let (sim, mut st, a, b) = two_on_one_key();
    let steady = project_of(Some(&a), &b, ("running", None), "2");
    assert!(
        job_run(&sim, &steady, &mut st)
            .await
            .is_ok_and(|r| r.succeeded())
    );
    let project = project_of(Some(&a), &b, ("completed", Some("control")), "3");
    let notes = match job_run(&sim, &project, &mut st).await {
        Err(notes) => notes,
        Ok(report) => panic!("the job did not stop: {}", report_of(&report)),
    };
    let text = notes.join(" | ");
    assert!(text.contains("rolled out its winner"), "{text}");
    assert!(text.contains("set rolloutTest to \"2\""), "{text}");
    let project = project_of(Some(&a), &b, ("completed", Some("control")), "2");
    match job_run(&sim, &project, &mut st).await {
        Err(notes) => panic!("the advice did not end the hold: {notes:?}"),
        Ok(report) => assert!(report.succeeded(), "{}", report_of(&report)),
    }
    assert_eq!(sim.key(), Some(json!("2")), "A's winner stands");
    assert_eq!(sim.with(|s| s.exps[1].state.clone()), COMPLETED);
}
