//! Round 50: a carried value is confirmed before an overwrite sends it ("The guard before every config write" in
//! `docs/13`). A config is written by a whole overwrite, so a value the project leaves out is carried from Roblox: it must
//! come from a read just before the call, be the same in two reads, and not be empty where the plan read members; a read
//! whose version goes backwards is unreadable; `names-in` is symmetric.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store.

use rbx_web::http::{Body, Method};
use serde_json::{Value, json};

use crate::apply::Outcome;
use crate::plan::Action;
use crate::round43_tests::{
    ADDRESS, CONFIG, EXPERIMENTS, Env, LIST, RUNNING, both_bound, completing_project,
    experiment_read, no_experiment, planned, result, row, run_apply, run_plan, state,
};
use crate::round48_tests::{apply_completion_routes, config_writes};

fn full_at(version: i64, entries: Value, rules: Value, order: Value) -> Value {
    json!({"metadata": {"configVersion": version}, "entries": entries,
           "conditionalRules": {"rules": rules, "rulesOrder": order}})
}

fn full(entries: Value, rules: Value, order: Value) -> Value {
    full_at(30, entries, rules, order)
}

/// The answer seen once live on 2026-12-04 at 21:13:44 ("After round 49"): a 200 with no entries and no rules.
fn empty_answer() -> Value {
    json!({"metadata": {"configVersion": 30}, "entries": {}, "conditionalRules": null})
}

fn real_rules() -> Value {
    json!({"r1": {"tokens": [{"operand": "x"}]}})
}

/// Route the published reads in order: read number `i` (1-based, counting only `GET .../InExperienceConfig`, not the
/// draft) answers `answer(i)`; every read after `total` answers `answer(total + 1)`. Call after `config_writes`, so that
/// the draft's own route is matched first.
fn published_reads(env: &Env, answer: &dyn Fn(usize) -> Value, total: usize) {
    for i in 1..=total {
        env.transport
            .route_json_times(Method::Get, CONFIG, 200, answer(i), 1);
    }
    env.route(Method::Get, CONFIG, 200, answer(total + 1));
}

fn put_body(env: &Env) -> Option<Value> {
    env.requests()
        .into_iter()
        .find(|r| r.method == Method::Put && r.url.contains("draft:overwrite"))
        .and_then(|r| match r.body {
            Some(Body::Json(v)) => Some(v),
            _ => None,
        })
}

fn published(env: &Env) -> bool {
    env.writes().iter().any(|w| w.contains("/publish"))
}

fn entries_project() -> Value {
    json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "1", "probe": "b"}}}})
}

fn rules_project() -> Value {
    json!({"configs": {"InExperienceConfig": {"conditionalRules": {
        "rules": {"r1": {"tokens": [{"operand": "y"}]}}, "rulesOrder": ["r1"]}}}})
}

// ---- decisions 2 and 3: a carried value is the same in two reads, and not empty where the plan read members

/// One empty answer, or two in a row, at every published read of the apply in turn: the overwrite never takes every rule
/// away (the config is managed for its entries only, so the rules are carried).
#[tokio::test]
async fn r50_an_empty_answer_never_takes_every_rule_away() {
    let normal = full(
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    for window in [1usize, 2] {
        for k in 1..=8usize {
            let env = Env::new(&format!("r50-rules-{window}-{k}"));
            config_writes(&env);
            no_experiment(&env);
            let n = normal.clone();
            published_reads(
                &env,
                &move |i| {
                    if (k..k + window).contains(&i) {
                        empty_answer()
                    } else {
                        n.clone()
                    }
                },
                12,
            );
            run_apply(&env, entries_project(), state()).await;
            if let Some(body) = put_body(&env) {
                assert_ne!(
                    body.pointer("/conditionalRules/rules"),
                    Some(&json!({})),
                    "window {window} at {k}: the rules were sent empty: {body}"
                );
            }
        }
    }
}

/// The mirror: a config managed for its rules only, so the entries are carried. The overwrite never takes every entry away.
#[tokio::test]
async fn r50_an_empty_answer_never_takes_every_entry_away() {
    let normal = full(
        json!({"rolloutTest": "1", "probe": "a", "old": "x"}),
        real_rules(),
        json!(["r1"]),
    );
    for window in [1usize, 2] {
        for k in 1..=8usize {
            let env = Env::new(&format!("r50-entries-{window}-{k}"));
            config_writes(&env);
            no_experiment(&env);
            let n = normal.clone();
            published_reads(
                &env,
                &move |i| {
                    if (k..k + window).contains(&i) {
                        empty_answer()
                    } else {
                        n.clone()
                    }
                },
                12,
            );
            run_apply(&env, rules_project(), state()).await;
            if let Some(body) = put_body(&env) {
                assert_ne!(
                    body.get("entries"),
                    Some(&json!({})),
                    "window {window} at {k}: the entries were sent empty: {body}"
                );
            }
        }
    }
}

/// The timing the live answer had: just after a publish, here a completion's, in the same apply as an entries-only config.
#[tokio::test]
async fn r50_an_empty_answer_after_a_completion_never_takes_every_rule_away() {
    let before = full(
        json!({"rolloutTest": "1", "probe": "a", "old": "x"}),
        real_rules(),
        json!(["r1"]),
    );
    let after = full(
        json!({"rolloutTest": "2", "probe": "a", "old": "x"}),
        real_rules(),
        json!(["r1"]),
    );
    let mut project = completing_project("2");
    project["configs"]["InExperienceConfig"]["entries"]["probe"] = json!("b");
    for k in 2..=7usize {
        let env = Env::new(&format!("r50-completion-{k}"));
        config_writes(&env);
        let (b, a) = (before.clone(), after.clone());
        published_reads(
            &env,
            &move |i| {
                if i == k {
                    empty_answer()
                } else if i == 1 {
                    b.clone()
                } else {
                    a.clone()
                }
            },
            12,
        );
        apply_completion_routes(&env);
        run_apply(&env, project.clone(), both_bound()).await;
        if let Some(body) = put_body(&env) {
            assert_ne!(
                body.pointer("/conditionalRules/rules"),
                Some(&json!({})),
                "empty at read {k}: the rules were sent empty: {body}"
            );
        }
    }
}

/// An answer that differs between the two reads made just before the call holds the item, with the property named.
#[tokio::test]
async fn r50_two_reads_that_differ_hold_the_item_and_say_which_property() {
    let env = Env::new("r50-differ");
    config_writes(&env);
    no_experiment(&env);
    // The plan's read, then the carried read, then the confirming read: the rules differ between the last two.
    let one = full(
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    let two = full(
        json!({"rolloutTest": "1", "probe": "a"}),
        json!({"r1": {"tokens": [{"operand": "x"}]}, "r2": {"tokens": [{"operand": "z"}]}}),
        json!(["r1", "r2"]),
    );
    published_reads(
        &env,
        &|i| if i == 3 { two.clone() } else { one.clone() },
        12,
    );
    let applied = run_apply(&env, entries_project(), state()).await;
    assert!(
        put_body(&env).is_none(),
        "nothing is sent: {:?}",
        env.writes()
    );
    let r = result(&applied, ADDRESS);
    let held = r
        .skipped
        .iter()
        .map(|s| s.reason.as_str())
        .find(|reason| reason.contains("differ between two reads"))
        .unwrap_or_else(|| {
            panic!(
                "no hold for the differing reads: {:?} {:?}",
                r.skipped, r.error
            )
        });
    assert!(held.contains("conditionalRules.rules"), "{held}");
    assert!(held.contains("run again"), "{held}");
}

/// An empty carried value where the plan read members is held, with the property named; the next plan, which reads empty
/// too, lets it go.
#[tokio::test]
async fn r50_an_empty_carried_value_where_the_plan_read_members_is_held() {
    let normal = full(
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    let emptied = full(
        json!({"rolloutTest": "1", "probe": "a"}),
        json!({}),
        json!([]),
    );
    let env = Env::new("r50-emptied");
    config_writes(&env);
    no_experiment(&env);
    // The plan read the rule; every read after it finds none (someone took the rules away between the two).
    published_reads(
        &env,
        &|i| {
            if i == 1 {
                normal.clone()
            } else {
                emptied.clone()
            }
        },
        12,
    );
    let applied = run_apply(&env, entries_project(), state()).await;
    assert!(
        put_body(&env).is_none(),
        "nothing is sent: {:?}",
        env.writes()
    );
    let r = result(&applied, ADDRESS);
    let held = r
        .skipped
        .iter()
        .map(|s| s.reason.as_str())
        .find(|reason| reason.contains("read empty just before the call"))
        .unwrap_or_else(|| panic!("no hold for the empty value: {:?} {:?}", r.skipped, r.error));
    assert!(held.contains("conditionalRules.rules"), "{held}");
    assert!(held.contains("run again"), "{held}");

    // The next plan reads empty too: nothing is held, and the rules go as Roblox has them (none).
    let env = Env::new("r50-emptied-next");
    config_writes(&env);
    no_experiment(&env);
    env.route(Method::Get, CONFIG, 200, emptied.clone());
    run_apply(&env, entries_project(), state()).await;
    let body = put_body(&env).expect("an overwrite");
    assert_eq!(body.pointer("/conditionalRules/rules"), Some(&json!({})));
    assert!(published(&env));
}

/// A carried `entries` that reads `null` is unreadable: the overwrite is never sent with no `entries`.
#[tokio::test]
async fn r50_a_null_carried_map_is_unreadable_and_never_sent_as_absent() {
    let normal = full(
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    let nulled =
        json!({"metadata": {"configVersion": 30}, "entries": null, "conditionalRules": null});
    for k in 2..=6usize {
        let env = Env::new(&format!("r50-null-{k}"));
        config_writes(&env);
        no_experiment(&env);
        let (n, z) = (normal.clone(), nulled.clone());
        published_reads(
            &env,
            &move |i| if i == k { z.clone() } else { n.clone() },
            12,
        );
        run_apply(&env, rules_project(), state()).await;
        if let Some(body) = put_body(&env) {
            assert!(
                body.get("entries").is_some(),
                "read {k}: no entries sent: {body}"
            );
        }
    }
}

// ---- decision 1: every repository carries from a read just before the call

const DS: &str = "/configs/universes/100/repositories/DataStoresConfig";
const DS_ADDRESS: &str = "configs.DataStoresConfig";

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
        json!({"configVersion": 10}),
    );
}

fn ds_state() -> rollout_state::State {
    let mut state = rollout_state::State::new();
    state.bind(DS_ADDRESS, "DataStoresConfig");
    state
}

fn ds_put(env: &Env) -> Option<Value> {
    env.requests()
        .into_iter()
        .find(|r| r.method == Method::Put && r.url.contains("DataStoresConfig/draft:overwrite"))
        .and_then(|r| match r.body {
            Some(Body::Json(v)) => Some(v),
            _ => None,
        })
}

/// Another repository, managed for its entries only: a rule a person added after the plan's read is carried, not taken away.
#[tokio::test]
async fn r50_another_repository_carries_the_rules_of_the_read_just_before_the_call() {
    let env = Env::new("r50-ds-new-rule");
    ds_writes(&env);
    env.transport.route_json_times(
        Method::Get,
        DS,
        200,
        full(json!({"k": "a"}), real_rules(), json!(["r1"])),
        1,
    );
    env.route(
        Method::Get,
        DS,
        200,
        full(
            json!({"k": "a"}),
            json!({"r1": {"tokens": [{"operand": "x"}]}, "r2": {"tokens": [{"operand": "z"}]}}),
            json!(["r1", "r2"]),
        ),
    );
    no_experiment(&env);
    let project = json!({"configs": {"DataStoresConfig": {"entries": {"k": "b"}}}});
    run_apply(&env, project, ds_state()).await;
    let body = ds_put(&env).expect("an overwrite");
    assert_eq!(
        body["conditionalRules"]["rules"],
        json!({"r1": {"tokens": [{"operand": "x"}]}, "r2": {"tokens": [{"operand": "z"}]}}),
        "the rule added since the plan is carried"
    );
}

/// Another repository, with one empty answer at the plan's own read: the rules the later reads show are carried, not `{}`.
#[tokio::test]
async fn r50_another_repository_does_not_send_an_empty_plan_read_as_its_rules() {
    let env = Env::new("r50-ds-empty-plan");
    ds_writes(&env);
    env.transport
        .route_json_times(Method::Get, DS, 200, empty_answer(), 1);
    env.route(
        Method::Get,
        DS,
        200,
        full(json!({"k": "a"}), real_rules(), json!(["r1"])),
    );
    no_experiment(&env);
    let project = json!({"configs": {"DataStoresConfig": {"entries": {"k": "b"}}}});
    run_apply(&env, project, ds_state()).await;
    let body = ds_put(&env).expect("an overwrite");
    assert_eq!(body["conditionalRules"]["rules"], real_rules());
}

/// Another repository, with the plan's read showing a rule and an empty answer just before the call: held.
#[tokio::test]
async fn r50_another_repository_holds_an_empty_answer_just_before_the_call() {
    let env = Env::new("r50-ds-empty-carried");
    ds_writes(&env);
    env.transport.route_json_times(
        Method::Get,
        DS,
        200,
        full(json!({"k": "a"}), real_rules(), json!(["r1"])),
        1,
    );
    env.route(Method::Get, DS, 200, empty_answer());
    no_experiment(&env);
    let project = json!({"configs": {"DataStoresConfig": {"entries": {"k": "b"}}}});
    let applied = run_apply(&env, project, ds_state()).await;
    assert!(ds_put(&env).is_none(), "{:?}", env.writes());
    let r = result(&applied, DS_ADDRESS);
    assert!(
        r.skipped
            .iter()
            .any(|s| s.reason.contains("read empty just before the call")),
        "{:?} {:?}",
        r.skipped,
        r.error
    );
}

// ---- decision 4: a read whose version is missing, or goes backwards, is unreadable

/// The plan's read with no version, when the run has seen none, is read as it is (round 51 changed round 50's rule that it
/// is unreadable: `version-at` was seen only on `InExperienceConfig`); the later cases are in `round51_tests`.
#[tokio::test]
async fn r50_a_plan_read_with_no_version_is_read_as_it_is_until_a_version_was_seen() {
    let env = Env::new("r50-version-missing");
    config_writes(&env);
    no_experiment(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        json!({"entries": {"rolloutTest": "1", "probe": "a"},
               "conditionalRules": {"rules": {}, "rulesOrder": []}}),
    );
    let plan = run_plan(&env, entries_project(), &state()).await;
    let config = planned(&plan, ADDRESS);
    assert!(!config.changes.is_empty(), "{:?}", config.changes);
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
}

/// A read just before the call whose version is lower than the plan's, poisoned so that its values show if sent: at every
/// published read after the plan's, in turn, the overwrite never carries them.
#[tokio::test]
async fn r50_a_read_whose_version_goes_backwards_is_never_sent() {
    let normal = full_at(
        30,
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    let stale = full_at(
        29,
        json!({"rolloutTest": "1", "probe": "a", "ghost": "ZZZ"}),
        json!({"stale": {"tokens": [{"operand": "q"}]}}),
        json!(["stale"]),
    );
    for k in 2..=8usize {
        let env = Env::new(&format!("r50-backwards-{k}"));
        config_writes(&env);
        no_experiment(&env);
        let (n, s) = (normal.clone(), stale.clone());
        published_reads(
            &env,
            &move |i| if i == k { s.clone() } else { n.clone() },
            12,
        );
        run_apply(&env, entries_project(), state()).await;
        if let Some(body) = put_body(&env) {
            let shown = body.to_string();
            assert!(
                !shown.contains("ZZZ") && !shown.contains("stale"),
                "read {k} went backwards and was sent: {body}"
            );
        }
    }
}

/// A read just before the call whose version is lower than the plan's is unreadable, so the call is held.
#[tokio::test]
async fn r50_every_read_after_the_plans_that_went_backwards_holds_the_item() {
    let env = Env::new("r50-backwards-all");
    config_writes(&env);
    no_experiment(&env);
    let normal = full_at(
        30,
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    let stale = full_at(
        29,
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    published_reads(
        &env,
        &|i| {
            if i == 1 {
                normal.clone()
            } else {
                stale.clone()
            }
        },
        12,
    );
    run_apply(&env, entries_project(), state()).await;
    assert!(put_body(&env).is_none(), "{:?}", env.writes());
}

// ---- decision 5: names-in is symmetric

/// The sandbox's base project names the dangling rule in its order as Roblox holds it: no change, in the plan and while an
/// experiment runs.
#[tokio::test]
async fn r50_a_project_order_naming_a_rule_it_lacks_is_no_change() {
    let project = json!({"configs": {"InExperienceConfig": {
        "entries": {"rolloutTest": "1"},
        "conditionalRules": {"rules": {}, "rulesOrder": ["rolloutRule"]}}}});
    let env = Env::new("r50-dangling");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(
            json!({"rolloutTest": "1"}),
            json!({}),
            json!(["rolloutRule"]),
        ),
    );
    no_experiment(&env);
    let one = run_plan(&env, project.clone(), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{:?}", config.changes);
    let applied = run_apply(&env, project.clone(), state()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_ne!(result(&applied, ADDRESS).outcome, Outcome::Failed);

    // While an experiment runs: not a held write, and no note.
    let env = Env::new("r50-dangling-running");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(
            json!({"rolloutTest": "1"}),
            json!({}),
            json!(["rolloutRule"]),
        ),
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", RUNNING)], "total": 1}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", RUNNING, "rolloutTest"),
    );
    let one = run_plan(&env, project, &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None);
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
}

/// A project order that names a rule the project has is still compared: a real change is offered.
#[tokio::test]
async fn r50_a_project_order_naming_a_rule_it_has_is_still_compared() {
    let project = json!({"configs": {"InExperienceConfig": {
        "entries": {"rolloutTest": "1"},
        "conditionalRules": {"rules": real_rules(), "rulesOrder": ["r1", "ghost"]}}}});
    let env = Env::new("r50-order-change");
    config_writes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(json!({"rolloutTest": "1"}), real_rules(), json!([])),
    );
    no_experiment(&env);
    let one = run_plan(&env, project, &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update);
    let change = config
        .changes
        .iter()
        .find(|c| c.name == "conditionalRules.rulesOrder")
        .expect("the order changes");
    assert_eq!(change.to, json!(["r1"]));
}

/// The guard's own read, just before the write, is judged by the version too: a read of it that went backwards is
/// unreadable, and the write is held ("could not be read just before the write").
#[tokio::test]
async fn r50_the_guards_read_that_went_backwards_holds_the_write() {
    let normal = full_at(
        30,
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    let stale = full_at(
        29,
        json!({"rolloutTest": "1", "probe": "a"}),
        real_rules(),
        json!(["r1"]),
    );
    let mut held_by_the_guard = Vec::new();
    for k in 2..=8usize {
        let env = Env::new(&format!("r50-guard-backwards-{k}"));
        config_writes(&env);
        no_experiment(&env);
        let (n, s) = (normal.clone(), stale.clone());
        published_reads(
            &env,
            &move |i| if i == k { s.clone() } else { n.clone() },
            12,
        );
        let applied = run_apply(&env, entries_project(), state()).await;
        let r = result(&applied, ADDRESS);
        if put_body(&env).is_none()
            && r.skipped
                .iter()
                .any(|s| s.reason.contains("could not be read just before the write"))
        {
            held_by_the_guard.push(k);
        }
    }
    assert!(
        !held_by_the_guard.is_empty(),
        "no read made by the guard was held when it went backwards"
    );
}

// ---- the log of versions

#[test]
fn the_log_accepts_the_same_or_a_higher_version_and_refuses_a_lower_or_missing_one_after_one_was_seen()
 {
    use crate::reader::VersionLog;
    let log = VersionLog::new();
    let key = VersionLog::key("config", "A", "published");
    assert!(log.judge(&key, Some(5), "/v").is_ok());
    assert!(log.judge(&key, Some(5), "/v").is_ok());
    assert!(log.judge(&key, Some(7), "/v").is_ok());
    let lower = log.judge(&key, Some(6), "/v").unwrap_err();
    assert!(
        lower.contains("version 6") && lower.contains("version 7"),
        "{lower}"
    );
    let missing = log.judge(&key, None, "/v").unwrap_err();
    assert!(missing.contains("no version at `/v`"), "{missing}");
    // The refused read did not lower what is held; another item has its own.
    assert_eq!(log.seen(), vec![(key.clone(), 7)]);
    assert!(
        log.judge(&VersionLog::key("config", "B", "published"), Some(1), "/v")
            .is_ok()
    );
}

#[test]
fn a_log_is_seeded_with_the_versions_of_its_own_kind_only() {
    use crate::reader::VersionLog;
    let seen = vec![
        (VersionLog::key("config", "A", "published"), 9),
        (VersionLog::key("configs2", "A", "published"), 3),
    ];
    let log = VersionLog::seeded_for("config", &seen);
    assert_eq!(log.seen(), vec![seen[0].clone()]);
}

// ---- the guard's and the judgement's own reads: an empty answer where the plan read members is held

/// A kept winner on Roblox (the experiment completed, its winner "2" published), the project still at "1" and changing
/// `probe`. One published read at a time answers empty with a current version: the winner's key is never sent as the
/// project's value, and the guard's own read and the judgement's own read are each held when they are the empty one.
#[tokio::test]
async fn r50_an_empty_read_by_the_guard_or_the_judgement_never_drops_a_kept_winners_protection() {
    use crate::round43_tests::COMPLETED;
    let normal = full(
        json!({"rolloutTest": "2", "probe": "a", "old": "x"}),
        json!({}),
        json!([]),
    );
    let mut project = completing_project("1");
    project["configs"]["InExperienceConfig"]["entries"]["probe"] = json!("b");
    let mut reasons: Vec<String> = Vec::new();
    for k in 2..=8usize {
        let env = Env::new(&format!("r50-kept-empty-{k}"));
        config_writes(&env);
        let n = normal.clone();
        published_reads(
            &env,
            &move |i| {
                if i == k || i == k + 1 {
                    empty_answer()
                } else {
                    n.clone()
                }
            },
            12,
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
        let applied = run_apply(&env, project.clone(), both_bound()).await;
        if let Some(body) = put_body(&env) {
            assert_eq!(
                body.pointer("/entries/rolloutTest"),
                Some(&json!("2")),
                "read {k} was empty and the winner was rolled back: {body}"
            );
        }
        let r = result(&applied, ADDRESS);
        reasons.extend(r.skipped.iter().map(|s| s.reason.clone()));
        if r.skipped
            .iter()
            .any(|s| s.reason.contains("the guard's read"))
        {
            assert!(put_body(&env).is_none(), "read {k}: held, yet sent");
        }
    }
    assert!(
        reasons.iter().any(|r| r.contains("the guard's read")),
        "the guard's empty read was never held: {reasons:?}"
    );
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("read empty just before the update")),
        "the judgement's empty read was never held: {reasons:?}"
    );
}

/// The same while an experiment runs (the partial update): the judgement's own read that answers empty holds the entries.
#[tokio::test]
async fn r50_an_empty_read_by_the_judgement_while_an_experiment_runs_is_held() {
    let normal = full(
        json!({"rolloutTest": "1", "probe": "a", "old": "x"}),
        json!({}),
        json!([]),
    );
    let project = json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "1", "probe": "b", "old": null}}}});
    let mut held = Vec::new();
    for k in 2..=8usize {
        let env = Env::new(&format!("r50-running-empty-{k}"));
        config_writes(&env);
        let n = normal.clone();
        published_reads(
            &env,
            &move |i| {
                if i == k || i == k + 1 {
                    empty_answer()
                } else {
                    n.clone()
                }
            },
            12,
        );
        crate::round43_tests::running_experiment(&env);
        let applied = run_apply(&env, project.clone(), state()).await;
        let r = result(&applied, ADDRESS);
        if r.skipped
            .iter()
            .any(|s| s.reason.contains("the judgement's read"))
        {
            held.push(k);
            assert!(
                !env.writes().iter().any(|w| w.starts_with("PATCH")),
                "read {k}: held, yet sent: {:?}",
                env.writes()
            );
        }
    }
    assert!(
        !held.is_empty(),
        "the judgement's empty read was never held"
    );
}
