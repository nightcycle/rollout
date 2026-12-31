//! Round 17, the fourteenth reading's findings A and B: a renewal of the lock that cannot be
//! confirmed is not a lost lock, and a save of state that was answered with a body that cannot be
//! read is a save whose outcome is not known.
//!
//! A. A renewal is a conditional update of the lock entry, and the sender sends an update again after
//! a 503. When Roblox carried the first attempt out, the retries end on the rate limit, or the retry
//! is refused (the first attempt moved the version) and the read that would settle it fails: nobody
//! can say whether the renewal was made, and the store answers with an error. Apply took any error
//! for a lost lock, said that another run may be writing, and did not release: the record it had
//! renewed held every job off until it expired.
//!
//! B. A save that was carried out and answered 200 with no etag is a corrupt answer
//! (`StoreError::Corrupt`), which apply took for a save that was not made: it went on, and the next
//! save met the version its own save had made and was blamed on someone else, or the message for the
//! save of a new item's ID told a person to bind an item that the state already binds.
//!
//! The lock and the state go through the real data store backend, its client and its sender, over a
//! scripted data store, or through a memory store (one of the wrappers below). Every client has a
//! fake clock: nothing opens a connection and nothing waits.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rbx_web::client::{Client, Credentials, Secret};
use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{
    Body, Clock, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rbx_web::spec::Spec;
use rollout_state::{
    DataStoreBackend, DataStoreNames, LockRecord, MemoryStore, Revision, State, StateStore,
    StoreError, Versioned,
};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, apply};
use crate::testing::{COOKIE, KEY, definition};

const CAMPAIGNS: &str = "ads-management/v1/campaigns";

/// What a run says when its lock could not be renewed and nobody can say whether the renewal was
/// made.
const RENEWAL_NOT_KNOWN: &str = "the state lock could not be renewed, and whether the renewal was made is not known, so apply stopped before its next write";
/// What a run says when its renewal was refused: the lock is another run's.
const LOCK_LOST: &str =
    "the state lock was lost, so another run may be writing; apply stopped before its next write";
/// What the resources a run does not begin after a save whose outcome is not known are told.
const SAVE_NOT_KNOWN_STOP: &str = "an earlier save of the state may or may not have been made, so apply stopped before its next write. Check rollout state show, then run rollout plan.";

fn spec() -> Arc<Spec> {
    static SPEC: OnceLock<Arc<Spec>> = OnceLock::new();
    Arc::clone(SPEC.get_or_init(|| Arc::new(Spec::embedded().unwrap())))
}

fn options(allow_spending: bool) -> ApplyOptions<'static> {
    ApplyOptions {
        allow_purchases: false,
        allow_spending,
        publish: false,
        written_by: "round-17",
        written_at: "2026-12-02T10:00:00Z",
        lock_owner: "me",
        now: 1000,
        lock_seconds: 600,
    }
}

// ----------------------------------------------------------------------------- the Roblox side

/// Campaign `id` as Roblox reads it, named `name`, paused.
fn live(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2026-11-01T00:00:00Z", "durationInDays": 0},
        "status": "PAUSED",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "IMAGE_ONLY"},
        "deliveryStatus": "NOT_SERVING"
    })
}

/// Routes whose writes take the next number of seconds in `writes` (none left: no time) on both
/// clocks, once they have been answered. The limit of one request is a minute, as in the binary.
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

/// A client over `routes` whose lock is taken at wall second 1000 (see [`options`]), and whose writes
/// take `writes` seconds each, in order.
fn client_over(routes: &RoutedTransport, writes: &[u64]) -> Client<Timed, FakeClock> {
    let clock = FakeClock::new();
    clock.set_wall(1000);
    let transport = Timed {
        inner: routes.clone(),
        clock: clock.clone(),
        writes: Arc::new(Mutex::new(writes.iter().copied().collect())),
    };
    Client::new(
        spec(),
        Sender::new(transport, clock, RetryPolicy::default()),
        Credentials {
            api_key: Some(Secret::new(KEY)),
            cookie: Some(Secret::new(COOKIE)),
            ..rollout_web::no_credentials()
        },
    )
}

/// Every request to Roblox that was not a GET, with its exact body.
fn writes(routes: &RoutedTransport) -> Vec<String> {
    routes
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| {
            let body = match r.body {
                Some(Body::Json(body)) => body.to_string(),
                other => panic!("expected a JSON body, found {other:?}"),
            };
            format!(
                "{} {} {body}",
                r.method,
                r.url.trim_start_matches("https://apis.roblox.com/")
            )
        })
        .collect()
}

/// Two campaigns, 555 and 556, each to be renamed (two PATCHes, neither commits money). The first
/// read of each shows the old name and the later ones the new, which confirms the write.
fn two_campaigns() -> RoutedTransport {
    let routes = RoutedTransport::new();
    routes.set_request_limit(Duration::from_secs(60));
    for (id, old, new) in [("555", "A1", "A2"), ("556", "B1", "B2")] {
        let url = format!("{CAMPAIGNS}/{id}");
        routes.route_json_times(Method::Get, &url, 200, live(id, old), 1);
        routes.route_json(Method::Get, &url, 200, live(id, new));
    }
    routes.route_json(Method::Patch, CAMPAIGNS, 200, json!({}));
    routes
}

fn renamed() -> Value {
    json!({"adCampaigns": {"a": {"name": "A2"}, "b": {"name": "B2"}}})
}

fn both_bound() -> State {
    let mut state = State::new();
    state.bind("adCampaigns.a", "555");
    state.bind("adCampaigns.b", "556");
    state.stamp("an earlier run", "2026-12-01T08:00:00Z");
    state
}

const RENAME_A: &str = r#"PATCH ads-management/v1/campaigns/555 {"name":"A2"}"#;

/// Apply `project` over `store`, with `state` read at `version`.
async fn run<T: Transport, S: StateStore>(
    client: &Client<T, FakeClock>,
    store: &S,
    project: &Value,
    allow_spending: bool,
    state: &mut State,
    version: &mut Option<String>,
) -> Result<ApplyReport, String> {
    apply(
        client,
        &ApplyInput {
            definitions: &[definition("adCampaign")],
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(allow_spending),
        },
        state,
        version,
        store,
    )
    .await
    .map_err(|error| error.to_string())
}

fn resource<'a>(report: &'a ApplyReport, address: &str) -> &'a crate::apply::ResourceResult {
    report
        .resources
        .iter()
        .find(|r| r.address == address)
        .unwrap_or_else(|| panic!("no result for {address}: {report:?}"))
}

// ------------------------------------------------------------------- the stores that go wrong

/// A memory store whose first renewal by `me` is carried out and then answered with an error, as the
/// data store backend answers when the update was carried out and its outcome cannot be told.
struct RenewalCarriedOutThenUnknown {
    inner: MemoryStore,
    armed: AtomicBool,
}

impl StateStore for RenewalCarriedOutThenUnknown {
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
        let renewal = lock.owner == "me" && expected.owner == "me";
        let made = self.inner.replace_lock(lock, expected).await?;
        if renewal && made && self.armed.swap(false, Ordering::SeqCst) {
            return Err(StoreError::Io(
                "PATCH lock: HTTP 412: etag mismatch; an earlier attempt of the request may have been carried out, and the lock entry could not be read to tell whether it was: HTTP 500".to_owned(),
            ));
        }
        Ok(made)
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

/// A memory store whose first renewal by `me` finds that another run has the lock: it took it over
/// just before, as it can once the lease it renews is over. The renewal is refused outright.
struct RenewalRefused {
    inner: MemoryStore,
    armed: AtomicBool,
}

impl StateStore for RenewalRefused {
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
        if lock.owner == "me" && expected.owner == "me" && self.armed.swap(false, Ordering::SeqCst)
        {
            self.inner.delete_lock().await?;
            let taken = LockRecord {
                owner: "someone-else".to_owned(),
                acquired_at: 1350,
                expires_at: 1950,
                note: None,
            };
            assert!(self.inner.create_lock(&taken).await?);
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

/// A memory store whose first renewal by `me` fails with an error before it does anything: the record
/// in the entry is as it was.
struct RenewalFails {
    inner: MemoryStore,
    armed: AtomicBool,
}

impl StateStore for RenewalFails {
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
        if lock.owner == "me" && expected.owner == "me" && self.armed.swap(false, Ordering::SeqCst)
        {
            return Err(StoreError::Io(
                "PATCH lock: HTTP 503: service unavailable".to_owned(),
            ));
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

/// A folder of this test's own, empty.
fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-outcome-unknown-tests")
        .join(unique);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ------------------------------------------------------------------- the scripted data store

/// What one PATCH of an entry does, in the order they come for that entry; past the script, a plain
/// conditional write.
#[derive(Clone, Debug)]
enum Attempt {
    /// A plain conditional write.
    Plain,
    /// Written, and answered with this failure (the sender sends it again).
    CarriedOut(u16),
    /// Written, answered with this failure, and the next `reads` reads of the entry fail with 500.
    CarriedOutThenReadsFail(u16, usize),
    /// Not written, and answered with this status.
    Answered(u16),
    /// Written, and answered 200 with a body that has no etag.
    CarriedOutNoEtag,
}

#[derive(Default)]
struct Entries {
    /// Entry name to its version and value.
    values: BTreeMap<String, (u64, Value)>,
    scripts: BTreeMap<String, VecDeque<Attempt>>,
    /// Entry name to how many of its next reads fail with 500.
    failing_reads: BTreeMap<String, usize>,
    /// What the data store was asked, in order, and what it did.
    log: Vec<String>,
}

#[derive(Clone, Default)]
struct DataStore(Arc<Mutex<Entries>>);

fn reply(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: serde_json::to_vec(&body).unwrap(),
    }
}

impl Transport for DataStore {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut store = self.0.lock().unwrap();
        let body = match &request.body {
            Some(Body::Json(value)) => value.clone(),
            _ => Value::Null,
        };
        let tail = request
            .url
            .split("/entries")
            .nth(1)
            .unwrap_or("")
            .to_owned();
        let id = if let Some(rest) = tail.strip_prefix("?id=") {
            rest.split('&').next().unwrap_or("").to_owned()
        } else {
            tail.trim_start_matches('/')
                .split('?')
                .next()
                .unwrap_or("")
                .to_owned()
        };
        match request.method {
            Method::Get => {
                if let Some(left) = store.failing_reads.get_mut(&id)
                    && *left > 0
                {
                    *left -= 1;
                    store.log.push(format!("GET {id}: failed, 500"));
                    return Ok(reply(500, json!({"message": "internal error"})));
                }
                store.log.push(format!("GET {id}"));
                Ok(match store.values.get(&id) {
                    Some((v, value)) => {
                        reply(200, json!({"etag": format!("{id}-{v}"), "value": value}))
                    }
                    None => reply(404, json!({"message": "not found"})),
                })
            }
            Method::Post => {
                if store.values.contains_key(&id) {
                    store.log.push(format!("POST {id}: exists"));
                    return Ok(reply(
                        409,
                        json!({"code": "ALREADY_EXISTS", "message": "already exists"}),
                    ));
                }
                store.values.insert(id.clone(), (1, body["value"].clone()));
                store.log.push(format!("POST {id}: made"));
                Ok(reply(
                    200,
                    json!({"etag": format!("{id}-1"), "value": body["value"]}),
                ))
            }
            Method::Patch => {
                let attempt = store.scripts.get_mut(&id).and_then(VecDeque::pop_front);
                let current = store.values.get(&id).map(|(v, _)| format!("{id}-{v}"));
                let stale = current.as_deref() != body["etag"].as_str();
                match attempt {
                    Some(Attempt::Answered(status)) => {
                        store
                            .log
                            .push(format!("PATCH {id}: not carried out, {status}"));
                        return Ok(reply(status, json!({"message": "no"})));
                    }
                    Some(
                        Attempt::CarriedOut(status) | Attempt::CarriedOutThenReadsFail(status, _),
                    ) if !stale => {
                        let Some(entry) = store.values.get_mut(&id) else {
                            return Ok(reply(404, json!({"message": "not found"})));
                        };
                        entry.0 += 1;
                        entry.1 = body["value"].clone();
                        store
                            .log
                            .push(format!("PATCH {id}: carried out, answered {status}"));
                        if let Some(Attempt::CarriedOutThenReadsFail(_, reads)) = attempt {
                            store.failing_reads.insert(id.clone(), reads);
                        }
                        return Ok(reply(status, json!({"message": "failed after it wrote"})));
                    }
                    Some(Attempt::CarriedOutNoEtag) if !stale => {
                        let Some(entry) = store.values.get_mut(&id) else {
                            return Ok(reply(404, json!({"message": "not found"})));
                        };
                        entry.0 += 1;
                        entry.1 = body["value"].clone();
                        store.log.push(format!(
                            "PATCH {id}: carried out, answered 200 with no etag"
                        ));
                        return Ok(reply(200, json!({"value": body["value"]})));
                    }
                    _ => {}
                }
                if stale {
                    store.log.push(format!("PATCH {id}: stale, 412"));
                    return Ok(reply(
                        412,
                        json!({"code": "ABORTED", "message": "etag mismatch"}),
                    ));
                }
                let Some(entry) = store.values.get_mut(&id) else {
                    return Ok(reply(404, json!({"message": "not found"})));
                };
                entry.0 += 1;
                entry.1 = body["value"].clone();
                let version = entry.0;
                store.log.push(format!("PATCH {id}: carried out, 200"));
                Ok(reply(
                    200,
                    json!({"etag": format!("{id}-{version}"), "value": body["value"]}),
                ))
            }
            _ => Ok(reply(404, json!({"message": "no route"}))),
        }
    }
}

impl DataStore {
    fn log(&self) -> Vec<String> {
        self.0.lock().unwrap().log.clone()
    }

    /// What the entry holds.
    fn value(&self, entry: &str) -> Option<Value> {
        self.0
            .lock()
            .unwrap()
            .values
            .get(entry)
            .map(|(_, value)| value.clone())
    }

    fn script(&self, entry: &str, attempts: Vec<Attempt>) {
        self.0
            .lock()
            .unwrap()
            .scripts
            .entry(entry.to_owned())
            .or_default()
            .extend(attempts);
    }
}

/// A backend over `store`, whose sender retries as the binary's does (four attempts, the waits go
/// to a fake clock of its own).
fn backend(store: &DataStore) -> DataStoreBackend<DataStore, FakeClock> {
    let sender = Sender::new(store.clone(), FakeClock::new(), RetryPolicy::default());
    let client = Arc::new(Client::new(
        spec(),
        sender,
        Credentials {
            api_key: Some(Secret::new("sk-rollout-fake-round-17")),
            cookie: None,
            ..rollout_web::no_credentials()
        },
    ));
    DataStoreBackend::new(client, "100", DataStoreNames::default())
}

/// Run the two renamed campaigns over a data store that holds both bound, with the first write
/// taking 350 seconds of the 600 the lease lasts, so that the renewal falls due before the second
/// campaign. `script` says what the PATCHes of the entries do once the run has begun.
async fn two_campaigns_over_a_data_store(
    script: Vec<(&str, Vec<Attempt>)>,
) -> (Result<ApplyReport, String>, Vec<String>, DataStore) {
    let routes = two_campaigns();
    let client = client_over(&routes, &[350]);
    let data = DataStore::default();
    let store = backend(&data);
    let seeded = both_bound();
    let mut version = Some(store.write(&seeded, None).await.unwrap());
    let mut state = seeded;
    for (entry, attempts) in script {
        data.script(entry, attempts);
    }
    data.0.lock().unwrap().log.clear();
    let result = run(&client, &store, &renamed(), false, &mut state, &mut version).await;
    let sent = writes(&routes);
    assert!(routes.unmatched().is_empty(), "{:?}", routes.unmatched());
    (result, sent, data)
}

/// Every request to the data store that was not a GET, in order, as the data store logged it and
/// what it did.
fn data_store_writes(data: &DataStore) -> Vec<String> {
    data.log()
        .into_iter()
        .filter(|line| line.starts_with("POST ") || line.starts_with("PATCH "))
        .collect()
}

fn assert_released(lock: Option<Value>) {
    assert_eq!(
        lock.as_ref().and_then(|lock| lock["released"].as_bool()),
        Some(true),
        "the lock entry was left as it was: {lock:?}"
    );
}

// ================================================================================ A: a renewal

/// The reviewer's `x1`. Two campaigns are renamed; the first rename takes 350 seconds of the 600 the
/// lease lasts, so the renewal falls due before the second. The renewal's update is carried out, and
/// its outcome cannot be told: the store says so with an error. Apply took it for a lost lock, said
/// that another run may be writing, and did not release, so its own renewed record held the next job
/// off until it expired.
#[tokio::test]
async fn x1_a_renewal_that_cannot_be_confirmed_stops_the_run_and_the_lock_is_released() {
    let routes = two_campaigns();
    let client = client_over(&routes, &[350]);
    let store = RenewalCarriedOutThenUnknown {
        inner: MemoryStore::new(),
        armed: AtomicBool::new(true),
    };
    let seeded = both_bound();
    let mut version = Some(store.inner.write(&seeded, None).await.unwrap());
    let mut state = seeded;
    let report = run(&client, &store, &renamed(), false, &mut state, &mut version)
        .await
        .unwrap();

    // Nothing more was sent: the first campaign's rename, and not the second's.
    assert_eq!(writes(&routes), [RENAME_A]);
    assert!(routes.unmatched().is_empty(), "{:?}", routes.unmatched());
    assert_eq!(resource(&report, "adCampaigns.a").outcome, Outcome::Updated);
    let second = resource(&report, "adCampaigns.b");
    assert_eq!(second.outcome, Outcome::Failed, "{second:?}");
    // The run says that it cannot tell whether the renewal was made, and not that another run may be
    // writing.
    assert_eq!(
        second.error.as_deref(),
        Some(RENEWAL_NOT_KNOWN),
        "{second:?}"
    );
    assert!(!report.succeeded());
    // What the store said is in a warning, and the lock is not said to be lost.
    let warning = report
        .warnings
        .iter()
        .find(|w| w.context == "state lock")
        .unwrap_or_else(|| panic!("no warning about the lock: {:?}", report.warnings));
    assert_eq!(warning.expected, "the lock to be renewed");
    assert!(
        warning
            .found
            .starts_with("the renewal failed, and whether it was made is not known: "),
        "{}",
        warning.found
    );
    assert!(warning.found.contains("HTTP 412"), "{}", warning.found);
    assert!(
        report
            .warnings
            .iter()
            .all(|w| !w.found.contains("the lock was lost")),
        "{:?}",
        report.warnings
    );
    // The record in the entry was this run's own, renewed, and the run released it.
    assert_eq!(store.inner.read_lock().await.unwrap(), None);
}

/// The reviewer's `x2`. The renewal's update is carried out and answered 503, and every retry meets
/// the rate limit: nothing is read to tell, and the store answers with an error.
#[tokio::test]
async fn x2_a_renewal_carried_out_then_met_by_the_rate_limit_is_not_a_lost_lock() {
    let (result, sent, data) = two_campaigns_over_a_data_store(vec![(
        "lock",
        vec![
            Attempt::CarriedOut(503),
            Attempt::Answered(429),
            Attempt::Answered(429),
            Attempt::Answered(429),
        ],
    )])
    .await;
    let report = result.unwrap();

    // The run says that it cannot tell whether the renewal was made, and not that another run may be
    // writing.
    assert_eq!(resource(&report, "adCampaigns.a").outcome, Outcome::Updated);
    let second = resource(&report, "adCampaigns.b");
    assert_eq!(second.outcome, Outcome::Failed, "{second:?}");
    assert_eq!(
        second.error.as_deref(),
        Some(RENEWAL_NOT_KNOWN),
        "{second:?}"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.context == "state lock" && w.found.contains("HTTP 429")),
        "{:?}",
        report.warnings
    );
    // The entry held this run's renewed record, and the run released it.
    assert_released(data.value("lock"));
    // Nothing more was sent to Roblox. The data store was written to by the lock's creation, the
    // save before the first write, the renewal's four attempts (nothing was read to tell), and the
    // release.
    assert_eq!(sent, [RENAME_A]);
    assert_eq!(
        data_store_writes(&data),
        [
            "POST lock: made",
            "PATCH state: carried out, 200",
            "PATCH lock: carried out, answered 503",
            "PATCH lock: not carried out, 429",
            "PATCH lock: not carried out, 429",
            "PATCH lock: not carried out, 429",
            "PATCH lock: carried out, 200",
        ],
        "{:#?}",
        data.log()
    );
}

/// The reviewer's `x3`. The renewal's update is carried out and answered 503; its retry is refused
/// (the first attempt moved the version), and the read that would settle it fails.
#[tokio::test]
async fn x3_a_renewal_whose_settling_read_fails_is_not_a_lost_lock() {
    let (result, sent, data) = two_campaigns_over_a_data_store(vec![(
        "lock",
        vec![Attempt::CarriedOutThenReadsFail(503, 4)],
    )])
    .await;
    let report = result.unwrap();

    assert_eq!(resource(&report, "adCampaigns.a").outcome, Outcome::Updated);
    let second = resource(&report, "adCampaigns.b");
    assert_eq!(second.outcome, Outcome::Failed, "{second:?}");
    assert_eq!(
        second.error.as_deref(),
        Some(RENEWAL_NOT_KNOWN),
        "{second:?}"
    );
    assert!(
        report.warnings.iter().any(|w| w.context == "state lock"
            && w.found.contains("could not be read to tell whether it was")),
        "{:?}",
        report.warnings
    );
    assert_released(data.value("lock"));
    // Nothing more was sent to Roblox. The data store was written to by the lock's creation, the
    // save before the first write, the carried-out attempt of the renewal, the retry that met the
    // version it made, and the release.
    assert_eq!(sent, [RENAME_A]);
    assert_eq!(
        data_store_writes(&data),
        [
            "POST lock: made",
            "PATCH state: carried out, 200",
            "PATCH lock: carried out, answered 503",
            "PATCH lock: stale, 412",
            "PATCH lock: carried out, 200",
        ],
        "{:#?}",
        data.log()
    );
}

/// The renewal that falls due while an upload's operation is waited for fails with an error. The
/// upload was sent and its outcome is not known: it stays a create that was started, as it does for
/// any lost lock. The run does not say that another run may be writing, and releases the record.
#[tokio::test]
async fn a_renewal_that_cannot_be_confirmed_while_an_upload_is_waited_for_is_not_a_lost_lock() {
    let routes = RoutedTransport::new();
    routes.set_request_limit(Duration::from_secs(60));
    routes.route_json(
        Method::Post,
        "assets/v1/assets",
        200,
        json!({"operationId": "op1", "done": false}),
    );
    routes.route_json(
        Method::Get,
        "operations/op1",
        200,
        json!({"operationId": "op1", "done": false}),
    );
    let dir = scratch("upload-waited-for");
    std::fs::write(dir.join("model.rbxm"), b"model").unwrap();
    // The upload takes 350 seconds of the 600 the lease lasts, so the renewal falls due at the first
    // poll.
    let client = client_over(&routes, &[350]);
    let store = RenewalFails {
        inner: MemoryStore::new(),
        armed: AtomicBool::new(true),
    };
    let project = json!({"assets": {"model": {
        "name": "Model", "description": "d", "type": "Model",
        "creator": {"user": "1"}, "file": "model.rbxm"
    }}});
    let mut state = State::new();
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &[definition("asset")],
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: true,
                ..options(false)
            },
        },
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();

    let model = resource(&report, "assets.model");
    assert_eq!(model.outcome, Outcome::Failed, "{model:?}");
    assert_eq!(model.error.as_deref(), Some(RENEWAL_NOT_KNOWN), "{model:?}");
    // The upload was the only write, and nothing was sent after the renewal.
    let sent: Vec<String> = routes
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| format!("{} {}", r.method, r.url))
        .collect();
    assert_eq!(sent, ["POST https://apis.roblox.com/assets/v1/assets"]);
    assert!(routes.unmatched().is_empty(), "{:?}", routes.unmatched());
    // The upload may have been made: the entry stays, for a person to settle. The run released the
    // lock, which was its own.
    let stored = store.inner.read().await.unwrap().unwrap().value;
    assert!(stored.is_pending("assets.model"), "{:?}", stored.pending);
    assert!(stored.resource("assets.model").is_none());
    assert_eq!(store.inner.read_lock().await.unwrap(), None);
    assert!(!report.succeeded());
}

/// A renewal that is refused outright (another run's record is in the entry) is a lost lock, as it
/// was: the run says that another run may be writing, and leaves the lock, which is not its own,
/// alone.
#[tokio::test]
async fn a_renewal_refused_outright_is_a_lost_lock_and_is_not_released() {
    let routes = two_campaigns();
    let client = client_over(&routes, &[350]);
    let store = RenewalRefused {
        inner: MemoryStore::new(),
        armed: AtomicBool::new(true),
    };
    let seeded = both_bound();
    let mut version = Some(store.inner.write(&seeded, None).await.unwrap());
    let mut state = seeded;
    let report = run(&client, &store, &renamed(), false, &mut state, &mut version)
        .await
        .unwrap();

    assert_eq!(writes(&routes), [RENAME_A]);
    let second = resource(&report, "adCampaigns.b");
    assert_eq!(second.outcome, Outcome::Failed, "{second:?}");
    assert_eq!(second.error.as_deref(), Some(LOCK_LOST), "{second:?}");
    assert_eq!(
        store.inner.read_lock().await.unwrap().unwrap().owner,
        "someone-else"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.found == "the lock was lost during the run; it was left as it is"),
        "{:?}",
        report.warnings
    );
    assert!(
        report
            .warnings
            .iter()
            .all(|w| w.expected != "the lock to be renewed"),
        "{:?}",
        report.warnings
    );
}

// ====================================================================== B: an unreadable answer

/// The reviewer's `x6`. The first save of the state (the serial raised before the first write) is
/// carried out and answered 200 with a body that has no etag: the store says the answer is corrupt.
/// Apply took it for a save that was not made: the first campaign failed, and the run went on, so
/// that the second campaign's save met the version this run's own save had made, was refused, and
/// was said to be someone else's.
#[tokio::test]
async fn x6_a_save_made_whose_answer_cannot_be_read_stops_the_run_and_is_not_blamed_on_someone_else()
 {
    let (result, sent, data) =
        two_campaigns_over_a_data_store(vec![("state", vec![Attempt::CarriedOutNoEtag])]).await;
    let report = result.unwrap();

    // The first resource fails with what the save said and what is not known.
    let first = resource(&report, "adCampaigns.a");
    assert_eq!(first.outcome, Outcome::Failed, "{first:?}");
    let first = first.error.as_deref().unwrap();
    assert!(
        first.starts_with("state: could not save the state: corrupt state storage: "),
        "{first}"
    );
    assert!(first.contains("a usable etag"), "{first}");
    assert!(
        first.contains("Whether the state was saved is not known"),
        "{first}"
    );
    assert!(first.contains("rollout state show"), "{first}");
    assert!(first.contains("serial 2 or later"), "{first}");
    assert!(!first.contains("someone else saved it"), "{first}");
    // The next one is not begun, and is not told that someone else saved the state.
    let second = resource(&report, "adCampaigns.b");
    assert_eq!(second.outcome, Outcome::Failed, "{second:?}");
    assert_eq!(
        second.error.as_deref(),
        Some(SAVE_NOT_KNOWN_STOP),
        "{second:?}"
    );
    assert!(!report.succeeded());
    // Nothing was sent to Roblox: the first campaign's write waited for the save, and the second's
    // was not begun. One save was sent, and no second one for the next resource.
    assert_eq!(sent, Vec::<String>::new());
    assert_eq!(
        data_store_writes(&data),
        [
            "POST lock: made",
            "PATCH state: carried out, answered 200 with no etag",
            "PATCH lock: carried out, 200",
        ],
        "{:#?}",
        data.log()
    );
    // The save was made, as the serial shows, and the run still holds its lock, so it lets it go.
    assert_eq!(data.value("state").unwrap()["serial"], json!(2));
    assert_released(data.value("lock"));
}

/// The reviewer's `x8`. A campaign the project wants paused is created; the save of its ID is carried
/// out and answered 200 with a body that has no etag. Apply took it for a save that was not made: its
/// error said that the item is "not in the saved state" and to bind it, while the stored state binds
/// it already, and `state bind` refused it. The run stops, as for any save whose outcome is not known,
/// and the pause goes out as it does for any failed save of the new ID.
#[tokio::test]
async fn x8_a_new_id_saved_whose_answer_cannot_be_read_is_not_said_to_be_missing() {
    let routes = RoutedTransport::new();
    routes.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    routes.route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let client = client_over(&routes, &[]);
    let data = DataStore::default();
    let store = backend(&data);
    let seeded = State::new();
    let mut version = Some(store.write(&seeded, None).await.unwrap());
    let mut state = seeded;
    // The save that records the create as started is plain; the save of the new ID is made and its
    // answer cannot be read.
    data.script("state", vec![Attempt::Plain, Attempt::CarriedOutNoEtag]);
    data.0.lock().unwrap().log.clear();
    let project = json!({"adCampaigns": {"summer": {
        "name": "Summer Sale",
        "objective": "plays",
        "paymentType": "creditCard",
        "billingAccountId": "7",
        "budget": {"type": "daily", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-06-01T00:00:00Z", "durationInDays": 14},
        "status": "paused",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "imageOnly"}
    }}});
    let error = run(&client, &store, &project, true, &mut state, &mut version)
        .await
        .unwrap_err();

    // The create, and the pause to the ID that was answered: nothing else.
    let sent = writes(&routes);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent[0].starts_with("POST ads-management/v1/campaigns {"),
        "{sent:?}"
    );
    assert_eq!(
        sent[1],
        r#"PATCH ads-management/v1/campaigns/555 {"status":"PAUSED"}"#
    );
    assert!(routes.unmatched().is_empty(), "{:?}", routes.unmatched());
    // The run stops with what the save said and what is not known, and the ID is one to look for, not
    // one that is missing.
    assert!(
        error.starts_with("state: could not save the state: corrupt state storage: "),
        "{error}"
    );
    assert!(
        error.contains("Whether the state was saved is not known"),
        "{error}"
    );
    assert!(error.contains("serial 2 or later"), "{error}");
    assert!(
        error.contains("These items were created in this run, and whether the saved state names them is not known: adCampaigns.summer is ID 555 (if rollout state show does not list it, rollout state bind adCampaigns.summer 555)."),
        "{error}"
    );
    assert!(!error.contains("are not in the saved state"), "{error}");
    assert!(
        error.ends_with(
            ". Before it stopped, apply sent what the definition says cannot wait for the save of adCampaigns.summer (ID 555): status paused."
        ),
        "{error}"
    );
    // The data store was written to by the lock's creation, the save that records the create as
    // started, the save of the new ID, and the release.
    assert_eq!(
        data_store_writes(&data),
        [
            "POST lock: made",
            "PATCH state: carried out, 200",
            "PATCH state: carried out, answered 200 with no etag",
            "PATCH lock: carried out, 200",
        ],
        "{:#?}",
        data.log()
    );
    // What the state holds: the save was made, so it binds the campaign, and nothing is pending.
    let stored = data.value("state").unwrap();
    assert_eq!(
        stored["resources"]["adCampaigns.summer"]["id"],
        json!("555")
    );
    assert!(stored.get("pendingCreates").is_none(), "{stored}");
    assert_released(data.value("lock"));
}
