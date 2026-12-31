//! Round 51: an empty carried value is confirmed by a read made later, a change held at apply fails the run, a config's
//! `entries` read as `null` is the empty map, a read with no version is accepted until the run has seen one, and every
//! apply-time hold is a hold ("The guard before every config write" in `docs/13`).
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store.

use std::time::Duration;

use rbx_web::http::{Body, Method};
use serde_json::{Value, json};

use crate::apply::Outcome;
use crate::plan::Action;
use crate::round43_tests::{
    ADDRESS, CONFIG, Env, no_experiment, planned, result, row, run_apply, run_plan,
    running_experiment, state,
};
use crate::round48_tests::config_writes;

const DS: &str = "/configs/universes/100/repositories/DataStoresConfig";
const DS_ADDRESS: &str = "configs.DataStoresConfig";
const RUNNING: &str = "EXPERIMENT_STATE_RUNNING";

fn full_at(version: i64, entries: Value, rules: Value, order: Value) -> Value {
    json!({"metadata": {"configVersion": version}, "entries": entries,
           "conditionalRules": {"rules": rules, "rulesOrder": order}})
}

fn full(entries: Value, rules: Value, order: Value) -> Value {
    full_at(30, entries, rules, order)
}

/// The answer seen once live on 2026-12-04 at 21:13:44: a 200 with no entries and no rules.
fn empty_answer() -> Value {
    json!({"metadata": {"configVersion": 30}, "entries": {}, "conditionalRules": null})
}

fn real_rules() -> Value {
    json!({"r1": {"tokens": [{"operand": "x"}]}})
}

/// Route the published reads of `path` in order: read `i` (1-based) answers `answer(i)`; after `total`, `answer(total+1)`.
fn reads_of(env: &Env, path: &str, answer: &dyn Fn(usize) -> Value, total: usize) {
    for i in 1..=total {
        env.transport
            .route_json_times(Method::Get, path, 200, answer(i), 1);
    }
    env.route(Method::Get, path, 200, answer(total + 1));
}

fn put_to(env: &Env, repository: &str) -> Option<Value> {
    env.requests()
        .into_iter()
        .find(|r| {
            r.method == Method::Put && r.url.contains(&format!("{repository}/draft:overwrite"))
        })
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

fn ds_writes(env: &Env) {
    env.route(
        Method::Get,
        &format!("{DS}/draft"),
        404,
        json!({"title": "Not Found", "status": 404}),
    );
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

fn ds_state() -> rollout_state::State {
    let mut state = rollout_state::State::new();
    state.bind(DS_ADDRESS, "DataStoresConfig");
    state
}

fn ds_entries_project() -> Value {
    json!({"configs": {"DataStoresConfig": {"entries": {"k": "b"}}}})
}

fn ds_rules_project() -> Value {
    json!({"configs": {"DataStoresConfig": {"conditionalRules": {
        "rules": {"r1": {"tokens": [{"operand": "y"}]}}, "rulesOrder": ["r1"]}}}})
}

fn ten_seconds(env: &Env) -> usize {
    env.clock
        .sleeps()
        .iter()
        .filter(|d| **d == Duration::from_secs(10))
        .count()
}

// ---- decision 1: an empty carried value is confirmed by a read made after a wait

/// Three empty answers in a row, from the apply's own plan read: the plan read no member, and the two carried reads agree.
/// The read made ten seconds later answers whole, so the change goes with what it shows, and the rules are not taken away.
#[tokio::test]
async fn r51_three_empty_answers_from_the_plans_read_then_a_whole_one_send_the_whole_rules() {
    let env = Env::new("r51-f1-rules");
    ds_writes(&env);
    no_experiment(&env);
    let normal = full(json!({"k": "a"}), real_rules(), json!(["r1"]));
    reads_of(
        &env,
        DS,
        &move |i| {
            if i <= 3 {
                empty_answer()
            } else {
                normal.clone()
            }
        },
        8,
    );
    let applied = run_apply(&env, ds_entries_project(), ds_state()).await;
    let body = put_to(&env, "DataStoresConfig").expect("the change goes");
    assert_eq!(
        body.pointer("/conditionalRules/rules"),
        Some(&real_rules()),
        "{body}"
    );
    assert_eq!(body.pointer("/entries"), Some(&json!({"k": "b"})));
    assert!(published_to(&env, "DataStoresConfig"));
    // The plan's empty read is confirmed after ten seconds (round 52), and the carried reads that came next are confirmed too.
    assert_eq!(ten_seconds(&env), 2, "{:?}", env.clock.sleeps());
    assert!(applied.report.succeeded());
}

#[tokio::test]
async fn r51_three_empty_answers_from_the_plans_read_then_a_whole_one_send_the_whole_entries() {
    let env = Env::new("r51-f1-entries");
    ds_writes(&env);
    no_experiment(&env);
    let normal = full(json!({"k": "a", "j": "b"}), real_rules(), json!(["r1"]));
    reads_of(
        &env,
        DS,
        &move |i| {
            if i <= 3 {
                empty_answer()
            } else {
                normal.clone()
            }
        },
        8,
    );
    let applied = run_apply(&env, ds_rules_project(), ds_state()).await;
    let body = put_to(&env, "DataStoresConfig").expect("the change goes");
    assert_eq!(
        body.get("entries"),
        Some(&json!({"k": "a", "j": "b"})),
        "{body}"
    );
    assert!(published_to(&env, "DataStoresConfig"));
    // The plan's empty read is confirmed after ten seconds (round 52), and the carried reads that came next are confirmed too.
    assert_eq!(ten_seconds(&env), 2, "{:?}", env.clock.sleeps());
    assert!(applied.report.succeeded());
}

/// A config that really has no rules reads empty every time: the later read gives it too, so it is sent, after the wait.
#[tokio::test]
async fn r51_an_empty_value_the_later_read_gives_too_is_sent_after_ten_seconds() {
    let env = Env::new("r51-empty-confirmed");
    ds_writes(&env);
    no_experiment(&env);
    env.route(
        Method::Get,
        DS,
        200,
        full(json!({"k": "a"}), json!({}), json!([])),
    );
    let applied = run_apply(&env, ds_entries_project(), ds_state()).await;
    let body = put_to(&env, "DataStoresConfig").expect("the change goes");
    assert_eq!(body.pointer("/conditionalRules/rules"), Some(&json!({})));
    assert!(published_to(&env, "DataStoresConfig"));
    assert_eq!(ten_seconds(&env), 1, "{:?}", env.clock.sleeps());
    assert!(applied.report.succeeded());
}

/// The later read cannot confirm the empty value: it went backwards, or cannot be read. Nothing is sent, the item says why,
/// and the run does not succeed.
#[tokio::test]
async fn r51_an_empty_value_the_later_read_does_not_confirm_is_held() {
    let lower = full_at(29, json!({"k": "a"}), real_rules(), json!(["r1"]));
    let broken = json!({"metadata": {"configVersion": 30}, "entries": 5});
    for (label, later) in [("lower", lower), ("broken", broken)] {
        let env = Env::new(&format!("r51-unconfirmed-{label}"));
        ds_writes(&env);
        no_experiment(&env);
        let l = later.clone();
        reads_of(
            &env,
            DS,
            &move |i| if i <= 3 { empty_answer() } else { l.clone() },
            8,
        );
        let applied = run_apply(&env, ds_entries_project(), ds_state()).await;
        let r = result(&applied, DS_ADDRESS);
        assert!(put_to(&env, "DataStoresConfig").is_none(), "{label}");
        assert!(!published_to(&env, "DataStoresConfig"), "{label}");
        // The read that answers empty is read again by the read itself (round 52), and a later read that is not readable
        // makes it unreadable: the carried value could not be read, so nothing is sent. A later read the read itself
        // accepted (a mistyped field it cannot tell) is the carried confirmation's to hold.
        assert!(
            r.skipped
                .iter()
                .any(|s| (s.reason.contains("was not confirmed 10 seconds later")
                    && s.reason.contains("run again"))
                    || s.reason.contains("its live value could not be read")),
            "{label}: {:?}",
            r.skipped
        );
        assert!(!applied.report.succeeded(), "{label}");
    }
}

/// A value with members is not delayed.
#[tokio::test]
async fn r51_a_value_with_members_is_not_delayed() {
    let env = Env::new("r51-members");
    ds_writes(&env);
    no_experiment(&env);
    env.route(
        Method::Get,
        DS,
        200,
        full(json!({"k": "a"}), real_rules(), json!(["r1"])),
    );
    let applied = run_apply(&env, ds_entries_project(), ds_state()).await;
    assert!(put_to(&env, "DataStoresConfig").is_some());
    assert_eq!(ten_seconds(&env), 0, "{:?}", env.clock.sleeps());
    assert!(applied.report.succeeded());
}

// ---- decision 2: a change held at apply time fails the run

/// A held change is counted and listed on the item, and the run does not succeed.
#[tokio::test]
async fn r51_a_change_held_at_apply_is_listed_as_held_and_fails_the_run() {
    let env = Env::new("r51-held-listed");
    ds_writes(&env);
    no_experiment(&env);
    let normal = full(json!({"k": "a"}), real_rules(), json!(["r1"]));
    let stale = full_at(29, json!({"k": "a"}), real_rules(), json!(["r1"]));
    reads_of(
        &env,
        DS,
        &move |i| {
            if i <= 3 {
                empty_answer()
            } else if i == 4 {
                stale.clone()
            } else {
                normal.clone()
            }
        },
        8,
    );
    let applied = run_apply(&env, ds_entries_project(), ds_state()).await;
    let r = result(&applied, DS_ADDRESS);
    assert_eq!(
        r.held.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
        ["entries"],
        "{:?}",
        r.skipped
    );
    assert!(!applied.report.succeeded());
    assert_eq!(applied.report.to_json()["succeeded"], json!(false));
    assert_eq!(
        applied.report.to_json()["resources"][0]["held"][0]["name"],
        json!("entries")
    );
}

/// Two carried reads that differ, a carried value that cannot be read, a read with no version after one that had one, and
/// a read that fails at the guard: every one holds the change, and the run fails.
#[tokio::test]
async fn r51_every_apply_time_hold_of_a_planned_change_fails_the_run() {
    let normal = full(
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    // The project manages the entries, so it is the rules and their order that are carried and must agree.
    let other = full(
        json!({"rolloutTest": "1", "probe": "a"}),
        json!({"r1": {"tokens": [{"operand": "x"}]}, "r2": {"tokens": [{"operand": "q"}]}}),
        json!(["r1", "r2"]),
    );
    let no_version = json!({"entries": {"rolloutTest": "1", "probe": "a"},
        "conditionalRules": {"rules": real_rules(), "rulesOrder": ["r1"]}});
    let unreadable =
        json!({"metadata": {"configVersion": 30}, "entries": 5, "conditionalRules": 7});
    let project = json!({"configs": {"InExperienceConfig": {
        "entries": {"rolloutTest": "1", "probe": "b"}}}});
    for (label, odd) in [
        ("differs", other),
        ("no version", no_version),
        ("unreadable", unreadable),
    ] {
        let mut held_somewhere = Vec::new();
        for k in 2..=6usize {
            let env = Env::new(&format!("r51-hold-{}-{k}", label.replace(' ', "-")));
            config_writes(&env);
            no_experiment(&env);
            let (n, o) = (normal.clone(), odd.clone());
            reads_of(
                &env,
                CONFIG,
                &move |i| if i == k { o.clone() } else { n.clone() },
                12,
            );
            let applied = run_apply(&env, project.clone(), state()).await;
            let r = result(&applied, ADDRESS);
            if put_to(&env, "InExperienceConfig").is_none() && r.outcome != Outcome::Failed {
                assert!(
                    !applied.report.succeeded(),
                    "{label} at {k}: held but the run succeeded: {:?}",
                    r.skipped
                );
                held_somewhere.push(k);
            }
        }
        assert!(!held_somewhere.is_empty(), "{label}: no read was held");
    }
}

// ---- decision 3: a config's entries read as null are the empty map

#[tokio::test]
async fn r51_null_entries_for_a_project_that_manages_the_rules_are_written_as_the_empty_map() {
    let env = Env::new("r51-null-entries");
    ds_writes(&env);
    no_experiment(&env);
    env.route(
        Method::Get,
        DS,
        200,
        json!({"metadata": {"configVersion": 30}, "entries": null,
               "conditionalRules": {"rules": real_rules(), "rulesOrder": ["r1"]}}),
    );
    let one = run_plan(&env, ds_rules_project(), &ds_state()).await;
    let config = planned(&one, DS_ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    let applied = run_apply(&env, ds_rules_project(), ds_state()).await;
    let r = result(&applied, DS_ADDRESS);
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    let body = put_to(&env, "DataStoresConfig").expect("the change goes");
    assert_eq!(body.get("entries"), Some(&json!({})), "{body}");
    assert!(applied.report.succeeded());
    // The empty map is confirmed ten seconds later like any other.
    assert_eq!(ten_seconds(&env), 1, "{:?}", env.clock.sleeps());
}

#[tokio::test]
async fn r51_the_projects_empty_entries_against_null_entries_are_no_change() {
    let env = Env::new("r51-null-vs-empty");
    ds_writes(&env);
    no_experiment(&env);
    env.route(
        Method::Get,
        DS,
        200,
        json!({"metadata": {"configVersion": 30}, "entries": null, "conditionalRules": null}),
    );
    let project = json!({"configs": {"DataStoresConfig": {"entries": {}}}});
    let one = run_plan(&env, project, &ds_state()).await;
    let config = planned(&one, DS_ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(config.changes.is_empty() && config.skipped.is_empty());
}

// ---- decision 4: a read with no version is accepted until the run has seen one

#[tokio::test]
async fn r51_a_plan_read_with_no_version_is_readable_when_the_run_has_seen_none() {
    let env = Env::new("r51-version-none-yet");
    config_writes(&env);
    no_experiment(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        json!({"entries": {"rolloutTest": "1", "probe": "a"},
               "conditionalRules": {"rules": real_rules(), "rulesOrder": ["r1"]}}),
    );
    let project = json!({"configs": {"InExperienceConfig": {
        "entries": {"rolloutTest": "1", "probe": "b"}}}});
    let one = run_plan(&env, project.clone(), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
    assert!(
        !one.warnings
            .iter()
            .any(|w| format!("{w:?}").contains("version")),
        "{:?}",
        one.warnings
    );
    let applied = run_apply(&env, project, state()).await;
    assert!(put_to(&env, "InExperienceConfig").is_some());
    assert!(applied.report.succeeded());
}

#[tokio::test]
async fn r51_a_read_with_no_version_after_one_that_had_one_is_unreadable() {
    let normal = full(
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    let none = json!({"entries": {"rolloutTest": "1", "probe": "a"},
        "conditionalRules": {"rules": real_rules(), "rulesOrder": ["r1"]}});
    let project = json!({"configs": {"InExperienceConfig": {
        "entries": {"rolloutTest": "1", "probe": "b"}}}});
    let env = Env::new("r51-version-lost");
    config_writes(&env);
    no_experiment(&env);
    let (n, v) = (normal.clone(), none.clone());
    // The plan's read has a version; every read after it has none.
    reads_of(
        &env,
        CONFIG,
        &move |i| if i == 1 { n.clone() } else { v.clone() },
        12,
    );
    let applied = run_apply(&env, project, state()).await;
    assert!(put_to(&env, "InExperienceConfig").is_none());
    assert!(!applied.report.succeeded());
}

#[test]
fn the_log_accepts_a_read_with_no_version_until_one_has_been_seen() {
    use crate::reader::VersionLog;
    let log = VersionLog::new();
    let key = VersionLog::key("config", "A", "published");
    assert!(log.judge(&key, None, "/v").is_ok());
    assert!(log.judge(&key, None, "/v").is_ok());
    assert!(log.seen().is_empty());
    assert!(log.judge(&key, Some(5), "/v").is_ok());
    let missing = log.judge(&key, None, "/v").unwrap_err();
    assert!(missing.contains("no version at `/v`"), "{missing}");
    assert!(log.judge(&key, Some(4), "/v").is_err());
    // Another item has seen none.
    assert!(
        log.judge(&VersionLog::key("config", "B", "published"), None, "/v")
            .is_ok()
    );
}

// ---- decision 5: every apply-time hold is a hold

/// The plan held a running experiment's key; one read answers empty at the judgement (the reads after the plan's, in turn).
/// Nothing is sent, and the item is held, not failed with "no longer held".
#[tokio::test]
async fn r51_an_empty_answer_at_the_judgements_read_is_a_hold_not_a_failure() {
    let normal = full(
        json!({"rolloutTest": "1", "probe": "a", "old": "x"}),
        json!({}),
        json!([]),
    );
    let project = json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "3", "probe": "b", "old": "x"}}}});
    let mut judged = Vec::new();
    for k in 2..=6usize {
        let env = Env::new(&format!("r51-judgement-empty-{k}"));
        config_writes(&env);
        running_experiment(&env);
        let n = normal.clone();
        reads_of(
            &env,
            CONFIG,
            &move |i| {
                if i == k || i == k + 1 {
                    empty_answer()
                } else {
                    n.clone()
                }
            },
            10,
        );
        let applied = run_apply(&env, project.clone(), state()).await;
        let r = result(&applied, ADDRESS);
        if r.skipped
            .iter()
            .any(|s| s.reason.contains("the judgement's read"))
        {
            judged.push(k);
            assert_ne!(r.outcome, Outcome::Failed, "{k}: {r:?}");
            assert!(r.error.is_none(), "{k}: {:?}", r.error);
            assert!(env.writes().is_empty(), "{k}: {:?}", env.writes());
            assert!(!applied.report.succeeded(), "{k}");
            assert!(r.held.iter().any(|h| h.name == "entries"), "{k}: {r:?}");
        }
    }
    assert!(!judged.is_empty(), "no read was the judgement's");
}

/// A key the plan held that is not held now, the judgement having read the map, is still a change since the plan.
#[tokio::test]
async fn r51_a_key_held_by_the_plan_that_is_free_at_the_judgement_still_fails_the_item() {
    let live = json!({"rolloutTest": "1", "probe": "a", "old": "x"});
    let project = json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "3", "probe": "b", "old": "x"}}}});
    let env = Env::new("r51-free-at-judgement");
    config_writes(&env);
    env.route(Method::Get, CONFIG, 200, full(live, json!({}), json!([])));
    env.route_times(
        Method::Get,
        crate::round43_tests::LIST,
        json!({"experiments": [row("exp-1", RUNNING)], "total": 1}),
        1,
    );
    env.route(
        Method::Get,
        crate::round43_tests::LIST,
        200,
        json!({"experiments": [], "total": 0}),
    );
    env.route(
        Method::Get,
        &format!("{}/experiments/exp-1", crate::round43_tests::EXPERIMENTS),
        200,
        crate::round43_tests::experiment_read("exp-1", RUNNING, "rolloutTest"),
    );
    let applied = run_apply(&env, project, state()).await;
    let r = result(&applied, ADDRESS);
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
}
