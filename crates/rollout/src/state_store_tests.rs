#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rbx_web::client::{Client, Credentials, Secret};
use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{RetryPolicy, Sender};
use rollout_engine::doctor::STATE_STORE_ADVICE;
use rollout_state::{DataStoreBackend, DataStoreNames, FileStore, StoreError};

use super::{ProjectStore, SaveFailure, explain_refusal};

const READ: &str =
    "GET apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}";

#[test]
fn a_refusal_of_the_key_gets_the_advice_once_and_ends_in_one_full_stop() {
    for status in [401, 403] {
        for message in [
            "Insufficient scope",
            "Insufficient scope.",
            "",
            "no. really.",
        ] {
            let error =
                explain_refusal(StoreError::Io(format!("{READ}: HTTP {status}: {message}")));
            let StoreError::Io(text) = &error else {
                panic!("{error:?}");
            };
            assert!(
                text.starts_with(&format!("{READ}: HTTP {status}")),
                "Roblox's answer comes first: {text}"
            );
            assert!(
                text.ends_with(&format!(
                    ". Roblox refused the API key for this project's data store: {STATE_STORE_ADVICE}."
                )),
                "{text}"
            );
            assert_eq!(text.matches(STATE_STORE_ADVICE).count(), 1);
            assert!(!text.contains(".."), "{text}");
        }
    }
}

#[test]
fn every_other_failure_is_left_as_it_was() {
    for status in [400, 404, 409, 412, 429, 500] {
        let error = StoreError::Io(format!("{READ}: HTTP {status}: Forbidden"));
        assert_eq!(explain_refusal(error.clone()), error);
    }
    // A text that merely mentions the numbers, or a failure of another kind, is not a refusal.
    for error in [
        StoreError::Io("failed to read a file: HTTP 403 is not here".to_owned()),
        StoreError::Io("the lock file is in use: wait".to_owned()),
        StoreError::Corrupt(format!("{READ}: HTTP 403: not a refusal of ours")),
        StoreError::LockDamaged("HTTP 401".to_owned()),
        StoreError::Conflict {
            expected: None,
            found: None,
        },
    ] {
        assert_eq!(explain_refusal(error.clone()), error);
    }
}

// Round 9, fix 1: the project's store passes a lease's limit on to the data store.

mod limit {
    use std::sync::Arc;
    use std::time::Duration;

    use rbx_web::client::{Client, Credentials, Secret};
    use rbx_web::http::testing::{FakeClock, FakeTransport};
    use rbx_web::http::{RetryPolicy, Sender};
    use rollout_state::{
        DataStoreBackend, DataStoreNames, FileStore, LockRecord, SendLimit, State, StateStore,
        StoreError,
    };

    use crate::state_store::ProjectStore;

    fn lock(expires_at: u64) -> LockRecord {
        LockRecord {
            owner: "me".to_owned(),
            acquired_at: 1000,
            expires_at,
            note: None,
        }
    }

    /// A data store over a transport that has no answers: any request that is sent shows in its
    /// record, and fails.
    fn data_store() -> (ProjectStore<FakeTransport, FakeClock>, FakeTransport) {
        let transport = FakeTransport::new();
        let clock = FakeClock::new();
        clock.set_wall(1000);
        let client = Arc::new(Client::new(
            Arc::new(rbx_web::spec::Spec::embedded().unwrap()),
            Sender::new(transport.clone(), clock, RetryPolicy::default()),
            Credentials {
                api_key: Some(Secret::new("fake-key-for-the-project-store")),
                cookie: None,
                ..rollout_web::no_credentials()
            },
        ));
        (
            ProjectStore::DataStore(DataStoreBackend::new(
                client,
                "100",
                DataStoreNames::default(),
            )),
            transport,
        )
    }

    #[tokio::test]
    async fn a_data_store_project_hands_the_limit_to_the_data_store() {
        let (store, transport) = data_store();
        // The clock reads 0 and 1000: a limit at either has been reached.
        for limit in [
            SendLimit {
                monotonic: Some(Duration::ZERO),
                wall: None,
            },
            SendLimit {
                monotonic: None,
                wall: Some(1000),
            },
        ] {
            let errors = [
                store.read_lock_by(&limit).await.unwrap_err(),
                store
                    .replace_lock_by(&lock(1900), &lock(1600), &limit)
                    .await
                    .unwrap_err(),
                store
                    .write_by(&State::new(), Some("e1"), &limit)
                    .await
                    .unwrap_err(),
            ];
            for error in errors {
                assert!(
                    matches!(&error, StoreError::Io(text) if text.contains("the time allowed ran out")),
                    "{limit:?}: {error:?}"
                );
            }
        }
        assert!(
            transport.requests().is_empty(),
            "a request was sent past the limit: {:?}",
            transport.requests()
        );
    }

    #[tokio::test]
    async fn a_local_project_has_nothing_to_bound_and_works_as_it_did() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-cli/test-scratch")
            .join(format!("project-store-limit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store: ProjectStore<FakeTransport, FakeClock> =
            ProjectStore::Local(FileStore::new(dir.join("state")));
        let limit = SendLimit {
            monotonic: Some(Duration::ZERO),
            wall: Some(0),
        };
        let version = store
            .write_by(&State::new(), None, &limit)
            .await
            .expect("a file is written whatever the limit");
        assert_eq!(store.read().await.unwrap().unwrap().version, version);
        assert_eq!(store.read_lock_by(&limit).await.unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ------------------------------------- what a failed save of state says of what was saved (round 13)

const WRITE: &str =
    "PATCH apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}";

fn a_data_store() -> ProjectStore<RoutedTransport, FakeClock> {
    let client = std::sync::Arc::new(Client::new(
        std::sync::Arc::new(rbx_web::spec::Spec::embedded().unwrap()),
        Sender::new(
            RoutedTransport::new(),
            FakeClock::new(),
            RetryPolicy::default(),
        ),
        Credentials {
            api_key: Some(Secret::new("fake-store-key-never-real")),
            cookie: None,
            ..rollout_web::no_credentials()
        },
    ));
    ProjectStore::DataStore(DataStoreBackend::new(
        client,
        "100",
        DataStoreNames::default(),
    ))
}

fn a_folder() -> ProjectStore<RoutedTransport, FakeClock> {
    ProjectStore::Local(FileStore::new("not-used"))
}

#[test]
fn a_conflict_is_a_save_that_was_refused_in_either_store() {
    let conflict = StoreError::Conflict {
        expected: Some("e1".to_owned()),
        found: Some("e2".to_owned()),
    };
    assert_eq!(
        a_data_store().save_failure(&conflict),
        SaveFailure::NotSaved
    );
    assert_eq!(a_folder().save_failure(&conflict), SaveFailure::NotSaved);
}

#[test]
fn a_data_store_that_answered_with_a_refusal_did_not_save() {
    // Roblox answered that it did not do it: the key was refused, the request was bad, the entry or
    // the version was not there, the rate limit held it.
    for status in [400, 401, 403, 404, 409, 412, 429] {
        let error = StoreError::Io(format!("{WRITE}: HTTP {status}: no"));
        assert_eq!(
            a_data_store().save_failure(&error),
            SaveFailure::NotSaved,
            "{status}"
        );
    }
    // The refusal of the key carries its advice after Roblox's answer, and is one all the same.
    let refused = explain_refusal(StoreError::Io(format!(
        "{WRITE}: HTTP 403: Insufficient scope"
    )));
    assert_eq!(a_data_store().save_failure(&refused), SaveFailure::NotSaved);
}

#[test]
fn a_data_store_that_may_have_acted_on_the_request_is_not_known_to_have_failed_to_save() {
    // A request that timed out (408), an answer from a server that failed (5xx), a transport error
    // or timeout (no answer at all), and a success that cannot be read: the save may have been made.
    for error in [
        StoreError::Io(format!("{WRITE}: HTTP 408: Request Timeout")),
        StoreError::Io(format!("{WRITE}: HTTP 500: oops")),
        StoreError::Io(format!("{WRITE}: HTTP 503: oops")),
        StoreError::Io(format!(
            "{WRITE}: request failed after 4 attempt(s): request timed out"
        )),
        StoreError::Io(format!(
            "{WRITE}: request failed after 1 attempt(s): connection failed: reset"
        )),
        StoreError::Corrupt("data store entry response is missing a usable etag".to_owned()),
    ] {
        assert_eq!(
            a_data_store().save_failure(&error),
            SaveFailure::Unknown,
            "{error:?}"
        );
    }
}

#[test]
fn a_local_folder_that_failed_to_save_did_not() {
    // It renames a whole file into place or it does not, and says an error when it did not.
    for error in [
        StoreError::Io("failed to replace state.json: access is denied".to_owned()),
        StoreError::Corrupt("state serial 1 must be greater than stored serial 1".to_owned()),
    ] {
        assert_eq!(
            a_folder().save_failure(&error),
            SaveFailure::NotSaved,
            "{error:?}"
        );
    }
}

// ------------------------------- a save that may have been made although it failed (round 15)

fn a_save_that_may_have_been_made(reason: &str) -> StoreError {
    StoreError::SaveUnknown {
        reason: reason.to_owned(),
        another_state_stored: false,
    }
}

#[test]
fn a_save_that_may_have_been_carried_out_is_not_known_to_have_failed_in_either_store() {
    // The data store says so when an attempt of the save may have been carried out: a refusal that
    // came after one is no refusal, whatever its status.
    for another_state_stored in [false, true] {
        let error = StoreError::SaveUnknown {
            reason: format!(
                "{WRITE}: HTTP 429: slow down; an earlier attempt of the request may have been carried out"
            ),
            another_state_stored,
        };
        assert_eq!(
            a_data_store().save_failure(&error),
            SaveFailure::Unknown,
            "{error:?}"
        );
        assert_eq!(a_folder().save_failure(&error), SaveFailure::Unknown);
    }
}

#[test]
fn a_status_in_the_text_of_a_save_that_may_have_been_carried_out_does_not_make_it_a_refusal() {
    // The 4xx in the text is the answer to the last attempt, which came after one that may have been
    // carried out.
    for status in [400, 401, 403, 404, 409, 412, 429] {
        let error = a_save_that_may_have_been_made(&format!("{WRITE}: HTTP {status}: no"));
        assert_eq!(
            a_data_store().save_failure(&error),
            SaveFailure::Unknown,
            "{status}"
        );
    }
}

#[test]
fn the_advice_for_a_refused_key_is_given_to_a_save_that_may_have_been_made_too() {
    // The key was refused by the last attempt, after a server error: Roblox's answer comes first,
    // the advice once, and it is still a save whose outcome is not known.
    let error = explain_refusal(a_save_that_may_have_been_made(&format!(
        "{WRITE}: HTTP 403: Insufficient scope; an earlier attempt of the request may have been carried out"
    )));
    let StoreError::SaveUnknown {
        reason,
        another_state_stored,
    } = &error
    else {
        panic!("{error:?}");
    };
    assert!(!*another_state_stored);
    assert!(
        reason.starts_with(&format!("{WRITE}: HTTP 403")),
        "{reason}"
    );
    assert!(
        reason.ends_with(&format!(
            ". Roblox refused the API key for this project's data store: {STATE_STORE_ADVICE}."
        )),
        "{reason}"
    );
    assert_eq!(reason.matches(STATE_STORE_ADVICE).count(), 1);
    assert_eq!(a_data_store().save_failure(&error), SaveFailure::Unknown);
    // A failure that is not a refusal of the key is left as it was.
    let other = a_save_that_may_have_been_made(&format!("{WRITE}: HTTP 503: unavailable"));
    assert_eq!(explain_refusal(other.clone()), other);
}

#[test]
fn a_folder_and_a_data_store_that_saved_nothing_odd_have_no_notes() {
    assert!(a_folder().take_notes().is_empty());
    assert!(a_data_store().take_notes().is_empty());
}
