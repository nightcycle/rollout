//! Round 46: the thirty-sixth reading's findings. A winner a completion rolled out is not undone without a person saying
//! so (a change that would undo it, and the forget of the experiment, are held writes); apply never sends what the
//! approved plan held; the draft reset quotes the draft's hash; a draft holding exactly rollout's change is not someone
//! else's; a `null` entry equals an absent one. Tests through the engine, over the built-in definitions of `config` and
//! `experiment` ("A write that is refused while another item runs", "A publish with nothing to publish" and "A winner a
//! completion rolled out" in `docs/13`).
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store.

use rbx_web::http::Method;
use serde_json::{Value, json};

use crate::apply::Outcome;
use crate::plan::Action;
use crate::round43_tests::{
    ADDRESS, COMPLETED, CONFIG, EXPERIMENTS, Env, LIST, LIVE, RUNNING, both_bound,
    completing_project, experiment_read, no_experiment, patch_draft, planned, project, result, row,
    run_apply, run_plan, running_experiment, state, whole_draft,
};

const EXPERIMENT: &str = "experiments.greeting";

fn not_found() -> Value {
    json!({"title": "Not Found", "status": 404, "detail": "No draft exists for repository InExperienceConfig in universe 100."})
}

fn published(entries: Value) -> Value {
    json!({"metadata": {"configVersion": 3}, "entries": entries, "conditionalRules": null})
}

/// What Roblox has after an experiment was completed with the winner `other` (`rolloutTest` = "2").
fn after_completion() -> Value {
    json!({"rolloutTest": "2", "probe": "a", "old": "x"})
}

/// The list and the read of `exp-1` say it is completed.
fn completed_experiment(env: &Env) {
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

/// The config as the completion left it, with the writes accepted, and nothing pending.
fn config_after_completion(env: &Env) {
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
    env.route(Method::Get, CONFIG, 200, published(after_completion()));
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

fn running_project(config_value: &str) -> Value {
    let mut project = completing_project(config_value);
    project["experiments"]["greeting"]["state"] = json!("running");
    project["experiments"]["greeting"]
        .as_object_mut()
        .map(|map| map.remove("completeWith"));
    project
}

fn held_reason<'a>(skipped: &'a [crate::plan::Skipped], parts: &[&str]) -> &'a str {
    skipped
        .iter()
        .map(|s| s.reason.as_str())
        .find(|reason| parts.iter().all(|part| reason.contains(part)))
        .unwrap_or_else(|| panic!("no hold with {parts:?}: {skipped:?}"))
}

// ---- decision 1: a winner a completion rolled out is not undone without a person saying so

#[tokio::test]
async fn r46_a_project_that_says_running_does_not_roll_a_winner_back() {
    let env = Env::new("r46-running-says");
    config_after_completion(&env);
    completed_experiment(&env);
    let project = running_project("1");
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(config.changes.is_empty(), "{:?}", config.changes);
    let reason = held_reason(&config.skipped, &["rolloutTest", "exp-1", "\"2\""]);
    for part in ["RunningTest", "winner", "\"1\""] {
        assert!(reason.contains(part), "{part}: {reason}");
    }
    assert!(
        config
            .notes
            .iter()
            .any(|n| n.name == "(held write)" && n.text == reason),
        "{:?}",
        config.notes
    );
    assert!(
        !one.held_record_notes().is_empty(),
        "a held write is what a job stops on"
    );
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let two = result(&applied, ADDRESS);
    assert!(
        two.skipped.iter().any(|s| s.reason == reason),
        "{:?}",
        two.skipped
    );
}

#[tokio::test]
async fn r46_a_project_that_says_completed_does_not_roll_a_winner_back() {
    let env = Env::new("r46-completed-says");
    config_after_completion(&env);
    completed_experiment(&env);
    let project = completing_project("1");
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    held_reason(&config.skipped, &["rolloutTest", "exp-1", "\"2\""]);
    assert!(!one.held_record_notes().is_empty());
    run_apply(&env, project, both_bound()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

#[tokio::test]
async fn r46_taking_the_experiment_out_holds_its_forget_and_the_rollback() {
    let env = Env::new("r46-forgotten");
    config_after_completion(&env);
    completed_experiment(&env);
    let project = project(json!({"rolloutTest": "1", "probe": "a", "old": "x"}));
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    held_reason(&config.skipped, &["rolloutTest", "exp-1"]);
    let forget = planned(&one, EXPERIMENT);
    assert_eq!(forget.action, Action::None, "{forget:?}");
    let reason = held_reason(&forget.skipped, &["rolloutTest", "exp-1", "\"2\""]);
    assert!(
        forget
            .notes
            .iter()
            .any(|n| n.name == "(held write)" && n.text == reason),
        "{:?}",
        forget.notes
    );
    assert!(
        !forget.notes.iter().any(|n| n.name == "(forget)"),
        "it is not forgotten: {:?}",
        forget.notes
    );
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let two = result(&applied, EXPERIMENT);
    assert_ne!(two.outcome, Outcome::Forgotten, "{two:?}");
    assert!(!two.skipped.is_empty(), "{two:?}");
}

#[tokio::test]
async fn r46_a_completion_with_no_winner_holds_nothing() {
    let env = Env::new("r46-no-winner");
    // A completion with no winner publishes nothing: the config still holds the project's value.
    let live = json!({"rolloutTest": "1", "probe": "a", "old": "x"});
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
    env.route(Method::Get, CONFIG, 200, published(live));
    env.route(
        Method::Put,
        &format!("{CONFIG}/draft:overwrite"),
        200,
        json!({"draftHash": "h3"}),
    );
    env.route(
        Method::Post,
        &format!("{CONFIG}/publish"),
        200,
        json!({"configVersion": 4}),
    );
    completed_experiment(&env);
    let project = project(json!({"rolloutTest": "1", "probe": "b", "old": "x"}));
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
    let forget = planned(&one, EXPERIMENT);
    assert_eq!(forget.action, Action::Remove, "{forget:?}");
    assert!(forget.skipped.is_empty(), "{:?}", forget.skipped);
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
    assert_eq!(
        result(&applied, EXPERIMENT).outcome,
        Outcome::Forgotten,
        "{:?}",
        result(&applied, EXPERIMENT)
    );
    assert_eq!(
        env.body_of(Method::Put, "draft:overwrite")["entries"]["probe"],
        json!("b")
    );
}

#[tokio::test]
async fn r46_a_project_that_keeps_the_winner_forgets_the_experiment() {
    let env = Env::new("r46-kept");
    config_after_completion(&env);
    completed_experiment(&env);
    let project = project(after_completion());
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    assert_eq!(planned(&one, ADDRESS).action, Action::None);
    let forget = planned(&one, EXPERIMENT);
    assert_eq!(forget.action, Action::Remove, "{forget:?}");
    assert!(forget.skipped.is_empty(), "{:?}", forget.skipped);
    let applied = run_apply(&env, project, both_bound()).await;
    assert_eq!(
        result(&applied, EXPERIMENT).outcome,
        Outcome::Forgotten,
        "{:?}",
        result(&applied, EXPERIMENT)
    );
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

#[tokio::test]
async fn r46_the_other_entries_go_whole_with_the_winners_key_as_roblox_has_it() {
    let env = Env::new("r46-mixed");
    config_after_completion(&env);
    completed_experiment(&env);
    let project = running_project("1");
    let mut project = project;
    project["configs"]["InExperienceConfig"]["entries"]["probe"] = json!("b");
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert_eq!(
        config.changes[0].to,
        json!({"rolloutTest": "2", "probe": "b", "old": "x"}),
        "{config:?}"
    );
    held_reason(&config.skipped, &["rolloutTest", "exp-1"]);
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
    assert_eq!(
        env.body_of(Method::Put, "draft:overwrite")["entries"],
        json!({"rolloutTest": "2", "probe": "b", "old": "x"})
    );
    assert!(
        result(&applied, ADDRESS)
            .skipped
            .iter()
            .any(|s| s.reason.contains("exp-1")),
        "{:?}",
        result(&applied, ADDRESS).skipped
    );
}

#[tokio::test]
async fn r46_a_winner_the_project_does_not_hold_is_only_judged_for_experiments_rollout_holds() {
    // The state binds no experiment: a completed experiment Roblox lists is nobody's concern here.
    let env = Env::new("r46-unbound");
    config_after_completion(&env);
    completed_experiment(&env);
    let one = run_plan(
        &env,
        project(json!({"rolloutTest": "1", "probe": "a", "old": "x"})),
        &state(),
    )
    .await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
}

// ---- decision 2: apply never sends what the approved plan held

#[tokio::test]
async fn r46_a_key_the_plan_held_is_not_sent_when_the_experiment_ended_before_the_call() {
    let env = Env::new("r46-held-then-ended");
    env.config(whole_draft("h1", &LIVE()), LIVE());
    env.route_times(
        Method::Get,
        LIST,
        json!({"experiments": [row("exp-1", RUNNING)], "total": 1}),
        2,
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
        experiment_read("exp-1", RUNNING, "rolloutTest"),
    );
    let entries = json!({"rolloutTest": "9", "probe": "b", "old": "x"});
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.changes[0].to, json!({"probe": "b"}));
    held_reason(
        &config.skipped,
        &["rolloutTest", "until the experiment ends"],
    );
    let applied = run_apply(&env, project(entries), state()).await;
    let two = result(&applied, ADDRESS);
    assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
    let message = two.error.clone().unwrap_or_default();
    for part in ["changed on Roblox since the plan", "run plan again"] {
        assert!(message.contains(part), "{part}: {message}");
    }
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(!applied.report.succeeded());
}

#[tokio::test]
async fn r46_a_draft_that_appeared_after_a_plan_that_held_a_key_sends_nothing_and_fails_the_item() {
    let env = Env::new("r46-draft-appeared");
    // The plan and apply's own plan see nothing pending; just before the call someone's draft is there.
    env.route_times(
        Method::Get,
        &format!("{CONFIG}/draft"),
        whole_draft("h1", &LIVE()),
        2,
    );
    env.route(
        Method::Get,
        &format!("{CONFIG}/draft"),
        200,
        patch_draft("h5", &json!({"colleague": "edit"})),
    );
    env.route(Method::Get, CONFIG, 200, published(LIVE()));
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
        json!({"configVersion": 4}),
    );
    running_experiment(&env);
    let entries = json!({"rolloutTest": "9", "probe": "b", "old": "x"});
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    assert_eq!(planned(&one, ADDRESS).changes[0].to, json!({"probe": "b"}));
    let applied = run_apply(&env, project(entries), state()).await;
    let two = result(&applied, ADDRESS);
    assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
    assert!(
        two.error
            .as_deref()
            .unwrap_or_default()
            .contains("changed on Roblox since the plan"),
        "{:?}",
        two.error
    );
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

#[tokio::test]
async fn r46_a_pending_draft_that_is_gone_at_apply_is_not_overwritten() {
    let env = Env::new("r46-draft-gone");
    // The plan holds the update for someone's draft; by apply the draft is gone and the experiment still runs.
    env.route_times(
        Method::Get,
        &format!("{CONFIG}/draft"),
        patch_draft("h1", &json!({"colleague": "edit"})),
        1,
    );
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
    env.route(Method::Get, CONFIG, 200, published(LIVE()));
    env.route(
        Method::Patch,
        &format!("{CONFIG}/draft"),
        200,
        json!({"draftHash": "h2"}),
    );
    env.route(
        Method::Put,
        &format!("{CONFIG}/draft:overwrite"),
        200,
        json!({"draftHash": "h3"}),
    );
    env.route(
        Method::Post,
        &format!("{CONFIG}/publish"),
        200,
        json!({"configVersion": 4}),
    );
    running_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    assert_eq!(planned(&one, ADDRESS).action, Action::None);
    run_apply(&env, project(entries), state()).await;
    assert!(
        !env.writes().iter().any(|w| w.starts_with("PUT")),
        "no overwrite: {:?}",
        env.writes()
    );
}

// ---- decision 3: the reset after an empty draft quotes the draft's hash

const EMPTY_DRAFT: fn() -> Value = || json!({"validationErrors": [{"key": "", "code": "EmptyDraft", "message": "The draft contains no changes from the current published configuration and cannot be published."}]});

fn empty_draft_routes(env: &Env, reset_status: u16) {
    env.route(Method::Get, CONFIG, 200, published(LIVE()));
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
    env.route(
        Method::Put,
        &format!("{CONFIG}/draft:overwrite"),
        200,
        json!({"draftHash": "h3"}),
    );
    env.route(
        Method::Post,
        &format!("{CONFIG}/publish"),
        400,
        EMPTY_DRAFT(),
    );
    env.route(
        Method::Delete,
        &format!("{CONFIG}/draft"),
        reset_status,
        json!({"message": "draft hash does not match"}),
    );
    no_experiment(env);
}

#[tokio::test]
async fn r46_the_reset_quotes_the_hash_of_the_draft_the_call_made() {
    let env = Env::new("r46-reset-hash");
    empty_draft_routes(&env, 200);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let applied = run_apply(&env, project(entries), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    assert_eq!(
        env.body_of(Method::Delete, "InExperienceConfig/draft"),
        json!({"draftHash": "h3"})
    );
    assert!(
        one.notes
            .iter()
            .any(|n| n.text.contains("The draft that was left is reset")),
        "{:?}",
        one.notes
    );
}

#[tokio::test]
async fn r46_a_reset_the_hash_does_not_match_leaves_the_draft_and_warns() {
    let env = Env::new("r46-reset-refused");
    empty_draft_routes(&env, 409);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let applied = run_apply(&env, project(entries), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    assert!(applied.report.succeeded());
    assert!(
        one.notes
            .iter()
            .any(|n| n.text.contains("could not be reset")),
        "{:?}",
        one.notes
    );
    assert!(
        applied
            .report
            .warnings
            .iter()
            .any(|w| w.found.contains("409") && w.found.contains("reset")),
        "{:?}",
        applied.report.warnings
    );
    assert_eq!(
        env.body_of(Method::Delete, "InExperienceConfig/draft"),
        json!({"draftHash": "h3"})
    );
}

// ---- decision 4: a draft that holds exactly rollout's change is not someone else's

const ENTRIES: fn() -> Value = || json!({"rolloutTest": "1", "probe": "b", "old": "x"});
const GONE: fn() -> Value = || json!({"rolloutTest": "1", "probe": "b"});

fn own_draft_routes(
    env: &Env,
    (before, after): (Value, Value),
    written: Value,
    reads: (usize, usize),
) {
    env.route_times(Method::Get, &format!("{CONFIG}/draft"), before, reads.1);
    env.route(Method::Get, &format!("{CONFIG}/draft"), 200, after);
    env.route_times(Method::Get, CONFIG, published(LIVE()), reads.0);
    env.route(Method::Get, CONFIG, 200, published(written));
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
        json!({"configVersion": 4}),
    );
    running_experiment(env);
}

#[tokio::test]
async fn r46_a_draft_that_holds_exactly_rolloutss_change_is_published() {
    for (name, entries, sent) in [
        ("set", ENTRIES(), json!({"probe": "b"})),
        (
            "set-and-removal",
            GONE(),
            json!({"probe": "b", "old": null}),
        ),
    ] {
        let env = Env::new(&format!("r46-own-draft-{name}"));
        own_draft_routes(
            &env,
            (patch_draft("h1", &sent), patch_draft("h2", &sent)),
            entries.clone(),
            (6, 3),
        );
        let one = run_plan(&env, project(entries.clone()), &state()).await;
        let config = planned(&one, ADDRESS);
        assert_eq!(config.action, Action::Update, "{name}: {config:?}");
        assert!(config.skipped.is_empty(), "{name}: {:?}", config.skipped);
        assert!(
            config.notes.iter().any(|n| n
                .text
                .contains("a draft holding exactly this change is pending")),
            "{name}: {:?}",
            config.notes
        );
        let applied = run_apply(&env, project(entries), state()).await;
        let two = result(&applied, ADDRESS);
        assert_eq!(two.outcome, Outcome::Updated, "{name}: {two:?}");
        assert_eq!(
            env.writes(),
            [
                "PATCH /repositories/InExperienceConfig/draft",
                "POST /repositories/InExperienceConfig/publish"
            ],
            "{name}"
        );
        assert_eq!(
            env.body_of(Method::Patch, "InExperienceConfig/draft")["draftHash"],
            json!("h1"),
            "{name}"
        );
        assert_eq!(
            env.body_of(Method::Post, "publish")["draftHash"],
            json!("h2"),
            "{name}"
        );
    }
}

#[tokio::test]
async fn r46_a_draft_with_one_more_entry_or_another_value_still_holds() {
    for (name, draft) in [
        (
            "one-more",
            patch_draft("h1", &json!({"probe": "b", "colleague": "edit"})),
        ),
        ("another-value", patch_draft("h1", &json!({"probe": "c"}))),
        ("fewer", patch_draft("h1", &json!({}))),
        ("rules", {
            let mut draft = patch_draft("h1", &json!({"probe": "b"}));
            draft["conditionalRules"] = json!({"rules": {"r": {}}, "rulesOrder": ["r"]});
            draft
        }),
    ] {
        let env = Env::new(&format!("r46-not-own-{name}"));
        own_draft_routes(
            &env,
            (draft, patch_draft("h2", &json!({"probe": "b"}))),
            ENTRIES(),
            (6, 3),
        );
        let one = run_plan(&env, project(ENTRIES()), &state()).await;
        let config = planned(&one, ADDRESS);
        assert_eq!(config.action, Action::None, "{name}: {config:?}");
        assert!(
            config.skipped[0]
                .reason
                .contains("not the whole published config"),
            "{name}: {:?}",
            config.skipped
        );
        run_apply(&env, project(ENTRIES()), state()).await;
        assert!(env.writes().is_empty(), "{name}: {:?}", env.writes());
    }
}

// ---- decision 5: a null entry equals an absent one

#[tokio::test]
async fn r46_an_entry_named_null_is_the_same_as_an_absent_one_while_an_experiment_runs() {
    let env = Env::new("r46-null-partial");
    let live = json!({"rolloutTest": "1", "old": "x"});
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
    env.route(Method::Get, CONFIG, 200, published(live));
    running_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": null, "old": "x"});
    let one = run_plan(&env, project(entries), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(config.changes.is_empty(), "{:?}", config.changes);
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
}

#[tokio::test]
async fn r46_an_entry_named_null_is_the_same_as_an_absent_one_with_no_experiment_running() {
    let env = Env::new("r46-null-whole");
    let live = json!({"rolloutTest": "1", "old": "x"});
    env.route(Method::Get, CONFIG, 200, published(live));
    no_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": null, "old": "x"});
    let one = run_plan(&env, project(entries), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(config.changes.is_empty(), "{:?}", config.changes);
}

#[tokio::test]
async fn r46_an_entry_named_null_that_roblox_has_is_still_taken_away() {
    let env = Env::new("r46-null-present");
    let live = json!({"rolloutTest": "1", "probe": "a", "old": "x"});
    env.route(Method::Get, CONFIG, 200, published(live));
    no_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": null, "old": "x"});
    let one = run_plan(&env, project(entries), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
}
