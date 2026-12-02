#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rollout_engine::doctor::STATE_STORE_ADVICE;
use rollout_state::StoreError;

use super::explain_refusal;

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

    use rollout_client::{Client, Credentials, Secret};
    use rollout_http::testing::{FakeClock, FakeTransport};
    use rollout_http::{RetryPolicy, Sender};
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
            Arc::new(rollout_spec::Spec::embedded().unwrap()),
            Sender::new(transport.clone(), clock, RetryPolicy::default()),
            Credentials {
                api_key: Some(Secret::new("fake-key-for-the-project-store")),
                cookie: None,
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
