//! Round 8, fix 2: a plan made while another run applies is not carried out, and a request the
//! lease cannot outlast is not sent. Every client is over a `RoutedTransport` with a `FakeClock`
//! and every store is a memory store. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use rollout_http::testing::{FakeClock, RoutedTransport};
use rollout_http::{
    HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rollout_state::{
    LockRecord, MemoryStore, Revision, State, StateStore, StoreError, Versioned, acquire_lock,
    release_lock,
};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, Outcome, apply_plan, apply_plan_with, apply_with};
use crate::plan::{LockSeen, PlanInput, plan_for_apply, plan_guarded, plan_with};
use crate::reader::EngineError;
use crate::seal::Sealing;
use crate::testing::{COOKIE, KEY, definition};

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-lease-tests")
        .join(unique);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A transport over routes whose non-GET requests take `write_seconds` of the shared clock, and
/// whose limit for one request is `limit`, as the test sets it.
#[derive(Clone)]
struct SlowTransport {
    inner: RoutedTransport,
    clock: FakeClock,
    /// How far each request that is not a GET moves the monotonic clock.
    write_seconds: Arc<AtomicU64>,
    /// The wall clock is set to this Unix second by the next write, when it is not zero.
    wall_after_write: Arc<AtomicU64>,
    limit: Arc<AtomicU64>,
}

impl Transport for SlowTransport {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let response = self.inner.send(request).await;
        if request.method != Method::Get {
            self.clock.advance(Duration::from_secs(
                self.write_seconds.load(Ordering::SeqCst),
            ));
            let wall = self.wall_after_write.swap(0, Ordering::SeqCst);
            if wall != 0 {
                self.clock.set_wall(wall);
            }
        }
        response
    }

    fn request_limit(&self) -> Duration {
        Duration::from_secs(self.limit.load(Ordering::SeqCst))
    }
}

struct Env {
    client: rollout_client::Client<SlowTransport, FakeClock>,
    transport: SlowTransport,
    clock: FakeClock,
    dir: PathBuf,
}

impl Env {
    fn new(name: &str) -> Self {
        let clock = FakeClock::new();
        clock.set_wall(1000);
        let transport = SlowTransport {
            inner: RoutedTransport::new(),
            clock: clock.clone(),
            write_seconds: Arc::default(),
            wall_after_write: Arc::default(),
            limit: Arc::default(),
        };
        let spec = Arc::new(rollout_spec::Spec::embedded().unwrap());
        let client = rollout_client::Client::new(
            spec,
            Sender::new(transport.clone(), clock.clone(), RetryPolicy::default()),
            rollout_client::Credentials {
                api_key: Some(rollout_client::Secret::new(KEY)),
                cookie: Some(rollout_client::Secret::new(COOKIE)),
            },
        );
        let env = Self {
            client,
            transport,
            clock,
            dir: dir(name),
        };
        // The experience's settings: visibility is PRIVATE, and a change of it is a PATCH.
        env.transport.inner.route_json(
            Method::Get,
            "cloud/v2/universes/100",
            200,
            json!({"visibility": "PRIVATE", "voiceChatEnabled": false}),
        );
        env.transport
            .inner
            .route_json(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
        env
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .inner
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    fn requests(&self) -> usize {
        self.transport.inner.requests().len()
    }
}

fn project() -> Value {
    json!({"experience": {"visibility": "public"}})
}

fn options(now: u64, lock_seconds: u64) -> ApplyOptions<'static> {
    ApplyOptions {
        allow_purchases: false,
        publish: false,
        written_by: "lease",
        written_at: "2026-12-01T00:00:00Z",
        lock_owner: "me",
        now,
        lock_seconds,
    }
}

fn input<'a>(
    env: &'a Env,
    defs: &'a [rollout_resources::Definition],
    project: &'a Value,
    now: u64,
    lock_seconds: u64,
) -> ApplyInput<'a> {
    ApplyInput {
        definitions: defs,
        sections: project.as_object().unwrap(),
        universe: "100",
        project_dir: &env.dir,
        options: options(now, lock_seconds),
    }
}

fn plan_input<'a>(
    env: &'a Env,
    defs: &'a [rollout_resources::Definition],
    project: &'a Value,
    state: &'a State,
) -> PlanInput<'a> {
    PlanInput {
        definitions: defs,
        sections: project.as_object().unwrap(),
        state,
        universe: "100",
        project_dir: &env.dir,
    }
}

// ------------------------------------------------------------------------ (a) the engine's rule

#[tokio::test]
async fn apply_with_refuses_before_reading_roblox_when_another_run_holds_the_lock() {
    let env = Env::new("held-before-reading");
    let defs = [definition("experience")];
    let store = MemoryStore::new();
    acquire_lock(&store, "other", 1000, 600, Some("apply"))
        .await
        .unwrap();
    let project = project();
    let mut state = State::new();
    let error = apply_with(
        &env.client,
        &input(&env, &defs, &project, 1000, 600),
        &mut state,
        &mut None,
        &store,
        &Sealing::none(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, EngineError::Locked { holder, expires_at } if holder == "other" && *expires_at == 1600),
        "{error}"
    );
    assert_eq!(env.requests(), 0, "Roblox was read");
}

#[tokio::test]
async fn apply_with_ignores_a_lock_whose_time_has_passed() {
    let env = Env::new("expired-lock");
    let defs = [definition("experience")];
    let store = MemoryStore::new();
    acquire_lock(&store, "other", 100, 600, None).await.unwrap(); // expires at 700
    let project = project();
    let mut state = State::new();
    let report = apply_with(
        &env.client,
        &input(&env, &defs, &project, 1000, 600),
        &mut state,
        &mut None,
        &store,
        &Sealing::none(),
    )
    .await
    .unwrap();
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(env.writes().len(), 1);
}

#[tokio::test]
async fn a_plan_made_while_another_run_held_the_lock_is_not_carried_out_after_it_finishes() {
    // The reviewer's sequence: B plans while A is applying, A finishes, B is then asked to apply.
    let env = Env::new("planned-during-apply");
    let defs = [definition("experience")];
    let store = MemoryStore::new();
    acquire_lock(&store, "A", 1000, 600, Some("apply"))
        .await
        .unwrap();
    let project = project();
    let mut state = State::new();
    let planned = plan_guarded(
        &env.client,
        &plan_input(&env, &defs, &project, &state),
        &store,
        &Sealing::none(),
    )
    .await
    .unwrap();
    assert_eq!(
        planned.lock,
        Some(LockSeen::Held {
            owner: "A".to_owned(),
            expires_at: 1600
        })
    );
    assert!(planned.has_changes());
    release_lock(&store, "A").await.unwrap();
    let error = apply_plan(
        &env.client,
        &input(&env, &defs, &project, 1000, 600),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, EngineError::State { message } if message.contains("while another run held the state lock")),
        "{error}"
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_plan_that_carries_no_record_of_the_lock_is_not_carried_out() {
    let env = Env::new("no-record");
    let defs = [definition("experience")];
    let project = project();
    let mut state = State::new();
    let planned = plan_with(
        &env.client,
        &plan_input(&env, &defs, &project, &state),
        &Sealing::none(),
    )
    .await
    .unwrap();
    assert_eq!(planned.lock, None);
    let error = apply_plan_with(
        &env.client,
        &input(&env, &defs, &project, 1000, 600),
        &planned,
        &mut state,
        &mut None,
        &MemoryStore::new(),
        &Sealing::none(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, EngineError::State { message } if message.contains("not made under the engine's protection")),
        "{error}"
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_plan_made_under_a_free_or_expired_lock_is_carried_out() {
    for expired in [false, true] {
        let env = Env::new(&format!("free-{expired}"));
        let defs = [definition("experience")];
        let store = MemoryStore::new();
        if expired {
            acquire_lock(&store, "old", 100, 600, None).await.unwrap();
        }
        let project = project();
        let mut state = State::new();
        let planned = plan_for_apply(
            &env.client,
            &plan_input(&env, &defs, &project, &state),
            &store,
            &Sealing::none(),
        )
        .await
        .unwrap();
        assert!(matches!(
            planned.lock,
            Some(LockSeen::Free | LockSeen::Expired { .. })
        ));
        let report = apply_plan(
            &env.client,
            &input(&env, &defs, &project, 1000, 600),
            &planned,
            &mut state,
            &mut None,
            &store,
        )
        .await
        .unwrap();
        assert!(report.succeeded(), "{expired}: {report:?}");
        assert_eq!(env.writes().len(), 1);
    }
}

// ----------------------------------------------------------------------- (b) a request in flight

/// A store that counts renewals of the lock and moves the shared clock on at the first state read.
struct TimedStore {
    inner: MemoryStore,
    clock: FakeClock,
    read_advance: AtomicU64,
    renewals: AtomicUsize,
}

impl TimedStore {
    fn new(clock: FakeClock) -> Self {
        Self {
            inner: MemoryStore::new(),
            clock,
            read_advance: AtomicU64::new(0),
            renewals: AtomicUsize::new(0),
        }
    }
}

impl StateStore for TimedStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        let by = self.read_advance.swap(0, Ordering::SeqCst);
        self.clock.advance(Duration::from_secs(by));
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
        self.renewals.fetch_add(1, Ordering::SeqCst);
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

async fn run(
    env: &Env,
    store: &TimedStore,
    lock_seconds: u64,
    project: &Value,
) -> crate::apply::ApplyReport {
    let defs = [definition("experience")];
    let mut state = State::new();
    apply_with(
        &env.client,
        &input(env, &defs, project, 1000, lock_seconds),
        &mut state,
        &mut None,
        store,
        &Sealing::none(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn nothing_is_dispatched_when_the_lease_has_no_more_than_one_request_left() {
    // A lease of 60 seconds, less the second the clock's rounding can hide, against a request
    // that can last 60: whatever is sent could outlive it, and a renewal gives the same again.
    let env = Env::new("margin-short");
    env.transport.limit.store(60, Ordering::SeqCst);
    let store = TimedStore::new(env.clock.clone());
    let report = run(&env, &store, 60, &project()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(!report.succeeded(), "{report:?}");
    // The lock was not lost: it is a lease too short for a request, and it is released.
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn a_renewal_that_restores_the_margin_lets_the_write_go_ahead() {
    // A lease of 100 seconds, 45 of them gone: 54 are left, less than a request can last, and
    // more than half the lease. The lock is renewed for the margin, and the write goes.
    let env = Env::new("margin-renewed");
    env.transport.limit.store(60, Ordering::SeqCst);
    let store = TimedStore::new(env.clock.clone());
    store.read_advance.store(45, Ordering::SeqCst);
    let report = run(&env, &store, 100, &project()).await;
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(env.writes().len(), 1);
    assert!(store.renewals.load(Ordering::SeqCst) >= 1);
}

#[tokio::test]
async fn a_lease_with_plenty_left_dispatches_as_before() {
    let env = Env::new("margin-plenty");
    env.transport.limit.store(60, Ordering::SeqCst);
    let store = TimedStore::new(env.clock.clone());
    let report = run(&env, &store, 600, &project()).await;
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(env.writes().len(), 1);
}

const IN_FLIGHT: &str = "the lease ended while this call was in flight; another run may have planned without seeing it. Run rollout plan.";

#[tokio::test]
async fn a_call_that_returns_after_the_lease_ended_is_failed_and_nothing_follows_it() {
    for on_wall in [false, true] {
        let env = Env::new(&format!("in-flight-{on_wall}"));
        let defs = [definition("pass")];
        env.transport.inner.route_json(
            Method::Post,
            "game-passes/v1/universes/100/game-passes",
            200,
            json!({"gamePassId": 11}),
        );
        env.transport.inner.route_json(
            Method::Get,
            "game-passes/11/creator",
            200,
            json!({"name": "VIP"}),
        );
        if on_wall {
            // The machine slept during the call: the wall clock is past the lease (to 1600), and the
            // monotonic clock hardly moved.
            env.transport.wall_after_write.store(2000, Ordering::SeqCst);
        } else {
            env.transport.write_seconds.store(700, Ordering::SeqCst);
        }
        let project = json!({"passes": {"vip": {"name": "VIP"}, "second": {"name": "Second"}}});
        let store = TimedStore::new(env.clock.clone());
        let mut state = State::new();
        let report = apply_with(
            &env.client,
            &input(&env, &defs, &project, 1000, 600),
            &mut state,
            &mut None,
            &store,
            &Sealing::none(),
        )
        .await
        .unwrap();
        assert!(!report.succeeded(), "{on_wall}: {report:?}");
        let first = report
            .resources
            .iter()
            .find(|r| r.address == "passes.vip")
            .unwrap();
        assert_eq!(first.outcome, Outcome::Failed, "{on_wall}: {first:?}");
        assert!(
            first
                .error
                .as_deref()
                .is_some_and(|e| e.contains(IN_FLIGHT)),
            "{on_wall}: {first:?}"
        );
        // The create is not recorded as made, and its pending entry is kept.
        assert!(state.resource("passes.vip").is_none());
        let saved = store.inner.read().await.unwrap().unwrap().value;
        assert!(
            saved.is_pending("passes.vip"),
            "{on_wall}: {:?}",
            saved.pending
        );
        // Nothing was sent after it.
        assert_eq!(env.writes().len(), 1, "{on_wall}: {:?}", env.writes());
    }
}

#[tokio::test]
async fn a_call_that_returns_inside_the_lease_is_a_success_as_before() {
    let env = Env::new("in-flight-fine");
    env.transport.write_seconds.store(5, Ordering::SeqCst);
    let store = TimedStore::new(env.clock.clone());
    let report = run(&env, &store, 600, &project()).await;
    assert!(report.succeeded(), "{report:?}");
}

#[tokio::test]
async fn a_settings_write_that_returns_after_the_lease_ended_is_not_a_success() {
    // The reviewer's sequence: the request is dispatched inside the lease and completes after it.
    let env = Env::new("in-flight-settings");
    env.transport.write_seconds.store(700, Ordering::SeqCst);
    let store = TimedStore::new(env.clock.clone());
    let report = run(&env, &store, 600, &project()).await;
    assert!(!report.succeeded(), "{report:?}");
    let experience = &report.resources[0];
    assert_eq!(experience.outcome, Outcome::Failed, "{experience:?}");
    assert!(
        experience
            .error
            .as_deref()
            .is_some_and(|e| e.contains(IN_FLIGHT)),
        "{experience:?}"
    );
    assert_eq!(env.writes().len(), 1);
}
