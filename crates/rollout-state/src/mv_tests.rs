use crate::{
    FileBinding, MemoryStore, MoveError, RollbackOptions, State, StateStore, StoreError,
    acquire_lock, move_binding,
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

/// A store holding one saved state with a pass that has an icon, a second pass and the
/// experience.
async fn stored() -> (MemoryStore, String, State) {
    let store = MemoryStore::new();
    let mut state = State::new();
    state.bind("experience", "100");
    state.bind("passes.vip", "555");
    assert!(state.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new("sha-icon", "987654", true)
    ));
    state.bind("passes.other", "556");
    state.bind("badges.first", "700");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let version = store.write(&state, None).await.unwrap();
    (store, version, state)
}

async fn assert_unchanged(store: &MemoryStore, version: &str, state: &State) {
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.version, version);
    assert_eq!(&current.value, state);
    assert_eq!(store.history().await.unwrap().len(), 1);
    assert_eq!(store.read_lock().await.unwrap(), None, "the lock was left");
}

#[tokio::test]
async fn the_binding_moves_with_its_id_and_files_and_is_saved_as_a_new_revision() {
    let (store, v1, before) = stored().await;
    let moved = move_binding(&store, "passes.vip", "passes.founder", &options())
        .await
        .unwrap();

    assert_eq!(moved.replaced, v1);
    assert_ne!(moved.version, v1);
    assert!(moved.state.resource("passes.vip").is_none());
    let founder = moved.state.resource("passes.founder").unwrap();
    assert_eq!(founder.id, "555");
    assert_eq!(
        founder.files.get("icon"),
        Some(&FileBinding::new("sha-icon", "987654", true))
    );
    // Nothing else changed.
    for label in ["experience", "passes.other", "badges.first"] {
        assert_eq!(moved.state.resource(label), before.resource(label));
    }
    assert_eq!(moved.state.resources.len(), before.resources.len());
    assert_eq!(moved.state.serial, before.serial + 1);
    assert_eq!(moved.state.written_by, "rollout 0.2.0");
    assert_eq!(moved.state.written_at, "2026-12-01T12:00:00Z");

    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.version, moved.version);
    assert_eq!(current.value, moved.state);
    // The old revision is kept, so the move can be rolled back.
    assert_eq!(store.read_version(&v1).await.unwrap(), Some(before));
    assert_eq!(store.history().await.unwrap().len(), 2);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn a_second_move_works_from_the_first_ones_result() {
    let (store, _, _) = stored().await;
    move_binding(&store, "passes.vip", "passes.founder", &options())
        .await
        .unwrap();
    let again = move_binding(&store, "passes.founder", "passes.vip", &options())
        .await
        .unwrap();
    assert_eq!(again.state.resource("passes.vip").unwrap().id, "555");
    assert!(again.state.resource("passes.founder").is_none());
    assert_eq!(store.history().await.unwrap().len(), 3);
}

#[tokio::test]
async fn an_address_that_is_not_bound_is_refused_and_nothing_is_written() {
    let (store, v1, before) = stored().await;
    let err = move_binding(&store, "passes.missing", "passes.founder", &options())
        .await
        .unwrap_err();
    assert_eq!(err, MoveError::NotBound("passes.missing".to_owned()));
    assert!(err.to_string().contains("`passes.missing` is not bound"));
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn there_being_no_state_at_all_means_the_address_is_not_bound() {
    let store = MemoryStore::new();
    let err = move_binding(&store, "passes.vip", "passes.founder", &options())
        .await
        .unwrap_err();
    assert_eq!(err, MoveError::NotBound("passes.vip".to_owned()));
    assert_eq!(store.read().await.unwrap(), None);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn an_address_that_is_already_bound_is_refused_and_nothing_is_written() {
    let (store, v1, before) = stored().await;
    let err = move_binding(&store, "passes.vip", "passes.other", &options())
        .await
        .unwrap_err();
    assert_eq!(err, MoveError::AlreadyBound("passes.other".to_owned()));
    assert!(err.to_string().contains("`passes.other` is already bound"));
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn addresses_in_different_sections_are_refused() {
    let (store, v1, before) = stored().await;
    let err = move_binding(&store, "passes.vip", "badges.vip", &options())
        .await
        .unwrap_err();
    assert!(matches!(err, MoveError::DifferentSections { .. }), "{err}");
    assert!(err.to_string().contains("different sections"));
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn a_singleton_cannot_be_moved_from_or_to() {
    let (store, v1, before) = stored().await;
    for (from, to, named) in [
        ("experience", "passes.vip2", "experience"),
        ("passes.vip", "experience", "experience"),
        ("passes.vip", "passes", "passes"),
        ("passes.vip", "passes.", "passes."),
    ] {
        let err = move_binding(&store, from, to, &options())
            .await
            .unwrap_err();
        assert_eq!(err, MoveError::NotLabelled(named.to_owned()), "{from} {to}");
        assert!(err.to_string().contains("cannot be moved"));
    }
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn moving_to_the_same_address_is_refused() {
    let (store, v1, before) = stored().await;
    let err = move_binding(&store, "passes.vip", "passes.vip", &options())
        .await
        .unwrap_err();
    assert_eq!(err, MoveError::SameAddress("passes.vip".to_owned()));
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn a_lock_held_by_someone_else_stops_the_move_and_is_left_alone() {
    let (store, v1, before) = stored().await;
    let held = acquire_lock(&store, "bob", 2_000, 300, Some("apply"))
        .await
        .unwrap();
    let err = move_binding(&store, "passes.vip", "passes.founder", &options())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        MoveError::Store(StoreError::Locked {
            holder: held.clone()
        })
    );
    // Bob's lock is still bob's, and the state is as it was.
    assert_eq!(store.read_lock().await.unwrap(), Some(held));
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(
        (current.version.as_str(), &current.value),
        (v1.as_str(), &before)
    );
    assert_eq!(store.history().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_lock_that_has_expired_is_taken_over_and_released() {
    let (store, _, _) = stored().await;
    acquire_lock(&store, "bob", 1_000, 300, None).await.unwrap();
    let moved = move_binding(&store, "passes.vip", "passes.founder", &options())
        .await
        .unwrap();
    assert!(moved.state.resource("passes.founder").is_some());
    assert_eq!(store.read_lock().await.unwrap(), None);
}

// Finding 3 (fourth review): a pending create and its binding are not separated.

/// The stored state of `stored()` with a create started and not recorded at each address given.
async fn stored_with_pending(addresses: &[&str]) -> (MemoryStore, String, State) {
    let store = MemoryStore::new();
    let mut state = State::new();
    state.bind("passes.vip", "555");
    state.bind("passes.other", "556");
    for address in addresses {
        state.add_pending(address, "2026-12-01T09:00:00Z");
    }
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let version = store.write(&state, None).await.unwrap();
    (store, version, state)
}

#[tokio::test]
async fn an_address_with_a_pending_create_cannot_be_moved() {
    // `passes.vip` is bound to the old item and a replacement may have made another: moving the
    // binding would leave the entry that guards against a second replacement at the old address.
    let (store, v1, before) = stored_with_pending(&["passes.vip"]).await;
    let error = move_binding(&store, "passes.vip", "passes.founder", &options())
        .await
        .unwrap_err();
    assert_eq!(error, MoveError::Pending("passes.vip".to_owned()));
    let text = error.to_string();
    assert!(text.contains("`passes.vip`"), "{text}");
    assert!(text.contains("outcome is not recorded"), "{text}");
    assert!(text.contains("rollout state bind passes.vip"), "{text}");
    assert!(text.contains("rollout state unbind passes.vip"), "{text}");
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn nothing_can_be_moved_onto_an_address_with_a_pending_create() {
    // `passes.founder` is not bound, but a create for it was started and its outcome is not
    // recorded: the moved binding would sit beside an entry that says another item may exist.
    let (store, v1, before) = stored_with_pending(&["passes.founder"]).await;
    let error = move_binding(&store, "passes.vip", "passes.founder", &options())
        .await
        .unwrap_err();
    assert_eq!(error, MoveError::Pending("passes.founder".to_owned()));
    assert!(error.to_string().contains("`passes.founder`"));
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn a_pending_create_with_no_binding_is_named_as_pending_not_as_unbound() {
    let (store, v1, before) = stored_with_pending(&["passes.ghost"]).await;
    let error = move_binding(&store, "passes.ghost", "passes.founder", &options())
        .await
        .unwrap_err();
    assert_eq!(error, MoveError::Pending("passes.ghost".to_owned()));
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn other_pending_creates_do_not_stop_a_move_and_stay_where_they_are() {
    let (store, _, _) = stored_with_pending(&["passes.other"]).await;
    let moved = move_binding(&store, "passes.vip", "passes.founder", &options())
        .await
        .unwrap();
    assert!(moved.state.is_pending("passes.other"));
    assert!(!moved.state.is_pending("passes.founder"));
    assert_eq!(moved.state.resource("passes.founder").unwrap().id, "555");
}

#[test]
fn renaming_in_a_state_refuses_a_pending_address_on_either_side() {
    for pending in ["passes.vip", "passes.founder"] {
        let mut state = State::new();
        state.bind("passes.vip", "555");
        state.add_pending(pending, "t");
        let before = state.clone();
        assert!(!state.rename("passes.vip", "passes.founder"), "{pending}");
        assert_eq!(state, before, "{pending}");
    }
}
