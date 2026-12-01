//! Pending creates: the list of creates that were started and whose outcome no state records.

use serde_json::json;

use crate::{
    BindError, MemoryStore, RollbackOptions, State, StateStore, bind_binding, rollback,
    unbind_binding,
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
fn a_list_of_the_wrong_shape_is_kept_as_it_was() {
    let (state, warnings) = State::from_value(json!({"pendingCreates": ["x"]})).unwrap();
    assert!(state.pending.is_empty());
    assert_eq!(warnings.len(), 1);
    assert_eq!(state.to_value()["pendingCreates"], json!(["x"]));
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
async fn bind_rebinds_an_address_that_is_bound_and_pending() {
    // A replacement started creating the new item while the old one was bound.
    let (store, _) = stored_with_pending(true).await;
    let bound = bind_binding(&store, "passes.vip", "11", &options())
        .await
        .unwrap();
    assert!(bound.cleared_pending);
    assert_eq!(bound.state.resource("passes.vip").unwrap().id, "11");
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
