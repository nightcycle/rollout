//! Round 30: what the twenty-sixth reading found in homepage-thumbnail uploads, mostly in the paths
//! that recover from a replacement that did not finish: an answer with the old ID, a record whose
//! label is gone, a record whose label names the old thumbnail again, a deletion that fails, a 404
//! to a deletion, the settling of an upload whose outcome is not known, the warning for a thumbnail the
//! active configuration shows, and a re-import that names thumbnails by what they hold. Offline, over
//! the helpers of the parent module.

use super::*;

use rollout_state::{RollbackOptions, StateStore};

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

const RECORD: &str = "homepageThumbnails.hero~old=t-new";

fn writes_of(env: &Env) -> Vec<String> {
    let mut seen: Vec<String> = env
        .writes()
        .iter()
        .map(|r| {
            format!(
                "{} {}",
                r.method,
                r.url.rsplit('/').next().unwrap_or_default()
            )
        })
        .collect();
    seen.sort();
    seen
}

fn has_warning_text(notes: &[crate::plan::Note]) -> bool {
    notes
        .iter()
        .any(|n| n.text.contains("active personalization configuration"))
}

// ------------------------------------------------------------------ 1. an answer with the old ID

#[tokio::test]
async fn a_replacement_answered_with_the_old_id_binds_it_keeps_the_file_record_and_records_nothing_to_remove()
 {
    let env = Env::new("r30-n8");
    let state = changed_hero(&env);
    env.poll(vec![finished("op-2", "t-old", 9_000, "Approved")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    let applied = run_apply(&env, hero_project(), state).await;
    env.assert_writes(&[(Method::Post, UPLOAD)]);
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_ne!(hero.outcome, Outcome::Failed, "{:?}", hero.error);
    assert!(
        hero.notes.iter().any(|n| n.text.contains("t-old")),
        "{:?}",
        hero.notes
    );
    let bound = applied.state.resource("homepageThumbnails.hero").unwrap();
    assert_eq!(bound.id, "t-old");
    assert_eq!(
        bound.files["image"],
        FileBinding::new(&env.hash("art/hero.png"), "9000", false)
    );
    // Nothing is recorded for removal: the thumbnail the label stands for is not an old one.
    assert!(
        applied.state.resources.keys().all(|a| !a.contains('~')),
        "{:?}",
        applied.state.resources.keys().collect::<Vec<_>>()
    );
    // The next plan has nothing to do, and deletes nothing.
    let later = again(&env);
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    let next = run_plan(&later, hero_project(), &applied.state).await;
    assert!(!next.has_changes(), "{:?}", next.resources);
    assert!(next.resources.iter().all(|r| r.action == Action::None));
}

// ------------------------------------------------------------------ 9. a record whose label names the old item

#[tokio::test]
async fn a_record_whose_label_is_bound_to_the_old_thumbnail_again_is_held_and_says_how_to_clear_it()
{
    let env = Env::new("r30-n7");
    env.file("art/old.png", b"HERO-PNG");
    let mut state = State::new();
    bind(
        &mut state,
        &env,
        "homepageThumbnails.hero",
        "t-old",
        "9000",
        "art/old.png",
    );
    state.bind(RECORD, "t-old");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Reviewing"),
        ]),
    );
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/old.png"}}});
    let next = run_plan(&env, project, &state).await;
    let record = resource(&next, RECORD);
    assert_eq!(record.action, Action::None, "{record:?}");
    let reason = &record.skipped[0].reason;
    assert!(reason.contains("homepageThumbnails.hero"), "{reason}");
    assert!(
        reason.contains(&format!("rollout state unbind {RECORD}")),
        "{reason}"
    );
    assert!(reason.contains("t-old"), "{reason}");
    assert!(!next.has_changes(), "{:?}", next.resources);
}

#[tokio::test]
async fn a_record_whose_item_another_label_binds_is_held_and_never_removed() {
    let env = Env::new("r30-other-label");
    env.file("art/hero.png", b"HERO-PNG-2");
    env.file("art/old.png", b"HERO-PNG");
    let mut state = State::new();
    bind(
        &mut state,
        &env,
        "homepageThumbnails.hero",
        "t-new",
        "9002",
        "art/hero.png",
    );
    bind(
        &mut state,
        &env,
        "homepageThumbnails.other",
        "t-old",
        "9000",
        "art/old.png",
    );
    state.bind(RECORD, "t-old");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
    let project = json!({"homepageThumbnails": {
        "hero": {"image": "art/hero.png"},
        "other": {"image": "art/old.png"},
    }});
    let next = run_plan(&env, project.clone(), &state).await;
    let record = resource(&next, RECORD);
    assert_eq!(record.action, Action::None, "{record:?}");
    assert!(
        record.skipped[0]
            .reason
            .contains("homepageThumbnails.other"),
        "{}",
        record.skipped[0].reason
    );
    let applied = run_apply(&env, project, state).await;
    env.assert_writes(&[]);
    assert_eq!(
        applied
            .state
            .resource("homepageThumbnails.other")
            .unwrap()
            .id,
        "t-old"
    );
}

// ------------------------------------------------------------------ 8. a record whose label is gone

#[tokio::test]
async fn a_record_whose_label_is_taken_out_of_the_project_removes_its_old_thumbnail_and_says_why() {
    let env = Env::new("r30-n1");
    env.file("art/hero.png", b"HERO-PNG-2");
    let mut state = State::new();
    bind(
        &mut state,
        &env,
        "homepageThumbnails.hero",
        "t-new",
        "9002",
        "art/hero.png",
    );
    state.bind(RECORD, "t-old");
    let rows = || {
        page(vec![
            row_in("t-old", 9_000, "Approved", "Inactive"),
            row_in("t-new", 9_002, "Reviewing", "Inactive"),
        ])
    };
    env.route(Method::Get, THUMBS, 200, rows());
    env.route(
        Method::Delete,
        "homepageThumbnailIds=t-new",
        200,
        json!({"t-new": true}),
    );
    env.route(
        Method::Delete,
        "homepageThumbnailIds=t-old",
        200,
        json!({"t-old": true}),
    );
    let planned = run_plan(&env, json!({}), &state).await;
    let hero = resource(&planned, "homepageThumbnails.hero");
    let record = resource(&planned, RECORD);
    assert_eq!(hero.action, Action::Remove);
    assert_eq!(record.action, Action::Remove, "{record:?}");
    assert_eq!(record.id.as_deref(), Some("t-old"));
    let said = record
        .notes
        .iter()
        .map(|n| n.text.clone())
        .collect::<String>();
    assert!(said.contains("homepageThumbnails.hero"), "{said}");
    assert!(said.contains("not in the project"), "{said}");
    let applied = run_apply(&env, json!({}), state).await;
    assert_eq!(
        writes_of(&env),
        [
            "DELETE thumbnails?homepageThumbnailIds=t-new",
            "DELETE thumbnails?homepageThumbnailIds=t-old"
        ]
    );
    assert!(applied.state.resources.is_empty(), "{:?}", applied.state);
}

#[tokio::test]
async fn a_record_left_by_a_label_that_is_gone_and_unbound_is_removed_by_the_next_plan() {
    // What the plan before this fix left: the label's new thumbnail removed, the record kept.
    let env = Env::new("r30-n1-left");
    let mut state = State::new();
    state.bind(RECORD, "t-old");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    env.route(
        Method::Delete,
        "homepageThumbnailIds=t-old",
        200,
        json!({"t-old": true}),
    );
    let next = run_plan(&env, json!({}), &state).await;
    let record = resource(&next, RECORD);
    assert_eq!(record.action, Action::Remove, "{record:?}");
    assert!(next.has_changes());
    let applied = run_apply(&env, json!({}), state).await;
    env.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-old")]);
    assert!(applied.state.resources.is_empty());
}

#[tokio::test]
async fn a_label_moved_with_state_mv_keeps_the_record_waiting_for_the_item_it_now_names() {
    let env = Env::new("r30-moved");
    env.file("art/hero.png", b"HERO-PNG-2");
    let mut state = State::new();
    // `rollout state mv homepageThumbnails.hero homepageThumbnails.banner`: the record keeps the old
    // label's address, and the project says `banner`.
    bind(
        &mut state,
        &env,
        "homepageThumbnails.banner",
        "t-new",
        "9002",
        "art/hero.png",
    );
    state.bind(RECORD, "t-old");
    let project = json!({"homepageThumbnails": {"banner": {"image": "art/hero.png"}}});
    let reviewing = again(&env);
    reviewing.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Reviewing"),
        ]),
    );
    let held = run_plan(&reviewing, project.clone(), &state).await;
    let record = resource(&held, RECORD);
    assert_eq!(record.action, Action::None, "{record:?}");
    assert!(
        record.skipped[0].reason.contains("Reviewing"),
        "{}",
        record.skipped[0].reason
    );
    let approved = again(&env);
    approved.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
    let next = run_plan(&approved, project, &state).await;
    assert_eq!(resource(&next, RECORD).action, Action::Remove);
}

// ------------------------------------------------------------------ 6. the warning for a replacement

fn active_replacement(env: &Env, config: &str) -> State {
    let state = changed_hero(env);
    env.poll(vec![finished("op-2", "t-new", 9_002, "Approved")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    env.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    env.list_then(
        page(vec![row_in("t-old", 9_000, "Approved", config)]),
        page(vec![
            row_in("t-old", 9_000, "Approved", config),
            row_in("t-new", 9_002, "Approved", "Inactive"),
        ]),
    );
    state
}

#[tokio::test]
async fn a_replacement_of_a_thumbnail_the_active_configuration_shows_warns_at_plan_and_apply() {
    let env = Env::new("r30-n2-plan");
    let state = active_replacement(&env, "Active");
    let planned = run_plan(&env, hero_project(), &state).await;
    let hero = resource(&planned, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::Replace);
    assert!(has_warning_text(&hero.notes), "{:?}", hero.notes);
    assert!(hero.notes.iter().any(|n| n.text.contains("t-old")));

    let later = Env::new("r30-n2-apply");
    let state = active_replacement(&later, "Active");
    let applied = run_apply(&later, hero_project(), state).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Replaced, "{:?}", hero.error);
    assert!(has_warning_text(&hero.notes), "{:?}", hero.notes);
}

#[tokio::test]
async fn a_replacement_of_a_thumbnail_no_configuration_shows_says_nothing() {
    let env = Env::new("r30-n2-inactive");
    let state = active_replacement(&env, "Inactive");
    let planned = run_plan(&env, hero_project(), &state).await;
    assert!(
        resource(&planned, "homepageThumbnails.hero")
            .notes
            .is_empty()
    );
    let later = Env::new("r30-n2-inactive-apply");
    let state = active_replacement(&later, "Inactive");
    let applied = run_apply(&later, hero_project(), state).await;
    assert!(result(&applied, "homepageThumbnails.hero").notes.is_empty());
}

// ------------------------------------------------------------------ 7. a deletion that fails

#[tokio::test]
async fn a_replacement_whose_old_deletion_fails_keeps_the_old_thumbnail_as_a_record() {
    for (name, status, answer) in [
        ("false", 200, json!({"t-old": false})),
        ("no-flag", 200, json!({})),
        ("server-error", 500, json!("oops")),
    ] {
        let env = Env::new(&format!("r30-n3-{name}"));
        let state = changed_hero(&env);
        env.poll(vec![finished("op-2", "t-new", 9_002, "Approved")]);
        env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
        env.route(Method::Delete, THUMBS, status, answer);
        env.list_then(
            page(vec![row("t-old", 9_000, "Approved")]),
            page(vec![
                row("t-old", 9_000, "Approved"),
                row("t-new", 9_002, "Approved"),
            ]),
        );
        let applied = run_apply(&env, hero_project(), state).await;
        let hero = result(&applied, "homepageThumbnails.hero");
        assert_eq!(hero.outcome, Outcome::Failed, "{name}");
        let error = hero.error.as_deref().unwrap_or_default();
        assert!(error.contains(RECORD), "{name}: {error}");
        assert_eq!(
            applied.state.resource(RECORD).map(|b| b.id.as_str()),
            Some("t-old"),
            "{name}"
        );
        assert_eq!(
            applied
                .state
                .resource("homepageThumbnails.hero")
                .unwrap()
                .id,
            "t-new"
        );
        // A later plan removes it, and the apply does.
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
        later.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
        let next = run_plan(&later, hero_project(), &applied.state).await;
        assert_eq!(resource(&next, RECORD).action, Action::Remove, "{name}");
        let done = run_apply(&later, hero_project(), applied.state).await;
        later.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-old")]);
        assert!(done.state.resource(RECORD).is_none(), "{name}");
    }
}

// ------------------------------------------------------------------ 10. a 404 to the deletion

#[tokio::test]
async fn a_404_to_the_deletion_is_read_against_the_list_before_the_label_is_forgotten() {
    // The list still shows it: not gone, and the label stays bound.
    let env = Env::new("r30-n6-shown");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    env.route(Method::Delete, THUMBS, 404, json!("not found"));
    let mut state = State::new();
    state.bind("homepageThumbnails.hero", "t-1");
    let applied = run_apply(&env, json!({}), state.clone()).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed, "{hero:?}");
    assert!(hero.error.as_deref().unwrap_or_default().contains("t-1"));
    assert!(applied.state.resource("homepageThumbnails.hero").is_some());

    // The complete list lacks it: gone, and forgotten.
    let env = Env::new("r30-n6-gone");
    env.route_times(
        Method::Get,
        THUMBS,
        page(vec![row("t-1", 9_001, "Approved")]),
        1,
    );
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    env.route(Method::Delete, THUMBS, 404, json!("not found"));
    let applied = run_apply(&env, json!({}), state).await;
    assert_eq!(
        result(&applied, "homepageThumbnails.hero").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("homepageThumbnails.hero").is_none());
}

// ------------------------------------------------------------------ 5. settling a started upload

fn options() -> RollbackOptions<'static> {
    RollbackOptions {
        lock_owner: "alice",
        now: 2_000,
        lock_seconds: 300,
        written_by: "rollout test",
        written_at: "2026-12-04T12:00:00Z",
    }
}

async fn stored(state: &State) -> MemoryStore {
    let store = MemoryStore::new();
    store.write(state, None).await.unwrap();
    store
}

#[tokio::test]
async fn settling_a_started_replacement_with_state_bind_does_not_upload_again_and_keeps_the_old_one()
 {
    let env = Env::new("r30-n4");
    let state = changed_hero(&env);
    env.poll(vec![waiting()]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    let applied = run_apply(&env, hero_project(), state).await;
    assert_eq!(
        result(&applied, "homepageThumbnails.hero").outcome,
        Outcome::Failed
    );
    assert!(applied.state.is_pending("homepageThumbnails.hero"));

    // The thumbnail turned up, and the plan says what to do.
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
    let held = run_plan(&later, hero_project(), &applied.state).await;
    let reason = &resource(&held, "homepageThumbnails.hero").skipped[0].reason;
    assert!(reason.contains("--force"), "{reason}");
    assert!(!reason.contains("unmanaged"), "{reason}");
    assert!(reason.contains("t-old"), "{reason}");

    // Done as it says.
    let store = stored(&applied.state).await;
    let bound =
        rollout_state::rebind_binding(&store, "homepageThumbnails.hero", "t-new", &options())
            .await
            .unwrap();
    assert_eq!(bound.kept_old.as_deref(), Some(RECORD));
    let settled = bound.state;
    assert_eq!(
        settled.resource(RECORD).map(|b| b.id.as_str()),
        Some("t-old")
    );
    let next = run_plan(&later, hero_project(), &settled).await;
    let hero = resource(&next, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::None, "{hero:?}");
    assert!(hero.skipped.is_empty(), "{hero:?}");
    // The old thumbnail goes, as for any replacement that finished.
    assert_eq!(resource(&next, RECORD).action, Action::Remove);
    later.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    let done = run_apply(&later, hero_project(), settled).await;
    later.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-old")]);
    assert!(done.state.resource(RECORD).is_none());
    assert_eq!(
        done.state.resource("homepageThumbnails.hero").unwrap().id,
        "t-new"
    );
}

#[tokio::test]
async fn settling_a_first_upload_whose_answer_was_lost_with_state_bind_does_not_upload_again() {
    let env = Env::new("r30-n4b");
    env.file("art/hero.png", b"HERO-PNG");
    env.route(Method::Post, UPLOAD, 502, json!("bad gateway"));
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    let applied = run_apply(&env, hero_project(), State::new()).await;
    assert!(applied.state.is_pending("homepageThumbnails.hero"));
    let store = stored(&applied.state).await;
    let bound = rollout_state::bind_binding(&store, "homepageThumbnails.hero", "t-1", &options())
        .await
        .unwrap();
    assert_eq!(bound.kept_old, None);
    let later = again(&env);
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let next = run_plan(&later, hero_project(), &bound.state).await;
    let hero = resource(&next, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::None, "{hero:?}");
    assert!(!next.has_changes(), "{:?}", next.resources);
}

#[tokio::test]
async fn a_bound_thumbnail_the_file_of_which_changed_is_still_replaced_after_a_settled_upload() {
    // The carried record is for the file that was sent: a file edited afterwards is a change.
    let env = Env::new("r30-n4c");
    env.file("art/hero.png", b"HERO-PNG");
    env.route(Method::Post, UPLOAD, 502, json!("bad gateway"));
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    let applied = run_apply(&env, hero_project(), State::new()).await;
    let store = stored(&applied.state).await;
    let bound = rollout_state::bind_binding(&store, "homepageThumbnails.hero", "t-1", &options())
        .await
        .unwrap();
    env.file("art/hero.png", b"HERO-PNG-EDITED");
    let later = again(&env);
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let next = run_plan(&later, hero_project(), &bound.state).await;
    assert_eq!(
        resource(&next, "homepageThumbnails.hero").action,
        Action::Replace
    );
}

// ------------------------------------------------------------------ 3, 4. re-import by what a thumbnail holds

fn route_thumbnail_image(env: &Env, asset: u64, bytes: &[u8]) {
    env.route(
        Method::Get,
        &format!("asset-delivery-api/v1/assetId/{asset}"),
        200,
        json!({"location": format!("{CDN}-{asset}")}),
    );
    env.transport.route_bytes(
        Method::Get,
        &format!("{CDN}-{asset}"),
        200,
        vec![],
        bytes.to_vec(),
    );
}

async fn run_import_in(env: &Env, state: &State, project: &Value) -> ImportResult {
    let definitions = kinds();
    let sections = sections(project.clone());
    crate::import::import_in_project(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state,
            options: ImportOptions {
                download_files: true,
                overwrite_files: false,
            },
        },
        &sections,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn a_re_import_with_the_list_in_another_order_binds_each_thumbnail_to_the_label_of_its_image()
{
    let env = Env::new("r30-n10");
    route_thumbnail_image(&env, 1_001, b"PNG-A");
    route_thumbnail_image(&env, 1_002, b"PNG-B");
    env.route_times(
        Method::Get,
        THUMBS,
        page(vec![
            row("t-a", 1_001, "Approved"),
            row("t-b", 1_002, "Approved"),
        ]),
        1,
    );
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-b", 1_002, "Approved"),
            row("t-a", 1_001, "Approved"),
        ]),
    );
    let first = run_import(&env, &State::new()).await;
    let project = json!({"homepageThumbnails": first.sections["homepageThumbnails"].clone()});
    let again_import = run_import_in(&env, &State::new(), &project).await;
    let bound: Vec<(String, String)> = again_import
        .bindings
        .iter()
        .map(|b| (b.address.clone(), b.id.clone()))
        .collect();
    assert!(
        bound.contains(&(
            "homepageThumbnails.homepageThumbnail".to_owned(),
            "t-a".to_owned()
        )),
        "{bound:?}"
    );
    assert!(
        bound.contains(&(
            "homepageThumbnails.homepageThumbnail2".to_owned(),
            "t-b".to_owned()
        )),
        "{bound:?}"
    );
    // Each image is downloaded once an import: two for the first, two for the second.
    assert_eq!(env.count(Method::Get, &format!("{CDN}-1001")), 2);
    assert_eq!(env.count(Method::Get, &format!("{CDN}-1002")), 2);
    let mut state = State::new();
    apply_to_state(&mut state, &again_import);
    let next = run_plan(&env, project, &state).await;
    assert!(!next.has_changes(), "{:?}", next.resources);
}

#[tokio::test]
async fn a_re_import_binds_a_thumbnail_to_the_renamed_label_whose_file_holds_its_image() {
    let env = Env::new("r30-n5");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 1_001, "Approved")]),
    );
    route_thumbnail_image(&env, 1_001, b"PNG-t-1");
    env.file("art/hero.png", b"PNG-t-1");
    let project = hero_project();
    let imported = run_import_in(&env, &State::new(), &project).await;
    assert_eq!(imported.bindings.len(), 1, "{:?}", imported.bindings);
    assert_eq!(imported.bindings[0].address, "homepageThumbnails.hero");
    assert_eq!(imported.bindings[0].id, "t-1");
    // The project's own file is the record, and no second copy is written.
    assert_eq!(imported.files.len(), 1, "{:?}", imported.skipped);
    assert_eq!(imported.files[0].path, "art/hero.png");
    assert_eq!(imported.files[0].remote_id, "1001");
    assert!(!env.dir.join("assets").exists());
    assert!(
        imported
            .sections
            .get("homepageThumbnails")
            .and_then(|s| s.get("homepageThumbnail"))
            .is_none(),
        "{:?}",
        imported.sections
    );
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let next = run_plan(&env, project, &state).await;
    assert!(!next.has_changes(), "{:?}", next.resources);
}

#[tokio::test]
async fn a_thumbnail_no_label_holds_the_image_of_is_named_by_the_old_rule() {
    let env = Env::new("r30-fallback");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 1_001, "Approved")]),
    );
    route_thumbnail_image(&env, 1_001, b"PNG-t-1");
    env.file("art/hero.png", b"SOMETHING ELSE");
    let imported = run_import_in(&env, &State::new(), &hero_project()).await;
    assert_eq!(imported.bindings.len(), 1);
    assert_eq!(
        imported.bindings[0].address,
        "homepageThumbnails.homepageThumbnail"
    );
    assert_eq!(imported.files.len(), 1);
    assert_eq!(env.count(Method::Get, &format!("{CDN}-1001")), 1);
}

#[tokio::test]
async fn the_skip_for_a_thumbnail_record_says_approval_where_a_table_says_the_table() {
    let env = Env::new("r30-skip");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 1_001, "Approved")]),
    );
    route_thumbnail_image(&env, 1_001, b"PNG");
    let mut state = State::new();
    state.bind(RECORD, "t-old");
    let imported = run_import(&env, &state).await;
    let skip = imported
        .skipped
        .iter()
        .find(|s| s.address == RECORD)
        .unwrap();
    assert!(skip.reason.contains("approved"), "{}", skip.reason);
    assert!(!skip.reason.contains("table"), "{}", skip.reason);
}

#[tokio::test]
async fn the_advice_for_an_unsettled_replacement_that_keeps_its_old_item_says_it_is_recorded() {
    let env = Env::new("r30-unsettled-advice");
    env.file("art/old.png", b"HERO-PNG");
    let mut state = State::new();
    bind(
        &mut state,
        &env,
        "homepageThumbnails.hero",
        "t-old",
        "9000",
        "art/old.png",
    );
    state.add_pending_for(
        "homepageThumbnails.hero",
        "2026-12-04T10:00:00Z",
        std::collections::BTreeMap::new(),
        Some("t-old".to_owned()),
    );
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    // The file is unchanged, so the plan replaces nothing and the entry is not held on a resource.
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/old.png"}}});
    let next = run_plan(&env, project, &state).await;
    let reason = &next.unsettled[0].reason;
    assert!(
        reason.contains("homepageThumbnails.hero~old=<id>"),
        "{reason}"
    );
    assert!(!reason.contains("unmanaged"), "{reason}");
}
