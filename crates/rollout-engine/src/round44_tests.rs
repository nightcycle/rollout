//! Round 44: the config draft as Roblox has it (seen live on 2026-12-04, 15:42 to 15:45). With nothing pending the draft
//! does not exist (its read answers 404); a draft that exists holds the whole config; a publish after something else
//! already published the values is refused as an empty draft. Tests of the config kind's `blocked-by` and
//! `nothing-to-publish` through the engine, over the built-in definitions ("A write that is refused while another item
//! runs" and "A publish with nothing to publish" in `docs/13`).
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store.

use rbx_web::http::Method;
use serde_json::{Value, json};

use crate::apply::Outcome;
use crate::plan::Action;
use crate::round43_tests::{
    ADDRESS, CONFIG, Env, LIVE, both_bound, completing_project, completion_routes, patch_draft,
    planned, project, result, run_apply, run_plan, running_experiment, state, whole_draft,
};

/// What the live draft read answers with no draft (seen on 2026-12-04): 404 with a problem document.
fn not_found() -> Value {
    json!({
        "type": "https://tools.ietf.org/html/rfc9110#section-15.5.5",
        "title": "Not Found",
        "status": 404,
        "detail": "No draft exists for repository InExperienceConfig in universe 100. A draft is created by updating or overwriting the draft, or by restoring a revision, and is removed when it is published or deleted.",
        "traceId": "00-0123456789abcdef-01"
    })
}

fn no_draft(env: &Env) {
    env.route(Method::Get, &format!("{CONFIG}/draft"), 404, not_found());
}

fn published(entries: Value) -> Value {
    json!({"metadata": {"configVersion": 3}, "entries": entries, "conditionalRules": null})
}

/// The writes of a partial update: the PATCH answers `h2`, the publish is accepted.
fn writes_accepted(env: &Env) {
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
}

const ENTRIES: fn() -> Value = || json!({"rolloutTest": "1", "probe": "b", "old": "x"});

/// Routes for a partial update: the published config reads as `LIVE` until the PATCH and as the project's entries
/// after (`n` reads), and the draft reads as `before` for the two reads before the call, then as `after`.
fn partial_routes(env: &Env, drafts: (Option<Value>, Value), counts: (usize, usize)) {
    partial_routes_for(env, drafts, counts, ENTRIES());
}

/// As `partial_routes`, with the published config reading as `written` once the call is made.
fn partial_routes_for(
    env: &Env,
    (before, after): (Option<Value>, Value),
    (n, reads): (usize, usize),
    written: Value,
) {
    match before {
        Some(draft) => env.route_times(Method::Get, &format!("{CONFIG}/draft"), draft, reads),
        None => no_draft_before(env, reads),
    }
    env.route(Method::Get, &format!("{CONFIG}/draft"), 200, after);
    env.route_times(Method::Get, CONFIG, published(LIVE()), n);
    env.route(Method::Get, CONFIG, 200, published(written));
    writes_accepted(env);
    running_experiment(env);
}

fn no_draft_before(env: &Env, reads: usize) {
    // The reads before the call (with a plan of its own: the plan's, apply's own plan's and the call's) answer 404 answer 404.
    env.transport.route_json_times(
        Method::Get,
        &format!("{CONFIG}/draft"),
        404,
        not_found(),
        reads,
    );
}

#[tokio::test]
async fn a_404_draft_read_means_nothing_is_pending_and_the_partial_update_goes_without_a_hash() {
    let env = Env::new("r44-404");
    partial_routes(
        &env,
        (None, patch_draft("h2", &json!({"probe": "b"}))),
        (6, 3),
    );
    let one = run_plan(&env, project(ENTRIES()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
    assert_eq!(config.changes[0].to, json!({"probe": "b"}));
    let applied = run_apply(&env, project(ENTRIES()), state()).await;
    let two = result(&applied, ADDRESS);
    assert_eq!(two.outcome, Outcome::Updated, "{two:?}");
    assert!(two.skipped.is_empty(), "{:?}", two.skipped);
    assert_eq!(
        env.writes(),
        [
            "PATCH /repositories/InExperienceConfig/draft",
            "POST /repositories/InExperienceConfig/publish"
        ]
    );
    let body = env.body_of(Method::Patch, "InExperienceConfig/draft");
    assert!(body.get("draftHash").is_none(), "{body}");
    assert_eq!(body["entries"], json!({"probe": "b"}));
    assert_eq!(
        env.body_of(Method::Post, "publish")["draftHash"],
        json!("h2")
    );
}

#[tokio::test]
async fn a_draft_equal_to_the_published_config_lets_the_update_go_with_its_hash() {
    let env = Env::new("r44-equal");
    partial_routes(
        &env,
        (
            Some(whole_draft("h1", &LIVE())),
            whole_draft("h2", &ENTRIES()),
        ),
        (6, 3),
    );
    let one = run_plan(&env, project(ENTRIES()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
    let applied = run_apply(&env, project(ENTRIES()), state()).await;
    assert_eq!(result(&applied, ADDRESS).outcome, Outcome::Updated);
    assert_eq!(
        env.body_of(Method::Patch, "InExperienceConfig/draft")["draftHash"],
        json!("h1")
    );
}

#[tokio::test]
async fn a_draft_that_differs_from_the_published_config_holds_the_update_in_plan_and_apply() {
    for (name, draft) in [
        (
            "value",
            whole_draft(
                "h1",
                &json!({"rolloutTest": "1", "probe": "edited", "old": "x"}),
            ),
        ),
        (
            "extra",
            whole_draft(
                "h1",
                &json!({"rolloutTest": "1", "probe": "a", "old": "x", "new": 1}),
            ),
        ),
        (
            "missing",
            whole_draft("h1", &json!({"rolloutTest": "1", "probe": "a"})),
        ),
        ("patched-equal", patch_draft("h1", &json!({"probe": "a"}))),
        (
            "patched-all-equal",
            patch_draft(
                "h1",
                &json!({"rolloutTest": "1", "probe": "a", "old": null}),
            ),
        ),
    ] {
        let env = Env::new(&format!("r44-differs-{name}"));
        partial_routes(&env, (Some(draft), whole_draft("h2", &ENTRIES())), (6, 3));
        let one = run_plan(&env, project(ENTRIES()), &state()).await;
        let config = planned(&one, ADDRESS);
        assert_eq!(config.action, Action::None, "{name}: {config:?}");
        let reason = config.skipped[0].reason.clone();
        assert!(reason.contains("not published"), "{name}: {reason}");
        let applied = run_apply(&env, project(ENTRIES()), state()).await;
        assert!(env.writes().is_empty(), "{name}: {:?}", env.writes());
        assert_eq!(
            result(&applied, ADDRESS).skipped[0].reason,
            reason,
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_draft_that_changed_between_the_read_and_the_patch_is_not_published() {
    let env = Env::new("r44-changed");
    // Nothing pending when read; after the PATCH, the draft also holds someone's key.
    let after = patch_draft("h2", &json!({"probe": "b", "colleague": "edit"}));
    partial_routes(&env, (None, after), (4, 2));
    let applied = run_apply(&env, project(ENTRIES()), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Failed, "{one:?}");
    let message = one.error.clone().unwrap_or_default();
    for part in [
        "not rollout's as well as rollout's",
        "/entries",
        "Nothing was published",
        "Creator Hub",
    ] {
        assert!(message.contains(part), "{part}: {message}");
    }
    assert_eq!(
        env.writes(),
        ["PATCH /repositories/InExperienceConfig/draft"],
        "no publish"
    );
    assert!(!applied.report.succeeded());
}

#[tokio::test]
async fn a_draft_that_cannot_be_read_after_the_patch_is_not_published() {
    let env2 = Env::new("r44-unread-after");
    // Two reads before the call answer 404 (nothing pending); the read after it answers 500.
    no_draft_before(&env2, 2);
    env2.route(
        Method::Get,
        &format!("{CONFIG}/draft"),
        500,
        json!({"message": "down"}),
    );
    env2.route(Method::Get, CONFIG, 200, published(LIVE()));
    writes_accepted(&env2);
    running_experiment(&env2);
    let applied = run_apply(&env2, project(ENTRIES()), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Failed, "{one:?}");
    assert!(
        one.error
            .as_deref()
            .unwrap_or_default()
            .contains("nothing was published"),
        "{:?}",
        one.error
    );
    assert_eq!(
        env2.writes(),
        ["PATCH /repositories/InExperienceConfig/draft"]
    );
}

#[tokio::test]
async fn a_completion_then_a_config_already_at_the_winners_value_sends_no_config_call_and_does_not_fail()
 {
    let env = Env::new("r44-already");
    // The plan (mine, and apply's own) read "1"; the completion publishes "2"; the read just before the config's call
    // shows it.
    let before = json!({"rolloutTest": "1", "probe": "a", "old": "x"});
    let after = json!({"rolloutTest": "2", "probe": "a", "old": "x"});
    env.route_times(Method::Get, CONFIG, published(before.clone()), 2);
    env.route(Method::Get, CONFIG, 200, published(after));
    no_draft(&env);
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
    completion_routes(&env);
    let project = completing_project("2");
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    assert_eq!(planned(&one, ADDRESS).action, Action::Update);
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
    let config = result(&applied, ADDRESS);
    assert_eq!(config.outcome, Outcome::Unchanged, "{config:?}");
    assert!(
        config.error.is_none() && config.skipped.is_empty(),
        "{config:?}"
    );
    assert!(
        config
            .notes
            .iter()
            .any(|n| n.text.contains("already as the project asks")),
        "{:?}",
        config.notes
    );
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert!(writes[0].contains("exp-1:complete"), "{writes:?}");
}

const EMPTY_DRAFT: fn() -> Value = || json!({"validationErrors": [{"key": "", "code": "EmptyDraft", "message": "The draft contains no changes from the current published configuration and cannot be published."}]});

fn empty_draft_routes(env: &Env, reset_status: u16) {
    env.route(Method::Get, CONFIG, 200, published(LIVE()));
    no_draft(env);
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
        json!({}),
    );
    env.route(
        Method::Get,
        "/experimentation/universes/100/experiments?maxPageSize=100",
        200,
        json!({"experiments": [], "total": 0}),
    );
}

#[tokio::test]
async fn a_publish_refused_as_an_empty_draft_is_a_success_and_the_draft_is_reset() {
    let env = Env::new("r44-empty");
    empty_draft_routes(&env, 200);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let applied = run_apply(&env, project(entries), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    assert!(one.error.is_none(), "{one:?}");
    assert!(applied.report.succeeded());
    assert!(
        one.notes.iter().any(|n| n.text.contains("EmptyDraft")),
        "{:?}",
        one.notes
    );
    assert_eq!(
        env.writes(),
        [
            "PUT /repositories/InExperienceConfig/draft:overwrite",
            "POST /repositories/InExperienceConfig/publish",
            "DELETE /repositories/InExperienceConfig/draft"
        ]
    );
    assert!(
        applied.report.warnings.is_empty(),
        "{:?}",
        applied.report.warnings
    );
}

#[tokio::test]
async fn a_reset_that_fails_after_an_empty_draft_is_a_warning_and_not_a_failure() {
    let env = Env::new("r44-empty-reset-fails");
    empty_draft_routes(&env, 500);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let applied = run_apply(&env, project(entries), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    assert!(
        applied
            .report
            .warnings
            .iter()
            .any(|w| w.found.contains("DELETE") || w.found.contains("reset")),
        "{:?}",
        applied.report.warnings
    );
}

#[tokio::test]
async fn another_refusal_of_the_publish_is_still_a_failure() {
    let env = Env::new("r44-other-refusal");
    env.route(Method::Get, CONFIG, 200, published(LIVE()));
    no_draft(&env);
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
        json!({"validationErrors": [{"key": "", "code": "Other", "message": "no"}]}),
    );
    env.route(
        Method::Get,
        "/experimentation/universes/100/experiments?maxPageSize=100",
        200,
        json!({"experiments": [], "total": 0}),
    );
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let applied = run_apply(&env, project(entries), state()).await;
    assert_eq!(result(&applied, ADDRESS).outcome, Outcome::Failed);
    assert!(!env.writes().iter().any(|w| w.starts_with("DELETE")));
}

// ---- round 45: a draft made by a PATCH holds only the entries patched (seen live on 2026-12-04)

/// The project's entries with `old` taken away: `probe` changes, `old` goes.
const GONE: fn() -> Value = || json!({"rolloutTest": "1", "probe": "b"});

#[tokio::test]
async fn a_partial_update_with_no_draft_before_passes_its_check_with_a_draft_of_only_what_it_sent()
{
    let env = Env::new("r45-none-before");
    // The PATCH made the draft Roblox makes of it: only the entries sent, a removal with a null value, no rules.
    let after = patch_draft("h2", &json!({"probe": "b", "old": null}));
    partial_routes_for(&env, (None, after), (4, 2), GONE());
    let applied = run_apply(&env, project(GONE()), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
    assert_eq!(
        env.writes(),
        [
            "PATCH /repositories/InExperienceConfig/draft",
            "POST /repositories/InExperienceConfig/publish"
        ]
    );
    let body = env.body_of(Method::Patch, "InExperienceConfig/draft");
    assert!(body.get("draftHash").is_none(), "{body}");
    assert_eq!(body["entries"], json!({"probe": "b", "old": null}));
    assert_eq!(
        env.body_of(Method::Post, "publish")["draftHash"],
        json!("h2")
    );
}

#[tokio::test]
async fn a_partial_update_with_the_whole_published_config_as_the_draft_before_passes_its_check() {
    for (name, after) in [
        (
            "removed-absent",
            whole_draft("h2", &json!({"rolloutTest": "1", "probe": "b"})),
        ),
        (
            "removed-null",
            whole_draft(
                "h2",
                &json!({"rolloutTest": "1", "probe": "b", "old": null}),
            ),
        ),
    ] {
        let env = Env::new(&format!("r45-whole-before-{name}"));
        partial_routes_for(
            &env,
            (Some(whole_draft("h1", &LIVE())), after),
            (4, 2),
            GONE(),
        );
        let applied = run_apply(&env, project(GONE()), state()).await;
        let one = result(&applied, ADDRESS);
        assert_eq!(one.outcome, Outcome::Updated, "{name}: {one:?}");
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
    }
}

#[tokio::test]
async fn a_whole_draft_after_a_patch_with_no_draft_before_is_not_what_rollout_made_and_is_not_published()
 {
    let env = Env::new("r45-whole-after-none");
    // Roblox does not make the whole config of a PATCH with no draft before it: this is someone's draft.
    partial_routes(&env, (None, whole_draft("h2", &ENTRIES())), (4, 2));
    let applied = run_apply(&env, project(ENTRIES()), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Failed, "{one:?}");
    assert_eq!(
        env.writes(),
        ["PATCH /repositories/InExperienceConfig/draft"],
        "no publish"
    );
}

#[tokio::test]
async fn a_draft_that_gains_an_entry_between_the_read_and_the_patch_is_not_published() {
    for (name, before, after) in [
        (
            "none-before-extra",
            None,
            patch_draft("h2", &json!({"probe": "b", "colleague": "edit"})),
        ),
        ("none-before-rules", None, {
            let mut draft = patch_draft("h2", &json!({"probe": "b"}));
            draft["conditionalRules"] = json!({"rules": {"r": {}}, "rulesOrder": ["r"]});
            draft
        }),
        (
            "whole-before-extra",
            Some(whole_draft("h1", &LIVE())),
            whole_draft(
                "h2",
                &json!({"rolloutTest": "1", "probe": "b", "old": "x", "colleague": "edit"}),
            ),
        ),
        (
            "whole-before-edited",
            Some(whole_draft("h1", &LIVE())),
            whole_draft("h2", &json!({"rolloutTest": "5", "probe": "b", "old": "x"})),
        ),
    ] {
        let env = Env::new(&format!("r45-gains-{name}"));
        partial_routes(&env, (before, after), (4, 2));
        let applied = run_apply(&env, project(ENTRIES()), state()).await;
        let one = result(&applied, ADDRESS);
        assert_eq!(one.outcome, Outcome::Failed, "{name}: {one:?}");
        let message = one.error.clone().unwrap_or_default();
        assert!(
            message.contains("not rollout's as well as rollout's"),
            "{name}: {message}"
        );
        assert_eq!(
            env.writes(),
            ["PATCH /repositories/InExperienceConfig/draft"],
            "{name}: no publish"
        );
    }
}

#[tokio::test]
async fn a_patch_draft_with_only_some_entries_holds_the_update_even_when_they_equal_the_published_values()
 {
    let env = Env::new("r45-patch-draft-holds");
    partial_routes(
        &env,
        (
            Some(patch_draft("h1", &json!({"probe": "a"}))),
            patch_draft("h2", &json!({"probe": "b"})),
        ),
        (6, 3),
    );
    let one = run_plan(&env, project(ENTRIES()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    let reason = config.skipped[0].reason.clone();
    for part in ["not the whole published config", "PATCH", "overwrite"] {
        assert!(reason.contains(part), "{part}: {reason}");
    }
    run_apply(&env, project(ENTRIES()), state()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}
