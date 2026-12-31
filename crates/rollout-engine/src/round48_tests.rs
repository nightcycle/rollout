//! Round 48: the thirty-eighth reading's findings. A carried `entries` comes from the read just before the call; a list
//! that is not whole fails closed; an unjudged experiment does not hide a running experiment's hold; only a forget is held
//! for an unjudged winner; apply's report lists a held skip once ("A write that is refused while another item runs",
//! "A winner a completion rolled out", "A winner that cannot be judged" in `docs/13`).
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store.

use rbx_web::http::Method;
use serde_json::{Value, json};

use crate::apply::Outcome;
use crate::plan::Action;
use crate::round43_tests::{
    ADDRESS, COMPLETED, CONFIG, DRAFT_STATE, EXPERIMENTS, Env, LIST, RUNNING, both_bound,
    completing_project, completion_routes, experiment_read, planned, result, row, run_apply,
    run_plan,
};

fn not_found() -> Value {
    json!({"title": "Not Found", "status": 404, "detail": "No draft exists for repository InExperienceConfig in universe 100."})
}

pub(crate) fn published(entries: Value) -> Value {
    json!({"metadata": {"configVersion": 3}, "entries": entries, "conditionalRules": null})
}

fn rules_only(mut project: Value) -> Value {
    project["configs"]["InExperienceConfig"] = json!({
        "conditionalRules": {"rules": {"r1": {"tokens": [{"operand": "x"}]}}, "rulesOrder": ["r1"]}
    });
    project
}

fn without_complete_with(mut project: Value) -> Value {
    project["experiments"]["greeting"]
        .as_object_mut()
        .map(|map| map.remove("completeWith"));
    project
}

/// The routes for the config's own reads and writes: the draft is not there, the overwrite and the publish are accepted.
pub(crate) fn config_writes(env: &Env) {
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
    env.route(
        Method::Put,
        &format!("{CONFIG}/draft:overwrite"),
        200,
        json!({"draftHash": "h3"}),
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
        json!({"configVersion": 10}),
    );
}

/// The completion's routes for an apply run on its own: the list and the item say running until the completion is made,
/// and completed after it.
pub(crate) fn apply_completion_routes(env: &Env) {
    env.route_times(
        Method::Get,
        LIST,
        json!({"experiments": [row("exp-1", RUNNING)], "total": 1}),
        1,
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED)], "total": 1}),
    );
    env.route_times(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        experiment_read("exp-1", RUNNING, "rolloutTest"),
        4,
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    env.route(
        Method::Post,
        &format!("{EXPERIMENTS}/experiments/exp-1:complete"),
        200,
        json!({"operation": {"operationId": "op-c", "done": false}}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/operations/op-c"),
        200,
        json!({"operation": {"operationId": "op-c", "done": true}}),
    );
}

// ---- decision 2: a carried property comes from the read just before the call

/// A config the project manages for its rules only, with a completion in the same apply: the completion publishes "2",
/// and the overwrite carries the entries as Roblox has them then, never the plan's "1".
#[tokio::test]
async fn r48_rules_only_config_beside_a_completion_carries_the_fresh_entries() {
    let env = Env::new("r48-rules-only-completion");
    config_writes(&env);
    // The apply's own plan reads "1", before the completion; every read after it shows Roblox's own publish.
    env.transport.route_json_times(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "1", "probe": "a"})),
        1,
    );
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "2", "probe": "a"})),
    );
    apply_completion_routes(&env);
    let project = rules_only(completing_project("2"));
    let applied = run_apply(&env, project, both_bound()).await;
    let writes = env.writes();
    assert!(writes[0].contains("exp-1:complete"), "{writes:?}");
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(body["entries"]["rolloutTest"], json!("2"), "{body}");
    assert_eq!(body["entries"]["probe"], json!("a"), "{body}");
    assert_eq!(body["conditionalRules"]["rulesOrder"], json!(["r1"]));
    let two = result(&applied, ADDRESS);
    assert_eq!(two.outcome, Outcome::Updated, "{two:?}");
}

/// The same, with the completion not yet seen in the read just before the call: nothing is sent for the config, and the
/// item says to run again.
#[tokio::test]
async fn r48_a_completion_not_yet_seen_holds_the_config_for_this_run() {
    let env = Env::new("r48-completion-not-seen");
    config_writes(&env);
    // Roblox still shows the old value after the completion.
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "1", "probe": "a"})),
    );
    apply_completion_routes(&env);
    let project = rules_only(completing_project("2"));
    let applied = run_apply(&env, project, both_bound()).await;
    let writes = env.writes();
    assert!(writes[0].contains("exp-1:complete"), "{writes:?}");
    assert!(
        !writes.iter().any(|w| w.contains("draft")),
        "nothing is sent to the config: {writes:?}"
    );
    let two = result(&applied, ADDRESS);
    assert_ne!(two.outcome, Outcome::Updated, "{two:?}");
    let held = two
        .skipped
        .iter()
        .map(|s| s.reason.as_str())
        .find(|reason| reason.contains("not yet seen"))
        .unwrap_or_else(|| panic!("no hold for a completion not yet seen: {:?}", two.skipped));
    for part in ["experiments.greeting", "rolloutTest", "run again"] {
        assert!(held.contains(part), "{part}: {held}");
    }
}

/// The plan says what the call carries: the entries as Roblox has them just before it, and what the completion publishes.
#[tokio::test]
async fn r48_the_plan_says_the_entries_are_carried_from_the_read_before_the_call() {
    let env = Env::new("r48-plan-says");
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "1", "probe": "a"})),
    );
    completion_routes(&env);
    let project = rules_only(completing_project("2"));
    let one = run_plan(&env, project, &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    let note = config
        .notes
        .iter()
        .map(|n| n.text.as_str())
        .find(|text| text.contains("as Roblox has it just before the call"))
        .unwrap_or_else(|| panic!("no note: {:?}", config.notes));
    assert!(note.contains("entries"), "{note}");
    assert!(
        note.contains("experiments.greeting") && note.contains("rolloutTest = \"2\""),
        "{note}"
    );
}

// ---- decision 3: a list that is not whole fails closed

/// More experiments than a page holds, and `skip` does not page: the second page repeats the first, so the list is not
/// proven whole and does not show the completed experiment rollout's state holds. Its winner cannot be judged: the entries
/// are held, in the plan and at apply, and nothing is sent.
#[tokio::test]
async fn r48_a_list_that_is_not_whole_holds_the_entries_for_an_experiment_it_does_not_show() {
    let env = Env::new("r48-partial-list");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "2", "probe": "a"})),
    );
    let rows: Vec<Value> = (0..100)
        .map(|i| row(&format!("other-{i}"), COMPLETED))
        .collect();
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": rows, "total": 101}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    let mut project = without_complete_with(completing_project("1"));
    project["configs"]["InExperienceConfig"]["entries"] = json!({"rolloutTest": "1", "probe": "a"});
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    let reason = config
        .skipped
        .iter()
        .map(|s| s.reason.as_str())
        .find(|reason| reason.contains("could not tell whether"))
        .unwrap_or_else(|| panic!("no hold: {:?}", config.skipped))
        .to_owned();
    assert!(reason.contains("exp-1"), "{reason}");
    assert!(reason.contains("not read in full"), "{reason}");
    assert!(!one.held_record_notes().is_empty(), "a job stops on it");
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(
        !env.writes().iter().any(|w| w.contains("draft")),
        "nothing is sent to the config: {:?}",
        env.writes()
    );
    let two = result(&applied, ADDRESS);
    assert!(
        two.skipped
            .iter()
            .any(|s| s.reason.contains("could not tell whether")),
        "{:?}",
        two.skipped
    );
}

/// A held experiment whose row gives no state cannot be told from a completed one.
#[tokio::test]
async fn r48_a_row_whose_state_cannot_be_read_holds_the_entries() {
    let env = Env::new("r48-row-without-state");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "2", "probe": "a"})),
    );
    let mut bare = row("exp-1", COMPLETED);
    bare.as_object_mut().map(|map| map.remove("state"));
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [bare], "total": 1}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    let mut project = without_complete_with(completing_project("1"));
    project["configs"]["InExperienceConfig"]["entries"] = json!({"rolloutTest": "1", "probe": "a"});
    let one = run_plan(&env, project, &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(
        config
            .skipped
            .iter()
            .any(|s| s.reason.contains("could not tell whether")
                && s.reason.contains("state of experiment exp-1")),
        "{:?}",
        config.skipped
    );
}

// ---- decision 4: an unjudged experiment does not hide a running experiment's hold

/// exp-1 (completed, variants unreadable) is unjudged, and exp-2 (not managed) runs on the key: the project changes only
/// the rules. The plan holds the rules for the running experiment, as it would without exp-1, and apply sends nothing.
#[tokio::test]
async fn r48_an_unjudged_experiment_does_not_hide_a_running_experiments_hold_on_the_rules() {
    let env = Env::new("r48-unjudged-running");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "1", "probe": "a"})),
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED), row("exp-2", RUNNING)], "total": 2}),
    );
    let mut read = experiment_read("exp-1", COMPLETED, "rolloutTest");
    read["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"] =
        json!("not a list");
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        read,
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-2"),
        200,
        experiment_read("exp-2", RUNNING, "rolloutTest"),
    );
    let mut project = without_complete_with(completing_project("1"));
    project["configs"]["InExperienceConfig"] = json!({
        "entries": {"rolloutTest": "1", "probe": "a"},
        "conditionalRules": {"rules": {"r1": {"tokens": [{"operand": "x"}]}}, "rulesOrder": ["r1"]}
    });
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(
        config
            .skipped
            .iter()
            .any(|s| s.name == "conditionalRules.rules" && s.reason.contains("exp-2")),
        "{:?}",
        config.skipped
    );
    assert!(
        one.held_record_notes()
            .iter()
            .any(|n| n.starts_with(ADDRESS)),
        "{:?}",
        one.held_record_notes()
    );
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let two = result(&applied, ADDRESS);
    assert!(
        two.skipped
            .iter()
            .any(|s| s.name == "conditionalRules.rules")
    );
}

// ---- decision 5: only a forget is held for an unjudged winner

/// The experiment list fails while rollout's state holds a draft experiment the project discards: a draft never ran, so
/// there is no winner to lose, and its discard is not held.
#[tokio::test]
async fn r48_the_discard_of_a_draft_is_not_held_for_an_unjudged_winner() {
    let env = Env::new("r48-draft-discard");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "1", "probe": "a"})),
    );
    env.route(Method::Get, LIST, 500, json!({"message": "internal"}));
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", DRAFT_STATE, "rolloutTest"),
    );
    let project =
        json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "1", "probe": "b"}}}});
    let one = run_plan(&env, project, &both_bound()).await;
    let experiment = planned(&one, "experiments.greeting");
    assert_eq!(experiment.action, Action::Remove, "{experiment:?}");
    assert!(experiment.skipped.is_empty(), "{:?}", experiment.skipped);
    // The config's own change is still held: the list could not be read.
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
}

/// The forget of a finished experiment whose variants stay unreadable is held, and the note names the way out: the exact
/// `rollout state unbind` command, as a deliberate act.
#[tokio::test]
async fn r48_the_forget_of_an_unreadable_experiment_is_held_and_names_the_way_out() {
    let env = Env::new("r48-forget-way-out");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "2", "probe": "a"})),
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED)], "total": 1}),
    );
    let mut read = experiment_read("exp-1", COMPLETED, "rolloutTest");
    read["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"] =
        json!("not a list");
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        read,
    );
    let mut project = without_complete_with(completing_project("1"));
    project
        .as_object_mut()
        .map(|sections| sections.remove("experiments"));
    let one = run_plan(&env, project, &both_bound()).await;
    let experiment = planned(&one, "experiments.greeting");
    assert_eq!(experiment.action, Action::None, "{experiment:?}");
    let reason = experiment
        .skipped
        .iter()
        .map(|s| s.reason.as_str())
        .find(|reason| reason.contains("could not tell whether"))
        .unwrap_or_else(|| panic!("no hold: {:?}", experiment.skipped));
    assert!(
        reason.contains("rollout state unbind experiments.greeting"),
        "{reason}"
    );
    let config = planned(&one, ADDRESS);
    assert!(
        config.skipped.iter().any(|s| s
            .reason
            .contains("rollout state unbind experiments.greeting")),
        "{:?}",
        config.skipped
    );
}

// ---- decision 6: apply's report lists a held skip once

/// A change to a key a kept winner holds is held in the plan, beside a change that goes: apply judges it again just before
/// the call, and its report lists the held key once, not once for the plan and once for the judgement.
#[tokio::test]
async fn r48_apply_lists_a_held_entries_skip_once() {
    let env = Env::new("r48-skip-once");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "2", "probe": "a", "old": "x"})),
    );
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
    // The project changes `probe` and asks for the old value of the winner's key.
    let mut project = without_complete_with(completing_project("1"));
    project["configs"]["InExperienceConfig"]["entries"] =
        json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    project["experiments"]["greeting"]["state"] = json!("completed");
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    let planned_holds = config
        .skipped
        .iter()
        .filter(|s| s.name == "entries")
        .count();
    assert_eq!(planned_holds, 1, "{:?}", config.skipped);
    let applied = run_apply(&env, project, both_bound()).await;
    let two = result(&applied, ADDRESS);
    let held: Vec<&str> = two
        .skipped
        .iter()
        .filter(|s| s.name == "entries")
        .map(|s| s.reason.as_str())
        .collect();
    assert_eq!(held.len(), 1, "listed once: {held:?}");
    assert_eq!(two.outcome, Outcome::Updated, "{two:?}");
}
