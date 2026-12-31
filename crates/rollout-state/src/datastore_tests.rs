use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rbx_web::client::{Client, Credentials, Secret};
use rbx_web::http::testing::{FakeClock, FakeTransport};
use rbx_web::http::{Body, Method, RetryPolicy, Sender};
use rbx_web::spec::Spec;
use serde_json::json;

use crate::datastore::{WriteFailure, classify_write_failure};
use crate::{
    DataStoreBackend, DataStoreNames, LockRecord, Revision, State, StateError, StateStore,
    StoreError, Versioned, acquire_lock, release_lock,
};

const UNIVERSE: &str = "123456789";
const FAKE_API_KEY: &str = "sk-rollout-fake-api-key-987654321";

#[test]
fn advertised_operations_resolve_and_cover_state_locks_and_history() {
    let spec = embedded_spec();
    let operations: Vec<_> = crate::DATA_STORE_OPERATIONS
        .iter()
        .map(|id| spec.operation(id).unwrap())
        .collect();
    assert_eq!(operations.len(), 5);
    let methods: Vec<_> = crate::DATA_STORE_OPERATIONS
        .iter()
        .map(|id| id.split_once(' ').unwrap().0)
        .collect();
    assert_eq!(methods, ["GET", "POST", "PATCH", "DELETE", "GET"]);
    assert!(crate::DATA_STORE_OPERATIONS[4].ends_with(":listRevisions"));
    for operation in operations {
        let transport = operation
            .transports
            .iter()
            .find(|t| t.auth.api_key)
            .unwrap();
        assert!(!transport.scopes.is_empty(), "{}", operation.id);
    }
}

fn embedded_spec() -> Arc<Spec> {
    static SPEC: OnceLock<Arc<Spec>> = OnceLock::new();
    Arc::clone(SPEC.get_or_init(|| Arc::new(Spec::embedded().unwrap())))
}

fn test_policy() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 1,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        max_retry_after: Duration::ZERO,
    }
}

fn make_backend(
    names: DataStoreNames,
) -> (DataStoreBackend<FakeTransport, FakeClock>, FakeTransport) {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    let sender = Sender::new(transport.clone(), clock, test_policy());
    let credentials = Credentials {
        api_key: Some(Secret::new(FAKE_API_KEY)),
        cookie: None,
        ..rollout_web::no_credentials()
    };
    let client = Arc::new(Client::new(embedded_spec(), sender, credentials));
    let backend = DataStoreBackend::new(client, UNIVERSE, names);
    (backend, transport)
}

fn default_backend() -> (DataStoreBackend<FakeTransport, FakeClock>, FakeTransport) {
    make_backend(DataStoreNames::default())
}

fn sample_state(serial: u64) -> State {
    let mut state = State::new();
    state.bind("places.start", "508693446");
    state.serial = serial;
    state.written_by = "rollout 0.1.0".to_owned();
    state.written_at = "2026-12-01T10:00:00Z".to_owned();
    state
}

fn base_url(data_store: &str) -> String {
    format!("https://apis.roblox.com/cloud/v2/universes/{UNIVERSE}/data-stores/{data_store}")
}

#[test]
fn classify_write_failure_rules_and_casing() {
    // 409 and 412 are always Conflict.
    assert_eq!(
        classify_write_failure(409, None, ""),
        WriteFailure::Conflict
    );
    assert_eq!(
        classify_write_failure(412, Some("FAILED_PRECONDITION"), "etag mismatch"),
        WriteFailure::Conflict
    );

    // 404 is always NotFound.
    assert_eq!(
        classify_write_failure(404, Some("NOT_FOUND"), "entry not found"),
        WriteFailure::NotFound
    );

    // 400 is Conflict when code or message matches ALREADY_EXISTS, ABORTED, or "already exists"
    // in upper, lower, or mixed case.
    for token in [
        "ALREADY_EXISTS",
        "already_exists",
        "Already_Exists",
        "ABORTED",
        "aborted",
        "AbOrTeD",
        "ALREADY EXISTS",
        "already exists",
        "Entry Already Exists in store",
    ] {
        assert_eq!(
            classify_write_failure(400, Some(token), "generic error"),
            WriteFailure::Conflict,
            "expected Conflict for code={token:?}"
        );
        assert_eq!(
            classify_write_failure(400, None, token),
            WriteFailure::Conflict,
            "expected Conflict for message={token:?}"
        );
    }

    // 400 without a matching code or message is Other.
    assert_eq!(
        classify_write_failure(400, Some("INVALID_ARGUMENT"), "invalid entry id"),
        WriteFailure::Other
    );

    // Non-400/404/409/412 statuses are Other even if their text mentions conflict phrases.
    for status in [401, 403, 429, 500, 503] {
        assert_eq!(
            classify_write_failure(status, Some("ALREADY_EXISTS"), "already exists"),
            WriteFailure::Other,
            "expected Other for status={status}"
        );
    }
}

#[tokio::test]
async fn read_returns_state_and_etag() {
    let (backend, transport) = default_backend();
    let state = sample_state(3);
    transport.push_json(
        200,
        json!({
            "path": "universes/123456789/data-stores/rollout/entries/state",
            "etag": "etag-v3",
            "revisionId": "rev-3",
            "revisionCreateTime": "2026-12-01T10:00:00Z",
            "value": state.to_value(),
        }),
    );

    let loaded = backend.read().await.unwrap();
    assert_eq!(
        loaded,
        Some(Versioned {
            value: state,
            version: "etag-v3".to_owned(),
        })
    );

    let requests = transport.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::Get);
    assert_eq!(
        requests[0].url,
        format!("{}/entries/state", base_url("rollout"))
    );
    assert_eq!(requests[0].body, None);
}

#[tokio::test]
async fn read_returns_none_on_404() {
    let (backend, transport) = default_backend();
    transport.push_json(404, json!({ "code": "NOT_FOUND", "message": "not found" }));

    assert_eq!(backend.read().await.unwrap(), None);
    assert_eq!(transport.requests().len(), 1);
}

#[tokio::test]
async fn read_rejects_missing_or_non_object_value_as_corrupt() {
    let cases = [
        json!({ "etag": "e1" }),
        json!({ "etag": "e1", "value": "not-an-object" }),
        json!({ "etag": "e1", "value": [1, 2, 3] }),
        json!({ "etag": "e1", "value": 42 }),
        json!({ "etag": "e1", "value": null }),
    ];

    for payload in cases {
        let (backend, transport) = default_backend();
        transport.push_json(200, payload);
        let err = backend.read().await.unwrap_err();
        assert!(
            matches!(err, StoreError::Corrupt(_)),
            "expected Corrupt, got {err:?}"
        );
    }
}

#[tokio::test]
async fn read_rejects_missing_or_empty_etag_as_corrupt() {
    let state_value = sample_state(1).to_value();
    let cases = [
        json!({ "value": state_value }),
        json!({ "etag": "", "value": state_value }),
        json!({ "etag": 123, "value": state_value }),
        json!(["not-an-object"]),
    ];

    for payload in cases {
        let (backend, transport) = default_backend();
        transport.push_json(200, payload);
        let err = backend.read().await.unwrap_err();
        assert!(
            matches!(err, StoreError::Corrupt(_)),
            "expected Corrupt, got {err:?}"
        );
    }
}

#[tokio::test]
async fn read_maps_500_to_io_error() {
    let (backend, transport) = default_backend();
    transport.push_json(500, json!({ "message": "internal server error" }));

    let err = backend.read().await.unwrap_err();
    assert!(matches!(err, StoreError::Io(_)), "expected Io, got {err:?}");
}

#[tokio::test]
async fn read_propagates_newer_state_format_error() {
    let (backend, transport) = default_backend();
    transport.push_json(
        200,
        json!({
            "etag": "etag-future",
            "value": { "format": 99 }
        }),
    );

    let err = backend.read().await.unwrap_err();
    assert_eq!(
        err,
        StoreError::State(StateError::NewerFormat {
            found: 99,
            supported: crate::FORMAT,
        })
    );
}

#[tokio::test]
async fn write_create_sends_post_with_id_query_and_returns_etag() {
    let (backend, transport) = default_backend();
    let state = sample_state(1);
    transport.push_json(
        200,
        json!({
            "etag": "etag-new-1",
            "revisionId": "rev-1",
            "revisionCreateTime": "2026-12-01T10:00:00Z",
            "value": state.to_value(),
        }),
    );

    let version = backend.write(&state, None).await.unwrap();
    assert_eq!(version, "etag-new-1");

    let requests = transport.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::Post);
    assert_eq!(
        requests[0].url,
        format!("{}/entries?id=state", base_url("rollout"))
    );
    assert_eq!(
        requests[0].body,
        Some(Body::Json(json!({ "value": state.to_value() })))
    );
}

#[tokio::test]
async fn write_create_409_fetches_current_etag_for_conflict() {
    let (backend, transport) = default_backend();
    let state = sample_state(1);
    transport.push_json(
        409,
        json!({ "code": "ALREADY_EXISTS", "message": "exists" }),
    );
    transport.push_json(
        200,
        json!({
            "etag": "etag-live",
            "value": state.to_value(),
        }),
    );

    let err = backend.write(&state, None).await.unwrap_err();
    assert_eq!(
        err,
        StoreError::Conflict {
            expected: None,
            found: Some("etag-live".to_owned()),
        }
    );

    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, Method::Post);
    assert_eq!(
        requests[0].url,
        format!("{}/entries?id=state", base_url("rollout"))
    );
    assert_eq!(requests[1].method, Method::Get);
    assert_eq!(
        requests[1].url,
        format!("{}/entries/state", base_url("rollout"))
    );
}

#[tokio::test]
async fn write_create_400_already_exists_with_failed_followup_reports_found_none() {
    let (backend, transport) = default_backend();
    let state = sample_state(1);
    transport.push_json(
        400,
        json!({ "code": "ALREADY_EXISTS", "message": "entry already exists" }),
    );
    transport.push_json(500, json!({ "message": "temporary outage" }));

    let err = backend.write(&state, None).await.unwrap_err();
    assert_eq!(
        err,
        StoreError::Conflict {
            expected: None,
            found: None,
        }
    );
    assert_eq!(transport.requests().len(), 2);
}

#[tokio::test]
async fn write_update_sends_patch_with_etag_and_value() {
    let (backend, transport) = default_backend();
    let state = sample_state(2);
    transport.push_json(
        200,
        json!({
            "etag": "etag-2",
            "revisionId": "rev-2",
            "revisionCreateTime": "2026-12-01T10:05:00Z",
            "value": state.to_value(),
        }),
    );

    let version = backend.write(&state, Some("etag-1")).await.unwrap();
    assert_eq!(version, "etag-2");

    let requests = transport.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::Patch);
    assert_eq!(
        requests[0].url,
        format!("{}/entries/state", base_url("rollout"))
    );
    assert_eq!(
        requests[0].body,
        Some(Body::Json(json!({
            "etag": "etag-1",
            "value": state.to_value(),
        })))
    );
}

#[tokio::test]
async fn write_update_409_and_412_report_conflict_with_both_versions() {
    let state = sample_state(2);
    for status in [409u16, 412u16] {
        let (backend, transport) = default_backend();
        transport.push_json(status, json!({ "message": "etag mismatch" }));
        transport.push_json(
            200,
            json!({
                "etag": "etag-latest",
                "value": state.to_value(),
            }),
        );

        let err = backend.write(&state, Some("etag-stale")).await.unwrap_err();
        assert_eq!(
            err,
            StoreError::Conflict {
                expected: Some("etag-stale".to_owned()),
                found: Some("etag-latest".to_owned()),
            },
            "unexpected error for status={status}"
        );

        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].method, Method::Patch);
        assert_eq!(requests[1].method, Method::Get);
    }
}

#[tokio::test]
async fn write_update_404_reports_conflict_with_found_none() {
    let (backend, transport) = default_backend();
    let state = sample_state(2);
    transport.push_json(404, json!({ "code": "NOT_FOUND", "message": "gone" }));

    let err = backend.write(&state, Some("etag-1")).await.unwrap_err();
    assert_eq!(
        err,
        StoreError::Conflict {
            expected: Some("etag-1".to_owned()),
            found: None,
        }
    );

    // 404 on update does not need a follow-up GET.
    let requests = transport.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::Patch);
}

#[tokio::test]
async fn write_update_500_is_a_save_whose_outcome_is_not_known() {
    // Round 15: a server that failed may have written before it did. It used to be an I/O error
    // like any other, which the binary told from a refusal by the text of the status.
    let (backend, transport) = default_backend();
    let state = sample_state(2);
    transport.push_json(500, json!({ "message": "server blew up" }));

    let err = backend.write(&state, Some("etag-1")).await.unwrap_err();
    assert!(
        matches!(&err, StoreError::SaveUnknown { reason, another_state_stored: false } if reason.contains("HTTP 500")),
        "expected SaveUnknown, got {err:?}"
    );
}

#[tokio::test]
async fn lock_read_present_absent_and_corrupt() {
    let (backend, transport) = default_backend();
    transport.push_json(
        200,
        json!({
            "etag": "lock-etag-1",
            "value": {
                "owner": "alice",
                "acquiredAt": 1000,
                "expiresAt": 1300,
                "note": "deploy"
            }
        }),
    );
    transport.push_json(
        200,
        json!({
            "etag": "lock-etag-2",
            "value": {
                "owner": "bob",
                "acquiredAt": 2000,
                "expiresAt": 2600
            }
        }),
    );
    transport.push_json(404, json!({ "message": "not found" }));
    transport.push_json(
        200,
        json!({
            "etag": "lock-etag-bad",
            "value": { "owner": "alice" }
        }),
    );

    let first = backend.read_lock().await.unwrap();
    assert_eq!(
        first,
        Some(LockRecord {
            owner: "alice".to_owned(),
            acquired_at: 1000,
            expires_at: 1300,
            note: Some("deploy".to_owned()),
        })
    );

    let second = backend.read_lock().await.unwrap();
    assert_eq!(
        second,
        Some(LockRecord {
            owner: "bob".to_owned(),
            acquired_at: 2000,
            expires_at: 2600,
            note: None,
        })
    );

    assert_eq!(backend.read_lock().await.unwrap(), None);

    let corrupt = backend.read_lock().await.unwrap_err();
    assert!(
        matches!(corrupt, StoreError::LockDamaged(_)),
        "expected LockDamaged, got {corrupt:?}"
    );

    let requests = transport.requests();
    assert_eq!(requests.len(), 4);
    for req in requests {
        assert_eq!(req.method, Method::Get);
        assert_eq!(req.url, format!("{}/entries/lock", base_url("rollout")));
        assert_eq!(req.body, None);
    }
}

#[tokio::test]
async fn lock_create_success_and_conflicts() {
    let (backend, transport) = default_backend();
    let lock = LockRecord {
        owner: "alice".to_owned(),
        acquired_at: 1000,
        expires_at: 1300,
        note: Some("deploy".to_owned()),
    };

    transport.push_json(200, json!({ "etag": "lock-e1", "value": {} }));
    // A create that finds the entry there looks at what it holds: a lock that is live.
    transport.push_json(409, json!({ "message": "conflict" }));
    transport.push_json(200, lock_response("bob", "lock-e1", 1300));
    transport.push_json(
        400,
        json!({ "code": "ALREADY_EXISTS", "message": "lock already exists" }),
    );
    transport.push_json(200, lock_response("bob", "lock-e1", 1300));

    assert!(backend.create_lock(&lock).await.unwrap());
    assert!(!backend.create_lock(&lock).await.unwrap());
    assert!(!backend.create_lock(&lock).await.unwrap());

    let requests = transport.requests();
    assert_eq!(requests.len(), 5);
    assert_eq!(requests[2].method, Method::Get);
    assert_eq!(requests[3].method, Method::Post);
    assert_eq!(requests[4].method, Method::Get);
    assert_eq!(requests[0].method, Method::Post);
    assert_eq!(
        requests[0].url,
        format!("{}/entries?id=lock", base_url("rollout"))
    );
    assert_eq!(
        requests[0].body,
        Some(Body::Json(json!({
            "value": {
                "owner": "alice",
                "acquiredAt": 1000,
                "expiresAt": 1300,
                "note": "deploy",
            }
        })))
    );
}

fn lock_response(owner: &str, etag: &str, expires_at: u64) -> serde_json::Value {
    json!({
        "etag": etag,
        "value": {
            "owner": owner,
            "acquiredAt": 1000,
            "expiresAt": expires_at,
            "note": null
        }
    })
}

/// The lock `lock_response("alice", _, 1300)` describes.
fn held_lock() -> LockRecord {
    LockRecord {
        owner: "alice".to_owned(),
        acquired_at: 1000,
        expires_at: 1300,
        note: None,
    }
}

fn renewed_lock() -> LockRecord {
    LockRecord {
        owner: "alice".to_owned(),
        acquired_at: 1000,
        expires_at: 1900,
        note: None,
    }
}

#[tokio::test]
async fn replace_lock_updates_conditionally_on_the_version_it_read() {
    let (backend, transport) = default_backend();
    transport.push_json(200, lock_response("alice", "lock-v7", 1300));
    transport.push_json(200, lock_response("alice", "lock-v8", 1900));

    assert!(
        backend
            .replace_lock(&renewed_lock(), &held_lock())
            .await
            .unwrap()
    );

    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, Method::Get);
    assert_eq!(requests[1].method, Method::Patch);
    assert_eq!(
        requests[1].url,
        format!("{}/entries/lock", base_url("rollout"))
    );
    assert_eq!(
        requests[1].body,
        Some(Body::Json(json!({
            "etag": "lock-v7",
            "value": {
                "owner": "alice",
                "acquiredAt": 1000,
                "expiresAt": 1900
            }
        })))
    );
    // The lock is never deleted.
    assert!(requests.iter().all(|r| r.method != Method::Delete));
}

#[tokio::test]
async fn replace_lock_returns_false_on_a_conflict_with_the_version() {
    for status in [409, 412, 404] {
        let (backend, transport) = default_backend();
        transport.push_json(200, lock_response("alice", "lock-v7", 1300));
        transport.push_json(status, json!({ "message": "the entry changed" }));
        assert!(
            !backend
                .replace_lock(&renewed_lock(), &held_lock())
                .await
                .unwrap(),
            "{status}"
        );
        assert_eq!(transport.requests().len(), 2);
    }
}

#[tokio::test]
async fn replace_lock_leaves_another_owners_or_a_missing_lock_alone() {
    let (backend, transport) = default_backend();
    transport.push_json(200, lock_response("bob", "lock-v7", 1300));
    transport.push_json(404, json!({ "message": "not found" }));

    assert!(
        !backend
            .replace_lock(&renewed_lock(), &held_lock())
            .await
            .unwrap()
    );
    assert!(
        !backend
            .replace_lock(&renewed_lock(), &held_lock())
            .await
            .unwrap()
    );
    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|r| r.method == Method::Get));
}

#[tokio::test]
async fn replace_lock_reports_a_failed_write_as_an_error() {
    let (backend, transport) = default_backend();
    transport.push_json(200, lock_response("alice", "lock-v7", 1300));
    transport.push_json(500, json!({ "message": "server error" }));
    let err = backend
        .replace_lock(&renewed_lock(), &held_lock())
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Io(_)), "{err:?}");
}

#[tokio::test]
async fn lock_delete_success_and_404() {
    let (backend, transport) = default_backend();
    transport.push_response(200, vec![], "");
    transport.push_json(404, json!({ "message": "not found" }));

    backend.delete_lock().await.unwrap();
    backend.delete_lock().await.unwrap();

    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    for req in requests {
        assert_eq!(req.method, Method::Delete);
        assert_eq!(req.url, format!("{}/entries/lock", base_url("rollout")));
        assert_eq!(req.body, None);
    }
}

#[tokio::test]
async fn acquire_and_release_lock_when_unlocked() {
    let (backend, transport) = default_backend();
    // acquire_lock: GET lock (404), then POST lock (200).
    transport.push_json(404, json!({ "message": "not found" }));
    transport.push_json(
        200,
        json!({
            "etag": "lock-1",
            "value": {
                "owner": "alice",
                "acquiredAt": 1000,
                "expiresAt": 1300,
                "note": "ci"
            }
        }),
    );
    // release_lock: GET lock (200, owned by alice), then remove_lock reads it again for its
    // version (200), then PATCHes the lock entry on that version (200).
    for _ in 0..2 {
        transport.push_json(
            200,
            json!({
                "etag": "lock-1",
                "value": {
                    "owner": "alice",
                    "acquiredAt": 1000,
                    "expiresAt": 1300,
                    "note": "ci"
                }
            }),
        );
    }
    transport.push_json(200, json!({ "etag": "lock-2", "value": {} }));

    let acquired = acquire_lock(&backend, "alice", 1000, 300, Some("ci"))
        .await
        .unwrap();
    assert_eq!(
        acquired,
        LockRecord {
            owner: "alice".to_owned(),
            acquired_at: 1000,
            expires_at: 1300,
            note: Some("ci".to_owned()),
        }
    );

    assert!(release_lock(&backend, "alice").await.unwrap());

    let requests = transport.requests();
    assert_eq!(requests.len(), 5);
    assert_eq!(requests[0].method, Method::Get);
    assert_eq!(requests[1].method, Method::Post);
    assert_eq!(requests[2].method, Method::Get);
    assert_eq!(requests[3].method, Method::Get);
    // The delete takes no condition, so the lock is not deleted: the entry is updated, on the
    // version that was read, to say the lock was released.
    assert_eq!(requests[4].method, Method::Patch);
    assert_eq!(
        requests[4].body,
        Some(Body::Json(json!({
            "etag": "lock-1",
            "value": { "released": true, "owner": "", "acquiredAt": 0, "expiresAt": 0 }
        })))
    );
}

#[tokio::test]
async fn a_released_lock_is_no_lock_and_is_taken_by_updating_its_entry() {
    let (backend, transport) = default_backend();
    let released = json!({
        "etag": "lock-9",
        "value": { "released": true, "owner": "", "acquiredAt": 0, "expiresAt": 0 }
    });
    transport.push_json(200, released.clone());
    assert_eq!(backend.read_lock().await.unwrap(), None);

    // A create finds the entry, sees it holds a released lock, and updates it on that version.
    transport.push_json(409, json!({ "message": "already exists" }));
    transport.push_json(200, released);
    transport.push_json(200, json!({ "etag": "lock-10", "value": {} }));
    let lock = LockRecord {
        owner: "bob".to_owned(),
        acquired_at: 1000,
        expires_at: 1300,
        note: None,
    };
    assert!(backend.create_lock(&lock).await.unwrap());
    let requests = transport.requests();
    assert_eq!(requests[3].method, Method::Patch);
    assert_eq!(
        requests[3].body,
        Some(Body::Json(json!({
            "etag": "lock-9",
            "value": { "owner": "bob", "acquiredAt": 1000, "expiresAt": 1300 }
        })))
    );
    assert!(requests.iter().all(|r| r.method != Method::Delete));
}

#[tokio::test]
async fn remove_lock_leaves_a_lock_that_is_not_the_record_given() {
    let (backend, transport) = default_backend();
    transport.push_json(200, lock_response("alice", "lock-1", 1900));
    transport.push_json(404, json!({ "message": "not found" }));
    transport.push_json(200, lock_response("alice", "lock-1", 1300));
    transport.push_json(409, json!({ "message": "the etag is stale" }));
    // Renewed since it was read: not the record given.
    assert!(!backend.remove_lock(&held_lock()).await.unwrap());
    // No lock.
    assert!(!backend.remove_lock(&held_lock()).await.unwrap());
    // The record given, but the entry changed between the read and the update.
    assert!(!backend.remove_lock(&held_lock()).await.unwrap());
    assert!(
        transport
            .requests()
            .iter()
            .all(|r| r.method != Method::Delete)
    );
}

#[tokio::test]
async fn acquire_and_release_lock_when_held_by_another() {
    let (backend, transport) = default_backend();
    let holder = LockRecord {
        owner: "alice".to_owned(),
        acquired_at: 1000,
        expires_at: 1300,
        note: Some("busy".to_owned()),
    };
    let lock_response = json!({
        "etag": "lock-1",
        "value": {
            "owner": "alice",
            "acquiredAt": 1000,
            "expiresAt": 1300,
            "note": "busy"
        }
    });
    transport.push_json(200, lock_response.clone());
    transport.push_json(200, lock_response);

    let err = acquire_lock(&backend, "bob", 1100, 300, None)
        .await
        .unwrap_err();
    assert_eq!(err, StoreError::Locked { holder });

    assert!(!release_lock(&backend, "bob").await.unwrap());

    // Neither call writes or deletes the lock.
    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, Method::Get);
    assert_eq!(requests[1].method, Method::Get);
}

#[tokio::test]
async fn history_single_page() {
    let (backend, transport) = default_backend();
    transport.push_json(
        200,
        json!({
            "dataStoreEntries": [
                {
                    "path": "universes/123456789/data-stores/rollout/entries/state@rev-2",
                    "revisionId": "rev-2",
                    "revisionCreateTime": "2026-12-01T10:05:00Z"
                },
                {
                    "path": "universes/123456789/data-stores/rollout/entries/state@rev-1",
                    "revisionId": "rev-1",
                    "revisionCreateTime": "2026-12-01T10:00:00Z"
                }
            ]
        }),
    );

    let revisions = backend.history().await.unwrap();
    assert_eq!(
        revisions,
        vec![
            Revision {
                version: "rev-2".to_owned(),
                serial: None,
                written_at: "2026-12-01T10:05:00Z".to_owned(),
                written_by: String::new(),
            },
            Revision {
                version: "rev-1".to_owned(),
                serial: None,
                written_at: "2026-12-01T10:00:00Z".to_owned(),
                written_by: String::new(),
            },
        ]
    );

    let requests = transport.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::Get);
    assert_eq!(
        requests[0].url,
        format!("{}/entries/state:listRevisions", base_url("rollout"))
    );
    assert_eq!(requests[0].body, None);
}

#[tokio::test]
async fn history_two_pages_passes_page_token() {
    let (backend, transport) = default_backend();
    transport.push_json(
        200,
        json!({
            "dataStoreEntries": [
                {
                    "path": "universes/123456789/data-stores/rollout/entries/state@rev-3",
                    "revisionId": "rev-3",
                    "revisionCreateTime": "2026-12-01T10:10:00Z"
                }
            ],
            "nextPageToken": "page-2-tok"
        }),
    );
    transport.push_json(
        200,
        json!({
            "dataStoreEntries": [
                {
                    "path": "universes/123456789/data-stores/rollout/entries/state@rev-2",
                    "revisionId": "rev-2",
                    "revisionCreateTime": "2026-12-01T10:05:00Z"
                },
                {
                    "path": "universes/123456789/data-stores/rollout/entries/state@rev-1",
                    "revisionId": "rev-1",
                    "revisionCreateTime": "2026-12-01T10:00:00Z"
                }
            ],
            "nextPageToken": ""
        }),
    );

    let revisions = backend.history().await.unwrap();
    let versions: Vec<&str> = revisions.iter().map(|r| r.version.as_str()).collect();
    assert_eq!(versions, vec!["rev-3", "rev-2", "rev-1"]);

    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, Method::Get);
    assert_eq!(
        requests[0].url,
        format!("{}/entries/state:listRevisions", base_url("rollout"))
    );
    assert_eq!(requests[1].method, Method::Get);
    assert_eq!(
        requests[1].url,
        format!(
            "{}/entries/state:listRevisions?pageToken=page-2-tok",
            base_url("rollout")
        )
    );
}

#[tokio::test]
async fn history_empty_list_and_404() {
    let (backend, transport) = default_backend();
    transport.push_json(200, json!({ "dataStoreEntries": [] }));
    transport.push_json(200, json!({}));
    transport.push_json(404, json!({ "code": "NOT_FOUND", "message": "not found" }));

    assert!(backend.history().await.unwrap().is_empty());
    assert!(backend.history().await.unwrap().is_empty());
    assert!(backend.history().await.unwrap().is_empty());
    assert_eq!(transport.requests().len(), 3);
}

#[tokio::test]
async fn history_stops_after_20_pages() {
    let (backend, transport) = default_backend();
    for page in 0..25 {
        transport.push_json(
            200,
            json!({
                "dataStoreEntries": [
                    {
                        "revisionId": format!("rev-{page}"),
                        "revisionCreateTime": "2026-12-01T10:00:00Z"
                    }
                ],
                "nextPageToken": format!("tok-{}", page + 1)
            }),
        );
    }

    let revisions = backend.history().await.unwrap();
    assert_eq!(revisions.len(), 20);
    assert_eq!(transport.requests().len(), 20);
    assert_eq!(transport.remaining(), 5);
}

#[tokio::test]
async fn read_version_present_and_404_use_at_form() {
    let (backend, transport) = default_backend();
    let state = sample_state(1);
    transport.push_json(
        200,
        json!({
            "etag": "etag-old",
            "revisionId": "08DC3D3F.0001",
            "value": state.to_value(),
        }),
    );
    transport.push_json(404, json!({ "code": "NOT_FOUND", "message": "not found" }));

    let loaded = backend.read_version("08DC3D3F.0001").await.unwrap();
    assert_eq!(loaded, Some(state));

    let missing = backend.read_version("missing-rev").await.unwrap();
    assert_eq!(missing, None);

    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, Method::Get);
    assert_eq!(
        requests[0].url,
        format!("{}/entries/state%4008DC3D3F.0001", base_url("rollout"))
    );
    assert_eq!(requests[0].body, None);

    assert_eq!(requests[1].method, Method::Get);
    assert_eq!(
        requests[1].url,
        format!("{}/entries/state%40missing-rev", base_url("rollout"))
    );
}

#[tokio::test]
async fn custom_data_store_names_appear_in_urls() {
    let names = DataStoreNames {
        data_store: "custom-store".to_owned(),
        state_entry: "my-state".to_owned(),
        lock_entry: "my-lock".to_owned(),
    };
    let (backend, transport) = make_backend(names);
    let state = sample_state(1);
    let lock = LockRecord {
        owner: "alice".to_owned(),
        acquired_at: 100,
        expires_at: 200,
        note: None,
    };

    transport.push_json(404, json!({ "message": "not found" }));
    transport.push_json(200, json!({ "etag": "e1", "value": state.to_value() }));
    transport.push_json(200, json!({ "etag": "e2", "value": state.to_value() }));
    transport.push_json(404, json!({ "message": "not found" }));
    transport.push_json(200, json!({ "etag": "l1", "value": {} }));
    transport.push_response(200, vec![], "");
    transport.push_json(200, json!({ "dataStoreEntries": [] }));
    transport.push_json(404, json!({ "message": "not found" }));

    assert_eq!(backend.read().await.unwrap(), None);
    assert_eq!(backend.write(&state, None).await.unwrap(), "e1");
    assert_eq!(backend.write(&state, Some("e1")).await.unwrap(), "e2");
    assert_eq!(backend.read_lock().await.unwrap(), None);
    assert!(backend.create_lock(&lock).await.unwrap());
    backend.delete_lock().await.unwrap();
    assert!(backend.history().await.unwrap().is_empty());
    assert_eq!(backend.read_version("r1").await.unwrap(), None);

    let prefix = base_url("custom-store");
    let urls: Vec<String> = transport.requests().into_iter().map(|r| r.url).collect();
    assert_eq!(
        urls,
        vec![
            format!("{prefix}/entries/my-state"),
            format!("{prefix}/entries?id=my-state"),
            format!("{prefix}/entries/my-state"),
            format!("{prefix}/entries/my-lock"),
            format!("{prefix}/entries?id=my-lock"),
            format!("{prefix}/entries/my-lock"),
            format!("{prefix}/entries/my-state:listRevisions"),
            format!("{prefix}/entries/my-state%40r1"),
        ]
    );
}

#[tokio::test]
async fn api_key_never_appears_in_error_display_text() {
    let (backend, transport) = default_backend();
    let state = sample_state(1);
    let lock = LockRecord {
        owner: "alice".to_owned(),
        acquired_at: 100,
        expires_at: 200,
        note: None,
    };

    let echoed_error = json!({
        "code": format!("ERR_{FAKE_API_KEY}"),
        "message": format!("rejected credentials {FAKE_API_KEY}")
    });
    for _ in 0..8 {
        transport.push_json(500, echoed_error.clone());
    }
    transport.push_response(
        403,
        vec![("content-type".to_owned(), "text/plain".to_owned())],
        format!("forbidden for key {FAKE_API_KEY}"),
    );

    let errors = [
        backend.read().await.unwrap_err(),
        backend.write(&state, None).await.unwrap_err(),
        backend.write(&state, Some("e1")).await.unwrap_err(),
        backend.read_lock().await.unwrap_err(),
        backend.create_lock(&lock).await.unwrap_err(),
        backend.delete_lock().await.unwrap_err(),
        backend.history().await.unwrap_err(),
        backend.read_version("rev-1").await.unwrap_err(),
        backend.read().await.unwrap_err(),
    ];

    for err in errors {
        let display = err.to_string();
        assert!(
            !display.contains(FAKE_API_KEY),
            "API key leaked into error display: {display}"
        );
        assert!(
            display.contains("[redacted]"),
            "expected redacted marker in error display: {display}"
        );
    }
}

#[tokio::test]
async fn a_lock_entry_holding_a_value_that_is_not_a_lock_is_damaged_and_blocks_taking_it() {
    // Each of these is a value that is not a lock (the entry exists, so it is not "no lock").
    for value in [
        json!("text"),
        json!([1, 2]),
        json!({}),
        json!({"owner": 5, "acquiredAt": 1, "expiresAt": 2}),
        json!({"owner": "x", "acquiredAt": "late", "expiresAt": 2}),
        json!({"owner": "x", "acquiredAt": 1, "expiresAt": 2, "note": 7}),
    ] {
        let (backend, transport) = default_backend();
        transport.push_json(200, json!({"etag": "e1", "value": value}));
        let read = backend.read_lock().await.unwrap_err();
        assert!(
            matches!(read, StoreError::LockDamaged(_)),
            "{value}: {read:?}"
        );
        // Taking the lock does not go past it: the entry cannot be read as a lock.
        let (backend, transport) = default_backend();
        transport.push_json(200, json!({"etag": "e1", "value": value}));
        let taken = crate::acquire_lock(&backend, "me", 1000, 600, None)
            .await
            .unwrap_err();
        assert!(
            matches!(taken, StoreError::LockDamaged(_)),
            "{value}: {taken:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Round 9, fix 1: a run whose lease ends holds the calls of its renewal and of its save to it.
// ---------------------------------------------------------------------------------------------

use rbx_web::http::testing::FakeClock as LimitClock;
use rbx_web::http::{Clock, HttpRequest, HttpResponse, Transport, TransportError};

use crate::SendLimit;

fn limited_backend(
    policy: RetryPolicy,
) -> (
    DataStoreBackend<FakeTransport, LimitClock>,
    FakeTransport,
    LimitClock,
) {
    let transport = FakeTransport::new();
    let clock = LimitClock::new();
    clock.set_wall(1000);
    let sender = Sender::new(transport.clone(), clock.clone(), policy);
    let credentials = Credentials {
        api_key: Some(Secret::new(FAKE_API_KEY)),
        cookie: None,
        ..rollout_web::no_credentials()
    };
    let client = Arc::new(Client::new(embedded_spec(), sender, credentials));
    (
        DataStoreBackend::new(client, UNIVERSE, DataStoreNames::default()),
        transport,
        clock,
    )
}

/// Limits the clock at 0 (monotonic) and 1000 (wall) has already reached: a request is late.
fn past_limits() -> [SendLimit; 2] {
    [
        SendLimit {
            monotonic: Some(Duration::ZERO),
            wall: None,
        },
        SendLimit {
            monotonic: None,
            wall: Some(1000),
        },
    ]
}

#[tokio::test]
async fn a_call_made_at_or_after_its_limit_sends_nothing_and_says_why() {
    for limit in past_limits() {
        let (backend, transport, _) = limited_backend(test_policy());
        let state = sample_state(1);
        let errors = [
            backend.read_lock_by(&limit).await.unwrap_err(),
            backend
                .replace_lock_by(&renewed_lock(), &held_lock(), &limit)
                .await
                .unwrap_err(),
            backend.write_by(&state, None, &limit).await.unwrap_err(),
            backend
                .write_by(&state, Some("e1"), &limit)
                .await
                .unwrap_err(),
        ];
        for error in errors {
            assert!(
                matches!(&error, StoreError::Io(text) if text.contains("the time allowed ran out")),
                "{limit:?}: {error:?}"
            );
        }
        assert!(
            transport.requests().is_empty(),
            "{limit:?}: a request was sent past the limit: {:?}",
            transport.requests()
        );
    }
}

#[tokio::test]
async fn a_call_inside_its_limit_is_made_as_it_was() {
    let (backend, transport, _) = limited_backend(test_policy());
    let limit = SendLimit {
        monotonic: Some(Duration::from_secs(599)),
        wall: Some(1599),
    };
    transport.push_json(200, lock_response("alice", "lock-v7", 1300));
    transport.push_json(200, lock_response("alice", "lock-v7", 1300));
    transport.push_json(200, lock_response("alice", "lock-v8", 1900));
    transport.push_json(200, json!({"etag": "state-v2", "value": {}}));
    assert_eq!(
        backend.read_lock_by(&limit).await.unwrap(),
        Some(held_lock())
    );
    assert!(
        backend
            .replace_lock_by(&renewed_lock(), &held_lock(), &limit)
            .await
            .unwrap()
    );
    assert_eq!(
        backend
            .write_by(&sample_state(2), Some("state-v1"), &limit)
            .await
            .unwrap(),
        "state-v2"
    );
    assert_eq!(transport.requests().len(), 4);
}

/// A transport that lets `seconds` pass on the clock for each request it answers.
#[derive(Clone)]
struct Ticking {
    inner: FakeTransport,
    clock: LimitClock,
    seconds: u64,
}

impl Transport for Ticking {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let answer = self.inner.send(request).await;
        self.clock.advance(Duration::from_secs(self.seconds));
        answer
    }
}

#[tokio::test]
async fn a_request_the_call_makes_after_its_first_is_held_to_the_limit_too() {
    // The write meets a conflict, and a conflict is followed by a read of the entry's version. That
    // read is a request of the same call, and it is not sent past the limit either: the first
    // request ends at second 10, the limit was 5.
    let transport = FakeTransport::new();
    let clock = LimitClock::new();
    let ticking = Ticking {
        inner: transport.clone(),
        clock: clock.clone(),
        seconds: 10,
    };
    let sender = Sender::new(ticking, clock.clone(), test_policy());
    let client = Arc::new(Client::new(
        embedded_spec(),
        sender,
        Credentials {
            api_key: Some(Secret::new(FAKE_API_KEY)),
            cookie: None,
            ..rollout_web::no_credentials()
        },
    ));
    let backend = DataStoreBackend::new(client, UNIVERSE, DataStoreNames::default());
    transport.push_json(409, json!({"message": "the entry changed"}));
    transport.push_json(200, json!({"etag": "state-v9", "value": {}}));
    let limit = SendLimit {
        monotonic: Some(Duration::from_secs(5)),
        wall: None,
    };
    let error = backend
        .write_by(&sample_state(2), Some("state-v1"), &limit)
        .await
        .unwrap_err();
    assert!(
        matches!(
            &error,
            StoreError::Conflict { expected: Some(expected), found: None } if expected == "state-v1"
        ),
        "{error:?}"
    );
    assert_eq!(
        transport.requests().len(),
        1,
        "the read of the version was sent past the limit"
    );
}

fn rate_limited() -> (u16, Vec<(String, String)>, Vec<u8>) {
    (
        429,
        vec![
            ("content-type".to_owned(), "application/json".to_owned()),
            ("retry-after".to_owned(), "120".to_owned()),
        ],
        br#"{"message":"slow down"}"#.to_vec(),
    )
}

#[tokio::test]
async fn a_renewal_is_not_retried_past_its_limit() {
    // The lock entry answers 429 and asks for 120 seconds. The lease ends in 100: the sender does
    // not wait for a retry that could not be sent in time.
    let (bounded, transport, clock) = limited_backend(RetryPolicy::default());
    let (status, headers, body) = rate_limited();
    transport.push_response(status, headers, body);
    transport.push_json(200, lock_response("alice", "lock-v7", 1300));
    let limit = SendLimit {
        monotonic: Some(Duration::from_secs(100)),
        wall: Some(1100),
    };
    let error = bounded.read_lock_by(&limit).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::Io(text) if text.contains("the time allowed ran out")),
        "{error:?}"
    );
    assert_eq!(transport.requests().len(), 1, "a retry was sent");
    assert!(clock.now() < Duration::from_secs(100), "{:?}", clock.now());

    // The same answers with no limit: the call waits the 120 seconds and asks again.
    let (free, transport, clock) = limited_backend(RetryPolicy::default());
    let (status, headers, body) = rate_limited();
    transport.push_response(status, headers, body);
    transport.push_json(200, lock_response("alice", "lock-v7", 1300));
    assert_eq!(free.read_lock().await.unwrap(), Some(held_lock()));
    assert_eq!(transport.requests().len(), 2);
    assert!(clock.now() >= Duration::from_secs(120), "{:?}", clock.now());
}
