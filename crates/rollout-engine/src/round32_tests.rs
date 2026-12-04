//! Round 32: what the twenty-eighth reading found of a thumbnail's file record and of the records a
//! replacement leaves. Import never overwrites the file record of a bound label with a download when the
//! project names the file at another path, never gives a record's address to an item, and a record is not
//! removed while a label of the section is bound to its ID. Offline, over the helpers of the parent module.

use super::*;

const HERO: &str = "homepageThumbnails.hero";

fn route_image(env: &Env, asset: u64, bytes: &[u8]) {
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

async fn import_in(
    env: &Env,
    state: &State,
    project: &Value,
    overwrite_files: bool,
) -> ImportResult {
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
                overwrite_files,
            },
        },
        &sections,
    )
    .await
    .unwrap()
}

// ------------------------------------------------------------------ 1. import over a bound label's file

/// A thumbnail rollout uploaded: state has the hash of `art/hero.png` and the asset the poll gave, and the
/// project names `art/hero.png`, not the path import would download to.
fn uploaded_hero(env: &Env) -> State {
    env.file("art/hero.png", b"ORIGINAL-1920x1080-RGB-PNG");
    let mut state = State::new();
    bind(&mut state, env, HERO, "t-1", "9001", "art/hero.png");
    state
}

fn serve_hero(env: &Env) {
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    route_image(env, 9_001, b"REENCODED-1024x576-PALETTE-PNG");
}

#[tokio::test]
async fn import_leaves_the_file_record_of_a_bound_label_alone_when_the_project_names_another_path()
{
    let env = Env::new("r32-import-record");
    let mut state = uploaded_hero(&env);
    serve_hero(&env);
    let before = state.resource(HERO).unwrap().files["image"].clone();
    let imported = import_in(&env, &state, &hero_project(), false).await;
    assert!(imported.files.is_empty(), "{:?}", imported.files);
    assert!(
        !env.dir
            .join("assets/homepageThumbnails/hero/image.png")
            .exists(),
        "a download was written"
    );
    let line = imported
        .skipped
        .iter()
        .find(|s| s.address == HERO && s.property.as_deref() == Some("image"))
        .unwrap_or_else(|| panic!("no line for the image: {:?}", imported.skipped));
    assert!(line.reason.contains("art/hero.png"), "{}", line.reason);
    assert!(line.reason.contains("record"), "{}", line.reason);
    apply_to_state(&mut state, &imported);
    assert_eq!(state.resource(HERO).unwrap().files["image"], before);
    // The next plan has nothing to do.
    let later = Env::new("r32-import-record-plan");
    later.file("art/hero.png", b"ORIGINAL-1920x1080-RGB-PNG");
    serve_hero(&later);
    let planned = run_plan(&later, hero_project(), &state).await;
    assert!(!planned.has_changes(), "{:?}", planned.resources);
}

#[tokio::test]
async fn import_with_overwrite_files_writes_the_download_and_still_leaves_the_record_alone() {
    let env = Env::new("r32-import-overwrite");
    let mut state = uploaded_hero(&env);
    serve_hero(&env);
    let before = state.resource(HERO).unwrap().files["image"].clone();
    let imported = import_in(&env, &state, &hero_project(), true).await;
    assert!(imported.files.is_empty(), "{:?}", imported.files);
    assert_eq!(
        std::fs::read(env.dir.join("assets/homepageThumbnails/hero/image.png")).unwrap(),
        b"REENCODED-1024x576-PALETTE-PNG"
    );
    assert!(
        imported
            .skipped
            .iter()
            .any(|s| s.address == HERO && s.reason.contains("record")),
        "{:?}",
        imported.skipped
    );
    apply_to_state(&mut state, &imported);
    assert_eq!(state.resource(HERO).unwrap().files["image"], before);
}

#[tokio::test]
async fn import_still_records_the_download_of_a_label_with_no_file_record() {
    let env = Env::new("r32-import-no-record");
    env.file("art/hero.png", b"ORIGINAL-1920x1080-RGB-PNG");
    let mut state = State::new();
    state.bind(HERO, "t-1");
    serve_hero(&env);
    let imported = import_in(&env, &state, &hero_project(), false).await;
    assert_eq!(imported.files.len(), 1, "{:?}", imported.skipped);
    apply_to_state(&mut state, &imported);
    assert!(state.resource(HERO).unwrap().files.contains_key("image"));
}

// ------------------------------------------------------------------ 3. a record a label is bound to again

const DROPPED: &str = "homepageThumbnails.hero~dropped=t-new";

fn listed_both(env: &Env) {
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
}

#[tokio::test]
async fn a_dropped_record_is_held_while_a_label_is_bound_to_its_id() {
    let env = Env::new("r32-dropped-held");
    env.file("art/hero.png", b"HERO-PNG-2");
    let mut state = State::new();
    bind(&mut state, &env, HERO, "t-new", "9002", "art/hero.png");
    state.bind(DROPPED, "t-new");
    listed_both(&env);
    let planned = run_plan(&env, hero_project(), &state).await;
    let record = resource(&planned, DROPPED);
    assert_ne!(record.action, Action::Remove, "{:?}", record.notes);
    assert!(
        record.skipped.iter().any(|s| s.reason.contains(HERO)
            && s.reason
                .contains(&format!("rollout state unbind {DROPPED}"))),
        "{:?}",
        record.skipped
    );
    assert_eq!(planned.held_record_notes().len(), 1);
    assert_eq!(resource(&planned, HERO).id.as_deref(), Some("t-new"));
}

#[tokio::test]
async fn a_refused_record_is_held_while_a_label_is_bound_to_its_id() {
    let env = Env::new("r32-refused-held");
    env.file("art/hero.png", b"HERO-PNG-2");
    let mut state = State::new();
    bind(&mut state, &env, HERO, "t-old", "9000", "art/hero.png");
    state.bind("homepageThumbnails.hero~refused=t-new", "t-old");
    listed_both(&env);
    let planned = run_plan(&env, hero_project(), &state).await;
    let record = resource(&planned, "homepageThumbnails.hero~refused=t-new");
    assert_ne!(record.action, Action::Remove, "{:?}", record.notes);
    assert_eq!(planned.held_record_notes().len(), 1);
}

#[tokio::test]
async fn a_dropped_record_no_label_is_bound_to_is_still_removed_and_says_item() {
    let env = Env::new("r32-dropped-removed");
    env.file("art/hero.png", b"HERO-PNG");
    let mut state = State::new();
    bind(&mut state, &env, HERO, "t-old", "9000", "art/hero.png");
    state.bind(DROPPED, "t-new");
    listed_both(&env);
    let planned = run_plan(&env, hero_project(), &state).await;
    let record = resource(&planned, DROPPED);
    assert_eq!(record.action, Action::Remove);
    assert!(planned.held_record_notes().is_empty());
    let note = record
        .notes
        .iter()
        .find(|n| n.name == "(remove)")
        .map(|n| n.text.clone())
        .unwrap_or_default();
    assert!(note.contains("item that replaced"), "{note}");
    assert!(!note.contains("thumbnail"), "{note}");
}

// ------------------------------------------------------------------ 4. import and the records

#[tokio::test]
async fn import_skips_a_dropped_record_and_writes_it_nowhere() {
    let env = Env::new("r32-import-dropped");
    env.file("art/old.png", b"HERO-PNG");
    let mut state = State::new();
    bind(&mut state, &env, HERO, "t-old", "9000", "art/old.png");
    state.bind(DROPPED, "t-new");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Reviewing"),
        ]),
    );
    route_image(&env, 9_000, b"OLD-REENCODED");
    route_image(&env, 9_002, b"NEW-REENCODED");
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/old.png"}}});
    let imported = import_in(&env, &state, &project, false).await;
    let labels: Vec<String> = imported
        .sections
        .get("homepageThumbnails")
        .and_then(Value::as_object)
        .map(|labels| labels.keys().cloned().collect())
        .unwrap_or_default();
    assert!(
        labels.iter().all(|label| !label.contains('~')),
        "{labels:?}"
    );
    assert!(
        imported.bindings.iter().all(|b| !b.address.contains('~')),
        "{:?}",
        imported.bindings
    );
    assert!(
        imported
            .skipped
            .iter()
            .any(|s| s.address == DROPPED && !s.reason.is_empty()),
        "{:?}",
        imported.skipped
    );
    assert!(imported.files.iter().all(|f| f.address != DROPPED));
}
