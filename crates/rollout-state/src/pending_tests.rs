//! Pending creates: the list of creates that were started and whose outcome no state records.

use serde_json::json;

use crate::{
    BindError, MemoryStore, RollbackOptions, State, StateError, StateStore, bind_binding,
    rebind_binding, rollback, unbind_binding,
};

fn options() -> RollbackOptions<'static> {
    RollbackOptions {
        lock_owner: "alice",
        now: 2_000,
        lock_seconds: 300,
        written_by: "rollout 0.2.0",
        written_at: "2026-12-01T12:00:00Z",
    }
}

async fn stored_with_pending(bound: bool) -> (MemoryStore, State) {
    let store = MemoryStore::new();
    let mut state = State::new();
    state.bind("experience", "100");
    if bound {
        state.bind("passes.vip", "10");
    }
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    store.write(&state, None).await.unwrap();
    (store, state)
}

#[test]
fn a_state_without_the_list_reads_as_one_with_no_pending_creates() {
    let (state, warnings) =
        State::from_value(json!({"format": 1, "serial": 3, "resources": {}})).unwrap();
    assert!(state.pending.is_empty());
    assert!(warnings.is_empty());
    // And a state with none is written without the key, so an older file stays as it was.
    assert!(state.to_value().get("pendingCreates").is_none());
}

#[test]
fn pending_creates_round_trip() {
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.add_pending("badges.first", "2026-12-01T10:00:00Z");
    let written = state.to_value();
    assert_eq!(
        written["pendingCreates"],
        json!({
            "badges.first": {"at": "2026-12-01T10:00:00Z"},
            "passes.vip": {"at": "2026-12-01T10:00:00Z"},
        })
    );
    let (back, warnings) = State::from_value(written).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(back, state);
    assert!(back.is_pending("passes.vip"));
}

#[test]
fn an_entry_that_cannot_be_read_still_stands() {
    let (state, warnings) =
        State::from_value(json!({"pendingCreates": {"passes.vip": 7}})).unwrap();
    assert!(state.is_pending("passes.vip"));
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].path, "pendingCreates.passes.vip");
}

#[test]
fn pending_creates_of_the_wrong_shape_make_the_state_unreadable() {
    for malformed in [
        json!(["x"]),
        json!("x"),
        json!(7),
        json!(true),
        serde_json::Value::Null,
    ] {
        let error =
            State::from_value(json!({"serial": 3, "pendingCreates": malformed})).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("pendingCreates"), "{text}");
        assert!(text.contains("repaired"), "{text}");
        assert!(text.contains("rolled back"), "{text}");
        assert!(matches!(error, StateError::Malformed { .. }), "{error:?}");
    }
}

#[test]
fn an_unknown_key_is_kept_and_pending_creates_are_written_from_the_state_alone() {
    let (mut state, _) = State::from_value(json!({
        "serial": 3,
        "futureKey": [1, 2],
        "pendingCreates": {"passes.old": {"at": "t0"}}
    }))
    .unwrap();
    state.add_pending("passes.vip", "t");
    state.clear_pending("passes.old");
    let written = state.to_value();
    assert_eq!(written["futureKey"], json!([1, 2]));
    assert_eq!(
        written["pendingCreates"],
        json!({"passes.vip": {"at": "t"}})
    );
    let (reloaded, _) = State::from_value(written).unwrap();
    assert!(reloaded.is_pending("passes.vip"));
    assert!(!reloaded.is_pending("passes.old"));
}

#[test]
fn a_file_store_will_not_read_malformed_pending_creates_and_writes_nothing_over_them() {
    let dir =
        std::env::temp_dir().join(format!("rollout-pending-malformed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text = "{\"format\": 1, \"serial\": 3, \"resources\": {}, \"pendingCreates\": [\"bad\"]}
";
    std::fs::write(dir.join("state.json"), text).unwrap();
    let store = crate::FileStore::new(&dir);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let error = runtime.block_on(store.read()).unwrap_err();
    assert!(error.to_string().contains("pendingCreates"), "{error}");
    assert!(error.to_string().contains("repaired"), "{error}");
    // A write is conditional on the version read, so it reads the state first and stops there.
    let error = runtime
        .block_on(store.write(&State::new(), Some("0000000003")))
        .unwrap_err();
    assert!(error.to_string().contains("pendingCreates"), "{error}");
    assert_eq!(
        std::fs::read_to_string(dir.join("state.json")).unwrap(),
        text
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn binding_an_address_ends_its_pending_create() {
    let mut state = State::new();
    state.add_pending("passes.vip", "t");
    state.bind("passes.vip", "11");
    assert!(!state.is_pending("passes.vip"));
    assert!(!state.clear_pending("passes.vip"));
}

#[tokio::test]
async fn bind_adopts_a_pending_address_and_removes_the_entry() {
    let (store, _) = stored_with_pending(false).await;
    let bound = bind_binding(&store, "passes.vip", "11", &options())
        .await
        .unwrap();
    assert!(bound.cleared_pending);
    assert_eq!(bound.state.resource("passes.vip").unwrap().id, "11");
    assert!(bound.state.pending.is_empty());
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.value, bound.state);
}

#[tokio::test]
async fn bind_still_refuses_a_bound_address_that_is_not_pending() {
    let store = MemoryStore::new();
    let mut state = State::new();
    state.bind("passes.vip", "10");
    store.write(&state, None).await.unwrap();
    let err = bind_binding(&store, "passes.vip", "11", &options())
        .await
        .unwrap_err();
    assert!(matches!(err, BindError::AlreadyBound { .. }));
}

#[tokio::test]
async fn bind_refuses_an_address_that_is_bound_and_pending_to_another_id() {
    // A replacement started creating the new item while the old one (10) was bound. Binding the
    // address to the new ID replaces the binding to the old item, which then stays on Roblox with
    // nothing to remember it by. It used to be done without a word (round 11, fix 2).
    let (store, before) = stored_with_pending(true).await;
    let version = store.read().await.unwrap().unwrap().version;
    let error = bind_binding(&store, "passes.vip", "11", &options())
        .await
        .unwrap_err();
    assert_eq!(
        error,
        BindError::AlreadyBound {
            address: "passes.vip".to_owned(),
            id: "10".to_owned()
        }
    );
    // It says what the address is bound to, that the old item stays, and how to go on.
    let text = error.to_string();
    assert!(text.contains("already bound to 10"), "{text}");
    assert!(text.contains("10 stays on Roblox, unmanaged"), "{text}");
    assert!(text.contains("--force"), "{text}");
    // Nothing was written: the state, its version and the pending entry are as they were.
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.version, version);
    assert_eq!(current.value, before);
    assert!(current.value.is_pending("passes.vip"));
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn rebind_adopts_the_new_item_of_a_started_replacement_and_names_the_old_one() {
    let (store, _) = stored_with_pending(true).await;
    let bound = rebind_binding(&store, "passes.vip", "11", &options())
        .await
        .unwrap();
    assert!(bound.cleared_pending);
    assert_eq!(bound.previous_id.as_deref(), Some("10"));
    assert_eq!(bound.state.resource("passes.vip").unwrap().id, "11");
    assert!(bound.state.pending.is_empty());
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.value, bound.state);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn bind_to_the_id_a_started_replacement_is_bound_to_settles_it_and_replaces_nothing() {
    // The new item does not exist (or is not wanted): the person binds the old one again.
    let (store, _) = stored_with_pending(true).await;
    let bound = bind_binding(&store, "passes.vip", "10", &options())
        .await
        .unwrap();
    assert!(bound.cleared_pending);
    assert_eq!(bound.previous_id, None);
    assert_eq!(bound.state.resource("passes.vip").unwrap().id, "10");
    assert!(bound.state.pending.is_empty());
}

#[tokio::test]
async fn unbind_clears_an_address_that_is_pending_and_not_bound() {
    let (store, _) = stored_with_pending(false).await;
    let forgot = unbind_binding(&store, "passes.vip", &options())
        .await
        .unwrap();
    assert!(forgot.cleared_pending);
    assert_eq!(forgot.id, "");
    assert!(forgot.state.pending.is_empty());
    assert!(forgot.state.resource("experience").is_some());
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.value, forgot.state);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn unbind_still_refuses_an_address_that_is_neither_bound_nor_pending() {
    let (store, state) = stored_with_pending(false).await;
    let version = store.read().await.unwrap().unwrap().version;
    let err = unbind_binding(&store, "passes.other", &options())
        .await
        .unwrap_err();
    assert_eq!(err, BindError::NotBound("passes.other".to_owned()));
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.version, version);
    assert_eq!(current.value, state);
}

#[tokio::test]
async fn unbind_of_a_bound_address_also_clears_its_pending_entry() {
    let (store, _) = stored_with_pending(true).await;
    let forgot = unbind_binding(&store, "passes.vip", &options())
        .await
        .unwrap();
    assert_eq!(forgot.id, "10");
    assert!(forgot.cleared_pending);
    assert!(forgot.state.pending.is_empty());
}

#[tokio::test]
async fn a_rollback_keeps_the_pending_creates_of_the_current_state() {
    let store = MemoryStore::new();
    let mut first = State::new();
    first.bind("experience", "100");
    first.stamp("rollout", "t1");
    let v1 = store.write(&first, None).await.unwrap();
    let mut second = first.clone();
    second.add_pending("passes.vip", "t2");
    second.bind("experience", "101");
    second.stamp("rollout", "t2");
    store.write(&second, Some(&v1)).await.unwrap();

    let done = rollback(&store, &v1, &options()).await.unwrap();
    assert_eq!(done.state.resource("experience").unwrap().id, "100");
    assert!(done.state.is_pending("passes.vip"));
}

// Binding an address to the ID it already has says nothing of a started replacement.

#[test]
fn binding_an_address_to_the_id_it_has_leaves_its_pending_create() {
    let mut state = State::new();
    state.bind("thumbnails.hero", "10");
    state.add_pending("thumbnails.hero", "t");
    state.bind("thumbnails.hero", "10");
    assert!(state.is_pending("thumbnails.hero"));
    assert_eq!(state.resource("thumbnails.hero").unwrap().id, "10");
}

#[test]
fn binding_an_address_to_an_id_it_did_not_have_ends_its_pending_create() {
    // A replacement: the new item's ID replaces the old.
    let mut state = State::new();
    state.bind("thumbnails.hero", "10");
    state.add_pending("thumbnails.hero", "t");
    state.bind("thumbnails.hero", "20");
    assert!(!state.is_pending("thumbnails.hero"));
    // A create: the address had no ID.
    state.add_pending("passes.vip", "t");
    state.bind("passes.vip", "11");
    assert!(!state.is_pending("passes.vip"));
}

#[tokio::test]
async fn the_users_bind_to_the_id_the_address_has_clears_the_pending_create() {
    let (store, _) = stored_with_pending(true).await;
    let rebound = bind_binding(&store, "passes.vip", "10", &options())
        .await
        .unwrap();
    assert!(rebound.cleared_pending);
    assert!(!rebound.state.is_pending("passes.vip"));
    assert_eq!(rebound.state.resource("passes.vip").unwrap().id, "10");
}

// Finding D (third review): an address with an empty label, as an older run may have left it in
// state, can be named to settle it.

async fn stored_under(address: &str, bound: bool) -> MemoryStore {
    let store = MemoryStore::new();
    let mut state = State::new();
    if bound {
        state.bind(address, "10");
    }
    state.add_pending(address, "2026-12-01T10:00:00Z");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    store.write(&state, None).await.unwrap();
    store
}

#[tokio::test]
async fn unbind_names_a_pending_address_with_an_empty_or_blank_label_as_stored() {
    for address in ["passes.", "passes. "] {
        let store = stored_under(address, false).await;
        let forgot = unbind_binding(&store, address, &options()).await.unwrap();
        assert!(forgot.cleared_pending, "{address:?}");
        assert!(!forgot.state.is_pending(address));
        assert!(
            store
                .read()
                .await
                .unwrap()
                .unwrap()
                .value
                .pending
                .is_empty()
        );
    }
}

#[tokio::test]
async fn bind_names_a_pending_address_with_an_empty_label_as_stored() {
    let store = stored_under("passes.", false).await;
    let bound = bind_binding(&store, "passes.", "11", &options())
        .await
        .unwrap();
    assert!(bound.cleared_pending);
    assert_eq!(bound.state.resource("passes.").unwrap().id, "11");
    assert!(bound.state.pending.is_empty());
}

#[tokio::test]
async fn an_empty_label_is_still_refused_where_state_does_not_hold_it() {
    let store = stored_under("passes.vip", false).await;
    let error = bind_binding(&store, "passes.", "11", &options())
        .await
        .unwrap_err();
    assert_eq!(error, BindError::NotLabelled("passes.".to_owned()));
    let error = unbind_binding(&store, "passes.", &options())
        .await
        .unwrap_err();
    assert_eq!(error, BindError::NotLabelled("passes.".to_owned()));
    // A bound address with a blank label is named as stored too.
    let store = stored_under("badges. ", true).await;
    let forgot = unbind_binding(&store, "badges. ", &options())
        .await
        .unwrap();
    assert_eq!(forgot.id, "10");
}

// ------------------------------------------------------------------ round 30: what a settled create carries

fn files(name: &str, hash: &str) -> std::collections::BTreeMap<String, String> {
    [(name.to_owned(), hash.to_owned())].into_iter().collect()
}

async fn stored_replacement(replaces: Option<&str>) -> MemoryStore {
    let store = MemoryStore::new();
    let mut state = State::new();
    state.bind("homepageThumbnails.hero", "t-old");
    state.bind_file(
        "homepageThumbnails.hero",
        "image",
        crate::FileBinding::new("sha-old", "9000", false),
    );
    state.add_pending_for(
        "homepageThumbnails.hero",
        "2026-12-01T10:00:00Z",
        files("image", "sha-new"),
        replaces.map(str::to_owned),
    );
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    store.write(&state, None).await.unwrap();
    store
}

#[test]
fn a_pending_create_keeps_its_files_and_the_item_it_replaces_through_a_save() {
    let mut state = State::new();
    state.add_pending_for(
        "s.a",
        "2026-12-01T10:00:00Z",
        files("image", "sha-new"),
        Some("t-old".to_owned()),
    );
    let (back, warnings) = State::from_value(state.to_value()).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(back.pending["s.a"].files["image"], "sha-new");
    assert_eq!(back.pending["s.a"].replaces.as_deref(), Some("t-old"));
    // One that has neither is written as it was, and read with none.
    let mut plain = State::new();
    plain.add_pending("s.b", "2026-12-01T10:00:00Z");
    let value = plain.to_value();
    assert_eq!(
        value["pendingCreates"]["s.b"],
        json!({"at": "2026-12-01T10:00:00Z"})
    );
    let (back, _) = State::from_value(value).unwrap();
    assert!(back.pending["s.b"].files.is_empty());
    assert_eq!(back.pending["s.b"].replaces, None);
}

#[tokio::test]
async fn binding_the_new_item_carries_the_file_and_records_the_old_item_for_removal() {
    let store = stored_replacement(Some("t-old")).await;
    let bound = rebind_binding(&store, "homepageThumbnails.hero", "t-new", &options())
        .await
        .unwrap();
    assert_eq!(bound.previous_id.as_deref(), Some("t-old"));
    assert_eq!(bound.carried_files, ["image"]);
    assert_eq!(
        bound.kept_old.as_deref(),
        Some("homepageThumbnails.hero~old=t-new")
    );
    let state = bound.state;
    let hero = state.resource("homepageThumbnails.hero").unwrap();
    assert_eq!(hero.id, "t-new");
    assert_eq!(hero.files["image"].sha256, "sha-new");
    assert_eq!(hero.files["image"].remote_id, crate::UNREAD_FILE_IDENTITY);
    assert_eq!(
        state
            .resource("homepageThumbnails.hero~old=t-new")
            .map(|b| b.id.as_str()),
        Some("t-old")
    );
    assert!(!state.is_pending("homepageThumbnails.hero"));
    // And it survives a save: the record is read back whole.
    let saved = store.read().await.unwrap().unwrap().value;
    assert_eq!(saved, state);
}

#[tokio::test]
async fn a_replacement_of_a_kind_that_does_not_keep_the_old_item_records_no_old_item() {
    let store = stored_replacement(None).await;
    let bound = rebind_binding(&store, "homepageThumbnails.hero", "t-new", &options())
        .await
        .unwrap();
    assert_eq!(bound.kept_old, None);
    assert_eq!(bound.carried_files, ["image"]);
    assert_eq!(bound.state.resources.len(), 1);
}

#[tokio::test]
async fn clearing_a_replacement_by_binding_the_old_item_again_carries_nothing() {
    let store = stored_replacement(Some("t-old")).await;
    let bound = bind_binding(&store, "homepageThumbnails.hero", "t-old", &options())
        .await
        .unwrap();
    assert!(bound.cleared_pending);
    assert_eq!(bound.kept_old, None);
    assert!(bound.carried_files.is_empty());
    let hero = bound.state.resource("homepageThumbnails.hero").unwrap();
    // The old item keeps the file record it had.
    assert_eq!(hero.files["image"].sha256, "sha-old");
    assert_eq!(bound.state.resources.len(), 1);
}

#[test]
fn the_address_of_a_kept_old_item_counts_up_while_it_is_taken() {
    let mut state = State::new();
    assert_eq!(state.kept_old_address("s.a", "n"), "s.a~old=n");
    state.bind("s.a~old=n", "x");
    assert_eq!(state.kept_old_address("s.a", "n"), "s.a~old2=n");
}
