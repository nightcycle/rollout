//! Round 48: the guard every config write passes, just before it is sent ("A write that is refused while another item runs"
//! in `docs/13`). The paths before it already shape the body right; these tests hand it a wrong body through the test-only
//! seam (`apply::seam`), which changes the call just before the guard, and show that nothing is sent.

use rbx_web::http::Method;
use rollout_resources::WriteBody;
use serde_json::{Map, Value, json};

use crate::apply::{Outcome, seam};
use crate::blocked::{Guarded, Protection, guard_entries};
use crate::round43_tests::{
    ADDRESS, COMPLETED, EXPERIMENTS, Env, LIST, LIVE, both_bound, completing_project,
    experiment_read, project, result, row, run_apply, running_experiment, whole_draft,
};
use crate::round48_tests::{apply_completion_routes, config_writes, published};

/// Sets the tamper for a test, and takes it away when the test ends.
pub(crate) struct Tamper;

impl Tamper {
    pub(crate) fn set(target: &'static str, key: &'static str, value: Value) -> Self {
        seam::TAMPER.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |call| {
                if call.target != target {
                    return;
                }
                if let WriteBody::Json(body) = &mut call.body
                    && let Some(Value::Object(entries)) = body.pointer_mut("/entries")
                {
                    entries.insert(key.to_owned(), value.clone());
                }
            }));
        });
        Self
    }
}

impl Drop for Tamper {
    fn drop(&mut self) {
        seam::TAMPER.with(|slot| *slot.borrow_mut() = None);
    }
}

fn map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn protect(key: &str, shows: Option<Value>) -> Protection {
    Protection {
        key: key.to_owned(),
        why: "a test says so".to_owned(),
        shows: shows.map(|value| ("experiments.greeting".to_owned(), value)),
    }
}

// ---- the guard's judgement, on its own

#[test]
fn a_whole_body_must_hold_each_protected_key_as_roblox_has_it() {
    let fresh = map(json!({"a": "2", "b": "x"}));
    let guard =
        |sent: Value| guard_entries(&[protect("a", None)], &fresh, (Some(&sent), true), "Item");
    assert_eq!(guard(json!({"a": "2", "b": "y"})), Guarded::Clear);
    let Guarded::Breaks(message) = guard(json!({"a": "1", "b": "x"})) else {
        panic!("a changed key goes through");
    };
    assert!(
        message.contains("would have sent a")
            && message.contains("\"1\"")
            && message.contains("Roblox has \"2\"")
            && message.contains("nothing was sent"),
        "{message}"
    );
    // A whole call that lacks the key takes it away, and so does a `null`.
    assert!(matches!(guard(json!({"b": "x"})), Guarded::Breaks(_)));
    assert!(matches!(
        guard(json!({"a": null, "b": "x"})),
        Guarded::Breaks(_)
    ));
}

#[test]
fn a_key_roblox_lacks_may_be_absent_or_null_in_the_body() {
    let fresh = map(json!({"b": "x"}));
    let protected = [protect("a", None)];
    for sent in [json!({"b": "x"}), json!({"a": null, "b": "x"})] {
        assert_eq!(
            guard_entries(&protected, &fresh, (Some(&sent), true), "Item"),
            Guarded::Clear
        );
    }
    let sent = json!({"a": "1", "b": "x"});
    assert!(matches!(
        guard_entries(&protected, &fresh, (Some(&sent), true), "Item"),
        Guarded::Breaks(_)
    ));
}

#[test]
fn a_partial_body_that_does_not_name_a_protected_key_leaves_it_as_it_is() {
    let fresh = map(json!({"a": "2"}));
    let protected = [protect("a", None)];
    let sent = json!({"b": "x"});
    assert_eq!(
        guard_entries(&protected, &fresh, (Some(&sent), false), "Item"),
        Guarded::Clear
    );
    assert_eq!(
        guard_entries(&protected, &fresh, (None, false), "Item"),
        Guarded::Clear
    );
    let removal = json!({"a": null});
    assert!(matches!(
        guard_entries(&protected, &fresh, (Some(&removal), false), "Item"),
        Guarded::Breaks(_)
    ));
}

#[test]
fn a_completion_made_in_this_run_must_be_seen_before_anything_is_sent() {
    let protected = [protect("a", Some(json!("2")))];
    let sent = json!({"a": "1"});
    let Guarded::Held(reason) = guard_entries(
        &protected,
        &map(json!({"a": "1"})),
        (Some(&sent), true),
        "Item",
    ) else {
        panic!("held until the completion is seen");
    };
    assert!(
        reason.contains("not yet seen") && reason.contains("run again"),
        "{reason}"
    );
    // Seen, and the body carries Roblox's value: clear. Seen, and the body puts the old one back: it breaks.
    let seen = map(json!({"a": "2"}));
    let carries = json!({"a": "2"});
    assert_eq!(
        guard_entries(&protected, &seen, (Some(&carries), true), "Item"),
        Guarded::Clear
    );
    assert!(matches!(
        guard_entries(&protected, &seen, (Some(&sent), true), "Item"),
        Guarded::Breaks(_)
    ));
}

// ---- the guard in an apply: a wrong body is stopped

/// A running experiment uses `rolloutTest`; the partial call is handed that key with another value.
#[tokio::test]
async fn the_guard_stops_a_partial_call_that_carries_a_key_a_running_experiment_uses() {
    let env = Env::new("r48-guard-partial");
    env.config(whole_draft("h1", &LIVE()), LIVE());
    running_experiment(&env);
    let _tamper = Tamper::set("patch", "rolloutTest", json!("9"));
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let applied = run_apply(&env, project(entries), crate::round43_tests::state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Failed, "{one:?}");
    let message = one.error.as_deref().unwrap_or_default();
    assert!(
        message.contains("would have sent rolloutTest")
            && message.contains("\"9\"")
            && message.contains("nothing was sent")
            && message.contains("running experiment exp-1"),
        "{message}"
    );
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

/// A completed experiment's winner sits at `rolloutTest`; the whole call is handed the old value over it.
#[tokio::test]
async fn the_guard_stops_a_whole_call_that_puts_a_kept_winners_key_back() {
    let env = Env::new("r48-guard-kept");
    config_writes(&env);
    env.route(
        Method::Get,
        crate::round43_tests::CONFIG,
        200,
        published(json!({"rolloutTest": "2", "probe": "a"})),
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
    let _tamper = Tamper::set("overwrite", "rolloutTest", json!("1"));
    let mut project = completing_project("2");
    project["configs"]["InExperienceConfig"]["entries"] = json!({"rolloutTest": "2", "probe": "b"});
    project
        .as_object_mut()
        .map(|sections| sections.remove("experiments"));
    let applied = run_apply(&env, project, both_bound()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Failed, "{one:?}");
    let message = one.error.as_deref().unwrap_or_default();
    assert!(
        message.contains("would have sent rolloutTest")
            && message.contains("rolled out its winner")
            && message.contains("nothing was sent"),
        "{message}"
    );
    assert!(
        !env.writes().iter().any(|w| w.contains("draft")),
        "{:?}",
        env.writes()
    );
}

/// A completion made in this apply published "2"; the overwrite is handed "1" over it.
#[tokio::test]
async fn the_guard_stops_a_call_that_puts_back_what_a_completion_in_this_run_published() {
    let env = Env::new("r48-guard-completion");
    config_writes(&env);
    env.transport.route_json_times(
        Method::Get,
        crate::round43_tests::CONFIG,
        200,
        published(json!({"rolloutTest": "1", "probe": "a"})),
        1,
    );
    env.route(
        Method::Get,
        crate::round43_tests::CONFIG,
        200,
        published(json!({"rolloutTest": "2", "probe": "a"})),
    );
    apply_completion_routes(&env);
    let _tamper = Tamper::set("overwrite", "rolloutTest", json!("1"));
    let mut project = completing_project("2");
    project["configs"]["InExperienceConfig"] = json!({
        "conditionalRules": {"rules": {"r1": {"tokens": [{"operand": "x"}]}}, "rulesOrder": ["r1"]}
    });
    let applied = run_apply(&env, project, both_bound()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Failed, "{one:?}");
    let message = one.error.as_deref().unwrap_or_default();
    assert!(
        message.contains("would have sent rolloutTest")
            && message.contains("completion of experiments.greeting in this run published it")
            && message.contains("nothing was sent"),
        "{message}"
    );
    let writes = env.writes();
    assert!(writes[0].contains("exp-1:complete"), "{writes:?}");
    assert!(
        !writes.iter().any(|w| w.contains("draft")),
        "no write reached the config: {writes:?}"
    );
}

/// With nothing handed to it the guard finds nothing: the ordinary whole write goes.
#[tokio::test]
async fn the_guard_finds_nothing_in_a_run_that_shaped_the_body_right() {
    let env = Env::new("r48-guard-clear");
    env.config(whole_draft("h1", &LIVE()), LIVE());
    crate::round43_tests::no_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let applied = run_apply(&env, project(entries), crate::round43_tests::state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    assert_eq!(
        env.writes(),
        [
            "PUT /repositories/InExperienceConfig/draft:overwrite",
            "POST /repositories/InExperienceConfig/publish"
        ]
    );
}
