//! Round 58: the forty-eighth reading's findings. No forget of a finished experiment skips its judgement (a 404 at the read
//! before the forget, and a read of the config that failed in the partial judgement, are judged as any other answer), and
//! every hold at apply that the plan did not show fails the run, for every kind, not only the kinds with `blocked-by` ("A
//! finished experiment is forgotten once its configs are judged" and "A change held at apply fails the run" in `docs/13`).
//!
//! Every client is over the stateful model of Roblox in `round57_sim` with a `FakeClock`, whose `on_request` lets a test
//! answer a request wrongly or act as a person between two requests; nothing here can open a connection or sleep. Each hold
//! this round adds or changes has a test that runs the next plan and apply with every answer right and shows the hold ends,
//! the run exits 0, and Roblox ends with the project's values, with no winner rolled back.

use std::sync::{Arc, Mutex};

use rbx_web::http::{HttpResponse, Method};
use rollout_state::State;
use serde_json::{Value, json};

use crate::apply::ApplyReport;
use crate::round57_sim::{
    COMPLETED, Exp, IEC, KEY, RUNNING, Sim, SimState, apply_of, bound, client, describe, iec,
    plan_of, report_of, respond, sim_with,
};

const AT_A: &str = "experiments.a";

fn wrong(status: u16) -> HttpResponse {
    respond(status, &json!({"message": "wrong"}))
}

/// The project: B completed with `other`, the key at "3", A taken out.
fn project(probe: &str) -> Value {
    let b = Exp::new("exp-2", "TestB", RUNNING, "3");
    json!({
        "configs": {IEC: {"entries": {KEY: "3", "probe": probe, "old": "x"}}},
        "experiments": {"b": b.project("completed", Some("other"))},
    })
}

/// A is completed and its winner "2" is at the key; B runs with treatment "3".
fn world() -> (Sim, State) {
    let a = Exp::new("exp-1", "TestA", COMPLETED, "2");
    let b = Exp::new("exp-2", "TestB", RUNNING, "3");
    let sim = sim_with(iec(json!({KEY: "2", "probe": "a", "old": "x"})), vec![a, b]);
    (sim, bound(&[("a", "exp-1"), ("b", "exp-2")]))
}

fn b_state(sim: &Sim) -> String {
    sim.with(|s| {
        s.exps
            .iter()
            .find(|e| e.id == "exp-2")
            .map(|e| e.state.clone())
            .unwrap_or_default()
    })
}

/// A person completes B in the Creator Hub with `control`: nothing is published.
fn person_completes_b(s: &mut SimState) {
    if let Some(e) = s.exps.iter_mut().find(|e| e.id == "exp-2") {
        e.state = COMPLETED.to_owned();
    }
}

/// Plan and apply, with every answer right, stopping on a plan note a person must read. `Err` has the notes.
async fn right_run(
    sim: &Sim,
    project: &Value,
    st: &mut State,
) -> Result<(String, ApplyReport), Vec<String>> {
    sim.with(|s| s.on_request = None);
    let c = client(sim);
    let planned = plan_of(&c, project, st).await;
    let notes = planned.held_record_notes();
    if !notes.is_empty() {
        return Err(notes);
    }
    let report = apply_of(&c, project, &planned, st).await;
    Ok((describe(&planned), report))
}

/// The apply of route a: B's `:complete` answers 404 (so B is not made), and, with `a_read`, A's own read just after it
/// answers 404 once. Returns the report; the plan offered A's forget with no note.
async fn first_apply(sim: &Sim, st: &mut State, project: &Value, a_read: bool) -> ApplyReport {
    let c = client(sim);
    let planned = plan_of(&c, project, st).await;
    assert!(
        planned.held_record_notes().is_empty(),
        "{}",
        describe(&planned)
    );
    let a_plan = planned.resources.iter().find(|r| r.address == AT_A);
    assert!(
        a_plan.is_some_and(|r| r.action == crate::plan::Action::Remove),
        "{}",
        describe(&planned)
    );
    let tried = Arc::new(Mutex::new(false));
    let once = Arc::new(Mutex::new(false));
    sim.with(|s| {
        s.on_request = Some(Box::new(move |method, path, _| {
            if *method == Method::Post && path.ends_with(":complete") {
                *tried.lock().unwrap_or_else(|e| e.into_inner()) = true;
                return Some(wrong(404));
            }
            let after_complete = *tried.lock().unwrap_or_else(|e| e.into_inner());
            let mut seen = once.lock().unwrap_or_else(|e| e.into_inner());
            if a_read
                && after_complete
                && !*seen
                && *method == Method::Get
                && path.ends_with("experiments/exp-1")
            {
                *seen = true;
                return Some(wrong(404));
            }
            None
        }));
    });
    apply_of(&c, project, &planned, st).await
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 1 (F2): no forget of a finished experiment skips its judgement.
// ---------------------------------------------------------------------------------------------------------------------

/// Route a: two wrong answers (B's completion is not made; A's read before the forget answers 404). A's forget is held with
/// A's winner "2" at the key, and the run exits 1. A person then completes B with `control`; no run publishes "3" over A's
/// winner.
#[tokio::test]
async fn r58_f2_a_forget_on_a_404_is_judged_and_the_winner_stays() {
    let (sim, mut st) = world();
    let project = project("a");
    let report = first_apply(&sim, &mut st, &project, true).await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    assert!(
        st.resource(AT_A).is_some(),
        "A is forgotten: {}",
        report_of(&report)
    );
    assert_eq!(sim.key(), Some(json!("2")));
    assert_eq!(b_state(&sim), RUNNING);
    sim.with(person_completes_b);
    for _ in 0..3 {
        let r = right_run(&sim, &project, &mut st).await;
        assert!(
            r.is_err(),
            "the plan stops on the held forget and the held config"
        );
        assert_eq!(sim.key(), Some(json!("2")), "A's winner was published over");
    }
}

/// The counterfactual of route a: A's read is right (one wrong answer), and A's forget is held, as before.
#[tokio::test]
async fn r58_f2_control_with_a_right_read_the_forget_is_held() {
    let (sim, mut st) = world();
    let project = project("a");
    let report = first_apply(&sim, &mut st, &project, false).await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    assert!(st.resource(AT_A).is_some(), "{}", report_of(&report));
    assert_eq!(sim.key(), Some(json!("2")));
}

/// The hold of route a ends: the next run, every answer right, completes B, publishes "3", and forgets A.
#[tokio::test]
async fn r58_f2_the_hold_after_a_404_ends_with_right_answers() {
    let (sim, mut st) = world();
    let project = project("a");
    let report = first_apply(&sim, &mut st, &project, true).await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    let (_, report) = right_run(&sim, &project, &mut st).await.expect("no note");
    assert!(report.succeeded(), "{}", report_of(&report));
    assert_eq!(sim.key(), Some(json!("3")));
    assert_eq!(b_state(&sim), COMPLETED);
    assert!(st.resource(AT_A).is_none(), "A is still in the state");
    assert_eq!(sim.entries().get("old"), Some(&json!("x")));
    assert_eq!(sim.rules().len(), 1);
}

/// A 404 at the read before the forget of a finished experiment whose winner the config does not hold: the forget goes, as
/// it did, with a warning, and the run exits 0.
#[tokio::test]
async fn r58_f2_control_a_404_for_an_experiment_whose_winner_the_config_does_not_hold_forgets_it() {
    let a = Exp::new("exp-1", "TestA", COMPLETED, "2");
    let sim = sim_with(iec(json!({KEY: "9", "probe": "a", "old": "x"})), vec![a]);
    let mut st = bound(&[("a", "exp-1")]);
    let project = json!({"configs": {IEC: {"entries": {KEY: "9", "probe": "a", "old": "x"}}}});
    let c = client(&sim);
    let planned = plan_of(&c, &project, &st).await;
    let once = Arc::new(Mutex::new(false));
    sim.with(|s| {
        s.on_request = Some(Box::new(move |method, path, _| {
            let mut seen = once.lock().unwrap_or_else(|e| e.into_inner());
            if !*seen && *method == Method::Get && path.ends_with("experiments/exp-1") {
                *seen = true;
                return Some(wrong(404));
            }
            None
        }));
    });
    let report = apply_of(&c, &project, &planned, &mut st).await;
    assert!(report.succeeded(), "{}", report_of(&report));
    assert!(st.resource(AT_A).is_none(), "{}", report_of(&report));
    assert_eq!(sim.key(), Some(json!("9")));
}

/// Route b: B's completion is not made, so the config's judgement takes the partial branch (B runs on the key), and its read
/// of the config answers 404. The config is held, and A's forget is held with it, with A's winner "2" at the key; the run
/// exits 1. A person then completes B with `control`; no run publishes "3" over A's winner.
async fn partial_read_fails(sim: &Sim, st: &mut State, project: &Value) -> ApplyReport {
    let c = client(sim);
    let planned = plan_of(&c, project, st).await;
    assert!(
        planned.held_record_notes().is_empty(),
        "{}",
        describe(&planned)
    );
    let tried = Arc::new(Mutex::new(false));
    let once = Arc::new(Mutex::new(false));
    sim.with(|s| {
        s.on_request = Some(Box::new(move |method, path, _| {
            if *method == Method::Post && path.ends_with(":complete") {
                *tried.lock().unwrap_or_else(|e| e.into_inner()) = true;
                return Some(wrong(404));
            }
            let after_complete = *tried.lock().unwrap_or_else(|e| e.into_inner());
            let mut seen = once.lock().unwrap_or_else(|e| e.into_inner());
            if after_complete
                && !*seen
                && *method == Method::Get
                && path.ends_with("repositories/InExperienceConfig")
            {
                *seen = true;
                return Some(wrong(404));
            }
            None
        }));
    });
    apply_of(&c, project, &planned, st).await
}

#[tokio::test]
async fn r58_f2b_a_forget_after_the_partial_judgements_read_fails_is_held_and_the_winner_stays() {
    let (sim, mut st) = world();
    let project = project("b");
    let report = partial_read_fails(&sim, &mut st, &project).await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    assert!(
        st.resource(AT_A).is_some(),
        "A is forgotten: {}",
        report_of(&report)
    );
    assert_eq!(sim.key(), Some(json!("2")));
    sim.with(person_completes_b);
    for _ in 0..3 {
        let r = right_run(&sim, &project, &mut st).await;
        assert!(
            r.is_err(),
            "the plan stops on the held forget and the held config"
        );
        assert_eq!(sim.key(), Some(json!("2")), "A's winner was published over");
    }
}

/// The hold of route b ends: the next run, every answer right, completes B, publishes "3", and forgets A.
#[tokio::test]
async fn r58_f2b_the_hold_after_a_failed_partial_read_ends_with_right_answers() {
    let (sim, mut st) = world();
    let project = project("b");
    let report = partial_read_fails(&sim, &mut st, &project).await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    let (_, report) = right_run(&sim, &project, &mut st).await.expect("no note");
    assert!(report.succeeded(), "{}", report_of(&report));
    assert_eq!(sim.key(), Some(json!("3")));
    assert_eq!(b_state(&sim), COMPLETED);
    assert!(st.resource(AT_A).is_none(), "A is still in the state");
    assert_eq!(sim.entries().get("old"), Some(&json!("x")));
    assert_eq!(sim.rules().len(), 1);
}

/// After a person completed B with `control`, the held forget's own advice (set the key to A's winner "2", and say B as it
/// is) ends both holds: the run exits 0, A is forgotten, and the key stays "2".
#[tokio::test]
async fn r58_f2_the_advice_after_a_persons_completion_ends_the_hold() {
    for route_b in [false, true] {
        let (sim, mut st) = world();
        let held = project(if route_b { "b" } else { "a" });
        let report = if route_b {
            partial_read_fails(&sim, &mut st, &held).await
        } else {
            first_apply(&sim, &mut st, &held, true).await
        };
        assert!(!report.succeeded(), "{}", report_of(&report));
        sim.with(person_completes_b);
        let b = Exp::new("exp-2", "TestB", RUNNING, "3");
        let advised = json!({
            "configs": {IEC: {"entries": {KEY: "2", "probe": if route_b { "b" } else { "a" }, "old": "x"}}},
            "experiments": {"b": b.project("completed", Some("control"))},
        });
        let (plan, report) = right_run(&sim, &advised, &mut st).await.expect("no note");
        assert!(report.succeeded(), "{plan}\n{}", report_of(&report));
        assert_eq!(sim.key(), Some(json!("2")));
        assert!(st.resource(AT_A).is_none(), "A is still in the state");
        // The next run is a steady state.
        let (_, again) = right_run(&sim, &advised, &mut st).await.expect("no note");
        assert!(
            again.succeeded() && sim.key() == Some(json!("2")),
            "{}",
            report_of(&again)
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 2 (F1): every hold at apply that the plan did not show fails the run, for every kind.
// ---------------------------------------------------------------------------------------------------------------------

/// The project as in route a, with A still in it (completed with `other`), so only B's completion is offered.
fn with_a() -> Value {
    let a = Exp::new("exp-1", "TestA", COMPLETED, "2");
    let mut p = project("a");
    p["experiments"]["a"] = a.project("completed", Some("other"));
    p
}

/// B's completion is offered, and Roblox answers an empty 200 (`{}`) at the experiment's read just before the completion and
/// at its confirmation: `completeWith`'s label is not among the (no) variants, so the completion is held.
async fn empty_reads(sim: &Sim, st: &mut State, project: &Value) -> ApplyReport {
    let c = client(sim);
    let planned = plan_of(&c, project, st).await;
    assert!(
        planned.held_record_notes().is_empty(),
        "{}",
        describe(&planned)
    );
    let seen = Arc::new(Mutex::new(0usize));
    sim.with(|s| {
        s.on_request = Some(Box::new(move |method, path, _| {
            if *method == Method::Get && path.ends_with("experiments/exp-2") {
                let mut k = seen.lock().unwrap_or_else(|e| e.into_inner());
                *k += 1;
                if *k <= 2 {
                    return Some(respond(200, &json!({})));
                }
            }
            None
        }));
    });
    apply_of(&c, project, &planned, st).await
}

#[tokio::test]
async fn r58_f1_a_completion_held_on_two_empty_experiment_reads_fails_the_run() {
    let (sim, mut st) = world();
    let project = with_a();
    let report = empty_reads(&sim, &mut st, &project).await;
    assert_eq!(b_state(&sim), RUNNING, "{}", report_of(&report));
    assert!(
        !report.succeeded(),
        "exit 0 although the completion was not made: {}",
        report_of(&report)
    );
    assert!(
        report
            .resources
            .iter()
            .any(|r| r.address == "experiments.b" && !r.held.is_empty())
    );
}

/// The hold ends: the next run, every answer right, makes the completion and exits 0, with the project's values on Roblox.
#[tokio::test]
async fn r58_f1_the_hold_ends_with_right_answers() {
    let (sim, mut st) = world();
    let project = with_a();
    let report = empty_reads(&sim, &mut st, &project).await;
    assert!(!report.succeeded(), "{}", report_of(&report));
    let (plan, report) = right_run(&sim, &project, &mut st).await.expect("no note");
    assert!(report.succeeded(), "{plan}\n{}", report_of(&report));
    assert_eq!(b_state(&sim), COMPLETED);
    assert_eq!(sim.key(), Some(json!("3")));
    assert_eq!(sim.entries().get("old"), Some(&json!("x")));
    assert_eq!(sim.rules().len(), 1);
    let (_, again) = right_run(&sim, &project, &mut st).await.expect("no note");
    assert!(again.succeeded(), "{}", report_of(&again));
}

/// Steady state: the completion is made, and nothing is counted as held in any resource.
#[tokio::test]
async fn r58_f1_control_a_completion_that_goes_counts_nothing_as_held() {
    let (sim, mut st) = world();
    let project = with_a();
    let (plan, report) = right_run(&sim, &project, &mut st).await.expect("no note");
    assert!(report.succeeded(), "{plan}\n{}", report_of(&report));
    assert!(
        report.resources.iter().all(|r| r.held.is_empty()),
        "{}",
        report_of(&report)
    );
    let (_, again) = right_run(&sim, &project, &mut st).await.expect("no note");
    assert!(
        again.succeeded()
            && again
                .resources
                .iter()
                .all(|r| r.held.is_empty() && r.skipped.is_empty())
    );
}
