//! Round 47: the thirty-seventh reading's findings. A key held in part (a winner a completion rolled out, or a key a
//! running experiment uses) is never sent with the project's value, by the whole call or by a companion of it; a winner
//! that cannot be judged holds the change (fail closed); a draft is rollout's own only in the `PATCH`'s shape; the plan
//! and the apply agree on what the whole call carries; an entry the project names `null` is left out of a whole call
//! ("A write that is refused while another item runs", "A winner a completion rolled out" in `docs/13`).
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store.

use rbx_web::http::{Body, Method};
use serde_json::{Value, json};

use crate::apply::Outcome;
use crate::plan::Action;
use crate::round43_tests::{
    ADDRESS, COMPLETED, CONFIG, EXPERIMENTS, Env, LIST, LIVE, both_bound, completing_project,
    experiment_read, no_experiment, planned, project, result, row, run_apply, run_plan,
    running_experiment, state, whole_draft,
};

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

fn with_rules(mut project: Value) -> Value {
    project["configs"]["InExperienceConfig"]["conditionalRules"] =
        json!({"rules": {"r1": {"tokens": [{"operand": "x"}]}}, "rulesOrder": ["r1"]});
    project
}

/// The JSON body of every request that writes (PUT, PATCH).
fn bodies(env: &Env) -> Vec<(Method, Value)> {
    env.requests()
        .into_iter()
        .filter(|r| matches!(r.method, Method::Put | Method::Patch))
        .filter_map(|r| match r.body {
            Some(Body::Json(value)) => Some((r.method, value)),
            _ => None,
        })
        .collect()
}

/// No write carries `key` with the value `wrong` (as a member of `entries`).
fn never_sends(env: &Env, key: &str, wrong: &Value) {
    for (method, body) in bodies(env) {
        assert_ne!(
            body.pointer(&format!("/entries/{key}")),
            Some(wrong),
            "{method} sent the project's value for the held key: {body}"
        );
    }
}

// ---- decision 1: a held key is never sent with the project's value, by a whole call or by a companion

#[tokio::test]
async fn r47_a_winner_found_only_at_apply_is_not_rolled_back_by_the_rules_overwrite() {
    let env = Env::new("r47-late-winner");
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
    // The plan apply makes for itself reads the config before the completion's publish landed.
    env.transport.route_json_times(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "1", "probe": "a", "old": "x"})),
        1,
    );
    env.route(Method::Get, CONFIG, 200, published(after_completion()));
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
        json!({"configVersion": 10}),
    );
    completed_experiment(&env);
    let project = with_rules(running_project("1"));
    let applied = run_apply(&env, project, both_bound()).await;
    never_sends(&env, "rolloutTest", &json!("1"));
    let two = result(&applied, ADDRESS);
    assert!(
        two.skipped
            .iter()
            .any(|s| s.reason.contains("roll the winner back")),
        "the key is reported held: {:?}",
        two.skipped
    );
    // What went out is the whole config with the winner's value and the new rules.
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(body["entries"]["rolloutTest"], json!("2"), "{body}");
    assert_eq!(body["conditionalRules"]["rulesOrder"], json!(["r1"]));
}

#[tokio::test]
async fn r47_one_failed_list_read_in_the_plan_does_not_let_the_rules_overwrite_roll_a_winner_back()
{
    let env = Env::new("r47-list-once");
    config_after_completion(&env);
    let listed = json!({"experiments": [row("exp-1", COMPLETED)], "total": 1});
    env.transport
        .route_json_times(Method::Get, LIST, 500, json!({"message": "internal"}), 1);
    env.route(Method::Get, LIST, 200, listed);
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    let project = with_rules(running_project("1"));
    let applied = run_apply(&env, project, both_bound()).await;
    never_sends(&env, "rolloutTest", &json!("1"));
    // Whichever read answered, nothing was sent for the item.
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let two = result(&applied, ADDRESS);
    assert_ne!(two.outcome, Outcome::Updated, "{two:?}");
}

// ---- decision 2: a winner that cannot be judged holds the change

fn unreadable_completed_experiment(env: &Env) {
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED)], "total": 1}),
    );
    // The state reads; the variants are not what Roblox's document says (a text, not a list), so which key the winner
    // sits at cannot be told.
    let mut read = experiment_read("exp-1", COMPLETED, "rolloutTest");
    read["experiment"]["experimentConfiguration"]["inGameConfigExperimentConfiguration"]["variants"] =
        json!("not a list");
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        read,
    );
}

fn unjudged_reason(skipped: &[crate::plan::Skipped]) -> &str {
    skipped
        .iter()
        .map(|s| s.reason.as_str())
        .find(|reason| reason.contains("could not tell whether"))
        .unwrap_or_else(|| panic!("no hold for a winner that could not be judged: {skipped:?}"))
}

#[tokio::test]
async fn r47_a_completed_experiment_whose_variants_cannot_be_read_holds_the_change_to_entries() {
    let env = Env::new("r47-unreadable");
    config_after_completion(&env);
    unreadable_completed_experiment(&env);
    let project = running_project("1");
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(config.changes.is_empty(), "{:?}", config.changes);
    let reason = unjudged_reason(&config.skipped).to_owned();
    for part in [
        "exp-1",
        "rolled out a winner",
        "nothing is sent",
        "run again when Roblox answers",
    ] {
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
    assert!(!one.held_record_notes().is_empty(), "a job stops on it");
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let two = result(&applied, ADDRESS);
    assert!(
        two.skipped
            .iter()
            .any(|s| s.reason.contains("could not tell whether")),
        "{:?}",
        two.skipped
    );
}

#[tokio::test]
async fn r47_a_failing_experiment_list_holds_the_change_when_the_state_holds_an_experiment() {
    let env = Env::new("r47-list-down");
    config_after_completion(&env);
    env.route(Method::Get, LIST, 500, json!({"message": "internal"}));
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    let project = running_project("1");
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    unjudged_reason(&config.skipped);
    assert!(!one.held_record_notes().is_empty());
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let two = result(&applied, ADDRESS);
    unjudged_reason(&two.skipped);
}

#[tokio::test]
async fn r47_a_failing_experiment_list_still_lets_a_project_with_no_experiment_in_state_update() {
    let env = Env::new("r47-list-down-no-state");
    env.config(whole_draft("h1", &LIVE()), LIVE());
    env.route(Method::Get, LIST, 500, json!({"message": "internal"}));
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
    assert!(
        one.warnings
            .iter()
            .any(|w| w.context == "config blocked-by"),
        "{:?}",
        one.warnings
    );
    let applied = run_apply(&env, project(entries.clone()), state()).await;
    assert_eq!(
        result(&applied, ADDRESS).outcome,
        Outcome::Updated,
        "{:?}",
        result(&applied, ADDRESS)
    );
    assert_eq!(
        env.body_of(Method::Put, "draft:overwrite")["entries"],
        entries
    );
}

#[tokio::test]
async fn r47_the_forget_of_a_completed_experiment_whose_variants_cannot_be_read_is_held() {
    let env = Env::new("r47-forget-unreadable");
    config_after_completion(&env);
    unreadable_completed_experiment(&env);
    // The experiment is out of the project, and the project's config would change the key.
    let mut project = running_project("1");
    project
        .as_object_mut()
        .map(|sections| sections.remove("experiments"));
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let experiment = planned(&one, "experiments.greeting");
    assert_eq!(experiment.action, Action::None, "{experiment:?}");
    unjudged_reason(&experiment.skipped);
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let two = result(&applied, "experiments.greeting");
    assert!(!two.skipped.is_empty(), "{two:?}");
    assert_ne!(two.outcome, Outcome::Forgotten, "{two:?}");
}

// ---- decision 3: a draft is rollout's own only in the PATCH's shape

#[tokio::test]
async fn r47_a_draft_in_the_overwrites_shape_holds_even_when_its_entries_are_rolloutss_change() {
    let env = Env::new("r47-overwrite-draft");
    let draft = whole_draft("h1", &json!({"probe": "b"}));
    env.route_times(Method::Get, &format!("{CONFIG}/draft"), draft.clone(), 3);
    env.route(Method::Get, &format!("{CONFIG}/draft"), 200, draft);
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
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(
        config.skipped[0]
            .reason
            .contains("not the whole published config"),
        "{:?}",
        config.skipped
    );
    run_apply(&env, project(entries), state()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

// ---- decision 4: the plan and the apply agree on what the whole call carries

#[tokio::test]
async fn r47_a_rules_change_beside_a_kept_key_is_an_update_that_is_made() {
    let env = Env::new("r47-rules-kept");
    config_after_completion(&env);
    completed_experiment(&env);
    let project = with_rules(running_project("1"));
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert!(
        config
            .changes
            .iter()
            .any(|c| c.name == "conditionalRules.rules"),
        "{:?}",
        config.changes
    );
    assert!(config.changes.iter().all(|c| c.name != "entries"));
    let carried = config
        .sent_with
        .iter()
        .flat_map(|(_, list)| list.iter())
        .find(|sent| sent.name == "entries")
        .unwrap_or_else(|| panic!("the whole call's entries are shown: {:?}", config.sent_with));
    assert_eq!(
        carried.value,
        after_completion(),
        "the winner's value is kept"
    );
    let applied = run_apply(&env, project, both_bound()).await;
    let two = result(&applied, ADDRESS);
    assert!(
        two.written
            .iter()
            .any(|name| name == "conditionalRules.rules"),
        "{two:?}"
    );
    assert!(
        two.skipped
            .iter()
            .all(|s| s.name != "conditionalRules.rules"),
        "{:?}",
        two.skipped
    );
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(body["entries"], after_completion(), "{body}");
    assert_eq!(body["conditionalRules"]["rulesOrder"], json!(["r1"]));
}

#[tokio::test]
async fn r47_rules_sent_with_a_kept_whole_update_are_not_also_reported_skipped() {
    let env = Env::new("r47-rules-and-entries");
    config_after_completion(&env);
    completed_experiment(&env);
    let mut project = with_rules(running_project("1"));
    project["configs"]["InExperienceConfig"]["entries"]["probe"] = json!("b");
    let applied = run_apply(&env, project, both_bound()).await;
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(
        body["entries"],
        json!({"rolloutTest": "2", "probe": "b", "old": "x"})
    );
    assert_eq!(body["conditionalRules"]["rulesOrder"], json!(["r1"]));
    let two = result(&applied, ADDRESS);
    assert!(
        two.skipped
            .iter()
            .all(|s| s.name != "conditionalRules.rules"),
        "{:?}",
        two.skipped
    );
    assert!(
        two.written
            .iter()
            .any(|name| name == "conditionalRules.rules"),
        "{two:?}"
    );
}

#[tokio::test]
async fn r47_the_whole_note_names_a_held_key_only_when_one_is_held_and_the_plan_shows_what_goes_along()
 {
    // Nothing held: the winner is in the project, and another entry changes.
    let env = Env::new("r47-note-none");
    config_after_completion(&env);
    completed_experiment(&env);
    let mut project = running_project("2");
    project["configs"]["InExperienceConfig"]["entries"]["probe"] = json!("b");
    let one = run_plan(&env, project, &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
    assert_eq!(config.changes[0].note, None, "{:?}", config.changes);
    assert!(
        config
            .sent_with
            .iter()
            .flat_map(|(_, list)| list.iter())
            .any(|sent| sent.name == "conditionalRules.rules"),
        "what the whole call carries stays in the plan: {:?}",
        config.sent_with
    );
    // A key held: the note names it.
    let env = Env::new("r47-note-held");
    config_after_completion(&env);
    completed_experiment(&env);
    let mut project = running_project("1");
    project["configs"]["InExperienceConfig"]["entries"]["probe"] = json!("b");
    let one = run_plan(&env, project, &both_bound()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(
        config.changes[0].note.as_deref(),
        Some("sent whole, with the winner's value kept for the key held below")
    );
    assert!(!config.sent_with.is_empty(), "{:?}", config.sent_with);
}

// ---- decision 5: an entry named null is left out of a whole call

#[tokio::test]
async fn r47_an_entry_named_null_is_left_out_of_the_overwrite() {
    let env = Env::new("r47-null-whole");
    env.config(whole_draft("h1", &LIVE()), LIVE());
    no_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": null, "old": "x"});
    let applied = run_apply(&env, project(entries), state()).await;
    assert_eq!(
        result(&applied, ADDRESS).outcome,
        Outcome::Updated,
        "{:?}",
        result(&applied, ADDRESS)
    );
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(
        body["entries"],
        json!({"rolloutTest": "1", "old": "x"}),
        "{body}"
    );
}

#[tokio::test]
async fn r47_an_entry_named_null_is_left_out_of_the_whole_call_beside_a_kept_key() {
    let env = Env::new("r47-null-kept");
    config_after_completion(&env);
    completed_experiment(&env);
    let mut project = running_project("1");
    project["configs"]["InExperienceConfig"]["entries"]["probe"] = json!(null);
    let applied = run_apply(&env, project, both_bound()).await;
    let _ = applied;
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(
        body["entries"],
        json!({"rolloutTest": "2", "old": "x"}),
        "{body}"
    );
}

#[tokio::test]
async fn r47_an_entry_named_null_stays_a_removal_in_the_partial_call() {
    let env = Env::new("r47-null-partial");
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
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
    let entries = json!({"rolloutTest": "1", "probe": null, "old": "x"});
    run_apply(&env, project(entries), state()).await;
    let body = env.body_of(Method::Patch, "InExperienceConfig/draft");
    assert_eq!(body["entries"], json!({"probe": null}), "{body}");
}

// ---- decision 1, as the rule for every companion: a property held in part is sent as its held-whole value

fn config_definition() -> rollout_resources::Definition {
    crate::round43_tests::defs()
        .into_iter()
        .find(|d| d.kind == "config")
        .unwrap_or_else(|| panic!("the config definition"))
}

#[test]
fn a_companion_held_in_part_is_sent_as_its_held_whole_value_and_never_as_the_projects() {
    use crate::companions::{Known, together};
    let definition = config_definition();
    let desired = vec![
        ("entries".to_owned(), json!({"rolloutTest": "1"})),
        ("conditionalRules.rulesOrder".to_owned(), json!(["r1"])),
    ];
    let safe = vec![("entries".to_owned(), json!({"rolloutTest": "2"}))];
    let unread = vec!["entries".to_owned()];
    let known = Known {
        desired: &desired,
        unread: &unread,
        safe: &safe,
        ..Known::default()
    };
    let group = together(
        &definition,
        "conditionalRules.rulesOrder",
        &json!(["r1"]),
        known,
    )
    .unwrap_or_else(|refused| panic!("{refused:?}"));
    let entries = group.iter().find(|(name, _)| name == "entries");
    assert_eq!(
        entries.map(|(_, value)| value),
        Some(&json!({"rolloutTest": "2"})),
        "{group:?}"
    );
}

#[test]
fn a_companion_held_whole_or_with_no_safe_value_stops_the_call() {
    use crate::companions::{Known, together};
    let definition = config_definition();
    let desired = vec![("entries".to_owned(), json!({"rolloutTest": "1"}))];
    let unread = vec!["entries".to_owned()];
    let known = Known {
        desired: &desired,
        unread: &unread,
        ..Known::default()
    };
    let refused = together(
        &definition,
        "conditionalRules.rulesOrder",
        &json!(["r1"]),
        known,
    );
    assert!(refused.is_err(), "{refused:?}");
}
