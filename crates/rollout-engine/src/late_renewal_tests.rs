//! Round 10, fix 2: what a run says when a renewal of its lock lands after the lease it renews has
//! ended (the ninth review's finding 2). The message has to be true of the resource in hand: it
//! says "Nothing was sent" only when nothing of the resource was. Every client is over a
//! `RoutedTransport` with a `FakeClock`, and every store is a memory store: nothing here can open a
//! connection. Each test uses a directory of its own, cleared before use.
//!
//! Every run is run A. Its lock is taken at wall second 1000 for 600 seconds. A write takes the
//! time the test gives it on both clocks, and A's first renewal takes 300 seconds more: so a run
//! whose first renewal falls due after a write of 350 or 400 seconds has the renewal land after
//! the lease it renews (to 1600) has ended.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{
    Clock, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rollout_resources::Definition;
use rollout_state::{LockRecord, MemoryStore, Revision, State, StateStore, StoreError, Versioned};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, apply};
use crate::testing::{COOKIE, KEY, definition};

/// What a run says when nothing of the resource in hand was sent: the words round 9 chose.
const NOTHING_SENT: &str = "the lease ended while the lock was being renewed; another run may have planned in the gap. Nothing was sent. Run rollout plan.";

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-late-renewal-tests")
        .join(unique);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Routes whose every write takes the next number of seconds in `writes` (none left: no time) on
/// both clocks, once it has been answered. The limit of one request is a minute, as in the binary.
#[derive(Clone)]
struct Timed {
    inner: RoutedTransport,
    clock: FakeClock,
    writes: Arc<Mutex<VecDeque<u64>>>,
}

impl Transport for Timed {
    fn request_limit(&self) -> Duration {
        self.inner.request_limit()
    }

    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let response = self.inner.send(request).await;
        if request.method != Method::Get {
            let seconds = self.writes.lock().unwrap().pop_front().unwrap_or(0);
            self.clock.advance(Duration::from_secs(seconds));
            let wall = self.clock.wall_secs().unwrap();
            self.clock.set_wall(wall + seconds);
        }
        response
    }
}

/// A memory store whose first renewal by run A takes 300 seconds, on both clocks, before it lands.
struct SlowRenewal {
    inner: MemoryStore,
    clock: FakeClock,
    armed: AtomicBool,
}

impl StateStore for SlowRenewal {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        self.inner.write(state, expected).await
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        if lock.owner == "A" && expected.owner == "A" && self.armed.swap(false, Ordering::SeqCst) {
            self.clock.advance(Duration::from_secs(300));
            let wall = self.clock.wall_secs().unwrap();
            self.clock.set_wall(wall + 300);
        }
        self.inner.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

/// What a run and its store ended with.
struct Ended {
    result: Result<ApplyReport, String>,
    /// The state as it stands in the store.
    stored: Option<State>,
    /// The lock as it stands in the store.
    lock: Option<LockRecord>,
    /// Every request that was not a GET.
    writes: Vec<HttpRequest>,
    /// Requests that matched no route.
    unmatched: Vec<HttpRequest>,
}

impl Ended {
    fn report(&self) -> &ApplyReport {
        self.result.as_ref().expect("the run ended in an error")
    }

    fn resource(&self, address: &str) -> &crate::apply::ResourceResult {
        self.report()
            .resources
            .iter()
            .find(|r| r.address == address)
            .unwrap_or_else(|| panic!("no result for {address}: {:?}", self.report()))
    }
}

/// One run of A over `project`: its routes, how long each write takes, what is on disk.
struct Run {
    name: &'static str,
    definitions: Vec<Definition>,
    project: Value,
    routes: RoutedTransport,
    /// How long each write takes, in order, in seconds.
    writes: Vec<u64>,
    files: Vec<(&'static str, &'static [u8])>,
    state: State,
    allow_purchases: bool,
}

impl Run {
    fn new(name: &'static str, kinds: &[&str], project: Value) -> Self {
        let routes = RoutedTransport::new();
        routes.set_request_limit(Duration::from_secs(60));
        Self {
            name,
            definitions: kinds.iter().map(|kind| definition(kind)).collect(),
            project,
            routes,
            writes: Vec::new(),
            files: Vec::new(),
            state: State::new(),
            allow_purchases: false,
        }
    }

    async fn go(self) -> Ended {
        let dir = dir(self.name);
        for (name, bytes) in &self.files {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        let clock = FakeClock::new();
        clock.set_wall(1000);
        let transport = Timed {
            inner: self.routes.clone(),
            clock: clock.clone(),
            writes: Arc::new(Mutex::new(self.writes.iter().copied().collect())),
        };
        let client = rbx_web::client::Client::new(
            Arc::new(rbx_web::spec::Spec::embedded().unwrap()),
            Sender::new(transport, clock.clone(), RetryPolicy::default()),
            rbx_web::client::Credentials {
                api_key: Some(rbx_web::client::Secret::new(KEY)),
                cookie: Some(rbx_web::client::Secret::new(COOKIE)),
                ..rollout_web::no_credentials()
            },
        );
        let store = SlowRenewal {
            inner: MemoryStore::new(),
            clock: clock.clone(),
            armed: AtomicBool::new(true),
        };
        let mut state = self.state.clone();
        let result = apply(
            &client,
            &ApplyInput {
                definitions: &self.definitions,
                sections: self.project.as_object().unwrap(),
                universe: "100",
                project_dir: &dir,
                other_tables: &[],
                unknown_tables: &[],
                options: ApplyOptions {
                    allow_purchases: self.allow_purchases,
                    allow_spending: false,
                    publish: false,
                    written_by: "late-renewal",
                    written_at: "2026-12-01T00:00:00Z",
                    lock_owner: "A",
                    now: 1000,
                    lock_seconds: 600,
                },
            },
            &mut state,
            &mut None,
            &store,
        )
        .await
        .map_err(|error| error.to_string());
        let requests = self.routes.requests();
        Ended {
            result,
            stored: store.inner.read().await.unwrap().map(|v| v.value),
            lock: store.inner.read_lock().await.unwrap(),
            writes: requests
                .into_iter()
                .filter(|r| r.method != Method::Get)
                .collect(),
            unmatched: self.routes.unmatched(),
        }
    }
}

const PASS_CREATE: &str = "game-passes/v1/universes/100/game-passes";

/// The reviewer's upload: an asset whose upload takes 350 seconds, answered with an operation that
/// is not done. The first poll finds less than half of the lease left and renews; the renewal
/// takes 300 seconds, so it lands after the lease it renews has ended.
fn an_upload_whose_operation_is_waited_for() -> Run {
    let mut run = Run::new(
        "upload-waited-for",
        &["asset"],
        json!({"assets": {"model": {
            "name": "Model", "description": "d", "type": "Model",
            "creator": {"user": "1"}, "file": "model.rbxm"
        }}}),
    );
    run.files.push(("model.rbxm", b"model"));
    run.allow_purchases = true;
    run.writes = vec![350];
    run.routes.route_json(
        Method::Post,
        "assets/v1/assets",
        200,
        json!({"operationId": "op1", "done": false}),
    );
    run.routes.route_json(
        Method::Get,
        "operations/op1",
        200,
        json!({"operationId": "op1", "done": false}),
    );
    run
}

#[tokio::test]
async fn a_late_renewal_while_an_upload_is_waited_for_says_the_upload_was_sent_and_names_its_operation()
 {
    let ended = an_upload_whose_operation_is_waited_for().go().await;
    let result = ended.resource("assets.model");
    assert_eq!(result.outcome, Outcome::Failed, "{result:?}");
    let error = result.error.as_deref().unwrap();
    // The upload was sent, and nobody knows what became of it: the message says so, and which
    // operation to look for.
    assert!(!error.contains("Nothing was sent"), "{error}");
    assert!(error.contains("was sent"), "{error}");
    assert!(error.contains("operation op1"), "{error}");
    assert_eq!(
        error,
        "the lease ended while the lock was being renewed, after POST apis/assets/v1/assets was sent; whether it was carried out is not known, operation op1. It is kept as a create that was started: check on Roblox, then rollout state bind assets.model <id> if it is there, or rollout state unbind assets.model if it is not. Run rollout plan."
    );
    assert!(!error.contains(".."), "{error}");
    // The upload was the only write, and nothing was sent after the renewal.
    assert_eq!(ended.writes.len(), 1, "{:?}", ended.writes);
    assert!(ended.unmatched.is_empty(), "{:?}", ended.unmatched);
}

#[tokio::test]
async fn the_upload_a_late_renewal_cut_short_stays_pending_and_the_lock_is_released() {
    let ended = an_upload_whose_operation_is_waited_for().go().await;
    // The entry stays: the upload may have been made, and a person settles it.
    let stored = ended.stored.as_ref().expect("a state was saved");
    assert!(stored.is_pending("assets.model"), "{:?}", stored.pending);
    assert!(stored.resource("assets.model").is_none());
    // The renewal replaced the run's own record, so the run released it.
    assert_eq!(ended.lock, None);
    assert!(!ended.report().succeeded());
}

/// The asset definition with its file made again instead of updated: no built-in kind replaces an
/// item, and a patch file can restore one.
fn an_asset_that_is_replaced() -> Definition {
    let text = include_str!("../../../resources/asset.yml").replace(
        "    write: [create:/fileContent, main:/fileContent]\n",
        "    write: create:/fileContent\n    recreate: true\n",
    );
    assert!(
        text.contains("recreate: true"),
        "the asset's file is not recreated"
    );
    Definition::from_yaml_str(&text).unwrap()
}

#[tokio::test]
async fn a_late_renewal_while_a_replacements_upload_is_waited_for_names_force_and_the_old_item() {
    // Round 13: the eleventh review's minor point. `assets.model` is bound to 555 and its file
    // changed, so the upload makes a new asset first. Its operation is waited for, and the renewal
    // that falls due at the first poll lands late. The address is bound to the item it would
    // replace, so `rollout state bind assets.model <id>` is refused: the message says `--force`, and
    // the old ID again to keep the old item and clear the entry.
    let mut run = an_upload_whose_operation_is_waited_for();
    run.definitions = vec![an_asset_that_is_replaced()];
    run.state.bind("assets.model", "555");
    assert!(run.state.bind_file(
        "assets.model",
        "file",
        rollout_state::FileBinding::new("old-hash", "3", false)
    ));
    run.routes.route_json(
        Method::Get,
        "assets/v1/assets/555",
        200,
        json!({
            "assetId": "555", "displayName": "Model", "description": "d", "assetType": "Model",
            "creationContext": {"creator": {"userId": "1"}}, "revisionId": "3", "state": "Active"
        }),
    );
    let ended = run.go().await;
    let model = ended.resource("assets.model");
    assert_eq!(model.outcome, Outcome::Failed, "{model:?}");
    assert_eq!(
        model.error.as_deref(),
        Some(
            "the lease ended while the lock was being renewed, after POST apis/assets/v1/assets was sent; whether it was carried out is not known, operation op1. It is kept as a replacement that was started, and assets.model is still bound to 555, the item it would replace: check on Roblox, then rollout state bind assets.model <id> --force if the new item is there (555 then stays on Roblox, unmanaged), or rollout state bind assets.model 555 if it is not, which keeps 555 and clears the entry. Run rollout plan."
        ),
        "{model:?}"
    );
    // The old item is bound still, the entry is pending, and the old item was not removed.
    let stored = ended.stored.as_ref().expect("a state was saved");
    assert_eq!(stored.resource("assets.model").unwrap().id, "555");
    assert!(stored.is_pending("assets.model"), "{:?}", stored.pending);
    assert_eq!(ended.writes.len(), 1, "{:?}", ended.writes);
    assert_eq!(ended.lock, None);
}

#[tokio::test]
async fn a_late_renewal_while_an_update_is_waited_for_says_it_was_sent_without_advice_for_a_create()
{
    // The same wait, for an update of an asset that is bound already: the write was sent and its
    // outcome is not known, so the message says so and names the operation. It does not tell a
    // person to unbind the asset: the item is theirs already, and there is no create to settle.
    let mut run = Run::new(
        "late-update-waited-for",
        &["asset"],
        json!({"assets": {"logo": {"name": "Logo", "file": "logo.png"}}}),
    );
    run.files.push(("logo.png", b"new logo bytes"));
    run.state.bind("assets.logo", "555");
    assert!(run.state.bind_file(
        "assets.logo",
        "file",
        rollout_state::FileBinding::new("old-hash", "3", false)
    ));
    run.writes = vec![350];
    run.routes.route_json(
        Method::Get,
        "assets/v1/assets/555",
        200,
        json!({"assetId": "555", "displayName": "Old name", "revisionId": "3"}),
    );
    run.routes.route_json(
        Method::Patch,
        "assets/v1/assets/555",
        200,
        json!({"operationId": "op-2", "done": false}),
    );
    run.routes.route_json(
        Method::Get,
        "operations/op-2",
        200,
        json!({"operationId": "op-2", "done": false}),
    );
    let ended = run.go().await;
    let logo = ended.resource("assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed, "{logo:?}");
    assert_eq!(
        logo.error.as_deref(),
        Some(
            "the lease ended while the lock was being renewed, after PATCH apis/assets/v1/assets/{assetId} was sent; whether it was carried out is not known, operation op-2. Run rollout plan."
        )
    );
    // The asset stays bound, and nothing is pending: there was no create.
    let stored = ended.stored.as_ref().expect("a state was saved");
    assert_eq!(stored.resource("assets.logo").unwrap().id, "555");
    assert!(stored.pending.is_empty(), "{:?}", stored.pending);
    assert_eq!(ended.writes.len(), 1, "{:?}", ended.writes);
    assert_eq!(ended.lock, None);
}

#[tokio::test]
async fn a_late_renewal_at_the_save_after_a_create_is_one_message_with_the_report_and_the_id() {
    // Two passes. The first is created in no time and saved. The second is created in 350 seconds:
    // the save of its ID finds less than half of the lease left and renews, and the renewal lands
    // late. The ninth review's repro read `...Nothing was sent. Run rollout plan.. These items were
    // created in this run...`, with no report of what had been done before.
    let mut run = Run::new(
        "late-at-the-save",
        &["pass"],
        json!({"passes": {"a": {"name": "A"}, "b": {"name": "B"}}}),
    );
    run.writes = vec![0, 350];
    run.routes
        .route_json_times(Method::Post, PASS_CREATE, 200, json!({"gamePassId": 11}), 1);
    run.routes
        .route_json(Method::Post, PASS_CREATE, 200, json!({"gamePassId": 12}));
    run.routes.route_json(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name": "A"}),
    );
    let ended = run.go().await;
    // The run is reported, not lost: the first pass as it was done, the second as the failure.
    let a = ended.resource("passes.a");
    assert_eq!(a.outcome, Outcome::Created, "{a:?}");
    assert_eq!(a.id.as_deref(), Some("11"));
    let b = ended.resource("passes.b");
    assert_eq!(b.outcome, Outcome::Failed, "{b:?}");
    assert_eq!(b.id.as_deref(), Some("12"));
    let error = b.error.as_deref().unwrap();
    // One message: no second sentence that says the opposite, and no double full stop.
    assert!(!error.contains("Nothing was sent"), "{error}");
    assert!(!error.contains(".."), "{error}");
    // It lists what was created and not saved, with the command that adopts it.
    assert!(error.contains("passes.b is ID 12"), "{error}");
    assert!(error.contains("rollout state bind passes.b 12"), "{error}");
    assert_eq!(
        error,
        "the lease ended while the lock was being renewed, after POST apis/game-passes/v1/universes/{universeId}/game-passes was sent and answered; another run may have planned in the gap. These items were created in this run and are not in the saved state: passes.b is ID 12 (rollout state bind passes.b 12). Adopt each with rollout state bind <address> <id>, or it will be created again. Run rollout plan."
    );
    // What is stored: the first pass bound, the second only as a create that was started.
    let stored = ended.stored.as_ref().expect("a state was saved");
    assert_eq!(stored.resource("passes.a").unwrap().id, "11");
    assert!(stored.resource("passes.b").is_none());
    assert!(stored.is_pending("passes.b"), "{:?}", stored.pending);
    assert_eq!(ended.lock, None);
    assert_eq!(ended.writes.len(), 2, "{:?}", ended.writes);
}

#[tokio::test]
async fn a_late_renewal_between_the_calls_of_one_resource_says_the_first_call_was_sent() {
    // The experience's voice chat setting and its team create setting are written by two calls. The first
    // takes 400 seconds, so the renewal that falls due before the second is the one that lands
    // late. The resource was written to before that, and "Nothing was sent" would be untrue of it.
    let mut run = Run::new(
        "late-between-calls",
        &["experience"],
        json!({"experience": {"voiceChat": true, "teamCreate": true}}),
    );
    run.writes = vec![400];
    run.routes.route_json(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"voiceChatEnabled": false}),
    );
    run.routes.route_json(
        Method::Get,
        "universes/100/teamcreate",
        200,
        json!({"isEnabled": false}),
    );
    run.routes
        .route_json(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    run.routes
        .route_json(Method::Patch, "universes/100/teamcreate", 200, json!({}));
    let ended = run.go().await;
    let experience = ended.resource("experience");
    assert_eq!(experience.outcome, Outcome::Failed, "{experience:?}");
    // What the first call wrote is in the report, beside the error.
    assert_eq!(experience.written, ["voiceChat"], "{experience:?}");
    let error = experience.error.as_deref().unwrap();
    assert!(!error.contains("Nothing was sent"), "{error}");
    assert_eq!(
        error,
        "the lease ended while the lock was being renewed; another run may have planned in the gap. Calls for this resource were sent before that, and what they wrote is listed with it; nothing more was sent or saved. Run rollout plan."
    );
    // Only the first call was sent.
    assert_eq!(ended.writes.len(), 1, "{:?}", ended.writes);
    assert!(
        ended.writes[0].url.contains("cloud/v2/universes/100"),
        "{:?}",
        ended.writes
    );
    assert_eq!(ended.lock, None);
}

#[tokio::test]
async fn a_late_renewal_at_the_save_after_a_removal_says_the_removal_was_sent_and_keeps_the_report()
{
    // A pass taken out of the project is taken off sale (a write, which takes 350 seconds) and then
    // forgotten in state. The save that forgets it finds less than half of the lease left, and the
    // renewal lands late: the pass was written to, and the state still binds it.
    let mut run = Run::new("late-after-a-removal", &["pass"], json!({"passes": {}}));
    run.state.bind("passes.vip", "7");
    run.writes = vec![350];
    run.routes.route_json(
        Method::Patch,
        "game-passes/v1/universes/100/game-passes/7",
        200,
        json!({}),
    );
    // Read back, the pass is off sale: the removal is confirmed, and the pass is forgotten.
    run.routes.route_json(
        Method::Get,
        "game-passes/7/creator",
        200,
        json!({"gamePassId": 7, "isForSale": false}),
    );
    let ended = run.go().await;
    let vip = ended.resource("passes.vip");
    assert_eq!(vip.outcome, Outcome::Failed, "{vip:?}");
    assert_eq!(vip.written, ["forSale"], "{vip:?}");
    let error = vip.error.as_deref().unwrap();
    assert!(!error.contains("Nothing was sent"), "{error}");
    assert_eq!(
        error,
        "the lease ended while the lock was being renewed; another run may have planned in the gap. Calls for this resource were sent before that, and what they wrote is listed with it; nothing more was sent or saved. Run rollout plan."
    );
    // The state the run saved before its write is what is stored: the pass is still bound, so the
    // next plan offers the removal again.
    let stored = ended.stored.as_ref().expect("a state was saved");
    assert_eq!(stored.resource("passes.vip").unwrap().id, "7");
    assert_eq!(ended.writes.len(), 1, "{:?}", ended.writes);
    assert_eq!(ended.lock, None);
}

#[tokio::test]
async fn a_late_renewal_at_the_save_of_a_replacement_leaves_the_old_item_alone_and_names_the_new_one()
 {
    // A thumbnail whose image changed is replaced: the new one is created, and only then is the old
    // one removed. The create takes 350 seconds, and the save of the new ID meets a late renewal:
    // the old thumbnail must not be removed, and the report says the new one exists.
    let mut run = Run::new(
        "late-at-a-replacement",
        &["thumbnail"],
        json!({"thumbnails": {"hero": {"image": "hero.png", "altText": "Hero"}}}),
    );
    run.files.push(("hero.png", b"new-image"));
    run.state.bind("thumbnails.hero", "10");
    run.writes = vec![350];
    run.routes.route_json(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode": "en"}),
    );
    run.routes.route_json(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data": [{"languageCode": "en", "mediaAssets": [
            {"mediaAssetId": 10, "mediaAssetAltText": "Hero"}
        ]}]}),
    );
    run.routes.route_json(
        Method::Post,
        "language-codes/en/image",
        200,
        json!({"mediaAssetId": 20}),
    );
    run.routes.route_json(
        Method::Delete,
        "language-codes/en/images/10",
        200,
        json!({}),
    );
    let ended = run.go().await;
    let hero = ended.resource("thumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed, "{hero:?}");
    assert_eq!(hero.id.as_deref(), Some("20"));
    let error = hero.error.as_deref().unwrap();
    assert!(!error.contains("Nothing was sent"), "{error}");
    assert!(!error.contains(".."), "{error}");
    assert!(error.contains("thumbnails.hero is ID 20"), "{error}");
    // The new image's ID was not recorded as the replacement, and the old item was not removed:
    // the message says both, in the words a replacement that failed afterwards uses, so that
    // adopting the new item (which replaces the binding to the old one) is not done blind. The
    // old item is named at the point where it would otherwise be forgotten (round 11, fix 2).
    assert!(
        error.contains("the old item 10 was not removed"),
        "the message does not name the old item: {error}"
    );
    // The binding is bound already, so adopting the new item replaces it, which needs --force.
    assert!(
        error.contains("rollout state bind thumbnails.hero 20 --force"),
        "{error}"
    );
    assert!(
        error.contains("(with --force for a replacement)"),
        "{error}"
    );
    assert!(
        ended.writes.iter().all(|w| w.method != Method::Delete),
        "{:?}",
        ended.writes
    );
    assert_eq!(ended.writes.len(), 1, "{:?}", ended.writes);
    assert_eq!(ended.lock, None);
}

#[tokio::test]
async fn a_late_renewal_before_anything_of_the_resource_was_sent_says_what_it_always_said() {
    // Two badges. The first is written in 400 seconds. The renewal that falls due before the second
    // is begun lands late, and nothing of the second badge has been sent: round 9's words stand.
    let mut run = Run::new(
        "late-before-the-resource",
        &["badge"],
        json!({"badges": {"one": {"name": "A1"}, "two": {"name": "B1"}}}),
    );
    run.state.bind("badges.one", "1");
    run.state.bind("badges.two", "2");
    run.writes = vec![400];
    for (id, live) in [(1u64, "A0"), (2, "B0")] {
        run.routes.route_json(
            Method::Get,
            &format!("badges.roblox.com/v1/badges/{id}"),
            200,
            json!({"id": id, "name": live, "description": "", "enabled": true}),
        );
        run.routes.route_json(
            Method::Patch,
            &format!("legacy-badges/v1/badges/{id}"),
            200,
            json!({}),
        );
    }
    let ended = run.go().await;
    assert_eq!(ended.resource("badges.one").outcome, Outcome::Updated);
    let two = ended.resource("badges.two");
    assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
    assert_eq!(two.error.as_deref(), Some(NOTHING_SENT), "{two:?}");
    assert_eq!(ended.writes.len(), 1, "{:?}", ended.writes);
    assert_eq!(ended.lock, None);
}

#[tokio::test]
async fn a_late_renewal_at_the_save_that_clears_the_pending_creates_is_a_warning_with_round_9s_words()
 {
    // A create Roblox refuses (400, which takes 350 seconds to come back) leaves its pending entry
    // to be cleared by the save at the end of the run. That save finds less than half of the lease
    // left and renews, and the renewal lands late: the entry stays, and the run says why in a
    // warning. Nothing of any resource is in question at that point.
    let mut run = Run::new(
        "late-at-the-end",
        &["pass"],
        json!({"passes": {"a": {"name": "A"}}}),
    );
    run.writes = vec![350];
    run.routes.route_json(
        Method::Post,
        PASS_CREATE,
        400,
        json!({"message": "refused"}),
    );
    let ended = run.go().await;
    let a = ended.resource("passes.a");
    assert_eq!(a.outcome, Outcome::Failed, "{a:?}");
    let warning = ended
        .report()
        .warnings
        .iter()
        .find(|w| w.found.contains("could not save that"))
        .unwrap_or_else(|| panic!("no warning: {:?}", ended.report().warnings));
    assert!(warning.found.contains(NOTHING_SENT), "{}", warning.found);
    // The entry is still stored, and the lock the renewal replaced is released.
    assert!(ended.stored.as_ref().unwrap().is_pending("passes.a"));
    assert_eq!(ended.lock, None);
}

/// What a run says when a renewal landed late, for a resource an earlier call of this run wrote to.
const AFTER_WRITES: &str = "the lease ended while the lock was being renewed; another run may have planned in the gap. Calls for this resource were sent before that, and what they wrote is listed with it; nothing more was sent or saved. Run rollout plan.";

#[tokio::test]
async fn a_late_renewal_at_the_save_of_a_resource_that_had_already_failed_is_reported_beside_its_error()
 {
    // The tenth review's repro. An asset bound to 555 gets a new file (the update call, answered at
    // once with revision 4) and is then archived: Roblox refuses the archive with a 400 that takes
    // 350 seconds to come back. The save of the new file's identity finds less than half of the
    // lease left and renews, and the renewal lands late. The resource had failed already, and the
    // run reported only that: nothing said the lease had ended, or that the state was not saved.
    let mut run = Run::new(
        "late-after-a-failure",
        &["asset"],
        json!({"assets": {"logo": {"name": "Logo", "file": "logo.png", "state": "archived"}}}),
    );
    run.files.push(("logo.png", b"new logo bytes"));
    run.state.bind("assets.logo", "555");
    assert!(run.state.bind_file(
        "assets.logo",
        "file",
        rollout_state::FileBinding::new("old-hash", "3", false)
    ));
    run.writes = vec![0, 350];
    run.routes.route_json(
        Method::Get,
        "assets/v1/assets/555",
        200,
        json!({"assetId": "555", "displayName": "Logo", "description": "", "revisionId": "3", "state": "Active"}),
    );
    run.routes.route_json(
        Method::Patch,
        "assets/v1/assets/555",
        200,
        json!({"operationId": "op-2", "done": true, "response": {"assetId": "555", "revisionId": "4"}}),
    );
    run.routes.route_json(
        Method::Post,
        "555:archive",
        400,
        json!({"message": "archiving refused"}),
    );
    let ended = run.go().await;
    let logo = ended.resource("assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed, "{logo:?}");
    let error = logo.error.as_deref().unwrap();
    // Both are in the resource's error: the 400 that failed it, and the late renewal that found the
    // lease ended at the save, in the words a late renewal after a write always has.
    let refused = error.find("archiving refused");
    let late = error.find(AFTER_WRITES);
    assert!(refused.is_some(), "the earlier error is gone: {error}");
    assert!(late.is_some(), "the late renewal is not said: {error}");
    assert!(refused < late, "the earlier error comes first: {error}");
    assert!(!error.contains(".."), "{error}");
    // What the update wrote is listed with the resource, and the state was not saved: the binding
    // is at the old revision, and the lock the renewal replaced is released.
    assert_eq!(logo.written, ["file"], "{logo:?}");
    let stored = ended.stored.as_ref().expect("a state was saved");
    assert_eq!(
        stored.resource("assets.logo").unwrap().files["file"].remote_id,
        "3"
    );
    assert_eq!(ended.lock, None);
    assert_eq!(ended.writes.len(), 2, "{:?}", ended.writes);
}

#[tokio::test]
async fn a_resource_that_failed_because_the_lease_ended_is_not_told_so_twice() {
    // The failure that met the late renewal already says so: the save that follows finds the lock
    // lost before it began, and adds nothing.
    let mut run = Run::new(
        "late-not-twice",
        &["experience"],
        json!({"experience": {"voiceChat": true, "teamCreate": true}}),
    );
    run.writes = vec![400];
    run.routes.route_json(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"voiceChatEnabled": false}),
    );
    run.routes.route_json(
        Method::Get,
        "universes/100/teamcreate",
        200,
        json!({"isEnabled": false}),
    );
    run.routes
        .route_json(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    run.routes
        .route_json(Method::Patch, "universes/100/teamcreate", 200, json!({}));
    let ended = run.go().await;
    let experience = ended.resource("experience");
    assert_eq!(experience.outcome, Outcome::Failed, "{experience:?}");
    assert_eq!(experience.error.as_deref(), Some(AFTER_WRITES));
}
