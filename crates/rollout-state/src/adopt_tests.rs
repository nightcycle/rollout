//! Round 31: adopting an item with the files the project names now (`rollout state bind
//! --file-is-current`), and what binding a label back to the old item of a replacement does with the
//! file record the old item had and with the item that replaced it.

use crate::{
    FileBinding, MemoryStore, RollbackOptions, State, StateStore, UNREAD_FILE_IDENTITY,
    bind_binding_with_files, rebind_binding, rebind_binding_with_files,
};

fn options() -> RollbackOptions<'static> {
    RollbackOptions {
        lock_owner: "alice",
        now: 2_000,
        lock_seconds: 300,
        written_by: "rollout test",
        written_at: "2026-12-04T12:00:00Z",
    }
}

fn image(hash: &str) -> Vec<(String, String)> {
    vec![("image".to_owned(), hash.to_owned())]
}

async fn stored(state: &State) -> MemoryStore {
    let store = MemoryStore::new();
    store.write(state, None).await.unwrap();
    store
}

const HERO: &str = "homepageThumbnails.hero";
const RECORD: &str = "homepageThumbnails.hero~old=t-new";

/// A replacement that kept its old item: the label is bound to the new item with the new file's record,
/// and a record holds the old item with the file record the old item had.
fn kept_replacement() -> State {
    let mut state = State::new();
    state.bind(HERO, "t-new");
    state.bind_file(HERO, "image", FileBinding::new("sha-new", "9002", false));
    state.bind(RECORD, "t-old");
    state.bind_file(RECORD, "image", FileBinding::new("sha-old", "9000", false));
    state
}

#[tokio::test]
async fn adopting_files_records_each_hash_with_the_unread_identity() {
    let store = stored(&State::new()).await;
    let bound = bind_binding_with_files(&store, HERO, "t-1", &image("sha-a"), &options())
        .await
        .unwrap();
    assert_eq!(bound.adopted_files, ["image"]);
    let hero = bound.state.resource(HERO).unwrap();
    assert_eq!(hero.id, "t-1");
    assert_eq!(hero.files["image"].sha256, "sha-a");
    assert_eq!(hero.files["image"].remote_id, UNREAD_FILE_IDENTITY);
    // It is what was saved.
    assert_eq!(store.read().await.unwrap().unwrap().value, bound.state);
}

#[tokio::test]
async fn adopting_files_for_a_label_bound_to_the_same_id_replaces_its_file_record_and_nothing_else()
{
    let mut state = State::new();
    state.bind(HERO, "t-1");
    state.bind_file(HERO, "image", FileBinding::new("sha-import", "9001", false));
    let store = stored(&state).await;
    let bound = bind_binding_with_files(&store, HERO, "t-1", &image("sha-mine"), &options())
        .await
        .unwrap();
    assert_eq!(bound.previous_id, None);
    assert_eq!(bound.adopted_files, ["image"]);
    let hero = bound.state.resource(HERO).unwrap();
    assert_eq!(hero.id, "t-1");
    assert_eq!(hero.files["image"].sha256, "sha-mine");
    assert_eq!(hero.files["image"].remote_id, UNREAD_FILE_IDENTITY);
}

#[tokio::test]
async fn binding_the_label_back_to_the_old_item_puts_its_file_record_back_and_settles_the_record() {
    let store = stored(&kept_replacement()).await;
    let bound = rebind_binding(&store, HERO, "t-old", &options())
        .await
        .unwrap();
    assert_eq!(bound.previous_id.as_deref(), Some("t-new"));
    assert_eq!(bound.restored_files, ["image"]);
    let hero = bound.state.resource(HERO).unwrap();
    assert_eq!(hero.id, "t-old");
    assert_eq!(hero.files["image"].sha256, "sha-old");
    assert_eq!(hero.files["image"].remote_id, "9000");
    // The record is settled: the old item is the label's, not a record's.
    assert!(bound.state.resource(RECORD).is_none());
    // The new item stays managed, recorded for removal under an address of its own.
    let dropped = bound.kept_new.as_deref().unwrap();
    assert_eq!(dropped, "homepageThumbnails.hero~dropped=t-new");
    assert_eq!(
        bound.state.resource(dropped).map(|b| b.id.as_str()),
        Some("t-new")
    );
    assert_eq!(store.read().await.unwrap().unwrap().value, bound.state);
}

#[tokio::test]
async fn binding_a_label_back_to_an_item_no_record_keeps_restores_nothing() {
    // Another item, not the one a record keeps: the plain replacement of a binding.
    let store = stored(&kept_replacement()).await;
    let bound = rebind_binding(&store, HERO, "t-other", &options())
        .await
        .unwrap();
    assert!(bound.restored_files.is_empty());
    assert_eq!(bound.kept_new, None);
    assert!(bound.state.resource(HERO).unwrap().files.is_empty());
    assert!(bound.state.resource(RECORD).is_some());
}

#[tokio::test]
async fn binding_the_new_item_with_the_files_of_the_project_leaves_the_record_for_the_next_plan() {
    // The way the plan gives for a label that is bound to the old item while a record waits: the label
    // is bound to the item that replaced it, with the file of the project as its file.
    let mut state = State::new();
    state.bind(HERO, "t-old");
    state.bind(RECORD, "t-old");
    let store = stored(&state).await;
    let bound = rebind_binding_with_files(&store, HERO, "t-new", &image("sha-new"), &options())
        .await
        .unwrap();
    assert_eq!(bound.previous_id.as_deref(), Some("t-old"));
    assert_eq!(bound.adopted_files, ["image"]);
    assert_eq!(bound.kept_new, None);
    assert!(bound.restored_files.is_empty());
    let hero = bound.state.resource(HERO).unwrap();
    assert_eq!(hero.id, "t-new");
    assert_eq!(hero.files["image"].sha256, "sha-new");
    assert_eq!(hero.files["image"].remote_id, UNREAD_FILE_IDENTITY);
    // The record still waits for the new item to be approved.
    assert_eq!(
        bound.state.resource(RECORD).map(|b| b.id.as_str()),
        Some("t-old")
    );
}

#[tokio::test]
async fn binding_an_unbound_label_to_the_old_item_a_record_keeps_settles_the_record_and_records_no_new_item()
 {
    // The label was forgotten while the record waited: nothing says what became of the item that
    // replaced it, so none is recorded, and the plain bind needs no `--force`.
    let mut state = kept_replacement();
    state.unbind(HERO);
    let store = stored(&state).await;
    let bound = crate::bind_binding(&store, HERO, "t-old", &options())
        .await
        .unwrap();
    assert_eq!(bound.restored_files, ["image"]);
    assert_eq!(bound.kept_new, None);
    assert_eq!(bound.shared_with, None);
    assert!(bound.state.resource(RECORD).is_none());
    let hero = bound.state.resource(HERO).unwrap();
    assert_eq!(hero.id, "t-old");
    assert_eq!(hero.files["image"].sha256, "sha-old");
}

// ------------------------------------------------------------------ round 32

const DROPPED: &str = "homepageThumbnails.hero~dropped=t-new";

/// A replacement a run started and did not finish: the label is bound to the old item with its file
/// record, and a create for the new image is pending.
fn started_replacement() -> State {
    let mut state = State::new();
    state.bind(HERO, "t-old");
    state.bind_file(HERO, "image", FileBinding::new("sha-old", "9000", false));
    state.add_pending_for(
        HERO,
        "2026-12-04T00:00:00Z",
        [("image".to_owned(), "sha-new".to_owned())]
            .into_iter()
            .collect(),
        Some("t-old".to_owned()),
    );
    state
}

#[tokio::test]
async fn binding_the_new_item_of_a_started_replacement_gives_the_record_the_file_records_the_label_had()
 {
    let store = stored(&started_replacement()).await;
    let bound = rebind_binding(&store, HERO, "t-new", &options())
        .await
        .unwrap();
    assert_eq!(bound.kept_old.as_deref(), Some(RECORD));
    let record = bound.state.resource(RECORD).unwrap();
    assert_eq!(record.id, "t-old");
    assert_eq!(record.files["image"].sha256, "sha-old");
    assert_eq!(record.files["image"].remote_id, "9000");
    // The label has the file the create sent, as before.
    assert_eq!(
        bound.state.resource(HERO).unwrap().files["image"].sha256,
        "sha-new"
    );
    // Binding back to the old item puts the old file record back, and nothing is to be uploaded again.
    let back = rebind_binding(&store, HERO, "t-old", &options())
        .await
        .unwrap();
    assert_eq!(back.restored_files, ["image"]);
    assert_eq!(
        back.state.resource(HERO).unwrap().files["image"].sha256,
        "sha-old"
    );
    assert_eq!(
        back.state.resource(HERO).unwrap().files["image"].remote_id,
        "9000"
    );
}

#[tokio::test]
async fn binding_a_label_to_the_id_a_dropped_record_holds_forgets_the_record() {
    // Round 31's flow left hero bound back to t-old and t-new recorded as dropped; the person goes on with
    // the replacement after all, binding hero to t-new again.
    let mut state = State::new();
    state.bind(HERO, "t-old");
    state.bind(DROPPED, "t-new");
    let store = stored(&state).await;
    let bound = rebind_binding_with_files(&store, HERO, "t-new", &image("sha-new"), &options())
        .await
        .unwrap();
    assert!(
        bound.state.resource(DROPPED).is_none(),
        "{:?}",
        bound.state.resources
    );
    assert_eq!(bound.settled_dropped, [DROPPED]);
    assert_eq!(bound.shared_with, None);
    assert_eq!(bound.state.resource(HERO).unwrap().id, "t-new");
    assert_eq!(store.read().await.unwrap().unwrap().value, bound.state);
}

#[tokio::test]
async fn a_plain_bind_to_the_id_a_dropped_record_holds_needs_no_force_and_forgets_the_record() {
    let mut state = State::new();
    state.bind(HERO, "t-old");
    state.bind(DROPPED, "t-new");
    state.unbind(HERO);
    let store = stored(&state).await;
    let bound = crate::bind_binding(&store, HERO, "t-new", &options())
        .await
        .unwrap();
    assert!(bound.state.resource(DROPPED).is_none());
    assert_eq!(bound.settled_dropped, [DROPPED]);
}

#[tokio::test]
async fn a_dropped_record_of_another_id_is_not_forgotten() {
    let mut state = State::new();
    state.bind(HERO, "t-old");
    state.bind(DROPPED, "t-new");
    let store = stored(&state).await;
    let bound = rebind_binding(&store, HERO, "t-other", &options())
        .await
        .unwrap();
    assert!(bound.state.resource(DROPPED).is_some());
    assert!(bound.settled_dropped.is_empty());
}

#[tokio::test]
async fn a_kind_that_settles_no_records_leaves_the_record_and_records_no_new_item() {
    let store = stored(&kept_replacement()).await;
    let kind = crate::BindKind {
        settles_records: false,
    };
    let bound = crate::bind_binding_as(&store, HERO, "t-old", &[], (true, kind), &options())
        .await
        .unwrap();
    assert_eq!(bound.previous_id.as_deref(), Some("t-new"));
    assert_eq!(bound.kept_new, None);
    assert!(bound.restored_files.is_empty());
    // The record is as it was, and is the other address that holds the ID.
    assert_eq!(
        bound.state.resource(RECORD).map(|b| b.id.as_str()),
        Some("t-old")
    );
    assert_eq!(bound.shared_with.as_deref(), Some(RECORD));
    assert!(
        bound
            .state
            .resources
            .keys()
            .all(|a| !a.contains("~dropped"))
    );
}

#[test]
fn an_address_is_a_record_when_its_label_holds_the_mark() {
    for record in [
        RECORD,
        DROPPED,
        "s.a~old",
        "s.a~refused2=x",
        "s.a~something=else",
    ] {
        assert!(crate::is_record_address(record), "{record}");
    }
    for label in ["experience", "s.a", "s.old", "~old"] {
        assert!(!crate::is_record_address(label), "{label}");
    }
}
