//! Round 33: what the twenty-ninth reading found. Import holds its section while a replacement is
//! started, a record held until a person settles it is a `(held record)` note, a replacement of a kind
//! that waits for the list keeps its old item as a record when a later write fails or is blocked, and
//! import says what a file record holds. Offline, over the helpers of the parent module.

use super::*;

use std::collections::BTreeMap;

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

async fn import_in(env: &Env, state: &State, project: &Value) -> ImportResult {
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

/// State of a replacement an earlier run started and did not settle: `hero` is bound to `t-old`, and the
/// entry holds the file the create sent and the item it replaces.
fn started_replacement(env: &Env) -> State {
    env.file("art/hero.png", b"HERO-PNG-1");
    env.file("art/hero2.png", b"HERO-PNG-2");
    let mut state = State::new();
    bind(&mut state, env, HERO, "t-old", "9000", "art/hero.png");
    let mut files = BTreeMap::new();
    files.insert("image".to_owned(), env.hash("art/hero2.png"));
    state.add_pending_for(
        HERO,
        "2026-12-04T00:00:00Z",
        files,
        Some("t-old".to_owned()),
    );
    state
}

// ------------------------------------------------------------ 1. import during a started replacement

#[tokio::test]
async fn r1_import_binds_nothing_new_while_a_replacement_is_started() {
    let env = Env::new("r33-1");
    let state = started_replacement(&env);
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
    route_image(&env, 9_000, b"OLD-REENCODED");
    route_image(&env, 9_002, b"NEW-REENCODED");
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/hero2.png"}}});
    let imported = import_in(&env, &state, &project).await;
    let bound: Vec<(&str, &str)> = imported
        .bindings
        .iter()
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert!(
        bound.iter().all(|(_, id)| *id != "t-new"),
        "the new item was bound: {bound:?}"
    );
    let held = imported
        .skipped
        .iter()
        .find(|s| s.address == "homepageThumbnails" && s.property.is_none())
        .unwrap_or_else(|| panic!("no hold: {:?}", imported.skipped));
    assert!(held.reason.contains(HERO), "{}", held.reason);
    assert!(held.reason.contains("t-new"), "{}", held.reason);
    assert!(held.reason.contains("unsettled"), "{}", held.reason);
    // Nothing is written to rollout.yml for the item left out.
    assert!(
        imported.sections.get("homepageThumbnails").is_none_or(|s| s
            .as_object()
            .is_some_and(|labels| labels.keys().all(|l| l == "hero"))),
        "{:?}",
        imported.sections
    );
}

#[tokio::test]
async fn r1_the_warning_for_a_started_replacement_no_longer_says_the_old_item_is_unmanaged() {
    let env = Env::new("r33-1-words");
    let state = started_replacement(&env);
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    route_image(&env, 9_000, b"OLD-REENCODED");
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/hero2.png"}}});
    let imported = import_in(&env, &state, &project).await;
    let warning = imported
        .warnings
        .iter()
        .find(|w| w.context == HERO)
        .unwrap_or_else(|| panic!("no warning: {:?}", imported.warnings));
    assert!(
        !warning.found.contains("stays on Roblox, unmanaged"),
        "{}",
        warning.found
    );
    assert!(warning.found.contains("~old"), "{}", warning.found);
    assert!(warning.found.contains("--force"), "{}", warning.found);
}

#[tokio::test]
async fn r1_a_started_create_of_a_kind_with_no_project_made_id_holds_the_section_even_when_bound() {
    let env = Env::new("r33-1-bound");
    env.file("art/hero.png", b"HERO-PNG-1");
    let mut state = State::new();
    bind(&mut state, &env, HERO, "t-old", "9000", "art/hero.png");
    // A started create of a bound address with no `replaces`: still no way to tell the new item.
    state.add_pending(HERO, "2026-12-04T00:00:00Z");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
    route_image(&env, 9_000, b"OLD-REENCODED");
    route_image(&env, 9_002, b"NEW-REENCODED");
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/hero.png"}}});
    let imported = import_in(&env, &state, &project).await;
    assert!(
        imported.bindings.iter().all(|b| b.id != "t-new"),
        "{:?}",
        imported.bindings
    );
}

#[test]
fn r1_a_kind_whose_ids_the_project_makes_is_not_held_by_a_bound_create_without_replaces() {
    let pieces = definition("localizationEntry");
    let mut state = State::new();
    state.bind("localizationEntries.a", "x");
    state.add_pending("localizationEntries.a", "t");
    assert!(crate::import::unsettled_creates(&pieces, &state, "localizationEntries.").is_empty());
    // Unbound, it still holds, as before; and with `replaces` it holds whatever the kind is.
    state.add_pending("localizationEntries.b", "t");
    assert_eq!(
        crate::import::unsettled_creates(&pieces, &state, "localizationEntries."),
        ["localizationEntries.b"]
    );
    state.add_pending_for(
        "localizationEntries.a",
        "t",
        BTreeMap::new(),
        Some("x".to_owned()),
    );
    assert_eq!(
        crate::import::unsettled_creates(&pieces, &state, "localizationEntries.").len(),
        2
    );
}

// ------------------------------------------------------------ 3. a held record with no note

async fn rejected_replacement(env: &Env, project: &Value) -> Applied {
    env.file("art/hero.png", b"HERO-PNG-1");
    env.file("art/hero2.png", b"HERO-PNG-2");
    let mut state = State::new();
    bind(&mut state, env, HERO, "t-old", "9000", "art/hero.png");
    env.poll(vec![finished("op-2", "t-new", 9_002, "Rejected")]);
    env.route(Method::Post, UPLOAD, 200, started("hero2.png", "op-2"));
    env.list_then(
        page(vec![row("t-old", 9_000, "Approved")]),
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Rejected"),
        ]),
    );
    run_apply(env, project.clone(), state).await
}

#[tokio::test]
async fn r3_a_record_held_for_a_rejected_replacement_is_a_held_record_note() {
    let env = Env::new("r33-3");
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/hero2.png"}}});
    let applied = rejected_replacement(&env, &project).await;
    let later = Env::new("r33-3-later");
    later.file("art/hero2.png", b"HERO-PNG-2");
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Rejected"),
        ]),
    );
    let next = run_plan(&later, project, &applied.state).await;
    assert!(!next.has_changes());
    let notes = next.held_record_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("t-old"), "{notes:?}");
}

#[tokio::test]
async fn r3_a_record_held_because_the_list_no_longer_shows_the_new_item_is_a_held_record_note() {
    let env = Env::new("r33-3-gone");
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/hero2.png"}}});
    let applied = rejected_replacement(&env, &project).await;
    let gone = Env::new("r33-3-gone-later");
    gone.file("art/hero2.png", b"HERO-PNG-2");
    gone.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    let next = run_plan(&gone, project, &applied.state).await;
    assert_eq!(next.held_record_notes().len(), 1, "{:?}", next.resources);
}

#[tokio::test]
async fn r3_a_record_that_only_waits_for_review_has_no_note() {
    let env = Env::new("r33-3-review");
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/hero2.png"}}});
    let applied = rejected_replacement(&env, &project).await;
    let later = Env::new("r33-3-review-later");
    later.file("art/hero2.png", b"HERO-PNG-2");
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Reviewing"),
        ]),
    );
    let next = run_plan(&later, project, &applied.state).await;
    assert!(next.held_record_notes().is_empty(), "{:?}", next.resources);
}

// ------------------------------------------------ 4. replace-after-listed on a failed or blocked write

/// The built-in thumbnail with one more property, `caption`, that no create carries: an update writes it
/// after the item is made, so a replacement can fail (or be blocked) after the new item is recorded.
fn captioned(money: bool) -> Definition {
    let text = include_str!("../../../resources/homepage-thumbnail.yml");
    let update = "update:\n  main:\n    op: PATCH apis/game-passes/v1/universes/{universeId}/game-passes/{gamePassId}\n    params: { universeId: $experience.id, gamePassId: $id }\n    body: json\n\nproperties:\n  caption:\n    type: string\n    read: item:/caption\n    write: main:/caption\n";
    let caption = if money {
        format!("{update}    money: true\n")
    } else {
        update.to_owned()
    };
    let text = text.replacen("\nproperties:\n", &format!("\n{caption}"), 1);
    Definition::from_yaml_str(&text).unwrap()
}

async fn replace_with_caption(env: &Env, money: bool) -> Applied {
    env.file("art/hero.png", b"HERO-PNG-1");
    env.file("art/hero2.png", b"HERO-PNG-2");
    let mut state = State::new();
    bind(&mut state, env, HERO, "t-old", "9000", "art/hero.png");
    env.poll(vec![finished("op-2", "t-new", 9_002, "Approved")]);
    env.route(Method::Post, UPLOAD, 200, started("hero2.png", "op-2"));
    env.route(
        Method::Patch,
        "game-passes/v1/universes/100/game-passes/t-new",
        500,
        json!({"message": "no"}),
    );
    env.list_then(
        page(vec![row("t-old", 9_000, "Approved")]),
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
    let project =
        json!({"homepageThumbnails": {"hero": {"image": "art/hero2.png", "caption": "Hero"}}});
    let definitions = [captioned(money)];
    let sections = sections(project);
    let input = ApplyInput {
        definitions: &definitions,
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
            written_at: "2026-12-01T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let store = MemoryStore::new();
    let mut state = state;
    let mut version = None;
    let report = apply(&env.client, &input, &mut state, &mut version, &store)
        .await
        .unwrap();
    Applied { report, state }
}

fn kept_old_record(applied: &Applied) -> Option<(&String, &rollout_state::ResourceState)> {
    applied
        .state
        .resources
        .iter()
        .find(|(address, bound)| address.contains('~') && bound.id == "t-old")
}

#[tokio::test]
async fn r4_a_failed_write_after_the_new_item_is_made_keeps_the_old_item_as_a_record() {
    let env = Env::new("r33-4-failed");
    let applied = replace_with_caption(&env, false).await;
    let hero = result(&applied, HERO);
    assert!(hero.error.is_some(), "{:?}", hero.outcome);
    assert_eq!(applied.state.resource(HERO).unwrap().id, "t-new");
    let (address, record) = kept_old_record(&applied)
        .unwrap_or_else(|| panic!("no record: {:?}", applied.state.resources.keys()));
    assert!(record.files.contains_key("image"), "{record:?}");
    assert!(
        hero.error
            .as_deref()
            .unwrap_or_default()
            .contains(address.as_str()),
        "{:?}",
        hero.error
    );
    // The write was made, and Roblox refused it.
    assert!(
        env.writes().iter().any(|r| r.method == Method::Patch),
        "{:?} {:?} {:?}",
        hero.error,
        hero.skipped,
        env.writes()
            .iter()
            .map(|w| format!("{} {}", w.method, w.url))
            .collect::<Vec<_>>()
    );
    // The old item was not removed.
    assert!(
        env.writes().iter().all(|r| r.method != Method::Delete),
        "{:?}",
        env.writes()
    );
}

#[tokio::test]
async fn r4_a_blocked_write_after_the_new_item_is_made_keeps_the_old_item_as_a_record() {
    let env = Env::new("r33-4-blocked");
    let applied = replace_with_caption(&env, true).await;
    let hero = result(&applied, HERO);
    assert!(hero.error.is_some(), "{:?}", hero.outcome);
    assert_eq!(applied.state.resource(HERO).unwrap().id, "t-new");
    let (_, record) = kept_old_record(&applied)
        .unwrap_or_else(|| panic!("no record: {:?}", applied.state.resources.keys()));
    assert!(record.files.contains_key("image"), "{record:?}");
    assert!(env.writes().iter().all(|r| r.method != Method::Delete));
    // The write was not made: the caption is skipped, and no PATCH went out.
    assert!(!hero.skipped.is_empty(), "{hero:?}");
    assert!(
        env.writes().iter().all(|r| r.method != Method::Patch),
        "{:?}",
        env.writes()
    );
}

// ------------------------------------------------------------ 5. what the skip says of a record

#[tokio::test]
async fn r5_the_skip_for_a_recorded_file_says_what_the_record_holds() {
    let env = Env::new("r33-5");
    env.file("art/hero.png", b"ORIGINAL");
    let mut state = State::new();
    bind(&mut state, &env, HERO, "t-old", "9000", "art/hero.png");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    route_image(&env, 9_000, b"REENCODED");
    let project = json!({"homepageThumbnails": {"hero": {"image": "art/other.png"}}});
    let imported = import_in(&env, &state, &project).await;
    let line = imported
        .skipped
        .iter()
        .find(|s| s.address == HERO && s.property.as_deref() == Some("image"))
        .unwrap_or_else(|| panic!("no line: {:?}", imported.skipped));
    assert!(!line.reason.contains("records the file"), "{}", line.reason);
    assert!(line.reason.contains("hash"), "{}", line.reason);
    assert!(line.reason.contains("art/other.png"), "{}", line.reason);
}
