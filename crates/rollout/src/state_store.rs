//! The command layer's two possible stores. No dynamic dispatch is needed for
//! StateStore's asynchronous methods.

use rbx_web::http::{Clock, Transport};
use rollout_engine::doctor::STATE_STORE_ADVICE;
use rollout_state::{
    DataStoreBackend, FileStore, LockRecord, Revision, SendLimit, State, StateStore, StoreError,
    Versioned,
};

pub(crate) enum ProjectStore<T: Transport, C: Clock> {
    Local(FileStore),
    DataStore(DataStoreBackend<T, C>),
}

/// What is added to a failure of the data store that was Roblox refusing the API key (401 or 403),
/// so the person reading it knows what to do. The data store's error carries Roblox's answer as
/// text (`<operation>: HTTP <status>: <message>`), and that is what is read here.
pub(crate) fn explain_refusal(error: StoreError) -> StoreError {
    let advised = |text: &str| {
        format!(
            "{}. Roblox refused the API key for this project's data store: {STATE_STORE_ADVICE}.",
            text.trim_end().trim_end_matches(['.', ':']).trim_end()
        )
    };
    let refused = |text: &str| text.contains(": HTTP 401:") || text.contains(": HTTP 403:");
    match error {
        StoreError::Io(text) if refused(&text) => StoreError::Io(advised(&text)),
        // The last attempt of a save was refused, after one that may have been carried out: the key
        // was refused all the same, and the save still may have been made.
        StoreError::SaveUnknown {
            reason,
            another_state_stored,
        } if refused(&reason) => StoreError::SaveUnknown {
            reason: advised(&reason),
            another_state_stored,
        },
        other => other,
    }
}

/// What a failed save of state says of whether the state was saved: a caller that has changed
/// other things for it has to know whether to put them back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveFailure {
    /// The store answered that it did not save: the version moved, Roblox refused the request, or a
    /// local file could not be put in place. The state is as it was.
    NotSaved,
    /// The request may have been acted on before it failed (no answer at all, a timeout, a server
    /// that failed, an answer that could not be read), so the state may or may not have been saved.
    Unknown,
}

/// The HTTP status in the text of a failure of the data store (`<operation>: HTTP <status>:
/// <message>`), when Roblox answered at all.
fn http_status(text: &str) -> Option<u16> {
    let after = &text[text.find(": HTTP ")? + ": HTTP ".len()..];
    let (digits, rest) = after.split_at(after.find(|c: char| !c.is_ascii_digit())?);
    if digits.len() != 3 || !rest.starts_with(':') {
        return None;
    }
    digits.parse().ok()
}

impl<T: Transport, C: Clock> ProjectStore<T, C> {
    /// What the store did that a person running the command should hear of, once, and then forgets:
    /// a save that was found to have been made after it had looked like a failure (see
    /// [`DataStoreBackend::take_notes`]). A folder has none.
    pub(crate) fn take_notes(&self) -> Vec<String> {
        match self {
            Self::Local(_) => Vec::new(),
            Self::DataStore(store) => store.take_notes(),
        }
    }

    /// What `error`, which a write of state returned, says of whether the state was saved. Only a
    /// failure that says the store did not save is [`SaveFailure::NotSaved`]: anything that may have
    /// reached Roblox and been carried out is [`SaveFailure::Unknown`], so a caller does not take
    /// back what a state that was saved depends on.
    ///
    /// The data store says which it is by the kind of error it returns. A [`StoreError::Conflict`]
    /// and an [`StoreError::Io`] whose status is a refusal come only from a save that no attempt
    /// could have carried out: the sender sends a save again after a server error or a lost answer,
    /// so the answer to a retry (a 412 that meets the version the first attempt made, a 429 that
    /// outlasts the retries) is a [`StoreError::SaveUnknown`], never one of those, unless the
    /// entry shows that the save was made and the save succeeded.
    pub(crate) fn save_failure(&self, error: &StoreError) -> SaveFailure {
        match (self, error) {
            // An attempt of the save may have been carried out, whatever the last answer was.
            (_, StoreError::SaveUnknown { .. }) => SaveFailure::Unknown,
            // The version it was to replace is not the stored one: the store refused the write.
            (_, StoreError::Conflict { .. }) => SaveFailure::NotSaved,
            // A folder renames a whole file into place or does not, and says an error when it did
            // not.
            (Self::Local(_), _) => SaveFailure::NotSaved,
            // Roblox answered with a refusal (a 4xx; a request that timed out, 408, says nothing of
            // what became of it): nothing was saved.
            (Self::DataStore(_), StoreError::Io(text))
                if http_status(text)
                    .is_some_and(|status| (400..500).contains(&status) && status != 408) =>
            {
                SaveFailure::NotSaved
            }
            (Self::DataStore(_), _) => SaveFailure::Unknown,
        }
    }
}

impl<T: Transport, C: Clock> StateStore for ProjectStore<T, C> {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        match self {
            Self::Local(store) => store.read().await,
            Self::DataStore(store) => store.read().await.map_err(explain_refusal),
        }
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        match self {
            Self::Local(store) => store.write(state, expected).await,
            Self::DataStore(store) => store.write(state, expected).await.map_err(explain_refusal),
        }
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        match self {
            Self::Local(store) => store.read_lock().await,
            Self::DataStore(store) => store.read_lock().await.map_err(explain_refusal),
        }
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.create_lock(lock).await,
            Self::DataStore(store) => store.create_lock(lock).await.map_err(explain_refusal),
        }
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.replace_lock(lock, expected).await,
            Self::DataStore(store) => store
                .replace_lock(lock, expected)
                .await
                .map_err(explain_refusal),
        }
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.remove_lock(expected).await,
            Self::DataStore(store) => store.remove_lock(expected).await.map_err(explain_refusal),
        }
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        match self {
            Self::Local(store) => store.delete_lock().await,
            Self::DataStore(store) => store.delete_lock().await.map_err(explain_refusal),
        }
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        match self {
            Self::Local(store) => store.history().await,
            Self::DataStore(store) => store.history().await.map_err(explain_refusal),
        }
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        match self {
            Self::Local(store) => store.read_version(version).await,
            Self::DataStore(store) => store.read_version(version).await.map_err(explain_refusal),
        }
    }

    // The three calls a run holds to its lease. They are forwarded, not left to the defaults: a
    // default would drop the limit, and the data store would send what it was never to send.
    async fn write_by(
        &self,
        state: &State,
        expected: Option<&str>,
        limit: &SendLimit,
    ) -> Result<String, StoreError> {
        match self {
            Self::Local(store) => store.write_by(state, expected, limit).await,
            Self::DataStore(store) => store
                .write_by(state, expected, limit)
                .await
                .map_err(explain_refusal),
        }
    }

    async fn read_lock_by(&self, limit: &SendLimit) -> Result<Option<LockRecord>, StoreError> {
        match self {
            Self::Local(store) => store.read_lock_by(limit).await,
            Self::DataStore(store) => store.read_lock_by(limit).await.map_err(explain_refusal),
        }
    }

    async fn replace_lock_by(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
        limit: &SendLimit,
    ) -> Result<bool, StoreError> {
        match self {
            Self::Local(store) => store.replace_lock_by(lock, expected, limit).await,
            Self::DataStore(store) => store
                .replace_lock_by(lock, expected, limit)
                .await
                .map_err(explain_refusal),
        }
    }
}

#[cfg(test)]
#[path = "state_store_tests.rs"]
mod tests;
