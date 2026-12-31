//! Round 53: the forty-third reading's findings. A config's 404 is believed only when the repository's revision list
//! agrees (`read.<source>.absent-only-if`, "An item that is never gone" in `docs/13`, which this replaces); a read with no
//! members where the plan read some is not "already as the project asks"; a whole call never takes a kept winner's key
//! away unless the project leaves the key out; empty experiment answers are confirmed like empty config reads; the
//! missing-key hold gives the way out that works.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection or sleep.

use std::time::Duration;

use rbx_web::http::{Body, Method};
use rollout_state::{MemoryStore, State};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, apply_plan};
use crate::plan::{Action, HELD_WRITE_NOTE, Plan};
use crate::round43_tests::{
    COMPLETED, CONFIG, EXPERIMENTS, Env, LIST, both_bound, completing_project, defs,
    experiment_read, no_experiment, planned, row, run_plan, sections, state,
};
use crate::round48_tests::config_writes;

const DS: &str = "/configs/universes/100/repositories/DataStoresConfig";
const IEC_ADDRESS: &str = "configs.InExperienceConfig";
const DS_ADDRESS: &str = "configs.DataStoresConfig";

fn full(entries: Value, rules: Value, order: Value) -> Value {
    json!({"metadata": {"configVersion": 30}, "entries": entries,
           "conditionalRules": {"rules": rules, "rulesOrder": order}})
}

fn empty_answer() -> Value {
    json!({"metadata": {"configVersion": 30}, "entries": {}, "conditionalRules": null})
}

fn not_found() -> Value {
    json!({"title": "Not Found", "status": 404, "detail": "has no published config"})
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

fn a_revision() -> Value {
    json!({"revisions": [{"repository": "x", "revisionId": "77", "version": 3, "time": "2026-12-04T10:00:00Z"}]})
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

/// The revision list of every repository answers `status` and `body`. It is routed before anything else, since the
/// published read's fragment is a part of this URL.
fn revisions(env: &Env, status: u16, body: Value) {
    env.route(Method::Get, "/revisions", status, body);
}

fn revisions_times(env: &Env, status: u16, body: Value, times: usize) {
    env.transport
        .route_json_times(Method::Get, "/revisions", status, body, times);
}

fn revision_reads(env: &Env) -> usize {
    env.gets("/revisions")
}

fn ds_writes(env: &Env) {
    env.route(Method::Get, &format!("{DS}/draft"), 404, not_found());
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

fn ds_state() -> State {
    let mut state = State::new();
    state.bind(DS_ADDRESS, "DataStoresConfig");
    state
}

fn ds_project() -> Value {
    json!({"configs": {"DataStoresConfig": {"entries": {"k": "b"}}}})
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

/// The CLI's flow: a plan, then `apply_plan` of that very plan, over one transport. The state the apply leaves is returned
/// so that a later run can start from it.
async fn plan_then_apply(env: &Env, project: Value, st: State) -> (Plan, ApplyReport, State) {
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

/// Route the published reads of `path` in order: read `i` (1-based) answers `answer(i)`, and read `total + 1` on.
fn answers_of(env: &Env, path: &str, answer: &dyn Fn(usize) -> (u16, Value), total: usize) {
    for i in 1..=total {
        let (status, body) = answer(i);
        env.transport
            .route_json_times(Method::Get, path, status, body, 1);
    }
    let (status, body) = answer(total + 1);
    env.route(Method::Get, path, status, body);
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 1 (F1, F3): a config's 404 is believed only when its revision list agrees.
// ---------------------------------------------------------------------------------------------------------------------

/// F1: a create whose publish failed (one 500) leaves the config bound and unpublished. The next run reads a true 404 and
/// a revision list that agrees (404, or 200 with no revision), and makes the create again: nothing holds it.
#[tokio::test]
async fn r53_f1_a_create_whose_publish_failed_is_made_again_on_the_next_run() {
    for (repo, list) in [
        ("DataStoresConfig", (404, not_found())),
        ("InExperienceConfig", (404, not_found())),
        ("DataStoresConfig", (200, json!({"revisions": []}))),
        ("InExperienceConfig", (200, json!({}))),
    ] {
        let path = format!("/configs/universes/100/repositories/{repo}");
        let address = format!("configs.{repo}");
        let env = Env::new(&format!("r53-f1-{repo}"));
        revisions(&env, list.0, list.1.clone());
        env.route(Method::Get, &format!("{path}/draft"), 404, not_found());
        env.route(
            Method::Put,
            &format!("{path}/draft:overwrite"),
            200,
            json!({"draftHash": "h3"}),
        );
        // The first publish meets a server error (a POST is not retried); any later one is accepted.
        env.transport.route_json_times(
            Method::Post,
            &format!("{path}/publish"),
            500,
            json!({"message": "internal error"}),
            1,
        );
        env.route(
            Method::Post,
            &format!("{path}/publish"),
            200,
            json!({"configVersion": 1}),
        );
        no_experiment(&env);
        env.route(Method::Get, &path, 404, not_found());
        let project = json!({"configs": {repo: {"entries": {"k": "b"}}}});
        let (_, first, bound) = plan_then_apply(&env, project.clone(), State::new()).await;
        assert!(
            bound.resource(&address).is_some(),
            "{repo}: bound after the overwrite"
        );
        assert!(!first.succeeded(), "{repo}: the publish failed");
        let (p2, second, _) = plan_then_apply(&env, project, bound).await;
        let plan = planned(&p2, &address);
        assert_eq!(plan.action, Action::Create, "{repo}: {:?}", plan.skipped);
        assert!(
            p2.held_record_notes().is_empty(),
            "{repo}: {:?}",
            p2.held_record_notes()
        );
        assert!(
            env.writes()
                .iter()
                .filter(|w| w.contains("/publish"))
                .count()
                >= 2,
            "{repo}: {:?}",
            env.writes()
        );
        assert!(second.succeeded(), "{repo}");
    }
}

/// A bound config whose published read answers 404 while its revision list shows a revision is held: the 404 is wrong.
#[tokio::test]
async fn r53_a_404_that_the_revision_list_contradicts_holds_a_bound_config() {
    for (path, st, project, address, repository) in [
        (DS, ds_state(), ds_project(), DS_ADDRESS, "DataStoresConfig"),
        (
            CONFIG,
            state(),
            json!({"configs": {"InExperienceConfig": {"entries": {"k": "b"}}}}),
            IEC_ADDRESS,
            "InExperienceConfig",
        ),
    ] {
        let env = Env::new("r53-bound-contradicted");
        revisions(&env, 200, a_revision());
        if repository == "DataStoresConfig" {
            ds_writes(&env);
        } else {
            config_writes(&env);
        }
        no_experiment(&env);
        env.route(Method::Get, path, 404, not_found());
        let (planned_run, report, _) = plan_then_apply(&env, project, st).await;
        let p = planned(&planned_run, address);
        assert_eq!(p.action, Action::None, "{repository}");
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

/// F3: a config the state does not bind, which exists. The plan's read and the create's read answer 404 and the revision
/// list shows a revision at both: the plan holds it, and nothing is sent.
#[tokio::test]
async fn r53_f3_two_404s_the_revision_list_contradicts_send_nothing_for_an_unbound_config() {
    let env = Env::new("r53-f3-plan");
    revisions(&env, 200, a_revision());
    ds_writes(&env);
    no_experiment(&env);
    answers_of(
        &env,
        DS,
        &|i| {
            if i <= 2 {
                (404, not_found())
            } else {
                (
                    200,
                    full(json!({"k": "a", "j": "c"}), real_rules(), json!(["r1"])),
                )
            }
        },
        20,
    );
    let (planned_run, report, _) = plan_then_apply(&env, ds_project(), State::new()).await;
    let p = planned(&planned_run, DS_ADDRESS);
    assert_eq!(p.action, Action::None);
    assert!(p.notes.iter().any(|n| n.name == HELD_WRITE_NOTE));
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(
        body_of(&env, Method::Put, "DataStoresConfig/draft:overwrite").is_none(),
        "{:?}",
        env.writes()
    );
    let _ = report;
}

/// F3, at the create's own read: the plan's read and its revision list agree (404, 404), the create's read answers 404 and
/// its revision list shows a revision. Nothing is sent; the item is held, and the run fails (exit 1).
#[tokio::test]
async fn r53_f3_a_create_whose_own_revision_list_shows_a_revision_is_held_with_exit_1() {
    for repository in ["DataStoresConfig", "InExperienceConfig"] {
        let path = format!("/configs/universes/100/repositories/{repository}");
        let address = format!("configs.{repository}");
        let env = Env::new("r53-f3-create");
        revisions_times(&env, 404, not_found(), 1);
        revisions(&env, 200, a_revision());
        if repository == "DataStoresConfig" {
            ds_writes(&env);
        } else {
            config_writes(&env);
        }
        no_experiment(&env);
        env.route(Method::Get, &path, 404, not_found());
        let project = json!({"configs": {repository: {"entries": {"k": "b"}}}});
        let (planned_run, report, _) = plan_then_apply(&env, project, State::new()).await;
        assert_eq!(
            planned(&planned_run, &address).action,
            Action::Create,
            "{repository}"
        );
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
            r.skipped.iter().any(|s| s
                .reason
                .contains(&format!("Roblox answered 404 for {address}, but its revision list shows a published revision"))),
            "{repository}: {:?}",
            r.skipped
        );
        assert!(!r.held.is_empty(), "{repository}");
        assert!(!report.succeeded(), "{repository}");
    }
}

/// A revision list that cannot be read (a server error) holds the item, at the plan and at the create's own read.
#[tokio::test]
async fn r53_a_revision_list_that_cannot_be_read_holds_the_item() {
    // At the plan.
    let env = Env::new("r53-unreadable-plan");
    revisions(&env, 500, json!({"message": "down"}));
    ds_writes(&env);
    no_experiment(&env);
    env.route(Method::Get, DS, 404, not_found());
    let (planned_run, report, _) = plan_then_apply(&env, ds_project(), State::new()).await;
    let p = planned(&planned_run, DS_ADDRESS);
    assert_eq!(p.action, Action::None);
    assert!(
        p.notes.iter().any(
            |n| n.name == HELD_WRITE_NOTE && n.text.contains("revision list could not be read")
        ),
        "{:?}",
        p.notes
    );
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let _ = report;
    // At the create's own read: the plan's revision list answered 404.
    let env = Env::new("r53-unreadable-create");
    revisions_times(&env, 404, not_found(), 1);
    revisions(&env, 500, json!({"message": "down"}));
    ds_writes(&env);
    no_experiment(&env);
    env.route(Method::Get, DS, 404, not_found());
    let (planned_run, report, _) = plan_then_apply(&env, ds_project(), State::new()).await;
    assert_eq!(planned(&planned_run, DS_ADDRESS).action, Action::Create);
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let r = report
        .resources
        .iter()
        .find(|r| r.address == DS_ADDRESS)
        .unwrap();
    assert!(!r.held.is_empty(), "{:?}", r.skipped);
    assert!(!report.succeeded());
}

/// A true new repository (404, and a revision list that says 404 or has no revision): a create, as before, unbound or bound.
#[tokio::test]
async fn r53_a_true_new_repository_is_created() {
    for (list, st) in [
        ((404, not_found()), State::new()),
        ((200, json!({"revisions": []})), State::new()),
        ((200, json!({})), State::new()),
        ((404, not_found()), ds_state()),
    ] {
        let env = Env::new("r53-new");
        revisions(&env, list.0, list.1.clone());
        ds_writes(&env);
        no_experiment(&env);
        env.route(Method::Get, DS, 404, not_found());
        let (planned_run, report, _) = plan_then_apply(&env, ds_project(), st).await;
        assert_eq!(planned(&planned_run, DS_ADDRESS).action, Action::Create);
        assert!(
            body_of(&env, Method::Put, "DataStoresConfig/draft:overwrite").is_some(),
            "{:?}",
            env.writes()
        );
        assert!(published_to(&env, "DataStoresConfig"));
        assert!(report.succeeded());
        // One revision call at the plan's read, one at the create's own read, none for the guard (it passes a 404).
        assert!(revision_reads(&env) >= 2, "{}", revision_reads(&env));
    }
}

/// The revision list is asked only when the published read answers 404.
#[tokio::test]
async fn r53_the_revision_list_is_not_asked_when_the_config_reads() {
    let env = Env::new("r53-not-asked");
    revisions(&env, 200, a_revision());
    ds_writes(&env);
    no_experiment(&env);
    env.route(
        Method::Get,
        DS,
        200,
        full(json!({"k": "a"}), real_rules(), json!(["r1"])),
    );
    let (_, report, _) = plan_then_apply(&env, ds_project(), ds_state()).await;
    assert_eq!(revision_reads(&env), 0);
    assert!(report.succeeded());
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 2 (F2): a read with no members where the plan read some is not "already as the project asks".
// ---------------------------------------------------------------------------------------------------------------------

/// The plan reads the entries (read 1); the "already" read and its confirmation (reads 2 and 3) both answer empty while
/// the project empties `entries`. Nothing is sent, and the item is held (exit 1) with the empty-read message.
#[tokio::test]
async fn r53_f2_two_empty_answers_at_the_already_read_hold_a_planned_change() {
    for (project, property) in [
        (
            json!({"configs": {"InExperienceConfig": {"entries": {}}}}),
            "entries",
        ),
        (
            json!({"configs": {"InExperienceConfig": {"conditionalRules": {"rules": {}, "rulesOrder": []}}}}),
            "conditionalRules.rules",
        ),
    ] {
        let env = Env::new("r53-f2");
        config_writes(&env);
        no_experiment(&env);
        revisions(&env, 404, not_found());
        answers_of(
            &env,
            CONFIG,
            &|i| {
                if i == 2 || i == 3 {
                    (200, empty_answer())
                } else {
                    (200, full(live_entries(), real_rules(), json!(["r1"])))
                }
            },
            20,
        );
        let (planned_run, report, _) = plan_then_apply(&env, project, state()).await;
        let p = planned(&planned_run, IEC_ADDRESS);
        assert!(
            p.changes.iter().any(|c| c.name == property),
            "{property}: {:?}",
            p.changes
        );
        assert!(env.writes().is_empty(), "{property}: {:?}", env.writes());
        let r = report
            .resources
            .iter()
            .find(|r| r.address == IEC_ADDRESS)
            .unwrap();
        assert!(r.written.is_empty(), "{property}");
        assert!(
            r.skipped
                .iter()
                .any(|s| s.reason.contains("read empty") && s.reason.contains("the plan read")),
            "{property}: {:?}",
            r.skipped
        );
        assert!(!r.held.is_empty(), "{property}");
        assert!(!report.succeeded(), "{property}");
    }
}

/// One empty answer at the "already" read is confirmed and the change is written (as before); and a config really emptied
/// on Roblox between the plan and the apply is held, and the next plan, which reads it empty too, has no change.
#[tokio::test]
async fn r53_f2_one_empty_answer_is_confirmed_and_a_really_emptied_config_is_planned_as_no_change()
{
    let env = Env::new("r53-f2-one");
    config_writes(&env);
    no_experiment(&env);
    revisions(&env, 404, not_found());
    answers_of(
        &env,
        CONFIG,
        &|i| {
            if i == 2 {
                (200, empty_answer())
            } else {
                (200, full(live_entries(), real_rules(), json!(["r1"])))
            }
        },
        20,
    );
    let project = json!({"configs": {"InExperienceConfig": {"entries": {}}}});
    let (_, report, _) = plan_then_apply(&env, project.clone(), state()).await;
    assert!(
        body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite").is_some(),
        "{:?}",
        env.writes()
    );
    assert!(report.succeeded());
    // Really emptied: every read answers empty. The plan has no change.
    let env = Env::new("r53-f2-emptied");
    config_writes(&env);
    no_experiment(&env);
    revisions(&env, 404, not_found());
    env.route(Method::Get, CONFIG, 200, empty_answer());
    let plan = run_plan(&env, project, &state()).await;
    assert!(planned(&plan, IEC_ADDRESS).changes.is_empty());
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 3 (L1): a whole call never takes a kept winner's key away unless the project leaves the key out.
// ---------------------------------------------------------------------------------------------------------------------

fn kept_project(config: Value) -> Value {
    let mut project = completing_project("1");
    project["configs"]["InExperienceConfig"] = config;
    project
}

/// Six confirmed empty answers (the plan's, the judgement's and the guard's reads, each twice) make the shaped body lack
/// the winner's key. Nothing is published without it.
#[tokio::test]
async fn r53_l1_six_empty_answers_do_not_take_a_kept_winners_key_away() {
    for (name, config) in [
        (
            "entries-only",
            json!({"entries": {"rolloutTest": "1", "probe": "b", "old": "x"}}),
        ),
        (
            "both",
            json!({"entries": {"rolloutTest": "1", "probe": "b", "old": "x"},
                   "conditionalRules": {"rules": real_rules(), "rulesOrder": ["r1"]}}),
        ),
        (
            "rules-only",
            json!({"conditionalRules": {"rules": {"r1": {"tokens": [{"operand": "y"}]}}, "rulesOrder": ["r1"]}}),
        ),
    ] {
        let env = Env::new("r53-l1");
        config_writes(&env);
        kept_winner_routes(&env);
        revisions(&env, 404, not_found());
        answers_of(
            &env,
            CONFIG,
            &|i| {
                if i <= 6 {
                    (200, empty_answer())
                } else {
                    (200, full(winner_entries(), real_rules(), json!(["r1"])))
                }
            },
            6,
        );
        let (_, report, _) = plan_then_apply(&env, kept_project(config), both_bound()).await;
        let put = body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite");
        let published = published_to(&env, "InExperienceConfig");
        assert!(
            !published
                || put.as_ref().and_then(|p| p.pointer("/entries/rolloutTest"))
                    == Some(&json!("2")),
            "{name}: published without the winner's key: {put:?}"
        );
        let _ = report;
    }
}

/// A whole call shaped by a fresh read that lacks the winner's key, where the project sets the key: held whole, nothing
/// published; a project that leaves the key out asks for it to go, and the call is made.
#[tokio::test]
async fn r53_l1_a_whole_call_is_held_unless_the_project_leaves_the_key_out() {
    // The key is gone on Roblox (every read lacks it), the project sets it: held, nothing is sent.
    let deleted = || {
        full(
            json!({"probe": "a", "old": "x"}),
            real_rules(),
            json!(["r1"]),
        )
    };
    let env = Env::new("r53-l1-set");
    config_writes(&env);
    kept_winner_routes(&env);
    revisions(&env, 404, not_found());
    env.route(Method::Get, CONFIG, 200, deleted());
    let project = kept_project(json!({"entries": {"rolloutTest": "1", "probe": "b", "old": "x"}}));
    let (_, report, _) = plan_then_apply(&env, project, both_bound()).await;
    assert!(
        body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite").is_none(),
        "{:?}",
        env.writes()
    );
    assert!(!published_to(&env, "InExperienceConfig"));
    let _ = report;
    // The project leaves the key out: it asks for the key to be gone, and the call is made without it.
    let env = Env::new("r53-l1-out");
    config_writes(&env);
    kept_winner_routes(&env);
    revisions(&env, 404, not_found());
    env.route(Method::Get, CONFIG, 200, deleted());
    let project = kept_project(json!({"entries": {"probe": "b", "old": "x"}}));
    let (_, report, _) = plan_then_apply(&env, project, both_bound()).await;
    let put = body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite")
        .unwrap_or_else(|| panic!("the call is made: {:?}", env.writes()));
    assert!(put.pointer("/entries/rolloutTest").is_none(), "{put}");
    assert_eq!(put.pointer("/entries/probe"), Some(&json!("b")), "{put}");
    assert!(report.succeeded());
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 4 (L2): an empty experiment answer is confirmed like an empty config read.
// ---------------------------------------------------------------------------------------------------------------------

/// Route the experiment list and read with the given answers by read number (1-based), normal otherwise.
fn experiment_answers(env: &Env, list_empty: &[usize], read_empty: &[usize]) {
    for i in 1..=12 {
        let body = if list_empty.contains(&i) {
            json!({"experiments": [], "total": 0})
        } else {
            json!({"experiments": [row("exp-1", COMPLETED)], "total": 1})
        };
        env.transport
            .route_json_times(Method::Get, LIST, 200, body, 1);
    }
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED)], "total": 1}),
    );
    let exp = format!("{EXPERIMENTS}/experiments/exp-1");
    for i in 1..=12 {
        let body = if read_empty.contains(&i) {
            json!({})
        } else {
            experiment_read("exp-1", COMPLETED, "rolloutTest")
        };
        env.transport
            .route_json_times(Method::Get, &exp, 200, body, 1);
    }
    env.route(
        Method::Get,
        &exp,
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
}

async fn kept_run(list_empty: &[usize], read_empty: &[usize]) -> (Option<Value>, bool, usize) {
    let env = Env::new("r53-l2");
    config_writes(&env);
    revisions(&env, 404, not_found());
    experiment_answers(&env, list_empty, read_empty);
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(winner_entries(), real_rules(), json!(["r1"])),
    );
    let project = kept_project(json!({"entries": {"rolloutTest": "1", "probe": "b", "old": "x"}}));
    let (_, report, _) = plan_then_apply(&env, project, both_bound()).await;
    let put = body_of(&env, Method::Put, "InExperienceConfig/draft:overwrite")
        .filter(|_| published_to(&env, "InExperienceConfig"));
    (put, report.succeeded(), ten_seconds(&env))
}

/// A list answering no experiment, once, at each survey (the plan's, the judgement's, the guard's), and an experiment read
/// with no variants, once, at each: each is confirmed ten seconds later, and the project's value never goes over the winner.
#[tokio::test]
async fn r53_l2_one_empty_experiment_answer_at_each_survey_does_not_roll_a_kept_winner_back() {
    for (name, list, read) in [
        ("list at the plan's survey", vec![1], vec![]),
        ("list at the judgement's survey", vec![2], vec![]),
        ("list at the guard's survey", vec![3], vec![]),
        ("list at every survey", vec![1, 3, 5], vec![]),
        ("read at the plan's survey", vec![], vec![1]),
        ("read at the judgement's survey", vec![], vec![2]),
        ("read at the guard's survey", vec![], vec![3]),
        ("read at every survey", vec![], vec![1, 3, 5]),
    ] {
        let (put, _, waits) = kept_run(&list, &read).await;
        if let Some(put) = &put {
            assert_eq!(
                put.pointer("/entries/rolloutTest"),
                Some(&json!("2")),
                "{name}: the winner's key went out as {put}"
            );
        }
        assert!(waits >= 1, "{name}: the empty answer was not confirmed");
    }
}

/// A project with no experiment in its state or on Roblox does not wait for an empty list: there is no winner to protect.
#[tokio::test]
async fn r53_l2_a_project_with_no_experiment_does_not_wait_for_an_empty_list() {
    let env = Env::new("r53-l2-none");
    config_writes(&env);
    no_experiment(&env);
    revisions(&env, 404, not_found());
    env.route(
        Method::Get,
        CONFIG,
        200,
        full(live_entries(), real_rules(), json!(["r1"])),
    );
    let project = json!({"configs": {"InExperienceConfig": {"entries": {"rolloutTest": "1", "probe": "b", "old": "x"}}}});
    let (_, report, _) = plan_then_apply(&env, project, state()).await;
    assert!(report.succeeded());
    assert_eq!(ten_seconds(&env), 0, "{:?}", env.clock.sleeps());
}

// ---------------------------------------------------------------------------------------------------------------------
// Decision 5 (L3): the missing-key hold says the way out that works.
// ---------------------------------------------------------------------------------------------------------------------

/// The key a kept winner was published at is gone from Roblox, and the project still sets it. The note says to leave the
/// key out of the project, and doing that (with the experiment in the project, or taken out too) leaves a plan with no note.
#[tokio::test]
async fn r53_l3_leaving_the_key_out_ends_the_missing_key_hold() {
    let deleted = || {
        full(
            json!({"probe": "a", "old": "x"}),
            real_rules(),
            json!(["r1"]),
        )
    };
    let entries_with = json!({"entries": {"rolloutTest": "2", "probe": "a", "old": "x"}});
    let entries_without = json!({"entries": {"probe": "a", "old": "x"}});
    let project = |config: &Value, with_experiment: bool| {
        if with_experiment {
            let mut p = completing_project("2");
            p["configs"]["InExperienceConfig"] = config.clone();
            p
        } else {
            json!({"configs": {"InExperienceConfig": config.clone()}})
        }
    };
    // The hold, and what its note says.
    let env = Env::new("r53-l3-hold");
    config_writes(&env);
    kept_winner_routes(&env);
    revisions(&env, 404, not_found());
    env.route(Method::Get, CONFIG, 200, deleted());
    let held = run_plan(&env, project(&entries_with, true), &both_bound()).await;
    let notes = held.held_record_notes();
    assert!(!notes.is_empty());
    assert!(
        notes
            .iter()
            .any(|n| n.contains("leave rolloutTest out of the project")),
        "{notes:?}"
    );
    assert!(
        !notes
            .iter()
            .any(|n| n.contains("first take the experiment out of the project")),
        "{notes:?}"
    );
    // Following the note ends it, with the experiment kept in the project and with it taken out too.
    for with_experiment in [true, false] {
        let env = Env::new("r53-l3-out");
        config_writes(&env);
        kept_winner_routes(&env);
        revisions(&env, 404, not_found());
        env.route(Method::Get, CONFIG, 200, deleted());
        let plan = run_plan(
            &env,
            project(&entries_without, with_experiment),
            &both_bound(),
        )
        .await;
        assert!(
            plan.held_record_notes().is_empty(),
            "experiment in the project {with_experiment}: {:?}",
            plan.held_record_notes()
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// `blocked::lost_winner_keys`, the guard's judgement of a whole call that would take a kept winner's key away.
// ---------------------------------------------------------------------------------------------------------------------

fn winner(key: &str) -> crate::blocked::Kept {
    crate::blocked::Kept {
        id: "exp-1".to_owned(),
        name: None,
        key: key.to_owned(),
        value: json!("2"),
    }
}

fn map(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

#[test]
fn a_key_the_read_lacks_and_the_body_leaves_out_is_lost_unless_the_project_leaves_it_out() {
    use crate::blocked::lost_winner_keys;
    let winners = [winner("rolloutTest")];
    let fresh = map(json!({"probe": "a"}));
    let body = json!({"probe": "b"});
    // The project sets the key, or sets no entries at all: it does not ask for the key to go.
    let asked = map(json!({"rolloutTest": "1", "probe": "b"}));
    assert_eq!(
        lost_winner_keys(&winners, &fresh, Some(&body), Some(&asked))
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        vec!["rolloutTest"]
    );
    assert_eq!(
        lost_winner_keys(&winners, &fresh, Some(&body), None).len(),
        1
    );
    assert_eq!(lost_winner_keys(&winners, &fresh, None, None).len(), 1);
    // The project leaves the key out, or names it null: it asks for the key to go.
    for asked in [
        map(json!({"probe": "b"})),
        map(json!({"rolloutTest": null, "probe": "b"})),
    ] {
        assert!(lost_winner_keys(&winners, &fresh, Some(&body), Some(&asked)).is_empty());
    }
    // Roblox has the key (the guard's protections take it), or the body sets it (the unseen check takes it).
    assert!(
        lost_winner_keys(
            &winners,
            &map(json!({"rolloutTest": "2"})),
            Some(&body),
            None
        )
        .is_empty()
    );
    assert!(
        lost_winner_keys(&winners, &fresh, Some(&json!({"rolloutTest": "1"})), None).is_empty()
    );
}

#[test]
fn two_winners_at_one_key_are_one_lost_key() {
    let winners = [winner("k"), winner("k")];
    let lost = crate::blocked::lost_winner_keys(&winners, &map(json!({})), Some(&json!({})), None);
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0].1.len(), 2);
}
