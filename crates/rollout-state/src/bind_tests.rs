use crate::{
    BindError, FileBinding, MemoryStore, RollbackOptions, State, StateStore, StoreError,
    acquire_lock, bind_binding, rebind_binding, unbind_binding,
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

/// A store holding one saved state: the experience, and an asset with a file.
async fn stored() -> (MemoryStore, String, State) {
    let store = MemoryStore::new();
    let mut state = State::new();
    state.bind("experience", "100");
    state.bind("assets.logo", "555");
    assert!(state.bind_file(
        "assets.logo",
        "file",
        FileBinding::new("sha-file", "3", false)
    ));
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
async fn bind_records_the_id_and_saves_a_new_revision() {
    let (store, v1, before) = stored().await;
    let bound = bind_binding(&store, "assets.banner", "123456", &options())
        .await
        .unwrap();
    assert_eq!(bound.id, "123456");
    assert_eq!(bound.replaced.as_deref(), Some(v1.as_str()));
    assert_ne!(bound.version, v1);
    assert_eq!(bound.state.resource("assets.banner").unwrap().id, "123456");
    assert!(
        bound
            .state
            .resource("assets.banner")
            .unwrap()
            .files
            .is_empty()
    );
    // Nothing else changed.
    for label in ["experience", "assets.logo"] {
        assert_eq!(bound.state.resource(label), before.resource(label));
    }
    assert_eq!(bound.state.serial, before.serial + 1);
    assert_eq!(bound.state.written_by, "rollout 0.2.0");
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.version, bound.version);
    assert_eq!(current.value, bound.state);
    // The old revision is kept, so the bind can be rolled back.
    assert_eq!(store.read_version(&v1).await.unwrap(), Some(before));
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn bind_with_no_state_yet_starts_one() {
    let store = MemoryStore::new();
    let bound = bind_binding(&store, "assets.logo", " 42 ", &options())
        .await
        .unwrap();
    assert_eq!(bound.replaced, None);
    assert_eq!(bound.id, "42");
    assert_eq!(bound.state.resource("assets.logo").unwrap().id, "42");
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.value, bound.state);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn bind_refuses_an_address_that_is_bound_and_says_to_unbind_first() {
    let (store, v1, before) = stored().await;
    let err = bind_binding(&store, "assets.logo", "999", &options())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        BindError::AlreadyBound {
            address: "assets.logo".to_owned(),
            id: "555".to_owned()
        }
    );
    let text = err.to_string();
    assert!(text.contains("already bound to 555"), "{text}");
    assert!(text.contains("rollout state unbind assets.logo"), "{text}");
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn bind_refuses_an_address_without_a_section_and_a_label() {
    let (store, v1, before) = stored().await;
    for address in ["experience", "assets", "assets.", ".logo", ""] {
        let err = bind_binding(&store, address, "1", &options())
            .await
            .unwrap_err();
        assert_eq!(err, BindError::NotLabelled(address.to_owned()), "{address}");
    }
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn bind_refuses_an_empty_id() {
    let (store, v1, before) = stored().await;
    for id in ["", "   "] {
        let err = bind_binding(&store, "assets.banner", id, &options())
            .await
            .unwrap_err();
        assert_eq!(err, BindError::EmptyId);
    }
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn bind_stopped_by_a_lock_held_by_someone_else_leaves_it_alone() {
    let (store, v1, before) = stored().await;
    let held = acquire_lock(&store, "bob", 2_000, 300, Some("apply"))
        .await
        .unwrap();
    let err = bind_binding(&store, "assets.banner", "1", &options())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        BindError::Store(StoreError::Locked {
            holder: held.clone()
        })
    );
    assert_eq!(store.read_lock().await.unwrap(), Some(held));
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(
        (current.version.as_str(), &current.value),
        (v1.as_str(), &before)
    );
    assert_eq!(store.history().await.unwrap().len(), 1);
}

#[tokio::test]
async fn bind_takes_over_an_expired_lock_and_releases_it() {
    let (store, _, _) = stored().await;
    acquire_lock(&store, "bob", 1_000, 300, None).await.unwrap();
    let bound = bind_binding(&store, "assets.banner", "1", &options())
        .await
        .unwrap();
    assert!(bound.state.resource("assets.banner").is_some());
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn unbind_forgets_the_binding_and_its_files_and_saves_a_new_revision() {
    let (store, v1, before) = stored().await;
    let forgot = unbind_binding(&store, "assets.logo", &options())
        .await
        .unwrap();
    assert_eq!(forgot.id, "555");
    assert_eq!(forgot.replaced.as_deref(), Some(v1.as_str()));
    assert!(forgot.state.resource("assets.logo").is_none());
    assert_eq!(
        forgot.state.resource("experience"),
        before.resource("experience")
    );
    assert_eq!(forgot.state.serial, before.serial + 1);
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.value, forgot.state);
    assert_eq!(store.read_version(&v1).await.unwrap(), Some(before));
    assert_eq!(store.history().await.unwrap().len(), 2);
    assert_eq!(store.read_lock().await.unwrap(), None);
    // And the label can be bound again, to something else.
    let again = bind_binding(&store, "assets.logo", "777", &options())
        .await
        .unwrap();
    assert_eq!(again.state.resource("assets.logo").unwrap().id, "777");
}

#[tokio::test]
async fn unbind_refuses_an_address_that_is_not_bound() {
    let (store, v1, before) = stored().await;
    let err = unbind_binding(&store, "assets.missing", &options())
        .await
        .unwrap_err();
    assert_eq!(err, BindError::NotBound("assets.missing".to_owned()));
    assert!(err.to_string().contains("`assets.missing` is not bound"));
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn unbind_with_no_state_at_all_means_not_bound() {
    let store = MemoryStore::new();
    let err = unbind_binding(&store, "assets.logo", &options())
        .await
        .unwrap_err();
    assert_eq!(err, BindError::NotBound("assets.logo".to_owned()));
    assert_eq!(store.read().await.unwrap(), None);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn unbind_refuses_a_singleton() {
    let (store, v1, before) = stored().await;
    for address in ["experience", "assets"] {
        let err = unbind_binding(&store, address, &options())
            .await
            .unwrap_err();
        assert_eq!(err, BindError::NotLabelled(address.to_owned()));
    }
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn unbind_stopped_by_a_lock_held_by_someone_else_leaves_it_alone() {
    let (store, v1, before) = stored().await;
    let held = acquire_lock(&store, "bob", 2_000, 300, Some("apply"))
        .await
        .unwrap();
    let err = unbind_binding(&store, "assets.logo", &options())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        BindError::Store(StoreError::Locked {
            holder: held.clone()
        })
    );
    assert_eq!(store.read_lock().await.unwrap(), Some(held));
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(
        (current.version.as_str(), &current.value),
        (v1.as_str(), &before)
    );
}

#[tokio::test]
async fn the_lock_is_released_after_every_unbind_path() {
    let (store, _, _) = stored().await;
    unbind_binding(&store, "assets.logo", &options())
        .await
        .unwrap();
    assert_eq!(store.read_lock().await.unwrap(), None);
    let _ = unbind_binding(&store, "assets.logo", &options()).await;
    assert_eq!(store.read_lock().await.unwrap(), None);
}

// Round 11, fix 2: binding over a binding is replacing it, and is said.

#[tokio::test]
async fn rebind_replaces_the_binding_drops_its_files_and_says_which_id_it_replaced() {
    let (store, v1, before) = stored().await;
    let bound = rebind_binding(&store, "assets.logo", "999", &options())
        .await
        .unwrap();
    assert_eq!(bound.id, "999");
    assert_eq!(bound.previous_id.as_deref(), Some("555"));
    assert!(!bound.cleared_pending);
    assert_eq!(bound.replaced.as_deref(), Some(v1.as_str()));
    let logo = bound.state.resource("assets.logo").unwrap();
    assert_eq!(logo.id, "999");
    // The file bindings were the old item's, and are not carried over to the new one.
    assert!(logo.files.is_empty(), "{:?}", logo.files);
    assert_eq!(
        bound.state.resource("experience"),
        before.resource("experience")
    );
    assert_eq!(bound.state.serial, before.serial + 1);
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.value, bound.state);
    // The old revision is kept, so the replaced binding is not lost to a person who looks.
    assert_eq!(store.read_version(&v1).await.unwrap(), Some(before));
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn rebind_of_an_address_that_is_not_bound_is_a_bind_and_replaces_nothing() {
    let (store, _, _) = stored().await;
    let bound = rebind_binding(&store, "assets.banner", "123456", &options())
        .await
        .unwrap();
    assert_eq!(bound.previous_id, None);
    assert_eq!(bound.state.resource("assets.banner").unwrap().id, "123456");
}

#[tokio::test]
async fn rebind_to_the_id_the_address_has_is_still_refused() {
    // Nothing would be replaced, and there is no started create to settle: it is already so.
    let (store, v1, before) = stored().await;
    let err = rebind_binding(&store, "assets.logo", "555", &options())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        BindError::AlreadyBound {
            address: "assets.logo".to_owned(),
            id: "555".to_owned()
        }
    );
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn bind_refuses_an_address_bound_to_another_id_and_the_text_names_the_old_item() {
    let (store, v1, before) = stored().await;
    let err = bind_binding(&store, "assets.logo", "999", &options())
        .await
        .unwrap_err();
    let text = err.to_string();
    assert!(text.contains("already bound to 555"), "{text}");
    assert!(text.contains("rollout state unbind assets.logo"), "{text}");
    assert!(
        text.contains("pass --force to replace the binding"),
        "{text}"
    );
    assert!(text.contains("555 stays on Roblox, unmanaged"), "{text}");
    assert_unchanged(&store, &v1, &before).await;
}

// Round 15, fix 2 (the twelfth review's finding 3): `state bind` let two addresses of one section be
// bound to one item, and taking out the one removed the item the other still wanted.

#[tokio::test]
async fn bind_refuses_an_id_another_address_of_the_section_is_bound_to_and_names_it() {
    // `assets.logo` is bound to 555; `assets.banner` is not bound to anything.
    let (store, v1, before) = stored().await;
    let err = bind_binding(&store, "assets.banner", "555", &options())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        BindError::BoundElsewhere {
            address: "assets.banner".to_owned(),
            id: "555".to_owned(),
            other: "assets.logo".to_owned(),
            pending: false,
            in_project: false,
        }
    );
    let text = err.to_string();
    assert!(
        text.contains("`assets.logo` is bound to 555 already"),
        "{text}"
    );
    assert!(text.contains("two labels stand for one item"), "{text}");
    assert!(
        text.contains("run `rollout state mv assets.logo assets.banner`"),
        "{text}"
    );
    assert!(text.contains("pass --force"), "{text}");
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn the_refusal_for_an_address_with_a_started_create_says_to_clear_its_record() {
    // The create of `assets.banner` was started and never recorded, and Roblox has the item: it is
    // bound under `assets.logo`. The record is the one to clear, not a second binding to make.
    let store = MemoryStore::new();
    let mut state = State::new();
    state.bind("assets.logo", "555");
    state.add_pending("assets.banner", "2026-12-01T10:00:00Z");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    store.write(&state, None).await.unwrap();
    let err = bind_binding(&store, "assets.banner", "555", &options())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        BindError::BoundElsewhere {
            address: "assets.banner".to_owned(),
            id: "555".to_owned(),
            other: "assets.logo".to_owned(),
            pending: true,
            in_project: false,
        }
    );
    let text = err.to_string();
    assert!(
        text.contains("clear the record with `rollout state unbind assets.banner`"),
        "{text}"
    );
    assert!(!text.contains("rollout state mv"), "{text}");
    // Nothing changed, and the entry is still there.
    let current = store.read().await.unwrap().unwrap().value;
    assert!(current.is_pending("assets.banner"));
    assert!(current.resource("assets.banner").is_none());
    assert_eq!(store.read_lock().await.unwrap(), None);
}

// Round 16, fix 2 (the thirteenth review's finding 2): the record of a create that was started is
// what to clear, but a label that is in the project still is to leave it first.

/// The refusal for `assets.banner`, whose create was started and never recorded, when `assets.logo`
/// has the item.
async fn refusal_for_a_waiting_banner() -> BindError {
    let store = MemoryStore::new();
    let mut state = State::new();
    state.bind("assets.logo", "555");
    state.add_pending("assets.banner", "2026-12-01T10:00:00Z");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    store.write(&state, None).await.unwrap();
    bind_binding(&store, "assets.banner", "555", &options())
        .await
        .unwrap_err()
}

#[tokio::test]
async fn the_library_does_not_see_the_project_and_gives_the_advice_it_gave_before() {
    let err = refusal_for_a_waiting_banner().await;
    assert!(
        matches!(
            &err,
            BindError::BoundElsewhere {
                in_project: false,
                ..
            }
        ),
        "{err:?}"
    );
    let text = err.to_string();
    assert!(
        text.contains("clear the record with `rollout state unbind assets.banner`"),
        "{text}"
    );
    assert!(!text.contains("still in rollout.yml"), "{text}");
}

#[tokio::test]
async fn a_caller_that_sees_the_label_in_the_project_is_told_to_take_it_out_first_and_why() {
    let err = refusal_for_a_waiting_banner()
        .await
        .with_address_in_project(true);
    let text = err.to_string();
    // What the record is, as before.
    assert!(
        text.contains("`assets.logo` is bound to 555 already"),
        "{text}"
    );
    assert!(
        text.contains("its record is what to clear, with `rollout state unbind assets.banner`"),
        "{text}"
    );
    // The label is to leave rollout.yml first, and the reason is said: the next apply creates it again.
    assert!(
        text.contains("`assets.banner` is still in rollout.yml, so take it out of the file first"),
        "{text}"
    );
    assert!(text.contains("the next apply creates it again"), "{text}");
    assert!(
        text.contains("apply refuses to bind a second time"),
        "{text}"
    );
    // The way to move the binding, for a person who wants the item under this label.
    assert!(
        text.contains("run `rollout state mv assets.logo assets.banner`"),
        "{text}"
    );
    assert!(text.contains("pass --force"), "{text}");
    // And saying it is not saying it was not in the project.
    let back = err.with_address_in_project(false).to_string();
    assert!(!back.contains("still in rollout.yml"), "{back}");
}

#[tokio::test]
async fn the_project_changes_nothing_for_a_refusal_that_has_no_waiting_create() {
    // The advice for an address with no create waiting is to move the binding, whatever the project
    // says.
    let (store, _, _) = stored().await;
    let err = bind_binding(&store, "assets.banner", "555", &options())
        .await
        .unwrap_err();
    let named = err.clone().with_address_in_project(true);
    assert_eq!(named.to_string(), err.to_string());
    assert!(
        named
            .to_string()
            .contains("run `rollout state mv assets.logo assets.banner`"),
        "{named}"
    );
    // Another refusal is not touched at all.
    let already = BindError::AlreadyBound {
        address: "assets.logo".to_owned(),
        id: "555".to_owned(),
    };
    assert_eq!(already.clone().with_address_in_project(true), already);
}

#[tokio::test]
async fn rebind_binds_it_all_the_same_and_says_which_address_shares_the_item() {
    let (store, v1, before) = stored().await;
    let bound = rebind_binding(&store, "assets.banner", "555", &options())
        .await
        .unwrap();
    assert_eq!(bound.shared_with.as_deref(), Some("assets.logo"));
    assert_eq!(bound.previous_id, None);
    assert_eq!(bound.state.resource("assets.banner").unwrap().id, "555");
    // The other address is as it was, with its file binding.
    assert_eq!(
        bound.state.resource("assets.logo"),
        before.resource("assets.logo")
    );
    assert_eq!(bound.replaced.as_deref(), Some(v1.as_str()));
    let current = store.read().await.unwrap().unwrap();
    assert_eq!(current.value, bound.state);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn an_id_bound_in_another_section_is_not_in_the_way() {
    // Sections are the kinds: a pass and an asset with the same number are two different items.
    let (store, _, _) = stored().await;
    let bound = bind_binding(&store, "passes.vip", "555", &options())
        .await
        .unwrap();
    assert_eq!(bound.shared_with, None);
    assert_eq!(bound.state.resource("passes.vip").unwrap().id, "555");
    assert_eq!(bound.state.resource("assets.logo").unwrap().id, "555");
}

#[tokio::test]
async fn a_bind_that_shares_nothing_says_nothing_of_sharing() {
    let (store, _, _) = stored().await;
    let bound = bind_binding(&store, "assets.banner", "123456", &options())
        .await
        .unwrap();
    assert_eq!(bound.shared_with, None);
    let forced = rebind_binding(&store, "assets.other", "777", &options())
        .await
        .unwrap();
    assert_eq!(forced.shared_with, None);
}

#[tokio::test]
async fn the_address_that_holds_the_id_is_not_another_address() {
    // Binding an address to the ID it has is "already bound", as it was, not "bound elsewhere".
    let (store, v1, before) = stored().await;
    let err = bind_binding(&store, "assets.logo", "555", &options())
        .await
        .unwrap_err();
    assert_eq!(
        err,
        BindError::AlreadyBound {
            address: "assets.logo".to_owned(),
            id: "555".to_owned()
        }
    );
    assert_unchanged(&store, &v1, &before).await;
}

#[tokio::test]
async fn moving_a_binding_with_unbind_and_bind_is_not_refused() {
    // The way to give an item another label: forget the first, then bind the second.
    let (store, _, _) = stored().await;
    unbind_binding(&store, "assets.logo", &options())
        .await
        .unwrap();
    let bound = bind_binding(&store, "assets.banner", "555", &options())
        .await
        .unwrap();
    assert_eq!(bound.shared_with, None);
    assert!(bound.state.resource("assets.logo").is_none());
}

#[tokio::test]
async fn the_refusal_is_for_the_first_address_in_the_sections_order_when_several_hold_the_id() {
    let store = MemoryStore::new();
    let mut state = State::new();
    state.bind("assets.b", "555");
    state.bind("assets.a", "555");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    store.write(&state, None).await.unwrap();
    let err = bind_binding(&store, "assets.c", "555", &options())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, BindError::BoundElsewhere { other, .. } if other == "assets.a"),
        "{err:?}"
    );
}
