//! Round 8, fix 2: a plan made while another run applies is not carried out, and a request the
//! lease cannot outlast is not sent. Every client is over a `RoutedTransport` with a `FakeClock`
//! and every store is a memory store. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{
    Clock, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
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
    client: rbx_web::client::Client<SlowTransport, FakeClock>,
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
        let spec = Arc::new(rbx_web::spec::Spec::embedded().unwrap());
        let client = rbx_web::client::Client::new(
            spec,
            Sender::new(transport.clone(), clock.clone(), RetryPolicy::default()),
            rbx_web::client::Credentials {
                api_key: Some(rbx_web::client::Secret::new(KEY)),
                cookie: Some(rbx_web::client::Secret::new(COOKIE)),
                ..rollout_web::no_credentials()
            },
        );
        let env = Self {
            client,
            transport,
            clock,
            dir: dir(name),
        };
        // The experience's settings: voice chat is off, and a change of it is a PATCH.
        env.transport.inner.route_json(
            Method::Get,
            "cloud/v2/universes/100",
            200,
            json!({"voiceChatEnabled": false}),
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
    json!({"experience": {"voiceChat": true}})
}

fn options(now: u64, lock_seconds: u64) -> ApplyOptions<'static> {
    ApplyOptions {
        allow_purchases: false,
        allow_spending: false,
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
        other_tables: &[],
        unknown_tables: &[],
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
        other_tables: &[],
        unknown_tables: &[],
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

// ---------------------------------------------------------------------------------------------
// Round 9, fix 1: a renewal that lands after the lease it renews has ended is a lost lock.
// ---------------------------------------------------------------------------------------------

use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use rollout_resources::Definition;

use crate::plan::Plan;

const RENEWED_LATE: &str = "the lease ended while the lock was being renewed; another run may have planned in the gap. Nothing was sent. Run rollout plan.";

/// The experience's badges `1` and `2`, named A0 and B0 on Roblox; a PATCH of either is answered.
fn badge_env(name: &str) -> Env {
    let env = Env::new(name);
    for (id, live) in [(1u64, "A0"), (2, "B0")] {
        env.transport.inner.route_json(
            Method::Get,
            &format!("badges.roblox.com/v1/badges/{id}"),
            200,
            json!({"id": id, "name": live, "description": "", "enabled": true}),
        );
        env.transport.inner.route_json(
            Method::Patch,
            &format!("legacy-badges/v1/badges/{id}"),
            200,
            json!({}),
        );
    }
    env
}

fn bound_badges() -> State {
    let mut state = State::new();
    state.bind("badges.one", "1");
    state.bind("badges.two", "2");
    state
}

fn client_over(env: &Env) -> rbx_web::client::Client<SlowTransport, FakeClock> {
    rbx_web::client::Client::new(
        Arc::new(rbx_web::spec::Spec::embedded().unwrap()),
        Sender::new(
            env.transport.clone(),
            env.clock.clone(),
            RetryPolicy::default(),
        ),
        rbx_web::client::Credentials {
            api_key: Some(rbx_web::client::Secret::new(KEY)),
            cookie: Some(rbx_web::client::Secret::new(COOKIE)),
            ..rollout_web::no_credentials()
        },
    )
}

fn options_of(owner: &'static str, now: u64) -> ApplyOptions<'static> {
    ApplyOptions {
        lock_owner: owner,
        ..options(now, 600)
    }
}

/// Run B: another job, with its own project, that reads the state, then the lock, then Roblox.
struct RunB<'a> {
    defs: &'a [Definition],
    project: &'a Value,
    client: &'a rbx_web::client::Client<SlowTransport, FakeClock>,
}

/// A memory store whose first renewal by run A is slow: the monotonic clock moves on by `mono_by`
/// seconds and the wall clock by `wall_by` before it lands (a machine that sleeps through it moves
/// only the wall clock). While it is outstanding, run B (when there is one) plans, in the command line's
/// order: state, then the lock, then Roblox. Every other call goes straight through.
struct GapStore<'a> {
    inner: MemoryStore,
    env: &'a Env,
    b: Option<RunB<'a>>,
    mono_by: u64,
    wall_by: u64,
    /// While the renewal is outstanding another run takes the lock, so the renewal is refused.
    thief: bool,
    armed: AtomicBool,
    /// What B made of its look: its plan, and the state and version it read first.
    planned_b: Mutex<Option<(Plan, State, String)>>,
    renewals: AtomicUsize,
}

impl<'a> GapStore<'a> {
    fn new(env: &'a Env, mono_by: u64, wall_by: u64) -> Self {
        Self {
            inner: MemoryStore::new(),
            env,
            b: None,
            mono_by,
            wall_by,
            thief: false,
            armed: AtomicBool::new(true),
            planned_b: Mutex::new(None),
            renewals: AtomicUsize::new(0),
        }
    }

    fn with_b(mut self, b: RunB<'a>) -> Self {
        self.b = Some(b);
        self
    }
}

impl StateStore for GapStore<'_> {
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
        if lock.owner == "A" && expected.owner == "A" {
            self.renewals.fetch_add(1, Ordering::SeqCst);
            if self.armed.swap(false, Ordering::SeqCst) {
                // Writes after A's first one are quick again.
                self.env.transport.write_seconds.store(0, Ordering::SeqCst);
                self.env.clock.advance(Duration::from_secs(self.mono_by));
                let wall = self.env.clock.wall_secs().unwrap_or(0) + self.wall_by;
                self.env.clock.set_wall(wall);
                if self.thief {
                    self.inner.delete_lock().await?;
                    let taken = LockRecord {
                        owner: "other".to_owned(),
                        acquired_at: wall,
                        expires_at: wall + 600,
                        note: None,
                    };
                    assert!(self.inner.create_lock(&taken).await?);
                }
                if let Some(b) = &self.b {
                    // A's record has not been replaced yet, and by the clock it has run out.
                    let snapshot = self.inner.read().await?.expect("state was saved");
                    // B runs on a thread of its own, with a runtime of its own: a plan's
                    // environment lookup (`Sealing`) is not `Send`, so it cannot be awaited
                    // inside a store call.
                    let planned = std::thread::scope(|scope| {
                        scope
                            .spawn(|| {
                                tokio::runtime::Builder::new_current_thread()
                                    .enable_all()
                                    .build()
                                    .unwrap()
                                    .block_on(plan_for_apply(
                                        b.client,
                                        &PlanInput {
                                            definitions: b.defs,
                                            sections: b.project.as_object().unwrap(),
                                            state: &snapshot.value,
                                            universe: "100",
                                            project_dir: &self.env.dir,
                                            other_tables: &[],
                                            unknown_tables: &[],
                                        },
                                        &self.inner,
                                        &Sealing::none(),
                                    ))
                            })
                            .join()
                            .unwrap()
                    })
                    .expect("B plans");
                    *self.planned_b.lock().unwrap() =
                        Some((planned, snapshot.value, snapshot.version));
                }
            }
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

/// What run A does in each test: its project says badge one is A1 and badge two is B1; its first
/// write takes 400 seconds, which leaves 199 of the 600 of its lease, so it renews before the next.
struct RunA<'a> {
    env: &'a Env,
    defs: [Definition; 1],
    project: Value,
    client: rbx_web::client::Client<SlowTransport, FakeClock>,
}

impl<'a> RunA<'a> {
    fn new(env: &'a Env) -> Self {
        env.transport.limit.store(60, Ordering::SeqCst);
        env.transport.write_seconds.store(400, Ordering::SeqCst);
        env.transport.wall_after_write.store(1400, Ordering::SeqCst);
        Self {
            env,
            defs: [definition("badge")],
            project: json!({"badges": {"one": {"name": "A1"}, "two": {"name": "B1"}}}),
            client: client_over(env),
        }
    }

    async fn apply(&self, store: &GapStore<'_>) -> crate::apply::ApplyReport {
        let mut state = bound_badges();
        let first = store.inner.write(&state, None).await.unwrap();
        let mut version = Some(first);
        apply_with(
            &self.client,
            &ApplyInput {
                definitions: &self.defs,
                sections: self.project.as_object().unwrap(),
                universe: "100",
                project_dir: &self.env.dir,
                other_tables: &[],
                unknown_tables: &[],
                options: options_of("A", 1000),
            },
            &mut state,
            &mut version,
            store,
            &Sealing::none(),
        )
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn a_renewal_that_lands_after_the_lease_ended_is_a_lost_lock_and_nothing_more_is_sent() {
    // The eighth review's scenario. Run A wants badge one to be A1 and badge two B1; its lock runs
    // from 1000 to 1600. Its first write takes 400 seconds, so 199 seconds of lease are left and A
    // renews. The renewal takes 300 seconds more. At 1700 run B (which wants badge two to stay B0)
    // reads the lock, sees it expired, and plans "badge two unchanged". The renewal then lands.
    let env = badge_env("late-renewal");
    let a = RunA::new(&env);
    let b_defs = [definition("badge")];
    let b_project = json!({"badges": {"one": {"name": "A2"}, "two": {"name": "B0"}}});
    let b_client = client_over(&env);
    let store = GapStore::new(&env, 300, 300).with_b(RunB {
        defs: &b_defs,
        project: &b_project,
        client: &b_client,
    });
    let report = a.apply(&store).await;

    // B did look in the gap, and saw A's lock as expired, as the review's B did.
    let (planned_b, _, _) = store.planned_b.lock().unwrap().take().expect("B planned");
    assert!(
        matches!(&planned_b.lock, Some(LockSeen::Expired { owner, expires_at: 1600 }) if owner == "A"),
        "{:?}",
        planned_b.lock
    );
    // A sent nothing after the renewal: badge one was written, badge two was not.
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "A went on writing: {writes:?}");
    assert!(writes[0].url.ends_with("/v1/badges/1"), "{writes:?}");
    assert!(!report.succeeded(), "{report:?}");
    let two = report
        .resources
        .iter()
        .find(|r| r.address == "badges.two")
        .unwrap();
    assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
    assert_eq!(two.error.as_deref(), Some(RENEWED_LATE), "{two:?}");
    // The run still owned the record it had just renewed, so it released it.
    assert_eq!(store.inner.read_lock().await.unwrap(), None);
    assert!(
        env.transport.inner.unmatched().is_empty(),
        "{:?}",
        env.transport.inner.unmatched()
    );
}

#[tokio::test]
async fn a_renewal_that_lands_late_on_either_clock_alone_is_a_lost_lock() {
    // The monotonic clock alone (it moves 300 seconds, the wall clock is read as it was), and the
    // wall clock alone (a machine that slept through the renewal: the wall clock moves 300 seconds
    // and the monotonic clock hardly moves). Each clock ends the lease it renews on its own.
    for (label, mono_by, wall_by) in [("monotonic", 300, 0), ("wall", 0, 300)] {
        let env = badge_env(&format!("late-renewal-{label}"));
        let a = RunA::new(&env);
        let store = GapStore::new(&env, mono_by, wall_by);
        let report = a.apply(&store).await;
        assert_eq!(env.writes().len(), 1, "{label}: {:?}", env.writes());
        let two = report
            .resources
            .iter()
            .find(|r| r.address == "badges.two")
            .unwrap();
        assert_eq!(two.outcome, Outcome::Failed, "{label}: {two:?}");
        assert_eq!(two.error.as_deref(), Some(RENEWED_LATE), "{label}: {two:?}");
        assert_eq!(store.inner.read_lock().await.unwrap(), None, "{label}");
    }
}

#[tokio::test]
async fn a_renewal_that_returns_inside_the_lease_goes_on_as_before() {
    // The same run, with a renewal that takes 30 seconds: it returns at 430 on the monotonic clock
    // and 1430 on the wall clock, inside the lease it renews (to 599 and 1599). A writes badge two.
    let env = badge_env("renewal-in-time");
    let a = RunA::new(&env);
    let store = GapStore::new(&env, 30, 30);
    let report = a.apply(&store).await;
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(env.writes().len(), 2, "{:?}", env.writes());
    // The lock was held to the end and is released as it always was.
    assert_eq!(store.inner.read_lock().await.unwrap(), None);
    assert!(report.warnings.iter().all(|w| w.context != "state lock"));
}

#[tokio::test]
async fn a_renewal_that_is_refused_is_a_lost_lock_as_before() {
    // Another run holds the lock when A's renewal reaches the store: the renewal is refused. A
    // stops before its next write and leaves the lock, which is not its own, alone.
    let env = badge_env("renewal-refused");
    let a = RunA::new(&env);
    let mut store = GapStore::new(&env, 5, 5);
    store.thief = true;
    let report = a.apply(&store).await;
    assert_eq!(env.writes().len(), 1, "{:?}", env.writes());
    assert!(!report.succeeded(), "{report:?}");
    let two = report
        .resources
        .iter()
        .find(|r| r.address == "badges.two")
        .unwrap();
    assert_eq!(two.outcome, Outcome::Failed, "{two:?}");
    assert_eq!(
        two.error.as_deref(),
        Some(
            "the state lock was lost, so another run may be writing; apply stopped before its next write"
        ),
        "{two:?}"
    );
    assert_eq!(
        store.inner.read_lock().await.unwrap().unwrap().owner,
        "other"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.found.contains("the lock was lost during the run")),
        "{:?}",
        report.warnings
    );
}

/// A memory store that notes the limit each bounded call was given, and which call it was.
struct LimitStore {
    inner: MemoryStore,
    seen: Mutex<Vec<(&'static str, rollout_state::SendLimit)>>,
}

impl LimitStore {
    fn new() -> Self {
        Self {
            inner: MemoryStore::new(),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn note(&self, call: &'static str, limit: &rollout_state::SendLimit) {
        self.seen.lock().unwrap().push((call, *limit));
    }

    fn seen(&self) -> Vec<(&'static str, rollout_state::SendLimit)> {
        self.seen.lock().unwrap().clone()
    }
}

impl StateStore for LimitStore {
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

    async fn write_by(
        &self,
        state: &State,
        expected: Option<&str>,
        limit: &rollout_state::SendLimit,
    ) -> Result<String, StoreError> {
        self.note("write", limit);
        self.inner.write(state, expected).await
    }

    async fn read_lock_by(
        &self,
        limit: &rollout_state::SendLimit,
    ) -> Result<Option<LockRecord>, StoreError> {
        self.note("read_lock", limit);
        self.inner.read_lock().await
    }

    async fn replace_lock_by(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
        limit: &rollout_state::SendLimit,
    ) -> Result<bool, StoreError> {
        self.note("replace_lock", limit);
        self.inner.replace_lock(lock, expected).await
    }
}

/// Run A over a `LimitStore`: its first write takes 400 seconds on both clocks, which leaves 199
/// of its 600, so it renews before the next. The lease runs to second 599 on the client's clock
/// (the second the clocks' rounding can hide is taken off) and to Unix second 1599 on the wall.
async fn run_a_over_a_limit_store(name: &str) -> (LimitStore, crate::apply::ApplyReport) {
    let env = badge_env(name);
    let a = RunA::new(&env);
    let store = LimitStore::new();
    let mut state = bound_badges();
    let first = store.inner.write(&state, None).await.unwrap();
    let mut version = Some(first);
    let report = apply_with(
        &a.client,
        &ApplyInput {
            definitions: &a.defs,
            sections: a.project.as_object().unwrap(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: options_of("A", 1000),
        },
        &mut state,
        &mut version,
        &store,
        &Sealing::none(),
    )
    .await
    .unwrap();
    (store, report)
}

#[tokio::test]
async fn a_renewal_carries_the_old_leases_end_as_its_limit_on_both_clocks() {
    let (store, report) = run_a_over_a_limit_store("renewal-limit").await;
    assert!(report.succeeded(), "{report:?}");
    let end = rollout_state::SendLimit {
        monotonic: Some(Duration::from_secs(599)),
        wall: Some(1599),
    };
    let renewal: Vec<_> = store
        .seen()
        .into_iter()
        .filter(|(call, _)| *call != "write")
        .collect();
    assert_eq!(
        renewal,
        vec![("read_lock", end), ("replace_lock", end)],
        "the renewal's two calls carry the end of the lease they renew"
    );
}

#[tokio::test]
async fn the_save_of_state_carries_the_leases_end_as_its_limit_on_both_clocks() {
    let (store, report) = run_a_over_a_limit_store("save-limit").await;
    assert!(report.succeeded(), "{report:?}");
    let end = rollout_state::SendLimit {
        monotonic: Some(Duration::from_secs(599)),
        wall: Some(1599),
    };
    let saves: Vec<_> = store
        .seen()
        .into_iter()
        .filter(|(call, _)| *call == "write")
        .collect();
    assert_eq!(
        saves,
        vec![("write", end)],
        "the save before the first write carries the end of the lease"
    );
}

// ---------------------------------------------------------------------------------------------
// Round 9, fix 2: a plan that saw an expired lock is carried out only over that same record.
// ---------------------------------------------------------------------------------------------

use rollout_state::renew_lock;

/// What a run says when the lock it was to take over is not the record its plan saw. A's lock ran
/// from 100 to 700, which is `1970-01-01T00:11:40Z`.
const LOCK_MOVED: &str = "the state lock changed after this plan was made (it was A's, expired at 1970-01-01T00:11:40Z). Nothing was sent. Run again.";

/// A plan for the experience made while A's lock, which ran out at 700, is in the store, so that it
/// records the lock as expired. The wall clock reads 1000.
async fn plan_over_an_expired_lock(
    env: &Env,
    store: &MemoryStore,
    defs: &[Definition],
    project: &Value,
    state: &State,
) -> Plan {
    acquire_lock(store, "A", 100, 600, None).await.unwrap();
    let planned = plan_for_apply(
        &env.client,
        &plan_input(env, defs, project, state),
        store,
        &Sealing::none(),
    )
    .await
    .unwrap();
    assert!(
        matches!(&planned.lock, Some(LockSeen::Expired { owner, expires_at: 700 }) if owner == "A"),
        "{:?}",
        planned.lock
    );
    planned
}

#[tokio::test]
async fn a_plan_that_saw_an_expired_lock_is_refused_when_that_record_was_renewed_and_released() {
    // A was alive after all: it renewed its lock, finished and released it, between the plan and
    // the apply. The record the plan saw is gone, and a run may have written without the plan
    // seeing it.
    let env = Env::new("moved-renewed-released");
    let defs = [definition("experience")];
    let store = MemoryStore::new();
    let project = project();
    let mut state = State::new();
    let planned = plan_over_an_expired_lock(&env, &store, &defs, &project, &state).await;
    assert!(renew_lock(&store, "A", 990, 600).await.unwrap());
    assert!(release_lock(&store, "A").await.unwrap());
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
        matches!(&error, EngineError::State { message } if message == LOCK_MOVED),
        "{error}"
    );
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    // Nothing was taken, and nothing was saved.
    assert_eq!(store.read_lock().await.unwrap(), None);
    assert!(store.read().await.unwrap().is_none());
}

#[tokio::test]
async fn a_plan_that_saw_an_expired_lock_is_refused_when_another_run_took_that_record_over() {
    for released in [true, false] {
        // Run C took over A's record, as a run may once the grace has passed. It has finished and
        // released the lock (and so has changed what the plan read), or it is still at work.
        let env = Env::new(&format!("moved-taken-over-{released}"));
        let defs = [definition("experience")];
        let store = MemoryStore::new();
        let project = project();
        let mut state = State::new();
        let planned = plan_over_an_expired_lock(&env, &store, &defs, &project, &state).await;
        acquire_lock(&store, "C", 1000, 600, Some("apply"))
            .await
            .unwrap();
        if released {
            assert!(release_lock(&store, "C").await.unwrap());
        }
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
            matches!(&error, EngineError::State { message } if message == LOCK_MOVED),
            "{released}: {error}"
        );
        assert!(env.writes().is_empty(), "{released}: {:?}", env.writes());
        // Whatever C holds is left as it is.
        assert_eq!(
            store
                .read_lock()
                .await
                .unwrap()
                .map(|lock| lock.owner)
                .as_deref(),
            if released { None } else { Some("C") },
            "{released}"
        );
    }
}

#[tokio::test]
async fn a_plan_that_saw_an_expired_lock_takes_over_that_record_and_goes_on() {
    // The plain case: the record the plan saw is still there. It is taken over, the plan is carried
    // out, and the lock is released at the end.
    let env = Env::new("moved-not");
    let defs = [definition("experience")];
    let store = MemoryStore::new();
    let project = project();
    let mut state = State::new();
    let planned = plan_over_an_expired_lock(&env, &store, &defs, &project, &state).await;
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
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(env.writes().len(), 1);
    assert_eq!(store.read_lock().await.unwrap(), None);
}

#[tokio::test]
async fn a_plan_that_saw_the_lock_free_goes_on_as_before_even_if_a_lock_is_expired_by_then() {
    // A plan that saw no lock is covered by the save before the first write and the version check,
    // so what is in the store when the lock is taken does not matter: an expired record is taken.
    let env = Env::new("moved-free");
    let defs = [definition("experience")];
    let store = MemoryStore::new();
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
    assert_eq!(planned.lock, Some(LockSeen::Free));
    acquire_lock(&store, "A", 100, 600, None).await.unwrap();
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
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(env.writes().len(), 1);
}

#[tokio::test]
async fn a_plan_made_in_the_gap_of_a_late_renewal_is_not_carried_out() {
    // The eighth review's scenario to its end. Run B planned at 1700, while run A's slow renewal
    // was outstanding, and saw A's lock as expired (it ran to 1600). A's renewal landed late, and A
    // stopped and released the record it had renewed. B is then asked to apply: the record its plan
    // saw is gone, so B is refused, and nothing it would have sent is sent.
    let env = badge_env("gap-b-refused");
    let a = RunA::new(&env);
    let b_defs = [definition("badge")];
    let b_project = json!({"badges": {"one": {"name": "A2"}, "two": {"name": "B0"}}});
    let b_client = client_over(&env);
    let store = GapStore::new(&env, 300, 300).with_b(RunB {
        defs: &b_defs,
        project: &b_project,
        client: &b_client,
    });
    let report = a.apply(&store).await;
    assert_eq!(env.writes().len(), 1, "{report:?}");
    let (planned_b, mut state_b, version_b) =
        store.planned_b.lock().unwrap().take().expect("B planned");
    let error = apply_plan(
        &b_client,
        &ApplyInput {
            definitions: &b_defs,
            sections: b_project.as_object().unwrap(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: options_of("B", env.clock.wall_secs().unwrap()),
        },
        &planned_b,
        &mut state_b,
        &mut Some(version_b),
        &store,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, EngineError::State { message }
            if message.starts_with("the state lock changed after this plan was made (it was A's, expired at ")),
        "{error}"
    );
    // Nothing was sent after A's one write.
    assert_eq!(env.writes().len(), 1, "{:?}", env.writes());
}

// ---------------------------------------------------------------------------------------------
// Round 9, fix 3: a lock counts as expired only once the grace after its expiry has passed.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_lock_within_the_grace_is_seen_by_a_plan_as_held_and_after_it_as_expired() {
    // A's lock runs to 700; the plan's clock reads 700 plus `past`.
    for (past, held) in [
        (0u64, true),
        (30, true),
        (59, true),
        (60, false),
        (300, false),
    ] {
        let env = Env::new(&format!("grace-plan-{past}"));
        env.clock.set_wall(700 + past);
        let defs = [definition("experience")];
        let store = MemoryStore::new();
        acquire_lock(&store, "A", 100, 600, None).await.unwrap();
        let project = project();
        let state = State::new();
        let planned = plan_guarded(
            &env.client,
            &plan_input(&env, &defs, &project, &state),
            &store,
            &Sealing::none(),
        )
        .await
        .unwrap();
        let expected = if held {
            LockSeen::Held {
                owner: "A".to_owned(),
                expires_at: 700,
            }
        } else {
            LockSeen::Expired {
                owner: "A".to_owned(),
                expires_at: 700,
            }
        };
        assert_eq!(planned.lock, Some(expected), "{past} seconds past");
        // A plan to be applied is refused while the lock is held, before Roblox is read.
        let requests = env.requests();
        let for_apply = plan_for_apply(
            &env.client,
            &plan_input(&env, &defs, &project, &state),
            &store,
            &Sealing::none(),
        )
        .await;
        match (held, &for_apply) {
            (true, Err(EngineError::Locked { holder, expires_at })) => {
                assert_eq!((holder.as_str(), *expires_at), ("A", 700), "{past}");
                assert_eq!(env.requests(), requests, "{past}: Roblox was read");
            }
            (false, Ok(_)) => {}
            (_, other) => panic!("{past} seconds past: {:?}", other.as_ref().map(|_| ())),
        }
    }
}

#[tokio::test]
async fn apply_does_not_take_over_a_lock_within_the_grace_and_does_after_it() {
    for (past, taken) in [(30u64, false), (59, false), (60, true)] {
        let env = Env::new(&format!("grace-apply-{past}"));
        env.clock.set_wall(700 + past);
        let defs = [definition("experience")];
        let store = MemoryStore::new();
        acquire_lock(&store, "A", 100, 600, None).await.unwrap();
        let project = project();
        let mut state = State::new();
        let result = apply_with(
            &env.client,
            &input(&env, &defs, &project, 700 + past, 600),
            &mut state,
            &mut None,
            &store,
            &Sealing::none(),
        )
        .await;
        if taken {
            let report = result.unwrap();
            assert!(report.succeeded(), "{past}: {report:?}");
            assert_eq!(env.writes().len(), 1, "{past}");
            assert_eq!(store.read_lock().await.unwrap(), None, "{past}");
        } else {
            assert!(
                matches!(&result, Err(EngineError::Locked { holder, expires_at: 700 }) if holder == "A"),
                "{past}: {:?}",
                result.map(|_| ())
            );
            assert_eq!(env.requests(), 0, "{past}: Roblox was read");
            assert_eq!(store.read_lock().await.unwrap().unwrap().owner, "A");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Round 14, fix 1: a lease that ends between two calls of a campaign stops the run before the
// resume, which goes after every other call.
// ---------------------------------------------------------------------------------------------

/// Campaign 555 as Roblox reads it, paused, with `budget` the amount of its budget.
fn paused_campaign(budget: &str) -> Value {
    json!({
        "id": "555",
        "name": "Summer Sale",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {"type": "DAILY", "amountMicros": budget},
        "schedule": {"startTime": "2026-11-01T00:00:00Z", "durationInDays": 0},
        "status": "PAUSED",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "IMAGE_ONLY"},
        "deliveryStatus": "NOT_SERVING"
    })
}

#[tokio::test]
async fn a_lease_that_ends_between_a_budget_cut_and_the_resume_stops_the_run_before_the_resume() {
    // The project resumes a paused campaign and cuts its budget, and the run is given the flag. The
    // cut goes first. It takes 400 seconds, which leaves 199 of the 600 of the lease, so the run
    // renews before the resume; the renewal takes 300 seconds more and lands after the lease ended.
    // That is a lost lock, and nothing more is sent: the resume, which would have been the second
    // call, is not. Sent first, as it was before this round, it would have gone out and the cut
    // would not.
    let env = Env::new("resume-after-lease");
    env.transport.limit.store(60, Ordering::SeqCst);
    env.transport.write_seconds.store(400, Ordering::SeqCst);
    env.transport.wall_after_write.store(1400, Ordering::SeqCst);
    let url = "ads-management/v1/campaigns/555";
    // The plan reads the old budget. The read before the resume (round 16: the item is read afresh
    // before the call that goes last) shows the cut in effect, so that it is the lease and not the
    // budget that stops the run before the resume.
    env.transport
        .inner
        .route_json_times(Method::Get, url, 200, paused_campaign("5000000"), 1);
    env.transport
        .inner
        .route_json(Method::Get, url, 200, paused_campaign("3000000"));
    env.transport
        .inner
        .route_json(Method::Patch, url, 200, json!({}));
    let defs = [definition("adCampaign")];
    let project = json!({"adCampaigns": {"summer": {
        "name": "Summer Sale",
        "objective": "plays",
        "paymentType": "creditCard",
        "billingAccountId": "7",
        "budget": {"type": "daily", "amountMicros": "3000000"},
        "schedule": {"startTime": "2026-11-01T00:00:00Z", "durationInDays": 0},
        "status": "active",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "imageOnly"}
    }}});
    let client = client_over(&env);
    let store = GapStore::new(&env, 300, 300);
    let mut state = State::new();
    state.bind("adCampaigns.summer", "555");
    let first = store.inner.write(&state, None).await.unwrap();
    let mut version = Some(first);
    let report = apply_with(
        &client,
        &ApplyInput {
            definitions: &defs,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_spending: true,
                ..options_of("A", 1000)
            },
        },
        &mut state,
        &mut version,
        &store,
        &Sealing::none(),
    )
    .await
    .unwrap();

    // One write went out, and it was the cut.
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(
        writes[0].body,
        Some(rbx_web::http::Body::Json(
            json!({"budget": {"amountMicros": "3000000"}})
        )),
        "{writes:?}"
    );
    assert!(!report.succeeded(), "{report:?}");
    let campaign = &report.resources[0];
    assert_eq!(campaign.outcome, Outcome::Failed, "{campaign:?}");
    assert_eq!(campaign.written, ["budget.amountMicros"], "{campaign:?}");
    let error = campaign.error.as_deref().unwrap();
    assert!(
        error.contains("the lease ended while the lock was being renewed")
            && error.contains("Calls for this resource were sent before that"),
        "{error}"
    );
    // The run still owned the record it had renewed, so it released it.
    assert_eq!(store.inner.read_lock().await.unwrap(), None);
}
