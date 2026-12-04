//! Round 29: what the twenty-fifth reading found in homepage-thumbnail uploads, outside the happy
//! path the sandbox ran: the file's identity from the poll, a replacement that waits for approval, a
//! removal whose answer has no flag, a re-import that finds the image on disk, and the warning for a
//! thumbnail the active configuration shows. Offline, over the helpers of the parent module.

use super::*;

/// A list row with the personalization status given.
fn row_in(id: &str, asset: u64, moderation: &str, config: &str) -> Value {
    let mut value = row(id, asset, moderation);
    value["personalizedConfigStatus"] = json!(config);
    value
}

/// A client of its own over the same directory: a later plan or apply, with routes of its own.
fn again(env: &Env) -> Env {
    let (client, transport, clock) = routed_client_with_clock();
    Env {
        client,
        transport,
        clock,
        dir: env.dir.clone(),
    }
}

fn leftover_of_hero(new: &str) -> String {
    format!("homepageThumbnails.hero~old={new}")
}

// ------------------------------------------------------------------ 1. identity from the poll

#[tokio::test]
async fn an_upload_is_recorded_from_the_poll_when_the_list_does_not_show_it_yet() {
    let env = Env::new("r29-lag");
    env.file("art/hero.png", b"HERO-PNG");
    env.poll(vec![finished("op-1", "t-1", 9_001, "Reviewing")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-1"));
    // The list lags: it never shows the new thumbnail while the apply runs.
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    let applied = run_apply(&env, hero_project(), State::new()).await;
    let bound = applied.state.resource("homepageThumbnails.hero").unwrap();
    assert_eq!(bound.id, "t-1");
    assert_eq!(
        bound.files["image"],
        FileBinding::new(&env.hash("art/hero.png"), "9001", false),
        "{:?}",
        result(&applied, "homepageThumbnails.hero")
    );
    // The next plan has nothing to do: no second upload of the same image.
    let later = again(&env);
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let next = run_plan(&later, hero_project(), &applied.state).await;
    assert!(!next.has_changes(), "{:?}", next.resources);
    assert!(
        resource(&next, "homepageThumbnails.hero")
            .skipped
            .is_empty(),
        "{:?}",
        next.resources
    );
}

#[tokio::test]
async fn a_replacement_the_list_does_not_show_leaves_state_the_next_plan_does_not_upload_again() {
    let env = Env::new("r29-replace-unlisted");
    let state = changed_hero(&env);
    env.poll(vec![finished("op-2", "t-new", 9_002, "Approved")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    // The list lags: it shows only the old thumbnail while the apply runs.
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    let applied = run_apply(&env, hero_project(), state).await;
    env.assert_writes(&[(Method::Post, UPLOAD)]);
    let bound = applied.state.resource("homepageThumbnails.hero").unwrap();
    assert_eq!(bound.id, "t-new");
    assert_eq!(
        bound.files["image"],
        FileBinding::new(&env.hash("art/hero.png"), "9002", false)
    );
    // The old thumbnail is remembered, to be removed once the new one is approved.
    assert_eq!(
        applied
            .state
            .resource(&leftover_of_hero("t-new"))
            .map(|b| b.id.as_str()),
        Some("t-old")
    );
    // The next plan does not upload again: the label has no change, and the old one goes.
    let later = again(&env);
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
    let next = run_plan(&later, hero_project(), &applied.state).await;
    let hero = resource(&next, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::None, "{hero:?}");
    assert!(hero.skipped.is_empty(), "{hero:?}");
    let old = resource(&next, &leftover_of_hero("t-new"));
    assert_eq!(old.action, Action::Remove, "{old:?}");
    assert_eq!(old.id.as_deref(), Some("t-old"));
}

// ------------------------------------------------------------------ 2. approval before removal

fn rejected_replacement(env: &Env) -> State {
    let state = changed_hero(env);
    env.poll(vec![finished("op-2", "t-new", 9_002, "Rejected")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    env.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    env.list_then(
        page(vec![row("t-old", 9_000, "Approved")]),
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Rejected"),
        ]),
    );
    state
}

#[tokio::test]
async fn a_replacement_the_poll_says_is_rejected_keeps_the_old_thumbnail_and_says_so() {
    let env = Env::new("r29-rejected");
    let state = rejected_replacement(&env);
    let applied = run_apply(&env, hero_project(), state).await;
    // Nothing is deleted: the experience keeps its one approved thumbnail.
    env.assert_writes(&[(Method::Post, UPLOAD)]);
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed);
    let error = hero.error.as_deref().unwrap();
    assert!(error.contains("Rejected"), "{error}");
    assert!(error.contains("t-old"), "{error}");
    assert!(error.contains("t-new"), "{error}");
    assert_eq!(
        applied
            .state
            .resource("homepageThumbnails.hero")
            .unwrap()
            .id,
        "t-new"
    );
    assert_eq!(
        applied
            .state
            .resource(&leftover_of_hero("t-new"))
            .map(|b| b.id.as_str()),
        Some("t-old")
    );
    // A later plan keeps it too, and says why.
    let env2 = again(&env);
    env2.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Rejected"),
        ]),
    );
    let next = run_plan(&env2, hero_project(), &applied.state).await;
    let old = resource(&next, &leftover_of_hero("t-new"));
    assert_eq!(old.action, Action::None, "{old:?}");
    let reason = &old.skipped[0].reason;
    assert!(reason.contains("Rejected"), "{reason}");
}

#[tokio::test]
async fn a_replacement_still_in_review_keeps_the_old_thumbnail_until_the_new_one_is_approved() {
    let env = Env::new("r29-reviewing");
    let state = changed_hero(&env);
    env.poll(vec![finished("op-2", "t-new", 9_002, "Reviewing")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    env.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    env.list_then(
        page(vec![row("t-old", 9_000, "Approved")]),
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Reviewing"),
        ]),
    );
    let applied = run_apply(&env, hero_project(), state).await;
    env.assert_writes(&[(Method::Post, UPLOAD)]);
    let hero = result(&applied, "homepageThumbnails.hero");
    // Waiting for a review is not a failure.
    assert_eq!(hero.outcome, Outcome::Replaced, "{:?}", hero.error);
    assert!(
        hero.notes.iter().any(|n| n.text.contains("t-old")),
        "{:?}",
        hero.notes
    );
    assert_eq!(
        applied
            .state
            .resource(&leftover_of_hero("t-new"))
            .map(|b| b.id.as_str()),
        Some("t-old")
    );

    // A plan while it is still reviewed holds the old one.
    let held = again(&env);
    held.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Reviewing"),
        ]),
    );
    let next = run_plan(&held, hero_project(), &applied.state).await;
    let old = resource(&next, &leftover_of_hero("t-new"));
    assert_eq!(old.action, Action::None, "{old:?}");
    assert!(old.skipped[0].reason.contains("Reviewing"), "{old:?}");

    // Once it is approved, the apply removes the old one and forgets the record.
    let later = again(&env);
    later.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
    let done = run_apply(&later, hero_project(), applied.state).await;
    later.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-old")]);
    assert_eq!(
        result(&done, &leftover_of_hero("t-new")).outcome,
        Outcome::Removed
    );
    assert!(done.state.resource(&leftover_of_hero("t-new")).is_none());
    assert_eq!(
        done.state.resource("homepageThumbnails.hero").unwrap().id,
        "t-new"
    );
}

// ------------------------------------------------------------------ 3. a removal with no flag

#[tokio::test]
async fn an_answer_with_no_flag_is_read_against_the_list_and_forgets_only_what_it_lacks() {
    for (name, answer) in [
        ("empty", json!({})),
        ("other", json!({"t-2": true})),
        ("text", json!({"t-1": "yes"})),
        ("list", json!(["t-1"])),
    ] {
        // The list still shows it: the removal is not made, and the label stays bound.
        let env = Env::new(&format!("r29-no-flag-shown-{name}"));
        env.route(
            Method::Get,
            THUMBS,
            200,
            page(vec![row("t-1", 9_001, "Approved")]),
        );
        env.route(Method::Delete, THUMBS, 200, answer.clone());
        let applied = run_apply(&env, json!({}), bound_one("t-1")).await;
        let hero = result(&applied, "homepageThumbnails.hero");
        assert_eq!(hero.outcome, Outcome::Failed, "{name}");
        assert!(
            hero.error.as_deref().unwrap_or_default().contains("t-1"),
            "{name}: {:?}",
            hero.error
        );
        assert!(
            applied.state.resource("homepageThumbnails.hero").is_some(),
            "{name}"
        );
        assert!(
            applied
                .report
                .warnings
                .iter()
                .any(|w| w.context == "homepageThumbnails.hero" && w.expected == "boolean"),
            "{name}: {:?}",
            applied.report.warnings
        );

        // The complete list lacks it: it is gone, and the label is forgotten.
        let env = Env::new(&format!("r29-no-flag-gone-{name}"));
        env.route(Method::Delete, THUMBS, 200, answer);
        env.route(Method::Get, THUMBS, 200, page(vec![]));
        let applied = run_apply(&env, json!({}), bound_one("t-1")).await;
        assert_eq!(
            result(&applied, "homepageThumbnails.hero").outcome,
            Outcome::Removed,
            "{name}"
        );
        assert!(applied.state.resource("homepageThumbnails.hero").is_none());
    }
}

#[tokio::test]
async fn an_empty_body_to_a_removal_is_warned_of_and_read_against_the_list() {
    let env = Env::new("r29-empty-body");
    env.transport
        .route_bytes(Method::Delete, THUMBS, 200, vec![], vec![]);
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let applied = run_apply(&env, json!({}), bound_one("t-1")).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed, "{hero:?}");
    assert!(applied.state.resource("homepageThumbnails.hero").is_some());
    assert!(
        applied.report.warnings.iter().any(|w| {
            w.context == "homepageThumbnails.hero"
                && w.expected == "boolean"
                && w.found.contains("no answer body")
        }),
        "{:?}",
        applied.report.warnings
    );
}

// ------------------------------------------------------------------ 4. re-import

fn route_one_thumbnail_with_image(env: &Env, bytes: &[u8]) {
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 1_001, "Approved")]),
    );
    env.route(
        Method::Get,
        "asset-delivery-api/v1/assetId/1001",
        200,
        json!({"location": format!("{CDN}-t-1")}),
    );
    env.transport.route_bytes(
        Method::Get,
        &format!("{CDN}-t-1"),
        200,
        vec![],
        bytes.to_vec(),
    );
}

#[tokio::test]
async fn a_re_import_that_finds_the_same_bytes_on_disk_records_the_file() {
    let env = Env::new("r29-reimport");
    route_one_thumbnail_with_image(&env, b"PNG-t-1");
    let first = run_import(&env, &State::new()).await;
    let project = Value::Object(first.sections.clone());
    // State is lost: import again into the same folder.
    let again = run_import(&env, &State::new()).await;
    assert_eq!(
        again.files.len(),
        1,
        "{:?} {:?}",
        again.files,
        again.skipped
    );
    assert_eq!(again.files[0].remote_id, "1001");
    let mut state = State::new();
    apply_to_state(&mut state, &again);
    let bound = state
        .resource("homepageThumbnails.homepageThumbnail")
        .unwrap();
    assert!(bound.files.contains_key("image"), "{:?}", bound.files);
    let next = run_plan(&env, project, &state).await;
    assert!(!next.has_changes(), "{:?}", next.resources);
}

#[tokio::test]
async fn a_re_import_that_finds_other_bytes_on_disk_records_nothing_and_says_so() {
    let env = Env::new("r29-reimport-differs");
    route_one_thumbnail_with_image(&env, b"PNG-t-1");
    env.file(
        "assets/homepageThumbnails/homepageThumbnail/image.png",
        b"MINE",
    );
    let again = run_import(&env, &State::new()).await;
    assert!(again.files.is_empty(), "{:?}", again.files);
    assert_eq!(again.skipped.len(), 1, "{:?}", again.skipped);
    let reason = &again.skipped[0].reason;
    assert!(reason.contains("already exists"), "{reason}");
    assert!(reason.contains("differ"), "{reason}");
    assert_eq!(
        std::fs::read(
            env.dir
                .join("assets/homepageThumbnails/homepageThumbnail/image.png")
        )
        .unwrap(),
        b"MINE"
    );
}

// ------------------------------------------------------------------ 5. the active configuration

#[tokio::test]
async fn a_removal_of_a_thumbnail_the_active_configuration_shows_warns_at_plan_and_apply() {
    let env = Env::new("r29-active");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row_in("t-1", 9_001, "Approved", "Active")]),
    );
    env.route(Method::Delete, THUMBS, 200, json!({"t-1": true}));
    let planned = run_plan(&env, json!({}), &bound_one("t-1")).await;
    let hero = resource(&planned, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::Remove);
    assert!(
        hero.notes
            .iter()
            .any(|n| n.text.contains("active personalization configuration")),
        "{:?}",
        hero.notes
    );
    let applied = run_apply(&env, json!({}), bound_one("t-1")).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Removed);
    assert!(
        hero.notes
            .iter()
            .any(|n| n.text.contains("active personalization configuration")),
        "{:?}",
        hero.notes
    );
}

#[tokio::test]
async fn a_removal_of_a_thumbnail_no_configuration_shows_says_nothing() {
    let env = Env::new("r29-inactive");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row_in("t-1", 9_001, "Approved", "Inactive")]),
    );
    env.route(Method::Delete, THUMBS, 200, json!({"t-1": true}));
    let planned = run_plan(&env, json!({}), &bound_one("t-1")).await;
    assert!(
        resource(&planned, "homepageThumbnails.hero")
            .notes
            .is_empty()
    );
    let applied = run_apply(&env, json!({}), bound_one("t-1")).await;
    assert!(result(&applied, "homepageThumbnails.hero").notes.is_empty());
}
