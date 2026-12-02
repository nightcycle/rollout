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
