//! Round 49: the thirty-ninth reading's findings around the guard before every config write ("The guard before every
//! config write" in `docs/13`). A completion of unknown outcome may have published; every whole companion the project
//! leaves out comes from the fresh read; a dangling rule name in the order is no change and a rule with no tokens is
//! not sent; a publication with no value protects nothing; the guard's own failed read holds.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store.

use rbx_web::http::Method;
use serde_json::{Value, json};

use crate::apply::Outcome;
use crate::plan::Action;
use crate::round43_tests::{
    ADDRESS, COMPLETED, CONFIG, EXPERIMENTS, Env, LIST, RUNNING, both_bound, completing_project,
    experiment_read, planned, result, row, run_apply, run_plan, state,
};
use crate::round48_tests::{apply_completion_routes, config_writes, published};

fn rules_only(mut project: Value) -> Value {
    project["configs"]["InExperienceConfig"] = json!({
        "conditionalRules": {"rules": {"r1": {"tokens": [{"operand": "x"}]}}, "rulesOrder": ["r1"]}
    });
    project
}

/// The apply of a rules-only config beside a completion whose operation ends as `operation` says (routed before the
/// success the shared routes give) or whose `:complete` answers with `complete` (a status and a body), with the
/// completion not yet seen in the read just before the config's call.
async fn apply_with_a_bad_completion(
    name: &str,
    complete: Option<(u16, Value)>,
    operation: Option<Value>,
) -> (Env, crate::round43_tests::Applied) {
    let env = Env::new(name);
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "1", "probe": "a"})),
    );
    if let Some((status, body)) = complete {
        env.route(
            Method::Post,
            &format!("{EXPERIMENTS}/experiments/exp-1:complete"),
            status,
            body,
        );
    }
    if let Some(body) = operation {
        env.route(
            Method::Get,
            &format!("{EXPERIMENTS}/operations/op-c"),
            200,
            body,
        );
    }
    apply_completion_routes(&env);
    let project = rules_only(completing_project("2"));
    let applied = run_apply(&env, project, both_bound()).await;
    (env, applied)
}

fn assert_config_held(env: &Env, applied: &crate::round43_tests::Applied) {
    let writes = env.writes();
    assert!(
        !writes.iter().any(|w| w.contains("draft")),
        "nothing is sent to the config: {writes:?}"
    );
    let two = result(applied, ADDRESS);
    assert_ne!(two.outcome, Outcome::Updated, "{two:?}");
    assert_ne!(two.outcome, Outcome::Failed, "{two:?}");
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

// ---- decision 1: a completion of unknown outcome may have published

/// The thirty-ninth reading's scenario: the completion's operation ends with a system error, which `unknown-when` says
/// may have done what was asked, and the winner is not yet in the config's read.
#[tokio::test]
async fn r49_a_completion_that_ends_in_a_system_error_holds_the_config() {
    let (env, applied) = apply_with_a_bad_completion(
        "r49-system-error",
        None,
        Some(
            json!({"operation": {"operationId": "op-c", "done": true, "error": {
                "errorType": "EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR",
                "message": "An internal system error occurred. Please try again later."
            }}}),
        ),
    )
    .await;
    assert_eq!(
        result(&applied, "experiments.greeting").outcome,
        Outcome::Failed
    );
    assert_config_held(&env, &applied);
}

/// A 5xx answer to the `:complete` itself: the request may have reached Roblox.
#[tokio::test]
async fn r49_a_completion_answered_with_a_server_error_holds_the_config() {
    let (env, applied) = apply_with_a_bad_completion(
        "r49-server-error",
        Some((500, json!({"errors": [{"code": 0, "message": "internal"}]}))),
        None,
    )
    .await;
    assert_eq!(
        result(&applied, "experiments.greeting").outcome,
        Outcome::Failed
    );
    assert_config_held(&env, &applied);
}

/// A poll that gives up before the operation is done.
#[tokio::test]
async fn r49_a_completion_whose_poll_gave_up_holds_the_config() {
    let (env, applied) = apply_with_a_bad_completion(
        "r49-poll-gave-up",
        None,
        Some(json!({"operation": {"operationId": "op-c", "done": false}})),
    )
    .await;
    assert_eq!(
        result(&applied, "experiments.greeting").outcome,
        Outcome::Failed
    );
    assert_config_held(&env, &applied);
}

/// A completion Roblox says failed for certain (an error type `unknown-when` does not list) leaves nothing that may have
/// been published: the config goes, with what Roblox has.
#[tokio::test]
async fn r49_a_completion_that_certainly_failed_lets_the_config_go() {
    let (env, applied) = apply_with_a_bad_completion(
        "r49-certain-failure",
        None,
        Some(
            json!({"operation": {"operationId": "op-c", "done": true, "error": {
                "errorType": "EXPERIMENT_API_ERROR_TYPE_INVALID_ARGUMENT",
                "message": "The experiment cannot be completed."
            }}}),
        ),
    )
    .await;
    assert_eq!(
        result(&applied, "experiments.greeting").outcome,
        Outcome::Failed
    );
    let two = result(&applied, ADDRESS);
    assert_eq!(two.outcome, Outcome::Updated, "{two:?}");
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(body["entries"]["rolloutTest"], json!("1"), "{body}");
}

// ---- decision 2: every whole companion the project leaves out comes from the read just before the call

/// A config managed for its entries only: the rules are carried from the read just before the call. A rule added on
/// Roblox after the plan's read (while apply waits at its prompt) is in the call, and not taken away.
#[tokio::test]
async fn r49_rules_left_out_are_carried_from_the_read_before_the_call() {
    let env = Env::new("r49-rules-carried-fresh");
    config_writes(&env);
    let body = |rules: Value, order: Value| {
        json!({"metadata": {"configVersion": 3}, "entries": {"rolloutTest": "1", "probe": "a"},
               "conditionalRules": {"rules": rules, "rulesOrder": order}})
    };
    // Apply's own plan reads one rule; every read after it shows a second rule a person added.
    env.transport.route_json_times(
        Method::Get,
        CONFIG,
        200,
        body(json!({"r1": {"tokens": [{"operand": "x"}]}}), json!(["r1"])),
        1,
    );
    env.route(
        Method::Get,
        CONFIG,
        200,
        body(
            json!({"r1": {"tokens": [{"operand": "x"}]}, "r2": {"tokens": [{"operand": "y"}]}}),
            json!(["r1", "r2"]),
        ),
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [], "total": 0}),
    );
    let project =
        json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "1", "probe": "b"}}}});
    let applied = run_apply(&env, project, state()).await;
    let two = result(&applied, ADDRESS);
    assert_eq!(two.outcome, Outcome::Updated, "{two:?}");
    let sent = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(
        sent["conditionalRules"]["rulesOrder"],
        json!(["r1", "r2"]),
        "{sent}"
    );
    assert!(
        sent["conditionalRules"]["rules"].get("r2").is_some(),
        "{sent}"
    );
    assert_eq!(sent["entries"]["probe"], json!("b"), "{sent}");
}

/// The config cannot be read just before the call (the rules it would carry are among what is read): nothing is sent.
#[tokio::test]
async fn r49_rules_that_cannot_be_read_before_the_call_hold_it() {
    let env = Env::new("r49-rules-unreadable");
    config_writes(&env);
    let ok = json!({"metadata": {"configVersion": 3}, "entries": {"rolloutTest": "1", "probe": "a"},
                    "conditionalRules": {"rules": {"r1": {"tokens": [{"operand": "x"}]}}, "rulesOrder": ["r1"]}});
    env.transport
        .route_json_times(Method::Get, CONFIG, 200, ok, 1);
    env.route(
        Method::Get,
        CONFIG,
        500,
        json!({"errors": [{"code": 0, "message": "internal"}]}),
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [], "total": 0}),
    );
    let project =
        json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "1", "probe": "b"}}}});
    let applied = run_apply(&env, project, state()).await;
    let two = result(&applied, ADDRESS);
    assert_ne!(two.outcome, Outcome::Updated, "{two:?}");
    assert!(
        !env.writes().iter().any(|w| w.contains("draft")),
        "{:?}",
        env.writes()
    );
}

// ---- decision 3: a dangling rule name converges, and a rule with no tokens is not sent

fn dangling_routes(env: &Env) {
    env.route(
        Method::Get,
        CONFIG,
        200,
        json!({"metadata": {"configVersion": 3}, "entries": {"rolloutTest": "1", "probe": "a"},
               "conditionalRules": {"rules": {}, "rulesOrder": ["rolloutRule"]}}),
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-9", RUNNING)], "total": 1}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-9"),
        200,
        experiment_read("exp-9", RUNNING, "rolloutTest"),
    );
}

/// Roblox keeps the name of a dropped empty rule in `rulesOrder`. A project that says no rules is the same as Roblox:
/// no change, so no held write on every plan while an experiment runs.
#[tokio::test]
async fn r49_a_dangling_rules_order_is_no_change() {
    let env = Env::new("r49-dangling-order");
    config_writes(&env);
    dangling_routes(&env);
    let project = json!({"configs": {"InExperienceConfig": {
        "entries": {"rolloutTest": "1", "probe": "a"},
        "conditionalRules": {"rules": {}, "rulesOrder": []}
    }}});
    let one = run_plan(&env, project, &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(config.changes.is_empty(), "{:?}", config.changes);
    assert!(
        one.held_record_notes().is_empty(),
        "{:?}",
        one.held_record_notes()
    );
}

/// A name with a rule behind it is part of the order, and a different order is a change.
#[tokio::test]
async fn r49_a_rules_order_with_a_rule_behind_each_name_still_differs() {
    let env = Env::new("r49-real-order");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        json!({"metadata": {"configVersion": 3}, "entries": {"rolloutTest": "1"},
               "conditionalRules": {"rules": {"a": {"tokens": [{"operand": "x"}]}, "b": {"tokens": [{"operand": "y"}]}},
                                    "rulesOrder": ["a", "b", "gone"]}}),
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [], "total": 0}),
    );
    let same = json!({"configs": {"InExperienceConfig": {
        "entries": {"rolloutTest": "1"},
        "conditionalRules": {"rules": {"a": {"tokens": [{"operand": "x"}]}, "b": {"tokens": [{"operand": "y"}]}},
                             "rulesOrder": ["a", "b"]}
    }}});
    let one = run_plan(&env, same, &state()).await;
    assert_eq!(planned(&one, ADDRESS).action, Action::None);
    let swapped = json!({"configs": {"InExperienceConfig": {
        "entries": {"rolloutTest": "1"},
        "conditionalRules": {"rules": {"a": {"tokens": [{"operand": "x"}]}, "b": {"tokens": [{"operand": "y"}]}},
                             "rulesOrder": ["b", "a"]}
    }}});
    let two = run_plan(&env, swapped, &state()).await;
    let config = planned(&two, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert!(
        config
            .changes
            .iter()
            .any(|c| c.name == "conditionalRules.rulesOrder"),
        "{:?}",
        config.changes
    );
}

fn tokenless_project() -> Value {
    json!({"configs": {"InExperienceConfig": {
        "entries": {"rolloutTest": "1", "probe": "b"},
        "conditionalRules": {"rules": {"rolloutRule": {"tokens": []}}, "rulesOrder": ["rolloutRule"]}
    }}})
}

fn plain_routes(env: &Env) {
    env.route(
        Method::Get,
        CONFIG,
        200,
        json!({"metadata": {"configVersion": 3}, "entries": {"rolloutTest": "1", "probe": "a"},
               "conditionalRules": {"rules": {"keep": {"tokens": [{"operand": "k"}]}}, "rulesOrder": ["keep"]}}),
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [], "total": 0}),
    );
}

/// A rule the project gives with no tokens is not sent: the plan skips both rules properties with the live record, and
/// it is a skip, so the deploy job is not stopped by a held write.
#[tokio::test]
async fn r49_a_rule_with_no_tokens_is_skipped_in_the_plan() {
    let env = Env::new("r49-tokenless-plan");
    config_writes(&env);
    plain_routes(&env);
    let one = run_plan(&env, tokenless_project(), &state()).await;
    let config = planned(&one, ADDRESS);
    for name in ["conditionalRules.rules", "conditionalRules.rulesOrder"] {
        let skip = config
            .skipped
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("{name} is not skipped: {:?}", config.skipped));
        for part in ["rolloutRule", "no tokens", "give it tokens or take it out"] {
            assert!(skip.reason.contains(part), "{part}: {}", skip.reason);
        }
    }
    // The entries change still goes, with the rules as Roblox has them.
    assert!(
        config.changes.iter().any(|c| c.name == "entries"),
        "{:?}",
        config.changes
    );
    assert!(
        !config
            .changes
            .iter()
            .any(|c| c.name.starts_with("conditionalRules")),
        "{:?}",
        config.changes
    );
    assert!(
        one.held_record_notes().is_empty(),
        "{:?}",
        one.held_record_notes()
    );
}

/// And at apply: the overwrite that carries the entries change takes the rules from Roblox, never the empty rule.
#[tokio::test]
async fn r49_a_rule_with_no_tokens_is_not_sent_by_apply() {
    let env = Env::new("r49-tokenless-apply");
    config_writes(&env);
    plain_routes(&env);
    let applied = run_apply(&env, tokenless_project(), state()).await;
    let two = result(&applied, ADDRESS);
    assert_eq!(two.outcome, Outcome::Updated, "{two:?}");
    assert!(
        two.skipped
            .iter()
            .any(|s| s.name == "conditionalRules.rules" && s.reason.contains("no tokens")),
        "{:?}",
        two.skipped
    );
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(body["entries"]["probe"], json!("b"), "{body}");
    assert_eq!(
        body["conditionalRules"]["rulesOrder"],
        json!(["keep"]),
        "{body}"
    );
    assert!(
        body["conditionalRules"]["rules"]
            .get("rolloutRule")
            .is_none(),
        "{body}"
    );
}

/// A rule with no `tokens` member at all is the same as one with an empty list.
#[tokio::test]
async fn r49_a_rule_with_no_tokens_member_is_skipped_too() {
    let env = Env::new("r49-tokenless-missing");
    config_writes(&env);
    plain_routes(&env);
    let mut project = tokenless_project();
    project["configs"]["InExperienceConfig"]["conditionalRules"]["rules"] =
        json!({"rolloutRule": {}});
    let one = run_plan(&env, project, &state()).await;
    let config = planned(&one, ADDRESS);
    assert!(
        config
            .skipped
            .iter()
            .any(|s| s.name == "conditionalRules.rules" && s.reason.contains("rolloutRule")),
        "{:?}",
        config.skipped
    );
}

/// A rule with tokens is sent as it always was.
#[tokio::test]
async fn r49_a_rule_with_tokens_is_sent() {
    let env = Env::new("r49-tokens-sent");
    config_writes(&env);
    plain_routes(&env);
    let mut project = tokenless_project();
    project["configs"]["InExperienceConfig"]["conditionalRules"]["rules"] =
        json!({"rolloutRule": {"tokens": [{"operand": "x"}]}});
    let applied = run_apply(&env, project, state()).await;
    let two = result(&applied, ADDRESS);
    assert_eq!(two.outcome, Outcome::Updated, "{two:?}");
    assert!(two.skipped.is_empty(), "{:?}", two.skipped);
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(
        body["conditionalRules"]["rulesOrder"],
        json!(["rolloutRule"]),
        "{body}"
    );
}

// ---- decision 4: a publication with no value protects nothing

/// A completion whose winner is the baseline publishes no value; the project's change to its key, which the plan approves,
/// is not failed by the guard.
#[tokio::test]
async fn r49_a_baseline_winner_does_not_fail_a_change_to_its_key() {
    let mut project = completing_project("3");
    project["experiments"]["greeting"]["completeWith"] = json!("control");
    let env = Env::new("r49-baseline-apply");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "1", "probe": "a", "old": "x"})),
    );
    apply_completion_routes(&env);
    let applied = run_apply(&env, project, both_bound()).await;
    let two = result(&applied, ADDRESS);
    assert_eq!(two.outcome, Outcome::Updated, "{two:?}");
    let body = env.body_of(Method::Put, "draft:overwrite");
    assert_eq!(body["entries"]["rolloutTest"], json!("3"), "{body}");
}

// ---- decision 5: the guard's own read failing holds

/// The list answers apply's own plan and the judgement just before the call, then fails once at the guard: the project's
/// ordinary change to `probe` is held ("run again when Roblox answers"), not failed, and nothing is sent.
#[tokio::test]
async fn r49_a_list_failure_at_the_guard_holds_an_ordinary_change() {
    let env = Env::new("r49-guard-list-fails");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        published(json!({"rolloutTest": "2", "probe": "a", "old": "x"})),
    );
    env.transport.route_json_times(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED)], "total": 1}),
        2,
    );
    env.route(
        Method::Get,
        LIST,
        500,
        json!({"errors": [{"code": 0, "message": "internal"}]}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    let mut project = completing_project("2");
    project["configs"]["InExperienceConfig"]["entries"]["probe"] = json!("b");
    let applied = run_apply(&env, project, both_bound()).await;
    let two = result(&applied, ADDRESS);
    assert_ne!(two.outcome, Outcome::Failed, "{two:?}");
    assert_ne!(two.outcome, Outcome::Updated, "{two:?}");
    let held = two
        .skipped
        .iter()
        .map(|s| s.reason.as_str())
        .find(|reason| reason.contains("run again when Roblox answers"))
        .unwrap_or_else(|| panic!("no hold: {:?}", two.skipped));
    assert!(held.contains("probe"), "{held}");
    assert!(
        !env.writes().iter().any(|w| w.contains("draft")),
        "{:?}",
        env.writes()
    );
}

/// The same list failure beside a key held for a known reason: a completion made in this run published `rolloutTest`,
/// and the body is handed the old value over it. That is a body that is wrong, and still fails.
#[tokio::test]
async fn r49_a_body_that_breaks_a_key_held_for_a_known_reason_still_fails_when_the_survey_fails() {
    {
        let k = 1usize;
        let env = Env::new("r49-scratch");
        config_writes(&env);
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
        env.transport.route_json_times(
            Method::Get,
            LIST,
            200,
            json!({"experiments": [row("exp-1", RUNNING)], "total": 1}),
            1,
        );
        env.transport.route_json_times(
            Method::Get,
            LIST,
            200,
            json!({"experiments": [row("exp-1", COMPLETED)], "total": 1}),
            k,
        );
        env.route(
            Method::Get,
            LIST,
            500,
            json!({"errors": [{"code": 0, "message": "internal"}]}),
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
        let _tamper =
            crate::round48_guard_tests::Tamper::set("overwrite", "rolloutTest", json!("1"));
        let project = rules_only(completing_project("2"));
        let applied = run_apply(&env, project, both_bound()).await;
        let two = result(&applied, ADDRESS);
        assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
        let message = two.error.as_deref().unwrap_or_default();
        assert!(
            message.contains("would have sent rolloutTest")
                && message.contains("completion of experiments.greeting in this run published it"),
            "{message}"
        );
        // The list was read the plan's time, once after the completion, and failed at the guard.
        assert_eq!(
            env.gets("experiments?maxPageSize"),
            k + 2,
            "{:?}",
            env.requests()
        );
        assert!(
            !env.writes().iter().any(|w| w.contains("draft")),
            "{:?}",
            env.writes()
        );
    }
}

// ---- a skip that is not the hollow rule's never makes an unread value look read

fn skip(name: &str) -> crate::plan::Skipped {
    crate::plan::Skipped {
        name: name.to_owned(),
        reason: "the live value could not be read".to_owned(),
    }
}

/// A skip of a property the project does not set (its live value could not be read) stays an unread name, so a whole call
/// that must carry it is refused. Only the `members-need` skips are left out.
#[test]
fn r49_an_unread_companion_the_project_does_not_set_stays_unread() {
    let config = crate::testing::definition("config");
    let desired: Vec<(String, Value)> = vec![("entries".to_owned(), json!({"a": 1}))];
    let names = crate::companions::unread_names(
        &config,
        &[
            skip("conditionalRules.rules"),
            skip("configVersion"),
            skip("entries"),
        ],
        &desired,
    );
    // `conditionalRules.rules` has a `members-need`, and is not among the desired values: it is the hollow rule's skip.
    assert_eq!(names, ["configVersion", "entries"]);
    // The same name with the project setting it is an unread value as before.
    let set: Vec<(String, Value)> = vec![("conditionalRules.rules".to_owned(), json!({}))];
    assert_eq!(
        crate::companions::unread_names(&config, &[skip("conditionalRules.rules")], &set),
        ["conditionalRules.rules"]
    );
    // A kind with no `members-need` leaves nothing out.
    let experiment = crate::testing::definition("experiment");
    assert_eq!(
        crate::companions::unread_names(&experiment, &[skip("name")], &[]),
        ["name"]
    );
}

/// And the whole call is refused for it: `together` finds no live value and says so.
#[test]
fn r49_a_whole_call_is_refused_for_an_unread_companion() {
    use crate::companions::{Known, together};
    let config = crate::testing::definition("config");
    let unread = crate::companions::unread_names(&config, &[skip("entries")], &[]);
    let desired: Vec<(String, Value)> = vec![(
        "conditionalRules.rules".to_owned(),
        json!({"r": {"tokens": [1]}}),
    )];
    let known = Known {
        desired: &desired,
        live: &[],
        unread: &unread,
        address: "configs.X",
        held: &[],
        safe: &[],
    };
    let refused = together(&config, "conditionalRules.rules", &desired[0].1, known)
        .expect_err("entries cannot be read");
    assert!(
        refused.reason.contains("its live value could not be read"),
        "{}",
        refused.reason
    );
}
