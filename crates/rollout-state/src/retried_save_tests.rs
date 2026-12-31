//! A save of state that is sent again after an attempt that may have been carried out (round 15, the
//! twelfth reading's finding 2).
//!
//! A save of state in a data store is a conditional PATCH, and the client treats a PATCH as safe to
//! repeat. When Roblox carries the first attempt out and answers 503 (or the connection drops after
//! the request arrived), the sender sends it again. The second attempt carries the etag from before
//! the first, which the first attempt made stale, and is refused (412). That refusal says nothing of
//! the save: it was made. The backend therefore reads the stored state and compares it with what it
//! sent. If it is that, the save was made. If it is not, nobody can say.

use std::sync::{Arc, OnceLock};

use rbx_web::client::{Client, Credentials, Secret};
use rbx_web::http::testing::{FakeClock, FakeTransport};
use rbx_web::http::{Method, RetryPolicy, Sender, TransportError};
use rbx_web::spec::Spec;
use serde_json::json;

use crate::{DataStoreBackend, DataStoreNames, State, StateStore, StoreError};

const UNIVERSE: &str = "123456789";
const KEY: &str = "sk-rollout-fake-api-key-retried-saves";
const ENTRY: &str =
    "https://apis.roblox.com/cloud/v2/universes/123456789/data-stores/rollout/entries/state";

fn spec() -> Arc<Spec> {
    static SPEC: OnceLock<Arc<Spec>> = OnceLock::new();
    Arc::clone(SPEC.get_or_init(|| Arc::new(Spec::embedded().unwrap())))
}

/// A backend whose sender retries as the binary's does: four attempts, and the waits go to a fake
/// clock.
fn retrying_backend() -> (DataStoreBackend<FakeTransport, FakeClock>, FakeTransport) {
    let transport = FakeTransport::new();
    let sender = Sender::new(transport.clone(), FakeClock::new(), RetryPolicy::default());
    let client = Arc::new(Client::new(
        spec(),
        sender,
        Credentials {
            api_key: Some(Secret::new(KEY)),
            cookie: None,
            ..rollout_web::no_credentials()
        },
    ));
    (
        DataStoreBackend::new(client, UNIVERSE, DataStoreNames::default()),
        transport,
    )
}

/// The state this run saves, at `serial`.
fn the_state_sent(serial: u64) -> State {
    let mut state = State::new();
    state.bind("passes.vip", "555");
    state.serial = serial;
    state.written_by = "rollout 0.1.0".to_owned();
    state.written_at = "2026-12-02T10:00:00Z".to_owned();
    state
}

fn methods(transport: &FakeTransport) -> Vec<Method> {
    transport.requests().iter().map(|r| r.method).collect()
}

#[tokio::test]
async fn a_save_carried_out_and_then_refused_on_its_retry_is_a_save_that_was_made() {
    let (backend, transport) = retrying_backend();
    let state = the_state_sent(2);
    // The first attempt is carried out and answered 503. The second carries the etag from before it.
    transport.push_json(503, json!({"message": "service unavailable"}));
    transport.push_json(412, json!({"code": "ABORTED", "message": "etag mismatch"}));
    // What the entry holds now: the state that was sent, at the version the first attempt made.
    transport.push_json(200, json!({"etag": "etag-2", "value": state.to_value()}));

    let version = backend.write(&state, Some("etag-1")).await.unwrap();

    assert_eq!(version, "etag-2");
    assert_eq!(
        methods(&transport),
        [Method::Patch, Method::Patch, Method::Get]
    );
    let requests = transport.requests();
    assert_eq!(
        requests[0].body, requests[1].body,
        "the retry is the first attempt again"
    );
    assert_eq!(requests[2].url, ENTRY);
    // It says so, once, for whoever is running the command.
    let notes = backend.take_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("was made"), "{}", notes[0]);
    assert!(
        backend.take_notes().is_empty(),
        "taking the notes empties them"
    );
}

#[tokio::test]
async fn the_same_when_the_first_attempts_answer_never_came() {
    // The request reached Roblox and was carried out, and the connection dropped before the answer.
    for error in [
        TransportError::Timeout,
        TransportError::Other("connection reset".to_owned()),
    ] {
        let (backend, transport) = retrying_backend();
        let state = the_state_sent(2);
        transport.push_error(error.clone());
        transport.push_json(412, json!({"message": "etag mismatch"}));
        transport.push_json(200, json!({"etag": "etag-2", "value": state.to_value()}));
        let version = backend.write(&state, Some("etag-1")).await.unwrap();
        assert_eq!(version, "etag-2", "{error:?}");
        assert_eq!(backend.take_notes().len(), 1, "{error:?}");
    }
}

#[tokio::test]
async fn a_state_that_is_not_the_one_sent_leaves_it_not_known() {
    // The first attempt may or may not have been carried out, and the entry holds another state now:
    // another writer saved after it, or instead of it.
    let (backend, transport) = retrying_backend();
    let state = the_state_sent(2);
    let other = the_state_sent(5);
    transport.push_json(503, json!({"message": "service unavailable"}));
    transport.push_json(412, json!({"message": "etag mismatch"}));
    transport.push_json(200, json!({"etag": "etag-9", "value": other.to_value()}));

    let error = backend.write(&state, Some("etag-1")).await.unwrap_err();

    match &error {
        StoreError::SaveUnknown {
            reason,
            another_state_stored,
        } => {
            assert!(*another_state_stored, "{error:?}");
            assert!(reason.contains("HTTP 412"), "{reason}");
            assert!(reason.contains("may have been carried out"), "{reason}");
            assert!(reason.contains("not the one this save sent"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        backend.take_notes().is_empty(),
        "nothing was found to have been made"
    );
}

#[tokio::test]
async fn a_stored_state_that_cannot_be_read_leaves_it_not_known() {
    // The entry is gone, or Roblox cannot say what it holds.
    let state = the_state_sent(2);
    let (backend, transport) = retrying_backend();
    transport.push_json(503, json!({"message": "service unavailable"}));
    transport.push_json(412, json!({"message": "etag mismatch"}));
    transport.push_json(404, json!({"message": "no entry"}));
    let gone = backend.write(&state, Some("etag-1")).await.unwrap_err();
    match &gone {
        StoreError::SaveUnknown {
            reason,
            another_state_stored,
        } => {
            assert!(!*another_state_stored, "{gone:?}");
            assert!(reason.contains("HTTP 412"), "{reason}");
            assert!(reason.contains("no state is stored"), "{reason}");
        }
        other => panic!("{other:?}"),
    }

    let (backend, transport) = retrying_backend();
    transport.push_json(503, json!({"message": "service unavailable"}));
    transport.push_json(412, json!({"message": "etag mismatch"}));
    for _ in 0..4 {
        transport.push_json(500, json!({"message": "internal error"}));
    }
    let unreadable = backend.write(&state, Some("etag-1")).await.unwrap_err();
    match &unreadable {
        StoreError::SaveUnknown {
            reason,
            another_state_stored,
        } => {
            assert!(!*another_state_stored, "{unreadable:?}");
            assert!(reason.contains("HTTP 412"), "{reason}");
            assert!(reason.contains("could not be read"), "{reason}");
            assert!(reason.contains("HTTP 500"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert!(backend.take_notes().is_empty());
}

#[tokio::test]
async fn a_conflict_on_the_first_attempt_is_still_a_refusal() {
    // Nothing came before it: the version was not the one expected, and nothing was carried out.
    let (backend, transport) = retrying_backend();
    let state = the_state_sent(2);
    transport.push_json(412, json!({"message": "etag mismatch"}));
    transport.push_json(
        200,
        json!({"etag": "etag-latest", "value": the_state_sent(5).to_value()}),
    );
    let error = backend.write(&state, Some("etag-1")).await.unwrap_err();
    assert_eq!(
        error,
        StoreError::Conflict {
            expected: Some("etag-1".to_owned()),
            found: Some("etag-latest".to_owned()),
        }
    );
    assert_eq!(methods(&transport), [Method::Patch, Method::Get]);
    assert!(backend.take_notes().is_empty());
}

#[tokio::test]
async fn a_conflict_that_follows_only_rate_limits_is_still_a_refusal() {
    // A 429 is Roblox saying that it did not do it.
    let (backend, transport) = retrying_backend();
    let state = the_state_sent(2);
    transport.push_json(429, json!({"message": "slow down"}));
    transport.push_json(412, json!({"message": "etag mismatch"}));
    transport.push_json(
        200,
        json!({"etag": "etag-latest", "value": state.to_value()}),
    );
    let error = backend.write(&state, Some("etag-1")).await.unwrap_err();
    // Even though the entry holds what was sent: nothing earlier could have made it, so the
    // conflict is the other writer's.
    assert_eq!(
        error,
        StoreError::Conflict {
            expected: Some("etag-1".to_owned()),
            found: Some("etag-latest".to_owned()),
        }
    );
    assert_eq!(
        methods(&transport),
        [Method::Patch, Method::Patch, Method::Get]
    );
    assert!(backend.take_notes().is_empty());
}

#[tokio::test]
async fn rate_limits_that_outlast_the_retries_after_a_server_error_leave_it_not_known() {
    let (backend, transport) = retrying_backend();
    let state = the_state_sent(2);
    transport.push_json(503, json!({"message": "service unavailable"}));
    for _ in 0..3 {
        transport.push_json(429, json!({"message": "slow down"}));
    }
    let error = backend.write(&state, Some("etag-1")).await.unwrap_err();
    match &error {
        StoreError::SaveUnknown {
            reason,
            another_state_stored,
        } => {
            assert!(!*another_state_stored);
            assert!(reason.contains("HTTP 429"), "{reason}");
            assert!(reason.contains("may have been carried out"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    // Nothing is asked of a store that is limiting the rate: the four attempts were all.
    assert_eq!(transport.requests().len(), 4);
}

#[tokio::test]
async fn a_refusal_after_a_server_error_that_is_not_a_conflict_leaves_it_not_known() {
    for status in [400u16, 401, 403, 404] {
        let (backend, transport) = retrying_backend();
        transport.push_json(503, json!({"message": "service unavailable"}));
        transport.push_json(status, json!({"message": "no"}));
        let error = backend
            .write(&the_state_sent(2), Some("etag-1"))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, StoreError::SaveUnknown { reason, .. } if reason.contains(&format!("HTTP {status}"))),
            "{status}: {error:?}"
        );
        assert_eq!(transport.requests().len(), 2, "{status}");
    }
}

#[tokio::test]
async fn a_server_error_or_a_lost_connection_on_every_attempt_leaves_it_not_known() {
    let (backend, transport) = retrying_backend();
    for _ in 0..4 {
        transport.push_json(503, json!({"message": "service unavailable"}));
    }
    let error = backend
        .write(&the_state_sent(2), Some("etag-1"))
        .await
        .unwrap_err();
    assert!(
        matches!(&error, StoreError::SaveUnknown { reason, another_state_stored: false } if reason.contains("HTTP 503")),
        "{error:?}"
    );

    let (backend, transport) = retrying_backend();
    for _ in 0..4 {
        transport.push_error(TransportError::Timeout);
    }
    let error = backend
        .write(&the_state_sent(2), Some("etag-1"))
        .await
        .unwrap_err();
    assert!(
        matches!(
            &error,
            StoreError::SaveUnknown {
                another_state_stored: false,
                ..
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn the_create_of_the_state_entry_answered_by_a_server_error_leaves_it_not_known() {
    // A create is never sent again, so there is no earlier attempt: the 503 is the answer, and it
    // says that the request may have been carried out.
    let (backend, transport) = retrying_backend();
    transport.push_json(503, json!({"message": "service unavailable"}));
    let error = backend.write(&the_state_sent(1), None).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::SaveUnknown { reason, .. } if reason.contains("HTTP 503")),
        "{error:?}"
    );
    assert_eq!(transport.requests().len(), 1);
}

#[tokio::test]
async fn a_refusal_that_nothing_earlier_could_have_changed_is_still_an_io_error() {
    // The key was refused, or the request was bad: Roblox did not do it, and no attempt came before
    // it. This is a failure that is known to have saved nothing.
    for status in [400u16, 401, 403] {
        let (backend, transport) = retrying_backend();
        transport.push_json(status, json!({"message": "no"}));
        let update = backend
            .write(&the_state_sent(2), Some("etag-1"))
            .await
            .unwrap_err();
        assert!(
            matches!(&update, StoreError::Io(text) if text.contains(&format!("HTTP {status}"))),
            "update {status}: {update:?}"
        );
        let (backend, transport) = retrying_backend();
        transport.push_json(status, json!({"message": "no"}));
        let create = backend.write(&the_state_sent(1), None).await.unwrap_err();
        assert!(
            matches!(&create, StoreError::Io(text) if text.contains(&format!("HTTP {status}"))),
            "create {status}: {create:?}"
        );
    }
    // An update of an entry that is not there is a conflict with nothing stored, as it was.
    let (backend, transport) = retrying_backend();
    transport.push_json(404, json!({"code": "NOT_FOUND", "message": "gone"}));
    let gone = backend
        .write(&the_state_sent(2), Some("etag-1"))
        .await
        .unwrap_err();
    assert_eq!(
        gone,
        StoreError::Conflict {
            expected: Some("etag-1".to_owned()),
            found: None,
        }
    );
}

#[tokio::test]
async fn an_ordinary_save_is_one_request_and_says_nothing() {
    let (backend, transport) = retrying_backend();
    let state = the_state_sent(2);
    transport.push_json(200, json!({"etag": "etag-2", "value": state.to_value()}));
    assert_eq!(
        backend.write(&state, Some("etag-1")).await.unwrap(),
        "etag-2"
    );
    assert_eq!(transport.requests().len(), 1);
    assert!(backend.take_notes().is_empty());
}

/// The fourteenth reading's `x5`. A save that was carried out and answered 200 with a body that
/// cannot be read (no etag, an empty one, no object) is a corrupt-answer error, and not
/// `SaveUnknown`: the store cannot tell the version the entry has now. It is what the answer to a
/// save looks like when the save was made, so a caller that changed other things for the save must
/// not take it for a save that was refused. Import does not; apply took it for one until round 17,
/// and now stops as it does for a `SaveUnknown`.
#[tokio::test]
async fn a_save_carried_out_whose_answer_cannot_be_read_is_a_corrupt_answer() {
    let state = the_state_sent(2);
    for (label, answer) in [
        ("no etag", json!({"value": state.to_value()})),
        (
            "an empty etag",
            json!({"etag": "", "value": state.to_value()}),
        ),
        (
            "an etag that is not text",
            json!({"etag": 7, "value": state.to_value()}),
        ),
        ("no object", json!(["not an object"])),
    ] {
        let (backend, transport) = retrying_backend();
        transport.push_json(200, answer);
        let saved = backend.write(&state, Some("etag-1")).await;
        assert!(
            matches!(saved, Err(StoreError::Corrupt(_))),
            "{label}: {saved:?}"
        );
        // It was answered, so it is not sent again.
        assert_eq!(methods(&transport), [Method::Patch], "{label}");
    }
}

#[tokio::test]
async fn a_save_that_was_retried_and_then_went_through_says_nothing_either() {
    // 503 on the first attempt, which was not carried out; the retry is accepted. Nothing to say.
    let (backend, transport) = retrying_backend();
    let state = the_state_sent(2);
    transport.push_json(503, json!({"message": "service unavailable"}));
    transport.push_json(200, json!({"etag": "etag-2", "value": state.to_value()}));
    assert_eq!(
        backend.write(&state, Some("etag-1")).await.unwrap(),
        "etag-2"
    );
    assert_eq!(transport.requests().len(), 2);
    assert!(backend.take_notes().is_empty());
}

#[tokio::test]
async fn notes_are_shared_by_the_clones_of_a_backend() {
    let (backend, transport) = retrying_backend();
    let state = the_state_sent(2);
    transport.push_json(503, json!({"message": "service unavailable"}));
    transport.push_json(412, json!({"message": "etag mismatch"}));
    transport.push_json(200, json!({"etag": "etag-2", "value": state.to_value()}));
    let copy = backend.clone();
    copy.write(&state, Some("etag-1")).await.unwrap();
    assert_eq!(backend.take_notes().len(), 1);
}
