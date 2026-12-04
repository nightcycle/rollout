//! Round 31: what the twenty-seventh reading found in homepage-thumbnail uploads. Roblox re-encodes an
//! uploaded image, so no recovery can rely on matching bytes: a thumbnail is adopted by saying so
//! (`rollout state bind --file-is-current`), a record whose label is bound to nothing is held, the
//! ways out of a held record neither upload an image again nor delete a thumbnail that is meant to be
//! kept, and a file record whose identity was not read is read by the first apply. Offline, over the
//! helpers of the parent module.

use super::*;

use rollout_state::{RollbackOptions, StateStore, UNREAD_FILE_IDENTITY};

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

const HERO: &str = "homepageThumbnails.hero";
const RECORD: &str = "homepageThumbnails.hero~old=t-new";

/// A replacement that kept its old thumbnail: the new one is in review. Returns the state after the
/// apply. The project's `art/hero.png` is the new image; `art/old.png` has what the old one was made from.
async fn replacement_in_review(env: &Env) -> State {
    let state = changed_hero(env);
    env.poll(vec![finished("op-2", "t-new", 9_002, "Reviewing")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    env.list_then(
        page(vec![row("t-old", 9_000, "Approved")]),
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Reviewing"),
        ]),
    );
    let applied = run_apply(env, hero_project(), state).await;
    env.assert_writes(&[(Method::Post, UPLOAD)]);
    assert_eq!(
        result(&applied, HERO).outcome,
        Outcome::Replaced,
        "{:?}",
        result(&applied, HERO)
    );
    assert_eq!(
        applied.state.resource(RECORD).map(|b| b.id.as_str()),
        Some("t-old")
    );
    applied.state
}

fn both_listed(env: &Env, new_status: &str) {
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, new_status),
        ]),
    );
}

// ------------------------------------------------------------------ 3. the old file record is kept

#[tokio::test]
async fn a_replacement_kept_in_review_keeps_the_old_thumbnails_file_record_with_its_record() {
    let env = Env::new("r31-keeps-files");
    let state = replacement_in_review(&env).await;
    let record = state.resource(RECORD).unwrap();
    let kept = record.files.get("image").unwrap();
    assert_eq!(kept.sha256, env.hash("art/old.png"));
    assert_eq!(kept.remote_id, "9000");
    // The label has the new image's record, as before.
    let hero = state.resource(HERO).unwrap();
    assert_eq!(hero.files["image"].sha256, env.hash("art/hero.png"));
    assert_eq!(hero.files["image"].remote_id, "9002");
}

#[tokio::test]
async fn binding_the_label_back_to_the_old_thumbnail_uploads_nothing_and_deletes_only_the_new_one()
{
    let env = Env::new("r31-bind-back");
    let state = replacement_in_review(&env).await;
    let store = stored(&state).await;
    let bound = rollout_state::rebind_binding(&store, HERO, "t-old", &options())
        .await
        .unwrap();
    let dropped = bound.kept_new.clone().unwrap();
    assert_eq!(bound.restored_files, ["image"]);
    assert!(bound.state.resource(RECORD).is_none());

    // The project still names the new image: that is a replacement again, as the guide says, and the
    // way out is to point the project back at the image the old thumbnail was made from.
    let later = again(&env);
    both_listed(&later, "Reviewing");
    let still_new = run_plan(&later, hero_project(), &bound.state).await;
    assert_eq!(resource(&still_new, HERO).action, Action::Replace);

    env.file("art/hero.png", b"HERO-PNG");
    let later = again(&env);
    both_listed(&later, "Reviewing");
    let next = run_plan(&later, hero_project(), &bound.state).await;
    let hero = resource(&next, HERO);
    assert_eq!(hero.action, Action::None, "{hero:?}");
    assert!(hero.changes.is_empty(), "{hero:?}");
    // The new thumbnail stays managed: its record is removed by a plan that says so.
    let removal = resource(&next, &dropped);
    assert_eq!(removal.action, Action::Remove, "{removal:?}");
    assert_eq!(removal.id.as_deref(), Some("t-new"));
    assert!(
        removal
            .notes
            .iter()
            .any(|n| n.text.contains("bound back to the old") && n.text.contains(&dropped)),
        "{:?}",
        removal.notes
    );
    later.route(Method::Delete, THUMBS, 200, json!({"t-new": true}));
    let done = run_apply(&later, hero_project(), bound.state).await;
    later.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-new")]);
    assert_eq!(
        done.state.resource(HERO).map(|b| b.id.as_str()),
        Some("t-old")
    );
    assert!(done.state.resource(&dropped).is_none());
}

#[tokio::test]
async fn forgetting_the_record_keeps_the_old_thumbnail_unmanaged_and_changes_nothing_else() {
    let env = Env::new("r31-forget-record");
    let state = replacement_in_review(&env).await;
    let store = stored(&state).await;
    let forgot = rollout_state::unbind_binding(&store, RECORD, &options())
        .await
        .unwrap();
    let later = again(&env);
    both_listed(&later, "Reviewing");
    let next = run_plan(&later, hero_project(), &forgot.state).await;
    assert!(!next.has_changes(), "{:?}", next.resources);
    assert_eq!(resource(&next, HERO).action, Action::None);
    assert!(next.resources.iter().all(|r| r.skipped.is_empty()));
    let done = run_apply(&later, hero_project(), forgot.state).await;
    later.assert_writes(&[]);
    assert_eq!(
        done.state.resource(HERO).map(|b| b.id.as_str()),
        Some("t-new")
    );
}

#[tokio::test]
async fn a_label_bound_to_the_old_thumbnail_while_a_record_waits_says_how_to_go_on_without_an_upload()
 {
    // The label is bound to the old thumbnail with the old file record, and a record still waits for
    // the replacement (what an older version's bind-back left).
    let env = Env::new("r31-holder");
    env.file("art/hero.png", b"HERO-PNG-2");
    env.file("art/old.png", b"HERO-PNG");
    let mut state = State::new();
    bind(&mut state, &env, HERO, "t-old", "9000", "art/old.png");
    state.bind(RECORD, "t-old");
    both_listed(&env, "Approved");
    let held = run_plan(&env, hero_project(), &state).await;
    let record = resource(&held, RECORD);
    assert_eq!(record.action, Action::None, "{record:?}");
    let reason = &record.skipped[0].reason;
    // Each way out the plan gives: it is the one that works, with the flags it needs.
    assert!(
        reason.contains(&format!("rollout state unbind {RECORD}")),
        "{reason}"
    );
    assert!(
        reason.contains(&format!(
            "rollout state bind {HERO} <id> --force --file-is-current"
        )),
        "{reason}"
    );
    assert!(
        reason.contains(&format!(
            "rollout state bind {HERO} t-old --file-is-current"
        )),
        "{reason}"
    );
    assert!(
        !reason.contains("label the project does not have"),
        "{reason}"
    );
    // A person has to look: an unattended job stops.
    let notes = held.held_record_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains(RECORD), "{notes:?}");

    // Way out one: forget the record. The label keeps the old thumbnail, and nothing is uploaded.
    let store = stored(&state).await;
    let forgot = rollout_state::unbind_binding(&store, RECORD, &options())
        .await
        .unwrap();
    let later = again(&env);
    both_listed(&later, "Approved");
    // The project's image is the new one: that is the replacement the project asks for, not a change the
    // way out made. Only its file record is what `--file-is-current` is for.
    let next = run_plan(&later, hero_project(), &forgot.state).await;
    assert_eq!(resource(&next, HERO).action, Action::Replace);

    // Way out two: bind the label to the item that replaced the old one, with the project's image as its
    // image. The record then waits for the new item, and the old one goes once it is approved.
    let files = vec![("image".to_owned(), env.hash("art/hero.png"))];
    let store = stored(&state).await;
    let bound = rollout_state::rebind_binding_with_files(&store, HERO, "t-new", &files, &options())
        .await
        .unwrap();
    let later = again(&env);
    both_listed(&later, "Approved");
    let next = run_plan(&later, hero_project(), &bound.state).await;
    let hero = resource(&next, HERO);
    assert_eq!(hero.action, Action::None, "{hero:?}");
    assert_eq!(resource(&next, RECORD).action, Action::Remove);
    later.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    let done = run_apply(&later, hero_project(), bound.state).await;
    later.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-old")]);
    // And the first apply read the item, so the record has Roblox's identity now.
    let image = &done.state.resource(HERO).unwrap().files["image"];
    assert_eq!(image.remote_id, "9002");
    assert_eq!(image.sha256, env.hash("art/hero.png"));
}

#[tokio::test]
async fn the_ways_out_of_a_record_that_waits_for_approval_upload_nothing_and_delete_what_they_say()
{
    let env = Env::new("r31-waiting-ways-out");
    let state = replacement_in_review(&env).await;
    let later = again(&env);
    both_listed(&later, "Reviewing");
    let held = run_plan(&later, hero_project(), &state).await;
    let record = resource(&held, RECORD);
    assert_eq!(record.action, Action::None);
    let reason = &record.skipped[0].reason;
    assert!(reason.contains("not approved yet"), "{reason}");
    assert!(
        reason.contains(&format!("rollout state unbind {RECORD}")),
        "{reason}"
    );
    // A record that only waits for review needs no person: a job is not stopped for it.
    assert!(
        held.held_record_notes().is_empty(),
        "{:?}",
        held.held_record_notes()
    );

    // Removed now, as the plan says: forget the record, and give the old thumbnail to a label the
    // project does not have.
    let store = stored(&state).await;
    let forgot = rollout_state::unbind_binding(&store, RECORD, &options())
        .await
        .unwrap();
    let bound = rollout_state::bind_binding(
        &forgot_store(&forgot).await,
        "homepageThumbnails.gone",
        "t-old",
        &options(),
    )
    .await
    .unwrap();
    let later = again(&env);
    both_listed(&later, "Reviewing");
    let next = run_plan(&later, hero_project(), &bound.state).await;
    assert_eq!(resource(&next, HERO).action, Action::None);
    let gone = resource(&next, "homepageThumbnails.gone");
    assert_eq!(gone.action, Action::Remove, "{gone:?}");
    assert_eq!(gone.id.as_deref(), Some("t-old"));
    later.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    let done = run_apply(&later, hero_project(), bound.state).await;
    later.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-old")]);
    assert_eq!(
        done.state.resource(HERO).map(|b| b.id.as_str()),
        Some("t-new")
    );
}

async fn forgot_store(forgot: &rollout_state::Rebound) -> MemoryStore {
    stored(&forgot.state).await
}

// ------------------------------------------------------------------ 2. a record whose label is bound to nothing

#[tokio::test]
async fn a_record_whose_label_is_in_the_project_but_bound_to_nothing_is_held_and_nothing_is_deleted()
 {
    let env = Env::new("r31-unbound-label");
    env.file("art/hero.png", b"HERO-PNG-2");
    let mut state = State::new();
    state.bind(RECORD, "t-old");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    let planned = run_plan(&env, hero_project(), &state).await;
    assert_eq!(resource(&planned, HERO).action, Action::Create);
    let record = resource(&planned, RECORD);
    assert_eq!(record.action, Action::None, "{record:?}");
    let reason = &record.skipped[0].reason;
    assert!(
        reason.contains(HERO) && reason.contains("binds it to nothing"),
        "{reason}"
    );
    assert!(
        reason.contains(&format!("rollout state unbind {RECORD}")),
        "{reason}"
    );
    // An unattended job stops on it: it is a note of the plan.
    let notes = planned.held_record_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains(RECORD), "{notes:?}");

    // The upload goes out; the old thumbnail is not deleted in the same apply.
    let later = again(&env);
    later.poll(vec![finished("op-3", "t-3", 9_003, "Reviewing")]);
    later.route(Method::Post, UPLOAD, 200, started("hero.png", "op-3"));
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-3", 9_003, "Reviewing"),
        ]),
    );
    let applied = run_apply(&later, hero_project(), state).await;
    later.assert_writes(&[(Method::Post, UPLOAD)]);
    assert_eq!(
        applied.state.resource(HERO).map(|b| b.id.as_str()),
        Some("t-3")
    );
    assert_eq!(
        applied.state.resource(RECORD).map(|b| b.id.as_str()),
        Some("t-old")
    );

    // Judged through the label once it is bound: held while the new thumbnail is in review, removed once
    // it is approved.
    let review = again(&env);
    review.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-3", 9_003, "Reviewing"),
        ]),
    );
    let waiting = run_plan(&review, hero_project(), &applied.state).await;
    assert_eq!(resource(&waiting, RECORD).action, Action::None);
    assert!(
        resource(&waiting, RECORD).skipped[0]
            .reason
            .contains("not approved yet")
    );
    let approved = again(&env);
    approved.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-3", 9_003, "Approved"),
        ]),
    );
    let removing = run_plan(&approved, hero_project(), &applied.state).await;
    assert_eq!(resource(&removing, RECORD).action, Action::Remove);
}

#[tokio::test]
async fn the_old_thumbnail_is_kept_when_the_new_upload_of_an_unbound_label_is_refused() {
    let env = Env::new("r31-unbound-refused");
    env.file("art/hero.png", b"HERO-PNG-2");
    let mut state = State::new();
    state.bind(RECORD, "t-old");
    env.route(
        Method::Post,
        UPLOAD,
        400,
        json!({"errors": [{"message": "bad image"}]}),
    );
    env.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    let applied = run_apply(&env, hero_project(), state).await;
    assert_eq!(result(&applied, HERO).outcome, Outcome::Failed);
    env.assert_writes(&[(Method::Post, UPLOAD)]);
    assert_eq!(
        applied.state.resource(RECORD).map(|b| b.id.as_str()),
        Some("t-old")
    );
}

#[tokio::test]
async fn a_record_whose_label_is_not_in_the_project_is_still_removed() {
    let env = Env::new("r31-label-out");
    let mut state = State::new();
    state.bind(RECORD, "t-old");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    let planned = run_plan(&env, json!({}), &state).await;
    assert_eq!(resource(&planned, RECORD).action, Action::Remove);
    assert!(planned.held_record_notes().is_empty());
}

// ------------------------------------------------------------------ 4. a file record whose identity was not read

fn unread_hero(env: &Env) -> State {
    env.file("art/hero.png", b"HERO-PNG");
    let mut state = State::new();
    state.bind(HERO, "t-1");
    state.bind_file(
        HERO,
        "image",
        FileBinding::new(&env.hash("art/hero.png"), UNREAD_FILE_IDENTITY, false),
    );
    state
}

#[tokio::test]
async fn a_plan_takes_an_unread_file_record_as_the_items_own_and_says_so() {
    let env = Env::new("r31-unread-plan");
    let state = unread_hero(&env);
    // Roblox shows another asset than the record could know.
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let planned = run_plan(&env, hero_project(), &state).await;
    let hero = resource(&planned, HERO);
    assert_eq!(hero.action, Action::None, "{hero:?}");
    assert!(hero.changes.is_empty());
    assert!(
        hero.notes
            .iter()
            .any(|n| n.name == crate::plan::UNREAD_FILE_NOTE && n.text.contains("image")),
        "{:?}",
        hero.notes
    );
    assert!(!planned.has_changes());
    assert!(planned.records_identities());
}

#[tokio::test]
async fn the_first_apply_records_the_identity_roblox_shows_and_the_next_plan_compares_as_usual() {
    let env = Env::new("r31-unread-apply");
    let state = unread_hero(&env);
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let applied = run_apply(&env, hero_project(), state).await;
    env.assert_writes(&[]);
    let image = &applied.state.resource(HERO).unwrap().files["image"];
    assert_eq!(image.remote_id, "9001");

    // Roblox shows another image now (changed in Creator Hub): the plan sees it, as for any file.
    let later = again(&env);
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_777, "Approved")]),
    );
    let next = run_plan(&later, hero_project(), &applied.state).await;
    let hero = resource(&next, HERO);
    assert_eq!(hero.action, Action::Replace, "{hero:?}");
    assert!(
        hero.changes
            .iter()
            .any(|c| c.note.as_deref() == Some("changed on Roblox since the last apply")),
        "{:?}",
        hero.changes
    );
    // And nothing is noted of an identity that was read.
    let same = again(&env);
    same.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let quiet = run_plan(&same, hero_project(), &applied.state).await;
    assert!(resource(&quiet, HERO).notes.is_empty());
    assert!(!quiet.records_identities());
}

#[tokio::test]
async fn an_unread_record_is_left_alone_when_the_list_cannot_say_what_roblox_shows() {
    let env = Env::new("r31-unread-unknown");
    let state = unread_hero(&env);
    env.route(Method::Get, THUMBS, 500, json!({"errors": []}));
    let applied = run_apply(&env, hero_project(), state).await;
    env.assert_writes(&[]);
    let image = &applied.state.resource(HERO).unwrap().files["image"];
    assert_eq!(image.remote_id, UNREAD_FILE_IDENTITY);
}

const PASS_LIST: &str = "game-passes/v1/universes/100/game-passes/creator";
const PASS_READ: &str = "game-passes/v1/universes/100/game-passes/123/creator";

fn pass_read(icon: u64, price: u64) -> Value {
    json!({
        "gamePassId": 123, "name": "VIP", "description": "", "isForSale": true,
        "priceInformation": {"defaultPriceInRobux": price}, "iconAssetId": icon,
        "isManagedPricingEnabled": false, "isTrialEnabled": false
    })
}

fn vip_project(price: u64) -> Value {
    json!({"passes": {"vip": {"name": "VIP", "forSale": true, "price": price, "icon": "art/vip.png"}}})
}

fn route_vip(env: &Env, icon: u64, price: u64) {
    env.route(
        Method::Get,
        PASS_LIST,
        200,
        json!({"gamePasses": [{"gamePassId": 123, "name": "VIP"}], "nextPageToken": null}),
    );
    env.route(Method::Get, PASS_READ, 200, pass_read(icon, price));
}

async fn plan_pass(env: &Env, project: Value, state: &State) -> Plan {
    let definitions = [definition("pass")];
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions: &definitions,
            sections: &sections,
            state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

async fn apply_pass(env: &Env, project: Value, state: State) -> Applied {
    let definitions = [definition("pass")];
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

fn unread_vip(env: &Env) -> State {
    env.file("art/vip.png", b"VIP-PNG");
    let mut state = State::new();
    state.bind("passes.vip", "123");
    state.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new(&env.hash("art/vip.png"), UNREAD_FILE_IDENTITY, false),
    );
    state
}

#[tokio::test]
async fn an_unread_icon_of_a_pass_is_noted_by_the_plan_and_read_by_the_apply_that_writes_the_pass()
{
    let env = Env::new("r31-unread-pass");
    let state = unread_vip(&env);
    route_vip(&env, 777, 100);
    let planned = plan_pass(&env, vip_project(100), &state).await;
    let vip = resource(&planned, "passes.vip");
    assert_eq!(vip.action, Action::None, "{vip:?}");
    assert!(
        vip.notes
            .iter()
            .any(|n| n.name == crate::plan::UNREAD_FILE_NOTE),
        "{:?}",
        vip.notes
    );

    // An apply that writes the pass (a price change) reads the icon's identity too.
    let later = again(&env);
    later.route_times(
        Method::Get,
        PASS_LIST,
        json!({"gamePasses": [{"gamePassId": 123, "name": "VIP"}], "nextPageToken": null}),
        1,
    );
    later.route(
        Method::Get,
        PASS_LIST,
        200,
        json!({"gamePasses": [{"gamePassId": 123, "name": "VIP"}], "nextPageToken": null}),
    );
    later.route_times(Method::Get, PASS_READ, pass_read(777, 100), 1);
    later.route(Method::Get, PASS_READ, 200, pass_read(777, 200));
    later.route(
        Method::Patch,
        "game-passes/v1/universes/100/game-passes/123",
        200,
        json!({}),
    );
    let applied = apply_pass(&later, vip_project(200), state).await;
    assert_ne!(result(&applied, "passes.vip").outcome, Outcome::Failed);
    let icon = &applied.state.resource("passes.vip").unwrap().files["icon"];
    assert_eq!(icon.remote_id, "777");

    // The icon is changed in Creator Hub later: the plan sees it.
    let after = again(&env);
    route_vip(&after, 888, 200);
    let next = plan_pass(&after, vip_project(200), &applied.state).await;
    let vip = resource(&next, "passes.vip");
    assert_eq!(vip.action, Action::Update, "{vip:?}");
    assert!(
        vip.changes
            .iter()
            .any(|c| c.note.as_deref() == Some("changed on Roblox since the last apply")),
        "{:?}",
        vip.changes
    );
}

#[tokio::test]
async fn a_pass_bound_after_a_lost_create_answer_has_its_icon_read_by_the_next_apply() {
    let env = Env::new("r31-unread-lost-answer");
    env.file("art/vip.png", b"VIP-PNG");
    let definitions = [definition("pass")];
    env.route(
        Method::Get,
        PASS_LIST,
        200,
        json!({"gamePasses": [], "nextPageToken": null}),
    );
    env.route(
        Method::Post,
        "game-passes/v1/universes/100/game-passes",
        502,
        json!("bad gateway"),
    );
    let first = apply_pass(&env, vip_project(100), State::new()).await;
    assert!(first.state.is_pending("passes.vip"));
    let _ = definitions;
    let store = stored(&first.state).await;
    let bound = rollout_state::bind_binding(&store, "passes.vip", "123", &options())
        .await
        .unwrap();
    assert_eq!(bound.carried_files, ["icon"]);
    let later = again(&env);
    route_vip(&later, 555, 100);
    let planned = plan_pass(&later, vip_project(100), &bound.state).await;
    assert!(planned.records_identities());
    let applied = apply_pass(&later, vip_project(100), bound.state).await;
    later.assert_writes(&[]);
    assert_eq!(
        applied.state.resource("passes.vip").unwrap().files["icon"].remote_id,
        "555"
    );
}

// ------------------------------------------------------------------ 1. adopting a thumbnail

#[tokio::test]
async fn a_thumbnail_adopted_with_the_files_of_the_project_is_no_change_and_uploads_nothing() {
    // The experience has a thumbnail, and state was lost: import binds it under a label of its own, and
    // the person moves it to `hero` and adopts it with the file of the project.
    let env = Env::new("r31-adopt");
    env.file("art/hero.png", b"ORIGINAL-1920x1080-RGB-PNG");
    route_thumbnail_image(&env, 9_001, b"REENCODED-1024x576-PALETTE-PNG");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let imported = run_import_in(&env, &State::new(), &json!({})).await;
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let store = stored(&state).await;
    rollout_state::move_binding(
        &store,
        "homepageThumbnails.homepageThumbnail",
        HERO,
        &options(),
    )
    .await
    .unwrap();
    let files = vec![("image".to_owned(), env.hash("art/hero.png"))];
    let bound = rollout_state::bind_binding_with_files(&store, HERO, "t-1", &files, &options())
        .await
        .unwrap();
    assert_eq!(bound.adopted_files, ["image"]);

    let later = again(&env);
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let next = run_plan(&later, hero_project(), &bound.state).await;
    assert!(!next.has_changes(), "{:?}", next.resources);
    assert_eq!(resource(&next, HERO).action, Action::None);
    let applied = run_apply(&later, hero_project(), bound.state).await;
    later.assert_writes(&[]);
    assert_eq!(
        applied.state.resource(HERO).unwrap().files["image"].remote_id,
        "9001"
    );
}

#[tokio::test]
async fn an_import_lists_a_label_with_a_file_that_stays_unbound_and_says_how_to_adopt_for_it() {
    let env = Env::new("r31-import-note");
    env.file("art/hero.png", b"ORIGINAL-1920x1080-RGB-PNG");
    route_thumbnail_image(&env, 9_001, b"REENCODED-1024x576-PALETTE-PNG");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let imported = run_import_in(&env, &State::new(), &hero_project()).await;
    // Import never binds a found thumbnail to a label by guess.
    let bound: Vec<(String, String)> = imported
        .bindings
        .iter()
        .map(|b| (b.address.clone(), b.id.clone()))
        .collect();
    assert_eq!(
        bound,
        [(
            "homepageThumbnails.homepageThumbnail".to_owned(),
            "t-1".to_owned()
        )]
    );
    let note = imported
        .notes
        .iter()
        .find(|n| n.address == HERO)
        .unwrap_or_else(|| panic!("no note for {HERO}: {:?}", imported.notes));
    assert!(note.text.contains("uploads"), "{}", note.text);
    assert!(note.text.contains("re-encodes"), "{}", note.text);
    assert!(
        note.text.contains(&format!(
            "rollout state mv homepageThumbnails.homepageThumbnail {HERO}"
        )),
        "{}",
        note.text
    );
    assert!(
        note.text
            .contains(&format!("rollout state bind {HERO} t-1 --file-is-current")),
        "{}",
        note.text
    );

    // Following it uploads nothing.
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let store = stored(&state).await;
    rollout_state::move_binding(
        &store,
        "homepageThumbnails.homepageThumbnail",
        HERO,
        &options(),
    )
    .await
    .unwrap();
    let files = vec![("image".to_owned(), env.hash("art/hero.png"))];
    let bound = rollout_state::bind_binding_with_files(&store, HERO, "t-1", &files, &options())
        .await
        .unwrap();
    let later = again(&env);
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let next = run_plan(&later, hero_project(), &bound.state).await;
    assert!(!next.has_changes(), "{:?}", next.resources);
}

#[tokio::test]
async fn an_import_says_nothing_of_a_label_that_is_bound_or_has_no_file() {
    let env = Env::new("r31-import-quiet");
    env.file("art/hero.png", b"ORIGINAL");
    route_thumbnail_image(&env, 9_001, b"REENCODED");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let mut state = State::new();
    state.bind(HERO, "t-1");
    let imported = run_import_in(&env, &state, &hero_project()).await;
    assert!(
        imported.notes.iter().all(|n| n.address != HERO),
        "{:?}",
        imported.notes
    );
    // A project with no label for it has nothing to adopt for.
    let imported = run_import_in(&env, &State::new(), &json!({})).await;
    assert!(imported.notes.is_empty(), "{:?}", imported.notes);
}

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
async fn the_advice_for_a_started_create_still_carries_the_file_and_names_the_flag() {
    let env = Env::new("r31-started-advice");
    env.file("art/hero.png", b"HERO-PNG");
    env.route(Method::Post, UPLOAD, 502, json!("bad gateway"));
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    let applied = run_apply(&env, hero_project(), State::new()).await;
    assert!(applied.state.is_pending(HERO));
    let later = again(&env);
    later.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let held = run_plan(&later, hero_project(), &applied.state).await;
    let reason = &resource(&held, HERO).skipped[0].reason;
    assert!(
        reason.contains(&format!("rollout state bind {HERO} <id>")),
        "{reason}"
    );
    assert!(reason.contains("does not upload it again"), "{reason}");
    assert!(reason.contains("--file-is-current"), "{reason}");
    // The advice's own bind uploads nothing, and the plan after it has no change.
    let store = stored(&applied.state).await;
    let bound = rollout_state::bind_binding(&store, HERO, "t-1", &options())
        .await
        .unwrap();
    let next = run_plan(&later, hero_project(), &bound.state).await;
    assert!(!next.has_changes(), "{:?}", next.resources);
}
