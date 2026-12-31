//! A renewal and a release of the lock that are sent again after an attempt that may have been
//! carried out (round 16, the thirteenth reading's finding 5).
//!
//! The lock in a data store is a conditional PATCH, as the save of state is, and the sender sends a
//! PATCH again after a 503 or a lost answer. When Roblox carried the first attempt out, the retry
//! carries the version from before it and is refused (412). The save of state reads the entry then,
//! and compares it with what it sent. The lock did not: a renewal that was made read as a lost lock,
//! and the run stopped without releasing, so its record held the next job off for up to eleven
//! minutes; a release that was made read as a lock that was no longer this run's. Both now read the
//! entry and compare it with the record sent.
//!
//! Every transport here is scripted, and the clock is a fake one: nothing opens a connection and
//! nothing waits.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rbx_web::client::{Client, Credentials, Secret};
use rbx_web::http::testing::{FakeClock, FakeTransport};
use rbx_web::http::{
    Body, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use crate::{
    DataStoreBackend, DataStoreNames, LockRecord, SendLimit, StateStore, StoreError, release_lock,
    renew_lock_by,
};

const UNIVERSE: &str = "123456789";
const KEY: &str = "sk-rollout-fake-api-key-lock-retries";
const LOCK: &str =
    "https://apis.roblox.com/cloud/v2/universes/123456789/data-stores/rollout/entries/lock";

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

fn lock(owner: &str, expires_at: u64) -> LockRecord {
    LockRecord {
        owner: owner.to_owned(),
        acquired_at: 1000,
        expires_at,
        note: None,
    }
}

/// The record as it is stored in the lock entry.
fn value_of(lock: &LockRecord) -> Value {
    json!({"owner": lock.owner, "acquiredAt": lock.acquired_at, "expiresAt": lock.expires_at})
}

/// What a read of the lock entry answers when it holds `lock`.
fn entry(lock: &LockRecord, etag: &str) -> Value {
    json!({"etag": etag, "value": value_of(lock)})
}

/// What a read of the lock entry answers when it holds a released lock.
fn released_entry(etag: &str) -> Value {
    json!({
        "etag": etag,
        "value": {"released": true, "owner": "", "acquiredAt": 0, "expiresAt": 0}
    })
}

fn methods(transport: &FakeTransport) -> Vec<Method> {
    transport.requests().iter().map(|r| r.method).collect()
}

/// The renewal's update is carried out and answered 503; its retry carries the version from before
/// and is refused as stale.
fn carried_out_then_refused(transport: &FakeTransport) {
    transport.push_json(503, json!({"message": "service unavailable"}));
    transport.push_json(412, json!({"code": "ABORTED", "message": "etag mismatch"}));
}

// ------------------------------------------------------------------------------ a renewal

/// The reviewer's d1. A renewal that was carried out and answered 503, whose retry was refused (412),
/// read as "the lock is not this run's", which apply takes for a lost lock and does not release.
#[tokio::test]
async fn a_renewal_that_was_carried_out_and_refused_on_its_retry_was_made() {
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    let renewed = lock("me", 2300);
    // The read of the lock entry before the update.
    transport.push_json(200, entry(&held, "lock-1"));
    carried_out_then_refused(&transport);
    // What the entry holds now: the record that was sent, at the version the first attempt made.
    transport.push_json(200, entry(&renewed, "lock-2"));

    let replaced = backend
        .replace_lock_by(&renewed, &held, &SendLimit::default())
        .await;

    assert_eq!(replaced, Ok(true));
    assert_eq!(
        methods(&transport),
        [Method::Get, Method::Patch, Method::Patch, Method::Get]
    );
    let requests = transport.requests();
    assert_eq!(
        requests[1].body, requests[2].body,
        "the retry is the first attempt again"
    );
    assert_eq!(
        requests[1].body,
        Some(Body::Json(
            json!({"etag": "lock-1", "value": value_of(&renewed)})
        ))
    );
    assert_eq!(requests[3].url, LOCK);
}

#[tokio::test]
async fn a_renewal_by_the_helper_that_apply_uses_is_made_too() {
    // `renew_lock_by` reads the lock, then replaces it: the same answer, through the helper.
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    transport.push_json(200, entry(&held, "lock-1"));
    carried_out_then_refused(&transport);
    transport.push_json(200, entry(&lock("me", 2900), "lock-2"));

    let renewed = renew_lock_by(&backend, "me", 2300, 600, &SendLimit::default()).await;

    assert_eq!(renewed, Ok(true));
    assert_eq!(
        methods(&transport),
        [
            Method::Get,
            Method::Get,
            Method::Patch,
            Method::Patch,
            Method::Get
        ]
    );
}

#[tokio::test]
async fn a_renewal_whose_entry_holds_another_runs_record_is_lost_as_before() {
    // The first attempt may or may not have been carried out, and the entry holds another run's
    // lock now: it took the lock over, or it is the lock this one was to replace, renewed by nobody.
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    let renewed = lock("me", 2300);
    transport.push_json(200, entry(&held, "lock-1"));
    carried_out_then_refused(&transport);
    transport.push_json(200, entry(&lock("someone-else", 3000), "lock-2"));

    let replaced = backend
        .replace_lock_by(&renewed, &held, &SendLimit::default())
        .await;

    assert_eq!(replaced, Ok(false));
    assert_eq!(
        methods(&transport),
        [Method::Get, Method::Patch, Method::Patch, Method::Get]
    );
}

#[tokio::test]
async fn a_renewal_whose_entry_still_holds_the_old_record_is_lost_as_before() {
    // The entry holds what the run held before, at another version: the renewal was not made, and
    // someone changed the entry under it.
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    let renewed = lock("me", 2300);
    transport.push_json(200, entry(&held, "lock-1"));
    carried_out_then_refused(&transport);
    transport.push_json(200, entry(&held, "lock-2"));

    assert_eq!(
        backend
            .replace_lock_by(&renewed, &held, &SendLimit::default())
            .await,
        Ok(false)
    );
}

#[tokio::test]
async fn a_renewal_whose_entry_is_gone_or_released_is_lost_as_before() {
    for (label, answer) in [
        ("gone", (404, json!({"message": "no entry"}))),
        ("released", (200, released_entry("lock-2"))),
    ] {
        let (backend, transport) = retrying_backend();
        let held = lock("me", 2000);
        transport.push_json(200, entry(&held, "lock-1"));
        carried_out_then_refused(&transport);
        transport.push_json(answer.0, answer.1);
        assert_eq!(
            backend
                .replace_lock_by(&lock("me", 2300), &held, &SendLimit::default())
                .await,
            Ok(false),
            "{label}"
        );
    }
}

#[tokio::test]
async fn a_renewal_refused_on_its_first_attempt_is_lost_as_before_and_reads_nothing_more() {
    // Nothing came before the refusal: the version was not the one read, and nothing was carried out.
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    transport.push_json(412, json!({"code": "ABORTED", "message": "etag mismatch"}));

    let replaced = backend
        .replace_lock_by(&lock("me", 2300), &held, &SendLimit::default())
        .await;

    assert_eq!(replaced, Ok(false));
    assert_eq!(methods(&transport), [Method::Get, Method::Patch]);
}

#[tokio::test]
async fn a_renewal_refused_after_only_rate_limits_is_lost_as_before() {
    // A 429 is Roblox saying that it did not do it: nothing earlier could have made the version move.
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    let renewed = lock("me", 2300);
    transport.push_json(200, entry(&held, "lock-1"));
    transport.push_json(429, json!({"message": "slow down"}));
    transport.push_json(412, json!({"code": "ABORTED", "message": "etag mismatch"}));
    // Whatever the entry holds, it is not read.
    transport.push_json(200, entry(&renewed, "lock-2"));

    let replaced = backend
        .replace_lock_by(&renewed, &held, &SendLimit::default())
        .await;

    assert_eq!(replaced, Ok(false));
    assert_eq!(
        methods(&transport),
        [Method::Get, Method::Patch, Method::Patch]
    );
}

#[tokio::test]
async fn a_renewal_that_cannot_tell_whether_it_was_made_says_so() {
    // The retry was refused, and the entry cannot be read: nobody can say whether the renewal was
    // made, and it is not taken for one that was.
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    carried_out_then_refused(&transport);
    for _ in 0..4 {
        transport.push_json(500, json!({"message": "internal error"}));
    }

    let error = backend
        .replace_lock_by(&lock("me", 2300), &held, &SendLimit::default())
        .await
        .unwrap_err();

    match &error {
        StoreError::Io(text) => {
            assert!(text.contains("HTTP 412"), "{text}");
            assert!(text.contains("may have been carried out"), "{text}");
            assert!(text.contains("could not be read"), "{text}");
            assert!(text.contains("HTTP 500"), "{text}");
        }
        other => panic!("{other:?}"),
    }
}

/// The fourteenth reading's `x2`. The renewal's update is carried out and answered 503, and every
/// retry meets the rate limit until the attempts are spent. Nothing is read to tell (the comparison
/// runs only after a conflict), so nobody can say whether the renewal was made: the store answers with
/// an error, and not with `Ok(false)`, which is what a lock that is not the run's is. Apply took the
/// error for a lost lock and left the record it had renewed behind; since round 17 it says that
/// whether the renewal was made is not known, and releases the lock.
#[tokio::test]
async fn a_renewal_carried_out_and_then_met_by_the_rate_limit_is_an_error_and_not_a_lost_lock() {
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    transport.push_json(503, json!({"message": "service unavailable"}));
    for _ in 0..3 {
        transport.push_json(429, json!({"message": "slow down"}));
    }

    let replaced = backend
        .replace_lock_by(&lock("me", 2300), &held, &SendLimit::default())
        .await;

    assert!(
        matches!(&replaced, Err(StoreError::Io(text)) if text.contains("HTTP 429")),
        "{replaced:?}"
    );
    // The read of the lock, and the four attempts of the update: nothing was read to tell.
    assert_eq!(
        methods(&transport),
        [
            Method::Get,
            Method::Patch,
            Method::Patch,
            Method::Patch,
            Method::Patch
        ]
    );
}

/// A transport that lets `seconds` pass on the clock for each request it answers.
#[derive(Clone)]
struct Ticking {
    inner: FakeTransport,
    clock: FakeClock,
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
async fn the_read_that_follows_a_conflict_is_held_to_the_lease_too() {
    // The renewal's requests carry the end of the lease as their limit. The read that settles the
    // conflict is one of them: past the limit it is not sent. Each request takes ten seconds: the
    // read of the lock ends at 10, the first update at 20, its retry (after the wait) at about 30,
    // and the limit is 25.
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    let sender = Sender::new(
        Ticking {
            inner: transport.clone(),
            clock: clock.clone(),
            seconds: 10,
        },
        clock.clone(),
        RetryPolicy::default(),
    );
    let client = Arc::new(Client::new(
        spec(),
        sender,
        Credentials {
            api_key: Some(Secret::new(KEY)),
            cookie: None,
            ..rollout_web::no_credentials()
        },
    ));
    let backend = DataStoreBackend::new(client, UNIVERSE, DataStoreNames::default());
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    carried_out_then_refused(&transport);
    transport.push_json(200, entry(&lock("me", 2300), "lock-2"));
    let limit = SendLimit {
        monotonic: Some(Duration::from_secs(25)),
        wall: None,
    };

    let replaced = backend
        .replace_lock_by(&lock("me", 2300), &held, &limit)
        .await;

    // The renewal cannot say whether it was made, and says so: it is not taken for one that was.
    assert!(
        matches!(&replaced, Err(StoreError::Io(text)) if text.contains("the time allowed ran out")),
        "{replaced:?}"
    );
    assert_eq!(
        methods(&transport),
        [Method::Get, Method::Patch, Method::Patch],
        "the read of the entry was sent past the limit"
    );
}

// ------------------------------------------------------------------------------ a release

/// The reviewer's d2. A release is the same kind of update: the record that says it was released is
/// written over the entry. One that was carried out and refused on its retry read as "the lock is no
/// longer this run's".
#[tokio::test]
async fn a_release_that_was_carried_out_and_refused_on_its_retry_was_made() {
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    carried_out_then_refused(&transport);
    transport.push_json(200, released_entry("lock-2"));

    let released = backend.remove_lock(&held).await;

    assert_eq!(released, Ok(true));
    assert_eq!(
        methods(&transport),
        [Method::Get, Method::Patch, Method::Patch, Method::Get]
    );
    assert_eq!(
        transport.requests()[1].body,
        Some(Body::Json(json!({
            "etag": "lock-1",
            "value": {"released": true, "owner": "", "acquiredAt": 0, "expiresAt": 0}
        })))
    );
}

#[tokio::test]
async fn a_release_by_the_helper_that_apply_uses_is_made_too() {
    // `release_lock` reads the lock, then removes it (which reads it again for its version).
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    transport.push_json(200, entry(&held, "lock-1"));
    carried_out_then_refused(&transport);
    transport.push_json(200, released_entry("lock-2"));

    assert_eq!(release_lock(&backend, "me").await, Ok(true));
}

#[tokio::test]
async fn a_release_whose_entry_holds_a_lock_is_not_made_as_before() {
    // The entry holds a lock, another run's: it is not released, and not this run's to release.
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    carried_out_then_refused(&transport);
    transport.push_json(200, entry(&lock("someone-else", 3000), "lock-2"));

    assert_eq!(backend.remove_lock(&held).await, Ok(false));
}

#[tokio::test]
async fn a_release_refused_on_its_first_attempt_is_not_made_as_before() {
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    transport.push_json(412, json!({"code": "ABORTED", "message": "etag mismatch"}));

    assert_eq!(backend.remove_lock(&held).await, Ok(false));
    assert_eq!(methods(&transport), [Method::Get, Method::Patch]);
}

#[tokio::test]
async fn the_server_error_that_never_stopped_is_still_an_error_and_reads_nothing() {
    // Four attempts, each a 503: no conflict, so nothing to compare.
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    for _ in 0..4 {
        transport.push_json(503, json!({"message": "service unavailable"}));
    }

    let error = backend.remove_lock(&held).await.unwrap_err();

    assert!(
        matches!(&error, StoreError::Io(text) if text.contains("HTTP 503")),
        "{error:?}"
    );
    assert_eq!(transport.requests().len(), 5);
}

#[tokio::test]
async fn a_lost_connection_then_a_refusal_is_a_release_that_was_made_too() {
    // The request reached Roblox and was carried out; the answer never came.
    let (backend, transport) = retrying_backend();
    let held = lock("me", 2000);
    transport.push_json(200, entry(&held, "lock-1"));
    transport.push_error(TransportError::Timeout);
    transport.push_json(412, json!({"code": "ABORTED", "message": "etag mismatch"}));
    transport.push_json(200, released_entry("lock-2"));

    assert_eq!(backend.remove_lock(&held).await, Ok(true));
}

// -------------------------------------------------------------------- taking over a released lock

#[tokio::test]
async fn taking_a_released_lock_that_was_carried_out_and_refused_on_its_retry_is_made() {
    // `create_lock` finds the entry exists, reads it, sees a released lock and updates it on that
    // version. That update is the same request, and gets the same answer.
    let (backend, transport) = retrying_backend();
    let mine = lock("me", 2000);
    transport.push_json(
        409,
        json!({"code": "ALREADY_EXISTS", "message": "already exists"}),
    );
    transport.push_json(200, released_entry("lock-9"));
    carried_out_then_refused(&transport);
    transport.push_json(200, entry(&mine, "lock-10"));

    assert_eq!(backend.create_lock(&mine).await, Ok(true));
}
