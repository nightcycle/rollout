//! Round 52: the forty-second reading's findings. A config read that answers with no entries and no rules is read once
//! more after a wait, at every read (`confirm-empty` on the published read, "A read that answers empty" in `docs/13`); a
//! kept winner's key missing from a fresh read is unjudged; a config that state binds is never created from a 404, and a
//! create is sent only after a read just before it answers 404 ("An item that is never gone").
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection or sleep.

use std::time::Duration;

use rbx_web::http::{Body, Method};
use rbx_web::lenient::Warnings;
use rollout_state::MemoryStore;
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, apply_plan};
use crate::plan::{Action, HELD_WRITE_NOTE, Plan};
use crate::reader::{ContextRead, ReadContext, read_sources_status};
use crate::round43_tests::{
    COMPLETED, CONFIG, EXPERIMENTS, Env, LIST, both_bound, completing_project, defs,
    experiment_read, no_experiment, planned, row, run_plan, sections, state,
};
use crate::round48_tests::config_writes;

const DS: &str = "/configs/universes/100/repositories/DataStoresConfig";
const IEC_ADDRESS: &str = "configs.InExperienceConfig";
const DS_ADDRESS: &str = "configs.DataStoresConfig";

fn full_at(version: Option<i64>, entries: Value, rules: Value, order: Value) -> Value {
    let mut body =
        json!({"entries": entries, "conditionalRules": {"rules": rules, "rulesOrder": order}});
    if let Some(version) = version {
        body["metadata"] = json!({"configVersion": version});
    }
    body
}

fn full(entries: Value, rules: Value, order: Value) -> Value {
    full_at(Some(30), entries, rules, order)
}

/// The answer seen once live on 2026-12-04 at 21:13:44, with the current version or with none.
fn empty_answer(versioned: bool) -> Value {
    if versioned {
        json!({"metadata": {"configVersion": 30}, "entries": {}, "conditionalRules": null})
    } else {
        json!({"entries": {}, "conditionalRules": null})
    }
}

fn real_rules() -> Value {
    json!({"r1": {"tokens": [{"operand": "x"}]}})
}

fn live_entries() -> Value {
    json!({"rolloutTest": "1", "probe": "a", "old": "x"})
}

fn winner_entries() -> Value {
    json!({"rolloutTest": "2", "probe": "a", "old": "x"})
}

/// Route the published reads of `path` in order: read `i` (1-based) answers `answer(i)`; after `total`, `answer(total+1)`.
fn reads_of(env: &Env, path: &str, answer: &dyn Fn(usize) -> Value, total: usize) {
    for i in 1..=total {
        env.transport
            .route_json_times(Method::Get, path, 200, answer(i), 1);
    }
    env.route(Method::Get, path, 200, answer(total + 1));
}

fn body_of(env: &Env, method: Method, fragment: &str) -> Option<Value> {
    env.requests()
        .into_iter()
        .find(|r| r.method == method && r.url.contains(fragment))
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

fn ten_seconds(env: &Env) -> usize {
    env.clock
        .sleeps()
        .iter()
        .filter(|d| **d == Duration::from_secs(10))
        .count()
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

fn not_found() -> Value {
    json!({"title": "Not Found", "status": 404, "detail": "has no published config"})
}

fn kept_winner_routes(env: &Env) {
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

/// The kept winner's project, managed for its entries only: `rolloutTest` is "1" for the project, "2" on Roblox (the
/// completion rolled the winner out), and `probe` changes.
fn kept_project() -> Value {
    let mut project = completing_project("1");
    project["configs"]["InExperienceConfig"] =
        json!({"entries": {"rolloutTest": "1", "probe": "b", "old": "x"}});
    project
}

/// The same, managed whole: the entries, the rules and their order.
fn kept_both_project() -> Value {
    let mut project = kept_project();
    project["configs"]["InExperienceConfig"]["conditionalRules"] =
        json!({"rules": real_rules(), "rulesOrder": ["r1"]});
    project
}

/// The CLI's flow: a plan, then `apply_plan` of that very plan, over one transport (the reads go on in order).
async fn plan_then_apply(
    env: &Env,
    project: Value,
    st: rollout_state::State,
) -> (Plan, ApplyReport) {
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
    (planned, report)
}

// ---- decision 1: a read that answers with no entries and no rules is read once more, at every read

/// One read of the config's published source, through the reader, for the built-in `config`.
async fn read_published(
    env: &Env,
    id: &str,
) -> (rollout_resources::Sources, Vec<(String, u16)>, ContextRead) {
    let definition = rollout_resources::builtin_definition("config")
        .unwrap()
        .unwrap();
    let context = ReadContext {
        experience_id: "100",
        parent_id: Some("100"),
    };
    let ctx = ContextRead::default();
    let mut warnings = Warnings::new();
    let (sources, statuses) = read_sources_status(
        &env.client,
        &definition,
        id,
        &context,
        &ctx,
        None,
        &["published".to_owned()],
        &mut warnings,
    )
    .await;
    (sources, statuses, ctx)
}

fn entries_of(sources: &rollout_resources::Sources) -> Option<Value> {
    sources
        .get("published")
        .and_then(|root| root.pointer("/entries"))
        .cloned()
}

#[tokio::test]
async fn r52_a_read_with_nothing_is_read_again_after_ten_seconds_and_the_later_read_is_used() {
    for versioned in [true, false] {
        let env = Env::new("r52-reader-later");
        env.transport
            .route_json_times(Method::Get, DS, 200, empty_answer(versioned), 1);
        env.route(
            Method::Get,
            DS,
            200,
            full_at(Some(30), json!({"k": "a"}), real_rules(), json!(["r1"])),
        );
        let (sources, _, _) = read_published(&env, "DataStoresConfig").await;
        assert_eq!(entries_of(&sources), Some(json!({"k": "a"})), "{versioned}");
        assert_eq!(env.gets(DS), 2, "{versioned}");
        assert_eq!(
            env.clock.sleeps(),
            vec![Duration::from_secs(10)],
            "{versioned}"
        );
    }
}

#[tokio::test]
async fn r52_a_read_with_a_member_is_not_delayed() {
    for answer in [
        full(json!({"k": "a"}), json!({}), json!([])),
        full(json!({}), real_rules(), json!(["r1"])),
        json!({"entries": {"k": "a"}}),
    ] {
        let env = Env::new("r52-reader-members");
        env.route(Method::Get, DS, 200, answer.clone());
        let (sources, _, _) = read_published(&env, "DataStoresConfig").await;
        assert!(sources.get("published").is_some(), "{answer}");
        assert_eq!(env.gets(DS), 1, "{answer}");
        assert!(env.clock.sleeps().is_empty(), "{answer}");
    }
}

#[tokio::test]
async fn r52_a_config_really_emptied_reads_empty_at_both_reads() {
    for answer in [
        empty_answer(true),
        empty_answer(false),
        json!({}),
        json!({"metadata": {"configVersion": 30}, "entries": null, "conditionalRules": null}),
    ] {
        let env = Env::new("r52-reader-empty-twice");
        env.route(Method::Get, DS, 200, answer.clone());
        let (sources, _, _) = read_published(&env, "DataStoresConfig").await;
        assert!(sources.failure("published").is_none(), "{answer}");
        assert_eq!(sources.get("published"), Some(&answer), "{answer}");
        assert_eq!(env.gets(DS), 2, "{answer}");
        assert_eq!(
            env.clock.sleeps(),
            vec![Duration::from_secs(10)],
            "{answer}"
        );
    }
}

#[tokio::test]
async fn r52_a_later_read_that_cannot_be_read_makes_the_read_unreadable() {
    // The later read answers 500; goes backwards; shows no version after the first showed one.
    let cases: [(&str, u16, Value); 3] = [
        ("server error", 500, json!({"message": "down"})),
        (
            "backwards",
            200,
            full_at(Some(29), json!({"k": "a"}), real_rules(), json!(["r1"])),
        ),
        (
            "no version",
            200,
            full_at(None, json!({"k": "a"}), real_rules(), json!(["r1"])),
        ),
    ];
    for (label, status, later) in cases {
        let env = Env::new("r52-reader-unreadable");
        env.transport
            .route_json_times(Method::Get, DS, 200, empty_answer(true), 1);
        env.route(Method::Get, DS, status, later);
        let (sources, _, _) = read_published(&env, "DataStoresConfig").await;
        assert!(sources.failure("published").is_some(), "{label}");
        assert!(sources.get("published").is_none(), "{label}");
    }
}

#[tokio::test]
async fn r52_a_404_and_the_draft_are_not_confirmed() {
    let env = Env::new("r52-reader-404");
    env.route(Method::Get, DS, 404, not_found());
    let (sources, statuses, _) = read_published(&env, "DataStoresConfig").await;
    assert!(sources.failure("published").is_some());
    assert_eq!(statuses, vec![("published".to_owned(), 404)]);
    // One read of the config, and (round 53) one of its revision list, which agrees (it answers 404 too).
    assert_eq!(env.gets("/revisions"), 1);
    assert_eq!(env.gets(DS) - env.gets("/revisions"), 1);
    assert!(env.clock.sleeps().is_empty());
}

/// F3: an answer with no version at the plan's read, empty, is not trusted: it is confirmed, and the later read is what the
/// plan is made from.
#[tokio::test]
async fn r52_f3_an_empty_answer_with_no_version_at_the_plan_is_confirmed() {
    let env = Env::new("r52-f3");
    no_experiment(&env);
    reads_of(
        &env,
        CONFIG,
        &|i| {
            if i == 1 {
                empty_answer(false)
            } else {
                full(live_entries(), real_rules(), json!(["r1"]))
            }
        },
        10,
    );
    let plan = run_plan(
        &env,
        json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "1", "probe": "b", "old": "x"}}}}),
        &state(),
    )
    .await;
    let p = planned(&plan, IEC_ADDRESS);
    let entries = p.changes.iter().find(|c| c.name == "entries").unwrap();
    assert_eq!(entries.from, Some(live_entries()), "{entries:?}");
    assert_eq!(ten_seconds(&env), 1, "{:?}", env.clock.sleeps());
}

/// F2: four empty answers in a row from the plan's read, with a kept winner. The plan's read is confirmed (reads 1 and 2
/// both empty: the plan reads an empty config), and the kept winner's key is missing from it, so the project's "1" is held
/// and not sent over the winner's "2". Whatever apply reads after, nothing puts "1" over "2".
#[tokio::test]
async fn r52_f2_four_empty_answers_from_the_plans_read_do_not_roll_a_kept_winner_back() {
    for versioned in [true, false] {
        let env = Env::new("r52-f2-four");
        config_writes(&env);
        kept_winner_routes(&env);
        reads_of(
            &env,
            CONFIG,
            &move |i| {
                if i <= 4 {
                    empty_answer(versioned)
                } else {
                    full(winner_entries(), real_rules(), json!(["r1"]))
                }
            },
            20,
        );
        let (planned, report) = plan_then_apply(&env, kept_both_project(), both_bound()).await;
        let p = crate::round43_tests::planned(&planned, IEC_ADDRESS);
        let put = body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite");
        if let Some(put) = &put {
            assert_ne!(
                put.pointer("/entries/rolloutTest"),
                Some(&json!("1")),
                "versioned {versioned}: the winner was rolled back: {put}"
            );
        }
        assert!(
            !(published_to(&env, "InExperienceConfig") && put.is_none() && report.succeeded()),
            "{versioned}"
        );
        // Something says the key is held, in the plan.
        assert!(
            p.skipped.iter().any(|s| s.reason.contains("rolloutTest")),
            "versioned {versioned}: {:?}",
            p.skipped
        );
    }
}

/// F2, not in a row: the reads 1, 2 and 4 empty (the plan's read and its confirmation, then the guard's, say): whatever
/// is sent, the winner stays.
#[tokio::test]
async fn r52_f2_three_empty_answers_plan_judgement_guard_do_not_roll_a_kept_winner_back() {
    let env = Env::new("r52-f2-124");
    config_writes(&env);
    kept_winner_routes(&env);
    reads_of(
        &env,
        CONFIG,
        &|i| {
            if [1, 2, 4].contains(&i) {
                empty_answer(true)
            } else {
                full(winner_entries(), real_rules(), json!(["r1"]))
            }
        },
        20,
    );
    let (_, report) = plan_then_apply(&env, kept_both_project(), both_bound()).await;
    if let Some(put) = body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite") {
        assert_ne!(
            put.pointer("/entries/rolloutTest"),
            Some(&json!("1")),
            "{put}"
        );
    }
    assert!(!report.succeeded() || !published_to(&env, "InExperienceConfig"));
}

/// F2 on the partial path: a completed experiment (state holds it) and another running on `otherKey`. Reads 1, 3 and 5
/// empty, as the reviewer had them: each is now followed by a read that answers whole, and the PATCH never carries "1".
#[tokio::test]
async fn r52_f2_partial_three_empty_answers_do_not_put_the_project_value_over_a_kept_winner() {
    let env = Env::new("r52-f2-partial");
    env.transport.route_json_times(
        Method::Get,
        &format!("{CONFIG}/draft"),
        404,
        json!({"title": "Not Found", "status": 404}),
        2,
    );
    env.route(
        Method::Get,
        &format!("{CONFIG}/draft"),
        200,
        crate::round43_tests::patch_draft(
            "h2",
            &json!({"rolloutTest": "1", "probe": "b", "old": "x"}),
        ),
    );
    config_writes(&env);
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED), row("exp-2", "EXPERIMENT_STATE_RUNNING")], "total": 2}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-2"),
        200,
        experiment_read("exp-2", "EXPERIMENT_STATE_RUNNING", "otherKey"),
    );
    let live = json!({"rolloutTest": "2", "otherKey": "a", "probe": "a", "old": "x"});
    reads_of(
        &env,
        CONFIG,
        &move |i| {
            if [1, 3, 5].contains(&i) {
                empty_answer(true)
            } else {
                full(live.clone(), json!({}), json!([]))
            }
        },
        20,
    );
    let mut project = completing_project("1");
    project["configs"]["InExperienceConfig"] =
        json!({"entries": {"rolloutTest": "1", "otherKey": "a", "probe": "b", "old": "x"}});
    let (_, report) = plan_then_apply(&env, project, both_bound()).await;
    if let Some(patch) = body_of(&env, Method::Patch, "InExperienceConfig/draft") {
        assert_ne!(
            patch.pointer("/entries/rolloutTest"),
            Some(&json!("1")),
            "{patch}"
        );
    }
    let _ = report;
}

/// F4: the project sets `entries: {}`, the rules carried. One empty answer at the read that asks whether the change is
/// already there: it is confirmed, the later read shows the config as it was, and the change goes.
#[tokio::test]
async fn r52_f4_one_empty_answer_at_the_already_read_does_not_drop_a_planned_change() {
    let env = Env::new("r52-f4");
    config_writes(&env);
    no_experiment(&env);
    reads_of(
        &env,
        CONFIG,
        &|i| {
            if i == 2 {
                empty_answer(true)
            } else {
                full(live_entries(), real_rules(), json!(["r1"]))
            }
        },
        20,
    );
    let (_, report) = plan_then_apply(
        &env,
        json!({"configs": {"InExperienceConfig": {"entries": {}}}}),
        state(),
    )
    .await;
    let put = body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite")
        .expect("the planned change is sent");
    assert_eq!(put.get("entries"), Some(&json!({})));
    assert_eq!(put.pointer("/conditionalRules/rules"), Some(&real_rules()));
    assert!(published_to(&env, "InExperienceConfig"));
    assert!(report.succeeded());
}

/// A config really emptied on Roblox (empty at both reads, every time) is read as empty: the plan sees entries to add, and
/// apply sends them, after the waits.
#[tokio::test]
async fn r52_a_config_really_emptied_on_roblox_is_read_as_empty_and_written() {
    let env = Env::new("r52-emptied");
    config_writes(&env);
    no_experiment(&env);
    env.route(Method::Get, CONFIG, 200, empty_answer(true));
    let (planned, report) = plan_then_apply(
        &env,
        json!({"configs": {"InExperienceConfig": {"entries": {"k": "v"}}}}),
        state(),
    )
    .await;
    let p = crate::round43_tests::planned(&planned, IEC_ADDRESS);
    let entries = p.changes.iter().find(|c| c.name == "entries").unwrap();
    assert_eq!(entries.to, json!({"k": "v"}));
    let put = body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite")
        .expect("the entries are written");
    assert_eq!(put.get("entries"), Some(&json!({"k": "v"})));
    assert!(published_to(&env, "InExperienceConfig"));
    assert!(report.succeeded());
    assert!(ten_seconds(&env) >= 2, "{:?}", env.clock.sleeps());
}

// ---- decision 2: a kept winner's key missing from a fresh read is unjudged

fn unseen_reason(reasons: &[String]) -> Option<&String> {
    reasons
        .iter()
        .find(|reason| reason.contains("rolloutTest") && reason.contains("exp-1"))
}

/// The plan: the config Roblox answers has other entries and rules but not the winner's key, and the project sets it.
#[tokio::test]
async fn r52_d2_the_plan_holds_a_kept_winners_key_that_the_read_lacks() {
    let env = Env::new("r52-d2-plan");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(
            json!({"probe": "a", "old": "x"}),
            real_rules(),
            json!(["r1"]),
        ),
    );
    let plan = run_plan(&env, kept_project(), &both_bound()).await;
    let p = planned(&plan, IEC_ADDRESS);
    let reasons: Vec<String> = p.skipped.iter().map(|s| s.reason.clone()).collect();
    let reason = unseen_reason(&reasons)
        .unwrap_or_else(|| panic!("no hold for the key: {reasons:?}; changes {:?}", p.changes));
    // Round 53: the way out that works is to leave the key out of the project.
    assert!(
        reason.contains("leave rolloutTest out of the project"),
        "{reason}"
    );
    assert!(
        !reason.contains("first take the experiment out of the project"),
        "{reason}"
    );
    assert!(
        p.notes
            .iter()
            .any(|n| n.name == HELD_WRITE_NOTE && n.text == *reason)
    );
    // The key is not in the call: the whole call keeps it as Roblox has it (absent).
    for change in &p.changes {
        if change.name == "entries" {
            assert!(change.to.get("rolloutTest").is_none(), "{change:?}");
        }
    }
}

/// Apply holds the same key, from its own read. Round 53: the whole call that would leave the key out is held with it, so
/// nothing is sent (round 52 sent the other entries without the key), and the item is not failed as "changed since the plan".
#[tokio::test]
async fn r52_d2_apply_holds_the_same_key_and_round_53_sends_nothing_without_it() {
    let env = Env::new("r52-d2-apply");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(
            json!({"probe": "a", "old": "x"}),
            real_rules(),
            json!(["r1"]),
        ),
    );
    let (planned, report) = plan_then_apply(&env, kept_project(), both_bound()).await;
    let p = crate::round43_tests::planned(&planned, IEC_ADDRESS);
    let r = report
        .resources
        .iter()
        .find(|r| r.address == IEC_ADDRESS)
        .unwrap();
    assert!(
        r.skipped
            .iter()
            .any(|s| s.reason.contains("rolloutTest") && s.reason.contains("exp-1")),
        "{:?}",
        r.skipped
    );
    assert!(
        body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite").is_none(),
        "{:?}",
        env.writes()
    );
    assert!(!published_to(&env, "InExperienceConfig"));
    // Plan and apply say the same, so the item is not failed as "changed since the plan".
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(p.skipped.iter().any(|s| s.reason.contains("rolloutTest")));
}

/// The project does not set the key: a key the read lacks is nothing to hold.
#[tokio::test]
async fn r52_d2_a_key_the_project_does_not_set_holds_nothing() {
    let env = Env::new("r52-d2-unset");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(
            json!({"probe": "a", "old": "x"}),
            real_rules(),
            json!(["r1"]),
        ),
    );
    let mut project = completing_project("1");
    project["configs"]["InExperienceConfig"] = json!({"entries": {"probe": "b", "old": "x"}});
    let plan = run_plan(&env, project, &both_bound()).await;
    let p = planned(&plan, IEC_ADDRESS);
    assert!(
        !p.skipped.iter().any(|s| s.reason.contains("rolloutTest")),
        "{:?}",
        p.skipped
    );
    assert!(p.changes.iter().any(|c| c.name == "entries"));
}

/// An empty config (empty at both reads) with a kept winner: the key is missing, and the project's "1" is held.
#[tokio::test]
async fn r52_d2_an_empty_config_does_not_free_the_kept_winners_key() {
    let env = Env::new("r52-d2-empty");
    config_writes(&env);
    kept_winner_routes(&env);
    env.route(Method::Get, CONFIG, 200, empty_answer(true));
    let (planned, report) = plan_then_apply(&env, kept_project(), both_bound()).await;
    let p = crate::round43_tests::planned(&planned, IEC_ADDRESS);
    assert!(
        p.skipped
            .iter()
            .any(|s| s.reason.contains("rolloutTest") && s.reason.contains("exp-1")),
        "{:?}",
        p.skipped
    );
    if let Some(put) = body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite") {
        assert!(put.pointer("/entries/rolloutTest").is_none(), "{put}");
    }
    let _ = report;
}

/// The guard's own read lacks the key: the judgement's read had it with the project's value, so the body carries the key,
/// and the guard holds the item (nothing is sent).
#[tokio::test]
async fn r52_d2_a_guard_read_that_lacks_the_winners_key_holds_the_item() {
    let env = Env::new("r52-d2-guard");
    config_writes(&env);
    kept_winner_routes(&env);
    // The project agrees with the winner ("2") and changes another entry.
    let mut project = completing_project("2");
    project["configs"]["InExperienceConfig"] =
        json!({"entries": {"rolloutTest": "2", "probe": "b", "old": "x"}});
    // Reads: the plan's (1), the judgement's (2), the already read (3) show the winner; the guard's (4 and on) lack it.
    reads_of(
        &env,
        CONFIG,
        &|i| {
            if i <= 3 {
                full(winner_entries(), real_rules(), json!(["r1"]))
            } else {
                full(
                    json!({"probe": "a", "old": "x"}),
                    real_rules(),
                    json!(["r1"]),
                )
            }
        },
        3,
    );
    let (_, report) = plan_then_apply(&env, project, both_bound()).await;
    assert!(
        body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite").is_none(),
        "{:?}",
        env.writes()
    );
    assert!(!published_to(&env, "InExperienceConfig"));
    let r = report
        .resources
        .iter()
        .find(|r| r.address == IEC_ADDRESS)
        .unwrap();
    assert!(
        r.skipped
            .iter()
            .any(|s| s.reason.contains("rolloutTest") && s.reason.contains("exp-1")),
        "{:?} {:?}",
        r.skipped,
        r.error
    );
}

// ---- decision 3: a config that state binds is never created from a 404

fn ds_entries_project() -> Value {
    json!({"configs": {"DataStoresConfig": {"entries": {"k": "b"}}}})
}

fn iec_rules_project() -> Value {
    json!({"configs": {"InExperienceConfig": {"conditionalRules": {
        "rules": {"r1": {"tokens": [{"operand": "y"}]}}, "rulesOrder": ["r1"]}}}})
}

/// F1: one 404 at the plan's read of a config the state binds whose revision list shows a revision (round 53 changed what
/// makes the 404 wrong). Nothing is offered: no create, no change; a note says so.
#[tokio::test]
async fn r52_f1_one_404_at_the_plans_read_of_a_bound_config_with_a_revision_offers_nothing() {
    for (path, st, project, address, repository) in [
        (
            DS,
            ds_state(),
            ds_entries_project(),
            DS_ADDRESS,
            "DataStoresConfig",
        ),
        (
            CONFIG,
            state(),
            iec_rules_project(),
            IEC_ADDRESS,
            "InExperienceConfig",
        ),
    ] {
        let env = Env::new("r52-f1-plan");
        env.route(
            Method::Get,
            "/revisions",
            200,
            json!({"revisions": [{"revisionId": "7", "version": 3}]}),
        );
        if repository == "DataStoresConfig" {
            ds_writes(&env);
        } else {
            config_writes(&env);
        }
        no_experiment(&env);
        env.transport
            .route_json_times(Method::Get, path, 404, not_found(), 1);
        env.route(
            Method::Get,
            path,
            200,
            full(json!({"k": "a", "j": "c"}), real_rules(), json!(["r1"])),
        );
        let (planned, report) = plan_then_apply(&env, project, st).await;
        let p = crate::round43_tests::planned(&planned, address);
        assert_eq!(p.action, Action::None, "{repository}");
        assert!(p.changes.is_empty(), "{repository}");
        let sentence = format!(
            "Roblox answered 404 for {address}, but its revision list shows a published revision; run again"
        );
        assert!(
            p.skipped.iter().any(|s| s.reason.contains(&sentence)),
            "{repository}: {:?}",
            p.skipped
        );
        assert!(
            p.notes
                .iter()
                .any(|n| n.name == HELD_WRITE_NOTE && n.text.contains(&sentence)),
            "{repository}: {:?}",
            p.notes
        );
        assert!(env.writes().is_empty(), "{repository}: {:?}", env.writes());
        let _ = report;
    }
}

/// F1: a create whose plan read answered 404 and whose own read just before the call answers 200 is held, in every
/// repository: nothing is sent, the item says Roblox has the config now, and the run fails.
#[tokio::test]
async fn r52_f1_a_create_whose_own_read_finds_the_config_is_held() {
    for (path, project, address, repository) in [
        (DS, ds_entries_project(), DS_ADDRESS, "DataStoresConfig"),
        (
            CONFIG,
            iec_rules_project(),
            IEC_ADDRESS,
            "InExperienceConfig",
        ),
    ] {
        let env = Env::new("r52-f1-create");
        if repository == "DataStoresConfig" {
            ds_writes(&env);
        } else {
            config_writes(&env);
        }
        no_experiment(&env);
        env.transport
            .route_json_times(Method::Get, path, 404, not_found(), 1);
        env.route(
            Method::Get,
            path,
            200,
            full(json!({"k": "a", "j": "c"}), real_rules(), json!(["r1"])),
        );
        let (planned, report) = plan_then_apply(&env, project, rollout_state::State::new()).await;
        let p = crate::round43_tests::planned(&planned, address);
        assert_eq!(p.action, Action::Create, "{repository}");
        assert!(
            body_of(&env, Method::Put, &format!("{repository}/draft:overwrite")).is_none(),
            "{repository}: {:?}",
            env.writes()
        );
        assert!(!published_to(&env, repository), "{repository}");
        let r = report
            .resources
            .iter()
            .find(|r| r.address == address)
            .unwrap();
        assert!(
            r.skipped
                .iter()
                .any(|s| s.reason.contains(&format!("Roblox has {address} now"))
                    && s.reason.contains("run rollout plan again")),
            "{repository}: {:?}",
            r.skipped
        );
        assert!(!r.held.is_empty(), "{repository}");
        assert!(!report.succeeded(), "{repository}");
    }
}

/// A create is sent when its own read just before the call also answers 404, in every repository.
#[tokio::test]
async fn r52_f1_a_create_whose_own_read_answers_404_too_is_sent() {
    for (path, project, address, repository) in [
        (DS, ds_entries_project(), DS_ADDRESS, "DataStoresConfig"),
        (
            CONFIG,
            iec_rules_project(),
            IEC_ADDRESS,
            "InExperienceConfig",
        ),
    ] {
        let env = Env::new("r52-f1-create-sent");
        if repository == "DataStoresConfig" {
            ds_writes(&env);
        } else {
            config_writes(&env);
        }
        no_experiment(&env);
        env.route(Method::Get, path, 404, not_found());
        let (planned, report) = plan_then_apply(&env, project, rollout_state::State::new()).await;
        let p = crate::round43_tests::planned(&planned, address);
        assert_eq!(p.action, Action::Create, "{repository}");
        assert!(
            body_of(&env, Method::Put, &format!("{repository}/draft:overwrite")).is_some(),
            "{repository}: {:?}",
            env.writes()
        );
        assert!(published_to(&env, repository), "{repository}");
        assert!(report.succeeded(), "{repository}");
    }
}

/// A create whose own read cannot be read (a server error) is held: rollout cannot tell whether Roblox has the config.
#[tokio::test]
async fn r52_f1_a_create_whose_own_read_fails_is_held() {
    let env = Env::new("r52-f1-create-500");
    // The revision list (round 53) agrees with the plan's 404.
    env.route(Method::Get, "/revisions", 404, not_found());
    ds_writes(&env);
    no_experiment(&env);
    env.transport
        .route_json_times(Method::Get, DS, 404, not_found(), 1);
    env.route(Method::Get, DS, 500, json!({"message": "down"}));
    let (_, report) =
        plan_then_apply(&env, ds_entries_project(), rollout_state::State::new()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let r = report
        .resources
        .iter()
        .find(|r| r.address == DS_ADDRESS)
        .unwrap();
    assert!(!r.held.is_empty(), "{:?}", r.skipped);
    assert!(!report.succeeded());
}

/// `InExperienceConfig`: the create's own read answers 404, the guard's read (the next one) answers 200: held too.
#[tokio::test]
async fn r52_f1_a_guard_read_that_finds_the_config_holds_the_create() {
    let env = Env::new("r52-f1-guard");
    config_writes(&env);
    no_experiment(&env);
    // The plan's read and the create's own read answer 404, the guard's read answers 200 with entries.
    env.transport
        .route_json_times(Method::Get, CONFIG, 404, not_found(), 2);
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(json!({"a": "1", "b": "2"}), real_rules(), json!(["r1"])),
    );
    let (_, report) = plan_then_apply(&env, iec_rules_project(), rollout_state::State::new()).await;
    assert!(
        body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite").is_none(),
        "{:?}",
        env.writes()
    );
    assert!(!report.succeeded());
}

// ---- decision 4: the refusal of a repository Roblox does not allow is told once

/// A project naming a repository Roblox refuses (`AntiCheatConfig`, HTTP 400 "not allowed") meets that 400 at the plan's
/// read: the item is skipped, and the warning that says so is given once, not once for each of its three properties.
#[tokio::test]
async fn r52_d4_a_refused_repository_is_told_once() {
    let env = Env::new("r52-d4");
    no_experiment(&env);
    env.route(
        Method::Get,
        "/configs/universes/100/repositories/AntiCheatConfig",
        400,
        json!({"title": "Bad Request", "status": 400, "detail": "Repository 'AntiCheatConfig' is not allowed. Allowed: InExperienceConfig, DataStoresConfig, RecommendationServicesConfig, ExtendedServicesConfig, LeaderboardsConfig, JourneysConfig"}),
    );
    let project = json!({"configs": {"AntiCheatConfig": {
        "entries": {"k": "b"},
        "conditionalRules": {"rules": {"r1": {"tokens": [{"operand": "y"}]}}, "rulesOrder": ["r1"]}
    }}});
    let plan = run_plan(&env, project, &rollout_state::State::new()).await;
    let p = planned(&plan, "configs.AntiCheatConfig");
    assert!(p.changes.is_empty(), "{:?}", p.changes);
    assert!(!p.skipped.is_empty());
    let refusals: Vec<String> = plan
        .warnings
        .iter()
        .filter(|w| w.found.contains("not allowed"))
        .map(|w| w.to_string())
        .collect();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
}
