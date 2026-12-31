#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use rbx_web::client::{Client, Credentials, Secret};
use rbx_web::http::testing::FakeClock;
use rbx_web::http::{
    Body, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rollout_state::{
    DataStoreBackend, DataStoreNames, FileStore, LockRecord, Revision, State, StateStore,
    StoreError, Versioned,
};
use serde_json::{Value, json};

use crate::apply_tests::{Project, runtime};

const CAUTION: &str = "Some changes may have been made before this error. Run rollout plan to see where things stand.";
use crate::context::DATA_STORE_KEY_ERROR;

const KEY: &str = "fake-datastore-cli-key";
const COOKIE: &str = "fake-datastore-cli-cookie";
const NOW: u64 = 1_800_000_000;
const ROOT: &str = "https://apis.roblox.com/cloud/v2/universes/100/data-stores/rollout/entries";
const CLOUD: &str = "https://apis.roblox.com/cloud/v2/universes/100";

enum Reply {
    Store,
    Json(u16, Value),
    Conflict,
    /// The request is carried out, as `Store` does, and the answer is this status: a server that
    /// failed after it had written.
    CarriedOut(u16),
}

struct Expected {
    method: Method,
    url: String,
    reply: Reply,
}

#[derive(Default)]
struct Script {
    expected: VecDeque<Expected>,
    requests: Vec<HttpRequest>,
    state: Option<Value>,
    version: u64,
    history: BTreeMap<String, Value>,
    lock: Option<Value>,
}

/// A scripted fake transport with an in-memory data store. Every request must
/// match the next expected method and complete URL; there is no network fallback.
#[derive(Clone, Default)]
struct FakeDataStore(Arc<Mutex<Script>>);

impl FakeDataStore {
    fn seed(&self, state: &State) {
        let mut script = self.0.lock().unwrap();
        script.state = Some(state.to_value());
        script.version = 1;
        script.history.insert("r1".to_owned(), state.to_value());
    }

    fn state(&self) -> Option<State> {
        self.0
            .lock()
            .unwrap()
            .state
            .clone()
            .map(|v| State::from_value(v).unwrap().0)
    }

    fn expect(&self, method: Method, suffix: &str) {
        self.step(method, &format!("{ROOT}{suffix}"), Reply::Store);
    }

    fn step(&self, method: Method, url: &str, reply: Reply) {
        self.0.lock().unwrap().expected.push_back(Expected {
            method,
            url: url.to_owned(),
            reply,
        });
    }

    fn json(&self, method: Method, url: &str, status: u16, value: Value) {
        self.step(method, url, Reply::Json(status, value));
    }

    fn acquire(&self) {
        self.expect(Method::Get, "/lock");
        self.expect(Method::Post, "?id=lock");
    }

    /// A release reads the lock, reads it again for its version, and updates the entry on that
    /// version to say it was released: Roblox's delete takes no condition.
    fn release(&self) {
        self.expect(Method::Get, "/lock");
        self.expect(Method::Get, "/lock");
        self.expect(Method::Patch, "/lock");
    }

    fn done(&self) {
        let script = self.0.lock().unwrap();
        assert!(
            script.expected.is_empty(),
            "unconsumed requests: {:?}",
            script
                .expected
                .iter()
                .map(|s| (&s.method, &s.url))
                .collect::<Vec<_>>()
        );
    }
}

fn response(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: serde_json::to_vec(&body).unwrap(),
    }
}

impl Transport for FakeDataStore {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut script = self.0.lock().unwrap();
        let expected = script
            .expected
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected {:?} {}", request.method, request.url));
        assert_eq!(
            (request.method, &request.url),
            (expected.method, &expected.url)
        );
        script.requests.push(request.clone());
        match expected.reply {
            Reply::Json(status, value) => return Ok(response(status, value)),
            Reply::Conflict => {
                // A writer that does not respect the lock beats this run's etag.
                let mut winner = sample(90);
                winner.bind("passes.concurrent", "777");
                script.state = Some(winner.to_value());
                script.version += 1;
                let revision = format!("r{}", script.version);
                script.history.insert(revision, winner.to_value());
                return Ok(response(412, json!({"message": "etag mismatch"})));
            }
            Reply::Store | Reply::CarriedOut(_) => {}
        }
        let suffix = request.url.strip_prefix(ROOT).unwrap();
        let body = match &request.body {
            Some(Body::Json(value)) => value.clone(),
            None => Value::Null,
            _ => panic!("unexpected request body"),
        };
        let result = match (request.method, suffix) {
            (Method::Get, "/state") => match &script.state {
                Some(value) => response(
                    200,
                    json!({"etag": format!("e{}", script.version), "value": value}),
                ),
                None => response(404, json!({"message": "missing"})),
            },
            (Method::Post, "?id=state") | (Method::Patch, "/state") => {
                if request.method == Method::Post {
                    assert!(script.state.is_none(), "create must not overwrite");
                    assert!(body.get("etag").is_none());
                } else {
                    assert_eq!(body["etag"], format!("e{}", script.version));
                }
                let state = body["value"].clone();
                State::from_value(state.clone()).unwrap();
                script.version += 1;
                script.state = Some(state.clone());
                let revision = format!("r{}", script.version);
                script.history.insert(revision, state.clone());
                response(
                    200,
                    json!({"etag": format!("e{}", script.version), "value": state}),
                )
            }
            (Method::Get, "/lock") => match &script.lock {
                Some(lock) => response(200, json!({"etag": "lock-etag", "value": lock})),
                None => response(404, json!({"message": "missing"})),
            },
            (Method::Patch, "/lock") => {
                assert_eq!(body["etag"], "lock-etag");
                assert!(
                    script.lock.is_some(),
                    "an update of a lock that is not there"
                );
                // A released lock is an entry that says so, which reads as no lock; here that is
                // no lock at all.
                script.lock = if body["value"]["released"] == json!(true) {
                    None
                } else {
                    Some(body["value"].clone())
                };
                response(200, json!({"etag": "lock-etag", "value": body["value"]}))
            }
            (Method::Post, "?id=lock") => {
                assert!(script.lock.is_none());
                script.lock = Some(body["value"].clone());
                response(200, json!({"etag": "lock"}))
            }
            (Method::Delete, "/lock") => {
                script.lock = None;
                response(200, json!({}))
            }
            (Method::Get, "/state:listRevisions") => {
                let entries: Vec<_> = script.history.keys().rev().map(|id| json!({"revisionId": id, "revisionCreateTime": "2026-12-01T10:00:00Z"})).collect();
                response(200, json!({"dataStoreEntries": entries}))
            }
            (Method::Get, suffix) if suffix.starts_with("/state%40") => {
                match script.history.get(&suffix[9..]) {
                    Some(value) => response(200, json!({"value": value})),
                    None => response(404, json!({"message": "missing"})),
                }
            }
            _ => panic!("unexpected data store operation"),
        };
        // A write that was carried out and answered with a failure.
        if let Reply::CarriedOut(status) = expected.reply {
            return Ok(response(status, json!({"message": "service unavailable"})));
        }
        Ok(result)
    }
}

struct Output {
    code: i32,
    out: String,
    err: String,
}

fn lookup(name: &str) -> Option<String> {
    match name {
        "ROLLOUT_API_KEY" => Some(KEY.to_owned()),
        "ROBLOSECURITY" => Some(COOKIE.to_owned()),
        _ => None,
    }
}

fn run(project: &Project, args: &[&str], transport: &FakeDataStore) -> Output {
    run_with(project, args, transport, &lookup)
}

fn run_with(
    project: &Project,
    args: &[&str],
    transport: &FakeDataStore,
    credentials: &dyn Fn(&str) -> Option<String>,
) -> Output {
    let mut argv = vec!["rollout".to_owned()];
    argv.extend(args.iter().map(|s| (*s).to_owned()));
    argv.extend([
        "--project".to_owned(),
        project.0.to_str().unwrap().to_owned(),
    ]);
    if !args.contains(&"--env") {
        argv.extend(["--env".to_owned(), "production".to_owned()]);
    }
    let mut out = Vec::new();
    let mut err = Vec::new();
    let clock = FakeClock::new();
    clock.set_wall(NOW);
    let code = runtime().block_on(crate::run_with_input_and_patches(
        argv,
        credentials,
        transport.clone(),
        clock,
        &mut std::io::empty(),
        &mut out,
        &mut err,
        None,
        &|| NOW,
    ));
    transport.done();
    let result = Output {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    };
    for secret in [KEY, COOKIE] {
        assert!(!result.out.contains(secret), "credential on stdout");
        assert!(!result.err.contains(secret), "credential on stderr");
    }
    result
}

fn remote_project(extra: &str) -> Project {
    Project::with(&format!("state: datastore\nauth: key-only\n{extra}"))
}

fn sample(serial: u64) -> State {
    let mut state = State::new();
    state.serial = serial;
    state.bind("passes.vip", "555");
    state
}

/// What the data store backend printed until it was checked against Roblox, on 2026-12-01.
const OLD_WARNING: &str = "has not yet been checked against Roblox";

fn announced(result: &Output) {
    assert_eq!(
        result
            .err
            .matches("state: data store `rollout` in universe 100\n")
            .count(),
        1,
        "{}",
        result.err
    );
    assert!(!result.err.contains(OLD_WARNING), "{}", result.err);
}

#[test]
fn datastore_show_outputs_history_and_revision_use_only_the_remote_store() {
    let project = remote_project("");
    let t = FakeDataStore::default();
    let state = sample(7);
    t.seed(&state);
    for (args, suffix) in [
        (vec!["state", "show", "--json"], "/state"),
        (vec!["outputs"], "/state"),
        (vec!["state", "history", "--json"], "/state:listRevisions"),
        (
            vec!["state", "show", "--revision", "r1", "--json"],
            "/state%40r1",
        ),
    ] {
        t.expect(Method::Get, suffix);
        let result = run(&project, &args, &t);
        assert_eq!(result.code, 0, "{}", result.err);
        announced(&result);
        let value: Value = serde_json::from_str(&result.out).unwrap();
        match args[0] {
            "outputs" => assert_eq!(value, json!({"passes": {"vip": "555"}})),
            _ if args[1] == "history" => assert_eq!(value[0]["version"], "r1"),
            _ => assert_eq!(value, state.to_value()),
        }
    }
    assert!(!project.0.join(".rollout").exists());
    assert_eq!(t.state(), Some(state));
}

/// Roblox's list of revisions has no contents, so the serial of a revision is not known from it.
/// Seen live on 2026-12-01: every revision was printed as `serial 0`.
#[test]
fn datastore_history_does_not_claim_a_serial_it_did_not_read() {
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&sample(7));

    t.expect(Method::Get, "/state:listRevisions");
    let result = run(&project, &["state", "history"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "r1  serial ?  2026-12-01T10:00:00Z
Roblox keeps fewer revisions than rollout makes saves: in a live check, one for each hour. A revision's serial is not known until it is read.
"
    );

    t.expect(Method::Get, "/state:listRevisions");
    let result = run(&project, &["state", "history", "--json"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value[0]["version"], "r1");
    assert!(value[0]["serial"].is_null(), "{value}");
}

#[test]
fn datastore_plan_reads_bindings_and_never_treats_state_as_a_section() {
    let project = remote_project("passes:\n  vip:\n    forSale: true\n");
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    // The order is the state, then the lock, then Roblox ("Concurrent runs" in `docs/06`).
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.json(
        Method::Get,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "isForSale": true}),
    );
    let result = run(&project, &["plan", "--json"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    announced(&result);
    assert!(!result.err.contains("unknown section"));
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let pass = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|resource| resource["address"] == "passes.vip")
        .unwrap();
    assert_eq!(pass["id"], "555");
    assert_eq!(value["summary"]["create"], 0);
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn datastore_apply_saves_a_removed_binding_under_the_lock() {
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.expect(Method::Get, "/state");
    // The lock is read before Roblox is, and taken only when the plan is confirmed.
    t.expect(Method::Get, "/lock");
    t.acquire();
    // Apply reads the state again once it holds the lock, to see that it is still the one the
    // plan was made from.
    t.expect(Method::Get, "/state");
    // The first save, before the first write, moves the version.
    t.expect(Method::Patch, "/state");
    t.json(
        Method::Patch,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555",
        200,
        json!({}),
    );
    t.json(
        Method::Get,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "isForSale": false}),
    );
    t.expect(Method::Patch, "/state");
    t.release();
    let result = run(&project, &["apply", "--yes", "--json"], &t);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    announced(&result);
    let state = t.state().unwrap();
    assert!(state.resources.is_empty());
    assert_eq!(state.serial, 9);
    assert_eq!(t.0.lock().unwrap().history.len(), 3);
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn datastore_apply_whose_first_save_was_carried_out_and_refused_on_its_retry_goes_on() {
    // Round 15, the twelfth review's finding 2, for apply. The save before the first write is a
    // PATCH: Roblox carries it out and answers 503, the sender sends it again, and the retry is
    // refused as stale. It used to be reported as another run's save (`the state changed while apply
    // was running; someone else saved it`), and apply stopped before it had sent anything; a save of
    // the creates it had started would have been reported as lost with the items it had made listed
    // as "not in the saved state". Now the save is found to have been made, and apply goes on.
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.acquire();
    t.expect(Method::Get, "/state");
    // The first save, before the first write: carried out, answered 503, refused on its retry, and
    // then the entry is read to see that it holds what was sent.
    t.step(
        Method::Patch,
        &format!("{ROOT}/state"),
        Reply::CarriedOut(503),
    );
    t.json(
        Method::Patch,
        &format!("{ROOT}/state"),
        412,
        json!({"code": "ABORTED", "message": "etag mismatch"}),
    );
    t.expect(Method::Get, "/state");
    t.json(
        Method::Patch,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555",
        200,
        json!({}),
    );
    t.json(
        Method::Get,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "isForSale": false}),
    );
    t.expect(Method::Patch, "/state");
    t.release();
    let result = run(&project, &["apply", "--yes", "--json"], &t);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        !result.err.contains("someone else saved it"),
        "{}",
        result.err
    );
    let state = t.state().unwrap();
    assert!(state.resources.is_empty());
    assert_eq!(state.serial, 9);
}

#[test]
fn datastore_apply_whose_first_save_was_found_made_says_so_on_standard_error() {
    // Round 16, the thirteenth review's finding 6. Import and the `state` commands print, as
    // `note: ...`, what the data store found out about a save it sent more than once: that it was
    // made although its answer was a failure. Apply did not, so a run that went on after such a
    // save said nothing of it.
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.acquire();
    t.expect(Method::Get, "/state");
    t.step(
        Method::Patch,
        &format!("{ROOT}/state"),
        Reply::CarriedOut(503),
    );
    t.json(
        Method::Patch,
        &format!("{ROOT}/state"),
        412,
        json!({"code": "ABORTED", "message": "etag mismatch"}),
    );
    t.expect(Method::Get, "/state");
    t.json(
        Method::Patch,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555",
        200,
        json!({}),
    );
    t.json(
        Method::Get,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "isForSale": false}),
    );
    t.expect(Method::Patch, "/state");
    t.release();
    let result = run(&project, &["apply", "--yes", "--json"], &t);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert_eq!(result.err.matches("note: ").count(), 1, "{}", result.err);
    assert!(
        result
            .err
            .contains("note: the save of the state was sent more than once: an attempt of it was carried out although its answer was a failure or never came"),
        "{}",
        result.err
    );
    // Standard output is still the one object.
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value["apply"]["succeeded"], json!(true));
}

#[test]
fn datastore_apply_without_a_save_that_was_retried_prints_no_note() {
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.acquire();
    t.expect(Method::Get, "/state");
    t.expect(Method::Patch, "/state");
    t.json(
        Method::Patch,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555",
        200,
        json!({}),
    );
    t.json(
        Method::Get,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "isForSale": false}),
    );
    t.expect(Method::Patch, "/state");
    t.release();
    let result = run(&project, &["apply", "--yes"], &t);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(!result.err.contains("note: "), "{}", result.err);
}

#[test]
fn datastore_apply_whose_first_save_may_have_been_overtaken_says_it_could_not_save() {
    // The entry holds another state when the retry is refused: nobody can say whether this save was
    // made. Apply stops before it sends anything, and says the outcome is not known.
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.acquire();
    t.expect(Method::Get, "/state");
    t.step(
        Method::Patch,
        &format!("{ROOT}/state"),
        Reply::CarriedOut(503),
    );
    t.json(
        Method::Patch,
        &format!("{ROOT}/state"),
        412,
        json!({"code": "ABORTED", "message": "etag mismatch"}),
    );
    t.json(
        Method::Get,
        &format!("{ROOT}/state"),
        200,
        json!({"etag": "e9", "value": sample(40).to_value()}),
    );
    t.release();
    let result = run(&project, &["apply", "--yes", "--json"], &t);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    // The resource whose save it was fails, with what the store says. (The save is the first thing
    // the removal of the pass does: nothing was sent for the pass, and the script has no call for it.)
    assert!(result.err.contains("passes.vip: failed"), "{}", result.err);
    assert!(
        result.err.contains("could not save the state: ")
            && result.err.contains("HTTP 412")
            && result
                .err
                .contains("an earlier attempt of the request may have been carried out")
            && result
                .err
                .contains("the state now stored is not the one this save sent"),
        "{}",
        result.err
    );
    assert!(
        !result.err.contains("someone else saved it"),
        "{}",
        result.err
    );
    // The lock is let go.
    assert!(t.0.lock().unwrap().lock.is_none(), "the lock was left held");
}

#[test]
fn datastore_apply_whose_first_save_is_not_known_stops_after_that_one_save() {
    // Round 16, the thirteenth review's finding 4. The save before the first write is carried out and
    // answered 503, and its retries meet the rate limit until they are spent: nobody can say whether
    // it was made. Apply went on to the second pass, whose save met the version this run's own first
    // attempt had made, and said that someone else saved the state. Now it says that the outcome is
    // not known and what to check, makes no second save and sends nothing.
    let project = remote_project("");
    let t = FakeDataStore::default();
    let mut state = sample(7);
    state.bind("passes.plus", "556");
    t.seed(&state);
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.acquire();
    t.expect(Method::Get, "/state");
    t.step(
        Method::Patch,
        &format!("{ROOT}/state"),
        Reply::CarriedOut(503),
    );
    for _ in 0..3 {
        t.json(
            Method::Patch,
            &format!("{ROOT}/state"),
            429,
            json!({"message": "slow down"}),
        );
    }
    t.release();
    let result = run(&project, &["apply", "--yes"], &t);
    assert_eq!(
        result.code, 1,
        "{}
{}",
        result.out, result.err
    );
    // Both passes failed, the first with the save's own words, the second because the run stopped.
    assert!(result.out.contains("passes.plus: failed"), "{}", result.out);
    assert!(result.out.contains("passes.vip: failed"), "{}", result.out);
    assert!(
        result.out.contains("could not save the state: ")
            && result.out.contains("HTTP 429")
            && result
                .out
                .contains("Whether the state was saved is not known")
            && result.out.contains("rollout state show")
            && result.out.contains("serial 8 or later"),
        "{}",
        result.out
    );
    assert!(
        result
            .out
            .contains("an earlier save of the state may or may not have been made"),
        "{}",
        result.out
    );
    assert!(
        !result.out.contains("someone else saved it"),
        "{}",
        result.out
    );
    // The save the first attempt made is the stored state, and nothing was written over it.
    assert_eq!(t.state().unwrap().serial, 8);
    // The lock is let go.
    assert!(t.0.lock().unwrap().lock.is_none(), "the lock was left held");
}

#[test]
fn datastore_apply_pauses_a_new_campaign_though_the_save_of_its_id_failed_and_still_stops() {
    // Round 16, the thirteenth review's finding 1. A campaign the project wants paused is created
    // (Roblox cannot create one paused) and the save of its ID is answered 503 on every attempt: the
    // run used to stop there, and nothing paused the campaign, then or later, since the record of
    // the started create holds its address. It still stops (exit 1), but the pause goes out first,
    // and the error says so.
    let project = remote_project(
        "adCampaigns:
  summer:
    name: Summer Sale
    objective: plays
    paymentType: creditCard
    budget:
      type: daily
      amountMicros: \"5000000\"
    schedule:
      startTime: \"2027-06-01T00:00:00Z\"
      durationInDays: 14
    creativeAssetIds: [\"111\"]
    status: paused
",
    );
    let t = FakeDataStore::default();
    let mut seeded = State::new();
    seeded.serial = 7;
    t.seed(&seeded);
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.acquire();
    t.expect(Method::Get, "/state");
    // The save that records the create as started.
    t.expect(Method::Patch, "/state");
    t.json(
        Method::Post,
        "https://apis.roblox.com/ads-management/v1/campaigns",
        200,
        json!({"id": "555"}),
    );
    // The save of the new ID: refused on all four attempts.
    for _ in 0..4 {
        t.json(
            Method::Patch,
            &format!("{ROOT}/state"),
            503,
            json!({"message": "service unavailable"}),
        );
    }
    // The pause, to the ID that was answered.
    t.json(
        Method::Patch,
        "https://apis.roblox.com/ads-management/v1/campaigns/555",
        200,
        json!({}),
    );
    t.release();
    let result = run(&project, &["apply", "--yes", "--allow-spending"], &t);
    assert_eq!(
        result.code, 1,
        "{}
{}",
        result.out, result.err
    );
    assert!(
        result.err.contains("error: could not save the state: "),
        "{}",
        result.err
    );
    assert!(
        result
            .err
            .contains("adCampaigns.summer is ID 555 (if rollout state show does not list it, rollout state bind adCampaigns.summer 555)"),
        "{}",
        result.err
    );
    assert!(
        result.err.contains(
            "Before it stopped, apply sent what the definition says cannot wait for the save of adCampaigns.summer (ID 555): status paused."
        ),
        "{}",
        result.err
    );
    assert!(result.err.contains(CAUTION), "{}", result.err);
    // The record of the started create is what the store holds, and nothing is bound.
    let stored = t.state().unwrap();
    assert!(stored.is_pending("adCampaigns.summer"));
    assert!(stored.resource("adCampaigns.summer").is_none());
    assert!(t.0.lock().unwrap().lock.is_none(), "the lock was left held");
}

#[test]
fn datastore_mv_bind_and_unbind_write_new_revisions() {
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    for args in [
        vec!["state", "mv", "passes.vip", "passes.founder"],
        vec!["state", "bind", "passes.extra", "999"],
        vec!["state", "unbind", "passes.extra"],
    ] {
        t.acquire();
        t.expect(Method::Get, "/state");
        t.expect(Method::Patch, "/state");
        t.release();
        let result = run(&project, &args, &t);
        assert_eq!(result.code, 0, "{}", result.err);
        announced(&result);
        assert!(t.0.lock().unwrap().lock.is_none());
    }
    assert_eq!(t.state().unwrap().serial, 10);
    assert_eq!(
        t.state().unwrap().resource("passes.founder").unwrap().id,
        "555"
    );
    assert!(t.state().unwrap().resource("passes.vip").is_none());
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn a_state_command_whose_save_was_carried_out_and_refused_on_its_retry_is_made_and_says_so() {
    // Round 15, the twelfth review's finding 2, for the commands that save state besides import: a
    // save that Roblox carried out and answered 503 is sent again, and the retry meets the version the
    // first attempt made. It used to be reported as another run's save (`the state changed while it
    // was being saved; nothing was written. Try again.`), though the binding was there.
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.acquire();
    t.expect(Method::Get, "/state");
    t.step(
        Method::Patch,
        &format!("{ROOT}/state"),
        Reply::CarriedOut(503),
    );
    t.json(
        Method::Patch,
        &format!("{ROOT}/state"),
        412,
        json!({"code": "ABORTED", "message": "etag mismatch"}),
    );
    t.expect(Method::Get, "/state");
    t.release();
    let result = run(&project, &["state", "bind", "passes.extra", "999"], &t);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        result
            .out
            .starts_with("Bound passes.extra to 999 in state for production."),
        "{}",
        result.out
    );
    assert!(
        !result.err.contains("nothing was written"),
        "{}",
        result.err
    );
    assert_eq!(result.err.matches("note: ").count(), 1, "{}", result.err);
    assert!(
        result
            .err
            .contains("note: the save of the state was sent more than once"),
        "{}",
        result.err
    );
    assert_eq!(
        t.state().unwrap().resource("passes.extra").unwrap().id,
        "999"
    );
    assert_eq!(t.state().unwrap().serial, 8);
    assert!(t.0.lock().unwrap().lock.is_none(), "the lock was left held");
}

#[test]
fn datastore_commands_require_the_key_before_making_any_request() {
    let project = remote_project("");
    for args in [
        vec!["state", "show"],
        vec!["state", "history"],
        vec!["state", "rollback", "r1", "--yes"],
        vec!["state", "mv", "passes.vip", "passes.founder"],
        vec!["state", "bind", "passes.vip", "555"],
        vec!["state", "unbind", "passes.vip"],
        vec!["state", "unlock"],
        vec!["outputs"],
        vec!["plan"],
        vec!["apply", "--yes"],
        vec!["import", "--no-files"],
        vec!["state", "push"],
        vec!["state", "pull"],
    ] {
        let t = FakeDataStore::default();
        // A cookie is not a substitute for the API key.
        let result = run_with(&project, &args, &t, &|name| {
            (name == "ROBLOSECURITY").then(|| COOKIE.to_owned())
        });
        assert_eq!(result.code, 1, "{args:?}");
        assert_eq!(
            result.err,
            format!("error: {DATA_STORE_KEY_ERROR}\n"),
            "{args:?}"
        );
        assert!(result.out.is_empty());
        assert!(t.0.lock().unwrap().requests.is_empty());
    }
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn transfers_always_need_the_key_even_when_the_project_uses_local_state() {
    let project = Project::with("");
    for command in ["push", "pull"] {
        let result = run_with(
            &project,
            &["state", command],
            &FakeDataStore::default(),
            &|_| None,
        );
        assert_eq!(result.code, 1);
        assert_eq!(result.err, format!("error: {DATA_STORE_KEY_ERROR}\n"));
    }
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn local_state_commands_do_not_even_look_up_credentials_or_load_patches() {
    let project = Project::with("state: local\n");
    let state = sample(7);
    runtime()
        .block_on(project.store().write(&state, None))
        .unwrap();
    project.write("patches/broken.yml", "not: [valid");
    for args in [
        vec!["state", "show"],
        vec!["state", "history"],
        vec!["outputs"],
        vec!["state", "mv", "passes.vip", "passes.founder"],
        vec!["state", "bind", "passes.extra", "999"],
        vec!["state", "unbind", "passes.extra"],
        vec!["state", "rollback", "0000000007", "--yes"],
        vec!["state", "unlock"],
    ] {
        let result = run_with(&project, &args, &FakeDataStore::default(), &|_| {
            panic!("local state looked up credentials")
        });
        assert_eq!(result.code, 0, "{args:?}: {}", result.err);
        assert_eq!(result.err.matches("state: local (").count(), 1);
        assert!(!result.err.contains(OLD_WARNING));
    }
}

#[test]
fn datastore_errors_redact_echoed_credentials() {
    let project = remote_project("");
    for args in [vec!["state", "show"], vec!["outputs"], vec!["plan"]] {
        let t = FakeDataStore::default();
        t.json(
            Method::Get,
            &format!("{ROOT}/state"),
            403,
            json!({"message": format!("rejected {KEY} {COOKIE}")}),
        );
        let result = run(&project, &args, &t);
        assert_eq!(result.code, 1);
        assert!(result.err.contains("[redacted]"));
        announced(&result);
    }
}

#[test]
fn remote_selection_does_not_read_or_change_an_existing_local_folder() {
    let project = remote_project("");
    project.write(
        ".rollout/state/production/state.json",
        "corrupt local state must be ignored",
    );
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.expect(Method::Get, "/state");
    let result = run(&project, &["state", "show"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        std::fs::read_to_string(project.0.join(".rollout/state/production/state.json")).unwrap(),
        "corrupt local state must be ignored"
    );
}

#[test]
fn push_and_pull_copy_snapshots_as_destination_revisions_and_keep_the_source() {
    // Both commands ignore the selected backend; exercise each with both settings.
    for setting in ["state: local\n", "state: datastore\n"] {
        for command in ["push", "pull"] {
            let project = Project::with(setting);
            let t = FakeDataStore::default();
            let mut value = sample(7).to_value();
            value["futureField"] = json!({"keep": true});
            value["resources"]["passes.vip"]["files"] = json!({"icon": {
                "sha256": "abc", "remoteId": "42", "lossy": true
            }});
            let source = State::from_value(value).unwrap().0;
            if command == "push" {
                runtime()
                    .block_on(project.store().write(&source, None))
                    .unwrap();
                t.acquire();
                t.expect(Method::Get, "/state");
                t.expect(Method::Post, "?id=state");
                t.release();
            } else {
                t.seed(&source);
                t.expect(Method::Get, "/state");
            }
            let result = run(&project, &["state", command], &t);
            assert_eq!(result.code, 0, "{}", result.err);
            announced(&result);
            let local = runtime()
                .block_on(project.store().read())
                .unwrap()
                .unwrap()
                .value;
            let remote = t.state().unwrap();
            let (original, copied, from, to) = if command == "push" {
                (local, remote, "local", "data store")
            } else {
                (remote, local, "data store", "local")
            };
            assert_eq!(original, source);
            assert_eq!(copied.resources, source.resources);
            assert_eq!(
                copied.to_value()["futureField"],
                source.to_value()["futureField"]
            );
            assert_eq!(copied.serial, 1);
            assert_eq!(copied.written_at, crate::import::rfc3339_utc(NOW));
            assert_eq!(
                result.out,
                format!(
                    "Copied state for production (serial 1, 1 resources) from {from} to {to}.\n"
                )
            );
            assert!(t.0.lock().unwrap().lock.is_none());
            assert!(
                runtime()
                    .block_on(project.store().read_lock())
                    .unwrap()
                    .is_none()
            );
        }
    }
}

#[test]
fn transfers_refuse_existing_destinations_then_force_appends_using_their_versions() {
    for command in ["push", "pull"] {
        let project = Project::with("");
        let t = FakeDataStore::default();
        let local_before = sample(30);
        let mut remote_before = sample(70);
        remote_before.bind("passes.remote", "777");
        runtime()
            .block_on(project.store().write(&local_before, None))
            .unwrap();
        t.seed(&remote_before);
        for force in [false, true] {
            if command == "push" {
                t.acquire();
                t.expect(Method::Get, "/state");
                if force {
                    t.expect(Method::Patch, "/state");
                }
                t.release();
            } else {
                t.expect(Method::Get, "/state");
            }
            let args = if force {
                vec!["state", command, "--force"]
            } else {
                vec!["state", command]
            };
            let result = run(&project, &args, &t);
            announced(&result);
            let local = runtime()
                .block_on(project.store().read())
                .unwrap()
                .unwrap()
                .value;
            let remote = t.state().unwrap();
            if force {
                assert_eq!(result.code, 0, "{}", result.err);
                if command == "push" {
                    assert_eq!(local, local_before);
                    assert_eq!(remote.serial, 71);
                    assert_eq!(remote.resources, local_before.resources);
                    assert_eq!(t.0.lock().unwrap().history.len(), 2);
                } else {
                    assert_eq!(remote, remote_before);
                    assert_eq!(local.serial, 31);
                    assert_eq!(local.resources, remote_before.resources);
                    assert_eq!(
                        runtime().block_on(project.store().history()).unwrap().len(),
                        2
                    );
                }
            } else {
                assert_eq!(result.code, 1);
                assert!(result.err.contains("destination already holds state"));
                assert!(result.err.contains("--force"));
                assert_eq!(local, local_before);
                assert_eq!(remote, remote_before);
            }
            assert!(t.0.lock().unwrap().lock.is_none());
            assert!(
                runtime()
                    .block_on(project.store().read_lock())
                    .unwrap()
                    .is_none()
            );
        }
    }
}

#[test]
fn a_push_whose_save_was_carried_out_and_refused_on_its_retry_is_made_and_says_so() {
    // The copy to the data store is a conditional save like any other: carried out, answered 503,
    // refused as stale on its retry. It is found to have been made, and the person is told.
    let project = Project::with("");
    let t = FakeDataStore::default();
    runtime()
        .block_on(project.store().write(&sample(30), None))
        .unwrap();
    t.seed(&sample(70));
    t.acquire();
    t.expect(Method::Get, "/state");
    t.step(
        Method::Patch,
        &format!("{ROOT}/state"),
        Reply::CarriedOut(503),
    );
    t.json(
        Method::Patch,
        &format!("{ROOT}/state"),
        412,
        json!({"code": "ABORTED", "message": "etag mismatch"}),
    );
    t.expect(Method::Get, "/state");
    t.release();
    let result = run(&project, &["state", "push", "--force"], &t);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        result
            .out
            .starts_with("Copied state for production (serial 71"),
        "{}",
        result.out
    );
    assert_eq!(result.err.matches("note: ").count(), 1, "{}", result.err);
    assert_eq!(t.state().unwrap().serial, 71);
}

#[test]
fn transfers_refuse_empty_sources_even_with_force() {
    for command in ["push", "pull"] {
        let project = remote_project("");
        let t = FakeDataStore::default();
        for force in [false, true] {
            if command == "pull" {
                t.expect(Method::Get, "/state");
            }
            let args = if force {
                vec!["state", command, "--force"]
            } else {
                vec!["state", command]
            };
            let result = run(&project, &args, &t);
            assert_eq!(result.code, 1);
            assert!(result.err.contains("source holds no state"));
            announced(&result);
            assert!(t.state().is_none());
            assert!(t.0.lock().unwrap().lock.is_none());
            assert!(!project.0.join(".rollout").exists());
        }
    }
}

#[test]
fn push_reports_conflicts_without_overwriting_the_concurrent_state_or_the_source() {
    for existing in [false, true] {
        let project = Project::with("");
        let t = FakeDataStore::default();
        let source = sample(7);
        runtime()
            .block_on(project.store().write(&source, None))
            .unwrap();
        if existing {
            t.seed(&sample(12));
        }
        t.acquire();
        t.expect(Method::Get, "/state");
        t.step(
            if existing {
                Method::Patch
            } else {
                Method::Post
            },
            &format!("{ROOT}{}", if existing { "/state" } else { "?id=state" }),
            Reply::Conflict,
        );
        t.expect(Method::Get, "/state");
        t.release();
        let result = run(&project, &["state", "push", "--force"], &t);
        assert_eq!(result.code, 1);
        assert!(
            result
                .err
                .contains("destination state changed while copying; nothing was written")
        );
        assert!(result.out.is_empty());
        assert_eq!(
            runtime()
                .block_on(project.store().read())
                .unwrap()
                .unwrap()
                .value,
            source
        );
        assert_eq!(t.state().unwrap().serial, 90);
        assert!(t.state().unwrap().resource("passes.concurrent").is_some());
        assert!(t.0.lock().unwrap().lock.is_none());
        assert_eq!(
            t.0.lock().unwrap().history.len(),
            if existing { 2 } else { 1 }
        );
    }
}

/// What an experience with nothing in it answers, in the order import asks.
fn script_an_empty_experience(t: &FakeDataStore) {
    t.json(
        Method::Get,
        CLOUD,
        200,
        json!({"visibility": "PRIVATE", "displayName": "My Game"}),
    );
    t.json(
        Method::Get,
        "https://develop.roblox.com/v1/universes/100",
        200,
        json!({"isActive": true}),
    );
    t.json(
        Method::Get,
        "https://apis.roblox.com/legacy-develop/v1/universes/100/teamcreate",
        200,
        json!({"isEnabled": false}),
    );
    t.json(
        Method::Get,
        "https://apis.roblox.com/legacy-game-internationalization/v1/game-icon/games/100",
        200,
        json!({"data": []}),
    );
    for (url, body) in [
        (
            "https://develop.roblox.com/v1/universes/100/places?limit=100",
            json!({"data": []}),
        ),
        (
            "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/creator",
            json!({"gamePasses": []}),
        ),
        (
            "https://apis.roblox.com/developer-products/v2/universes/100/developer-products/creator",
            json!({"developerProducts": []}),
        ),
        (
            "https://badges.roblox.com/v1/universes/100/badges?limit=100",
            json!({"data": []}),
        ),
        (
            "https://apis.roblox.com/cloud/v2/universes/100/secrets",
            json!({"secrets": []}),
        ),
        (
            "https://apis.roblox.com/notifications/v1/developer-configuration/experience-notifications-list?UniverseId=100&Count=100",
            json!({"notificationStringConfigs": []}),
        ),
        (
            "https://apis.roblox.com/virtual-events/v3/universes/100/game-events?pageSize=100&endsAfter=1970-01-01T00%3A00%3A00Z",
            json!({"gameEvents": []}),
        ),
        (
            "https://apis.roblox.com/matchmaking-api/v1/matchmaking/player-attributes/100",
            json!({"playerAttributeSchema": []}),
        ),
        (
            "https://apis.roblox.com/matchmaking-api/v1/matchmaking/server-attributes/100",
            json!({"serverAttributeSchema": []}),
        ),
        (
            "https://apis.roblox.com/matchmaking-api/v1/matchmaking/scoring-configurations/100",
            json!({"scoringConfigurations": []}),
        ),
        // The custom signals are listed from the same configurations, by a list of their own.
        (
            "https://apis.roblox.com/matchmaking-api/v1/matchmaking/scoring-configurations/100",
            json!({"scoringConfigurations": []}),
        ),
        (
            "https://apis.roblox.com/analytics-alert-control-plane/v1/resource/Universe/id/100/alerts",
            json!([]),
        ),
        (
            "https://apis.roblox.com/log-attribute-http-service/v1/universe-regexes?universeId=100&status=CreatorCreated",
            json!({"universeRegexes": []}),
        ),
        (
            "https://apis.roblox.com/analytics-custom-dashboards/v1/universes/100/custom-dashboards",
            json!({"dashboards": []}),
        ),
        // The events a group hosts come from the same list as the events.
        (
            "https://apis.roblox.com/virtual-events/v3/universes/100/game-events?pageSize=100&endsAfter=1970-01-01T00%3A00%3A00Z",
            json!({"gameEvents": []}),
        ),
        // The creatives of the ads, then the campaigns that name them.
        (
            "https://apis.roblox.com/ads-management/v1/creatives?universeId=100&isArchived=false&maxPageSize=500",
            json!({"creatives": []}),
        ),
        (
            "https://apis.roblox.com/ads-management/v1/campaigns?targetUniverseIds=100&maxPageSize=100",
            json!({"campaigns": []}),
        ),
        // The homepage thumbnails, then the active personalization configuration. A Creator Store
        // product has no list, so import asks nothing for it.
        (
            "https://apis.roblox.com/thumbnail-personalization-api/v1/universes/100/thumbnails",
            json!({"homepageThumbnails": []}),
        ),
        (
            "https://apis.roblox.com/thumbnail-personalization-api/v1/universes/100/personalization?status=Active",
            json!({"personalizedConfigs": []}),
        ),
        // The experiments come last: one page, whole at its total.
        (
            "https://apis.roblox.com/creator-configs-public-api/v1/experimentation/universes/100/experiments?maxPageSize=100",
            json!({"experiments": [], "total": 0}),
        ),
    ] {
        t.json(Method::Get, url, 200, body);
    }
}

#[test]
fn datastore_import_writes_only_remote_state_and_preserves_the_setting() {
    let project = remote_project("");
    // Key-only import skips calls requiring the unavailable localization scopes. It reads the state,
    // then the lock, then Roblox; and it takes the lock for its save of state and releases it.
    let t = FakeDataStore::default();
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    script_an_empty_experience(&t);
    t.acquire();
    // Under the lock, and before anything is written, the state is read again to see that it has
    // not moved (round 10, fix 1). There was none, and there still is none.
    t.expect(Method::Get, "/state");
    t.expect(Method::Post, "?id=state");
    t.release();
    let result = run(&project, &["import", "--no-files"], &t);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    announced(&result);
    assert_eq!(t.state().unwrap().resource("experience").unwrap().id, "100");
    assert_eq!(t.state().unwrap().serial, 1);
    assert!(!project.0.join(".rollout").exists());
    let saved = std::fs::read_to_string(project.0.join("rollout.yml")).unwrap();
    let parsed = rollout_engine::Project::from_yaml_str(&saved).unwrap();
    assert_eq!(
        parsed.state,
        Some(rollout_engine::project::StateBackend::DataStore)
    );
    assert!(!parsed.sections.contains_key("state"));
}

#[test]
fn datastore_import_reads_state_then_lock_and_stops_at_a_held_lock_before_reading_roblox() {
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.0.lock().unwrap().lock = Some(json!({
        "owner": "other-run",
        "acquiredAt": NOW,
        "expiresAt": NOW + 600,
        "note": null
    }));
    // Nothing else is scripted: a read of Roblox after the lock would be an unexpected request.
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    let before = std::fs::read_to_string(project.0.join("rollout.yml")).unwrap();
    let result = run(&project, &["import", "--no-files"], &t);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(
        result
            .err
            .contains("error: another apply is running on production (owner other-run, until "),
        "{}",
        result.err
    );
    assert!(result.err.contains("Wait for it to finish and run again."));
    assert!(result.out.is_empty(), "{}", result.out);
    assert_eq!(
        std::fs::read_to_string(project.0.join("rollout.yml")).unwrap(),
        before
    );
    assert_eq!(t.state().unwrap().serial, 7);
    t.done();
}

#[test]
fn datastore_import_that_fails_to_save_still_releases_the_lock() {
    // The order of the store's calls: state, lock (a look), Roblox, then the lock is taken, the
    // state is read again and has not moved, the save is refused (another writer that does not
    // respect the lock got there between the two), and the lock is released all the same.
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&State::new());
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    script_an_empty_experience(&t);
    t.acquire();
    t.expect(Method::Get, "/state");
    t.step(Method::Patch, &format!("{ROOT}/state"), Reply::Conflict);
    // After a conflict the backend asks for the version that is there now.
    t.expect(Method::Get, "/state");
    t.release();
    let before = std::fs::read(project.0.join("rollout.yml")).unwrap();
    let result = run(&project, &["import", "--no-files"], &t);
    assert_eq!(
        result.code, 1,
        "{}
{}",
        result.out, result.err
    );
    // The check under the lock passed and the save was refused all the same. The file was written
    // before the save, and is put back, so the message says that nothing was written (round 13,
    // fix 3: it used to say the file was written, and what to check before running import again).
    assert!(
        result.err.contains(SAVED_SINCE_NOTHING_WRITTEN),
        "{}",
        result.err
    );
    assert_eq!(
        std::fs::read(project.0.join("rollout.yml")).unwrap(),
        before,
        "rollout.yml is not as it was"
    );
    assert!(t.0.lock().unwrap().lock.is_none(), "the lock was left held");
    t.done();
}

/// What import says when its save is refused as stale after the check under the lock passed: what
/// it had written is put back. The same words as in `import_tests.rs`: one wording, pinned twice.
const SAVED_SINCE_NOTHING_WRITTEN: &str = "another run saved the state for production after this import checked it, so state was not written. Nothing was written: rollout.yml and the downloaded files are as they were. Run rollout import again.";

#[test]
fn datastore_import_whose_save_may_have_been_made_leaves_rollout_yml_and_says_what_to_check() {
    // Round 13, fix 3. The save is answered with a 500: the request reached Roblox, and the state
    // may or may not be saved. Putting `rollout.yml` back could leave a state that binds labels the
    // file no longer has, so it stays, the lock is let go, and the message says what to check and
    // what to do in each case.
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    script_an_empty_experience(&t);
    t.acquire();
    t.expect(Method::Get, "/state");
    t.json(
        Method::Post,
        &format!("{ROOT}?id=state"),
        500,
        json!({"message": "internal error"}),
    );
    t.release();
    let before = std::fs::read(project.0.join("rollout.yml")).unwrap();
    let result = run(&project, &["import", "--no-files"], &t);
    assert_eq!(
        result.code, 1,
        "{}
{}",
        result.out, result.err
    );
    let said = result.err.lines().last().unwrap();
    assert!(said.starts_with("error: cannot write state: "), "{said}");
    assert!(said.contains("HTTP 500"), "{said}");
    assert!(
        said.contains(
            "Whether state for production was saved is not known: the request may have reached Roblox before it failed. rollout.yml was written; it was left as it is, because putting it back could leave state binding labels that rollout.yml no longer has. Check rollout state show --env production: if it shows serial 1 or later, the save was made and nothing more is needed. If it says there is no state yet, it was not made: run rollout import --env production again."
        ),
        "{said}"
    );
    // The file import wrote is there, and the lock is let go.
    let after = std::fs::read(project.0.join("rollout.yml")).unwrap();
    assert_ne!(after, before, "rollout.yml was put back");
    assert!(t.0.lock().unwrap().lock.is_none(), "the lock was left held");
    t.done();
}

#[test]
fn datastore_import_whose_save_was_carried_out_and_refused_on_its_retry_is_a_save_that_was_made() {
    // Round 15, the twelfth review's finding 2. The save is a PATCH. Roblox carries it out and answers
    // 503; the sender sends it again; the retry carries the etag from before the first attempt, which
    // that attempt made stale, and is refused (412). Round 13 took that for a refusal: it put
    // `rollout.yml` back and said "Nothing was written" while the state bound what import found.
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&State::new());
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    script_an_empty_experience(&t);
    t.acquire();
    t.expect(Method::Get, "/state");
    t.step(
        Method::Patch,
        &format!("{ROOT}/state"),
        Reply::CarriedOut(503),
    );
    t.json(
        Method::Patch,
        &format!("{ROOT}/state"),
        412,
        json!({"code": "ABORTED", "message": "etag mismatch"}),
    );
    // After the conflict the backend reads the entry, to see whether the save was made.
    t.expect(Method::Get, "/state");
    t.release();
    let before = std::fs::read(project.0.join("rollout.yml")).unwrap();
    let result = run(&project, &["import", "--no-files"], &t);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    // Nothing false is said, and nothing is put back.
    assert!(
        !result.err.contains("Nothing was written"),
        "{}",
        result.err
    );
    assert!(
        !result.err.contains("another run saved the state"),
        "{}",
        result.err
    );
    assert_ne!(
        std::fs::read(project.0.join("rollout.yml")).unwrap(),
        before,
        "rollout.yml was put back"
    );
    // The state is what import saved, at the serial it made.
    let stored = t.state().unwrap();
    assert_eq!(stored.serial, 1);
    assert_eq!(stored.resource("experience").unwrap().id, "100");
    // It says how the save came to look as if it had failed, once, as a note.
    assert_eq!(result.err.matches("note: ").count(), 1, "{}", result.err);
    assert!(
        result
            .err
            .contains("note: the save of the state was sent more than once"),
        "{}",
        result.err
    );
    assert!(t.0.lock().unwrap().lock.is_none(), "the lock was left held");
    t.done();
}

#[test]
fn datastore_import_whose_save_may_have_been_overtaken_after_a_retry_says_what_to_check() {
    // The same, and the entry holds another state when the retry is refused: nobody can say whether
    // this save was made. `rollout.yml` stays, the lock is let go, and the message says what to check.
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&State::new());
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    script_an_empty_experience(&t);
    t.acquire();
    t.expect(Method::Get, "/state");
    t.step(
        Method::Patch,
        &format!("{ROOT}/state"),
        Reply::CarriedOut(503),
    );
    t.json(
        Method::Patch,
        &format!("{ROOT}/state"),
        412,
        json!({"code": "ABORTED", "message": "etag mismatch"}),
    );
    t.json(
        Method::Get,
        &format!("{ROOT}/state"),
        200,
        json!({"etag": "e9", "value": sample(9).to_value()}),
    );
    t.release();
    let before = std::fs::read(project.0.join("rollout.yml")).unwrap();
    let result = run(&project, &["import", "--no-files"], &t);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    let said = result.err.lines().last().unwrap();
    assert!(said.starts_with("error: cannot write state: "), "{said}");
    assert!(said.contains("HTTP 412"), "{said}");
    assert!(
        said.contains("Whether state for production was saved is not known"),
        "{said}"
    );
    assert!(
        said.contains("the state stored now is not the one this import sent"),
        "{said}"
    );
    assert!(!said.contains("Nothing was written"), "{said}");
    // The file import wrote is there, and the lock is let go.
    assert_ne!(
        std::fs::read(project.0.join("rollout.yml")).unwrap(),
        before,
        "rollout.yml was put back"
    );
    assert!(t.0.lock().unwrap().lock.is_none(), "the lock was left held");
    t.done();
}

#[test]
fn datastore_import_stops_under_the_lock_when_the_state_moved_and_writes_nothing() {
    // The order of the store's calls: state (read at version e1), lock (a look), Roblox, the lock
    // is taken, and then the state is read again, under the lock. Someone saved it meanwhile
    // (version e2), so import writes nothing and lets the lock go: no request for the state's
    // creation or update is in the script, so one would fail the test.
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.seed(&State::new());
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    script_an_empty_experience(&t);
    t.acquire();
    t.json(
        Method::Get,
        &format!("{ROOT}/state"),
        200,
        json!({"etag": "e2", "value": sample(2).to_value()}),
    );
    t.release();
    let before = std::fs::read_to_string(project.0.join("rollout.yml")).unwrap();
    let result = run(&project, &["import", "--no-files"], &t);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    assert_eq!(
        result.err.lines().last().unwrap(),
        "error: state for production changed while this import was reading Roblox (someone else saved it). Nothing was written; run rollout import again."
    );
    assert!(result.out.is_empty(), "{}", result.out);
    assert_eq!(
        std::fs::read_to_string(project.0.join("rollout.yml")).unwrap(),
        before
    );
    // The data store's state is what was seeded; the lock is let go.
    assert_eq!(t.state().unwrap().serial, 0);
    assert!(t.0.lock().unwrap().lock.is_none(), "the lock was left held");
    t.done();
}

fn remote_backend(t: &FakeDataStore) -> DataStoreBackend<FakeDataStore, FakeClock> {
    let client = Arc::new(Client::new(
        Arc::new(rbx_web::spec::Spec::embedded().unwrap()),
        Sender::new(t.clone(), FakeClock::new(), RetryPolicy::default()),
        Credentials {
            api_key: Some(Secret::new(KEY)),
            cookie: None,
            ..rollout_web::no_credentials()
        },
    ));
    DataStoreBackend::new(client, "100", DataStoreNames::default())
}

/// Deterministically insert a concurrent local revision after the copy has read
/// the destination's version, using the same FileStore the copy will write.
struct RacingFileStore(FileStore);

impl StateStore for RacingFileStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.0.read().await
    }
    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let mut winner = sample(90);
        winner.bind("passes.concurrent", "777");
        self.0.write(&winner, expected).await?;
        self.0.write(state, expected).await
    }
    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.0.read_lock().await
    }
    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.0.create_lock(lock).await
    }
    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.0.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.0.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.0.delete_lock().await
    }
    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.0.history().await
    }
    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.0.read_version(version).await
    }
}

#[test]
fn pull_detects_a_local_destination_conflict_and_keeps_both_stores_intact() {
    for existing in [false, true] {
        let project = Project::with("");
        let t = FakeDataStore::default();
        let source = sample(7);
        t.seed(&source);
        let local = project.store();
        if existing {
            runtime().block_on(local.write(&sample(12), None)).unwrap();
        }
        t.expect(Method::Get, "/state");
        let error = runtime()
            .block_on(super::copy_state(
                &remote_backend(&t),
                &RacingFileStore(local.clone()),
                true,
                NOW,
            ))
            .unwrap_err();
        assert!(error.contains("destination state changed while copying; nothing was written"));
        for secret in [KEY, COOKIE] {
            assert!(!error.contains(secret));
        }
        t.done();
        let destination = runtime().block_on(local.read()).unwrap().unwrap().value;
        assert_eq!(destination.serial, 90);
        assert!(destination.resource("passes.concurrent").is_some());
        assert_eq!(
            runtime().block_on(local.history()).unwrap().len(),
            if existing { 2 } else { 1 }
        );
        assert!(runtime().block_on(local.read_lock()).unwrap().is_none());
        assert_eq!(t.state(), Some(source));
        assert_eq!(t.0.lock().unwrap().history.len(), 1);
    }
}

#[test]
fn transfers_respect_the_destination_lock_and_do_not_take_a_source_lock() {
    for command in ["push", "pull"] {
        let project = Project::with("");
        let t = FakeDataStore::default();
        let source = sample(7);
        let holder = LockRecord {
            owner: "other-run".to_owned(),
            acquired_at: NOW,
            expires_at: NOW + 600,
            note: None,
        };
        if command == "push" {
            runtime()
                .block_on(project.store().write(&source, None))
                .unwrap();
            t.0.lock().unwrap().lock = Some(serde_json::to_value(&holder).unwrap());
            t.expect(Method::Get, "/lock");
        } else {
            t.seed(&source);
            runtime()
                .block_on(project.store().create_lock(&holder))
                .unwrap();
            t.expect(Method::Get, "/state");
        }
        let result = run(&project, &["state", command, "--force"], &t);
        assert_eq!(result.code, 1);
        assert!(result.err.contains("other-run"));
        assert!(result.out.is_empty());
        if command == "push" {
            assert!(t.state().is_none());
            assert_eq!(
                runtime()
                    .block_on(project.store().read())
                    .unwrap()
                    .unwrap()
                    .value,
                source
            );
            assert!(
                runtime()
                    .block_on(project.store().read_lock())
                    .unwrap()
                    .is_none()
            );
        } else {
            assert!(
                runtime()
                    .block_on(project.store().read())
                    .unwrap()
                    .is_none()
            );
            assert_eq!(t.state(), Some(source));
            assert!(t.0.lock().unwrap().lock.is_none());
        }
    }
}

#[test]
fn datastore_rollback_and_unlock_use_the_remote_store() {
    let project = remote_project("");
    let t = FakeDataStore::default();
    let first = sample(7);
    t.seed(&first);
    let mut current = sample(9);
    current.bind("passes.new", "777");
    t.0.lock().unwrap().state = Some(current.to_value());
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/state%40r1");
    t.acquire();
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/state%40r1");
    t.expect(Method::Patch, "/state");
    t.release();
    let result = run(&project, &["state", "rollback", "r1", "--yes"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    announced(&result);
    assert_eq!(t.state().unwrap().resources, first.resources);
    assert_eq!(t.state().unwrap().serial, 10);
    t.0.lock().unwrap().lock =
        Some(json!({"owner": "dead", "acquiredAt": NOW-100, "expiresAt": NOW-61}));
    // The expired lock (past its expiry by more than the grace) is read, then removed only if it
    // is still the one read.
    t.release();
    let result = run(&project, &["state", "unlock"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    announced(&result);
    assert!(t.0.lock().unwrap().lock.is_none());
    // Nothing of the state is kept locally, except the copy of the state the rollback replaced: a
    // data store keeps about one revision an hour, and the rollback's own save can push it out.
    assert!(!project.0.join(".rollout").join("state").exists());
    let kept = project
        .0
        .join(".rollout")
        .join("rollback")
        .join("production-serial-9.json");
    let (kept_state, _) = State::from_json_str(&std::fs::read_to_string(kept).unwrap()).unwrap();
    assert_eq!(kept_state.serial, 9);
    assert!(kept_state.resource("passes.new").is_some());
}

#[test]
fn doctor_adds_exactly_the_state_operations_and_spec_scopes_only_for_datastore() {
    let local = Project::with("");
    let remote = remote_project("");
    let t = FakeDataStore::default();
    let local_result = run(&local, &["doctor", "--offline", "--json"], &t);
    let remote_result = run(&remote, &["doctor", "--offline", "--json"], &t);
    // Resource diagnostics are independent of storage; selecting a backend must
    // add its requirements without changing the resource health result.
    assert_eq!(
        remote_result.code, local_result.code,
        "{}\n{}",
        remote_result.err, remote_result.out
    );
    assert!(!remote_result.err.contains(OLD_WARNING));
    let a: Value = serde_json::from_str(&local_result.out).unwrap();
    let b: Value = serde_json::from_str(&remote_result.out).unwrap();
    assert!(a.get("state").is_none());
    assert_eq!(b["state"], "data store");
    let added = &b["operations"].as_array().unwrap()[a["operations"].as_array().unwrap().len()..];
    let spec = rbx_web::spec::Spec::embedded().unwrap();
    let mut scopes = std::collections::BTreeSet::new();
    assert_eq!(added.len(), 5);
    for (item, id) in added.iter().zip(rollout_state::DATA_STORE_OPERATIONS) {
        let operation = spec.operation(id).unwrap();
        let expected = operation
            .transports
            .iter()
            .find(|t| t.auth.api_key)
            .unwrap();
        assert_eq!(item["operation"], operation.id);
        assert_eq!(item["usedBy"], json!(["state (data store)"]));
        assert_eq!(item["scopes"], json!(expected.scopes));
        assert_eq!(item["known"], true);
        scopes.extend(expected.scopes.clone());
    }
    assert_eq!(
        scopes,
        [
            "universe-datastores.objects:read",
            "universe-datastores.objects:create",
            "universe-datastores.objects:update",
            "universe-datastores.objects:delete",
            "universe-datastores.versions:list",
            // Roblox asks for these two only when the call makes the data store, or reads the
            // entry at a revision.
            "universe-datastores.control:create",
            "universe-datastores.versions:read"
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    );
    for scope in scopes {
        assert!(b["scopes"].as_array().unwrap().contains(&json!(scope)));
        assert!(!a["scopes"].as_array().unwrap().contains(&json!(scope)));
    }
    let text = run(&remote, &["doctor", "--offline"], &t);
    assert_eq!(text.out.matches("state: data store\n").count(), 1);
    assert!(!text.err.contains(OLD_WARNING));
    assert!(!remote.0.join(".rollout").exists());
}

#[test]
fn datastore_uses_the_selected_environments_universe() {
    let project = remote_project("");
    let t = FakeDataStore::default();
    let state = sample(7);
    let root = ROOT.replace("universes/100/", "universes/200/");
    t.json(
        Method::Get,
        &format!("{root}/state"),
        200,
        json!({"etag": "staging", "value": state.to_value()}),
    );
    let result = run(
        &project,
        &["state", "show", "--json", "--env", "staging"],
        &t,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        serde_json::from_str::<Value>(&result.out).unwrap(),
        state.to_value()
    );
    assert_eq!(
        result
            .err
            .matches("state: data store `rollout` in universe 200\n")
            .count(),
        1
    );
    assert!(!result.err.contains(OLD_WARNING));
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn check_accepts_the_setting_without_opening_any_state_store() {
    let project = remote_project("");
    let t = FakeDataStore::default();
    t.json(
        Method::Get,
        &format!("{CLOUD}/secrets"),
        200,
        json!({"secrets": []}),
    );
    let result = run(&project, &["check", "--kind", "secret", "--json"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.err.is_empty());
    let report: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(report["kinds"][0]["kind"], "secret");
    assert!(!project.0.join(".rollout").exists());
}

/// `rollout init` says where state lives, in words a new user can read: the key is written
/// explicitly, with a comment above it that names the other choice.
#[test]
fn init_writes_state_datastore_with_a_comment_and_the_project_plans_against_the_data_store() {
    let project = Project::new();
    let result = run_with(
        &project,
        &["init", "--universe", "100"],
        &FakeDataStore::default(),
        &|_| panic!("init looked up credentials"),
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let text = std::fs::read_to_string(project.0.join("rollout.yml")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let at = lines
        .iter()
        .position(|line| *line == "state: datastore")
        .unwrap_or_else(|| panic!("no `state: datastore` line in\n{text}"));
    let comment = lines[at - 1];
    assert!(
        comment.starts_with("# ")
            && comment.contains("data store")
            && comment.contains("`state: local`")
            && comment.contains("project folder"),
        "{comment}"
    );
    let parsed = rollout_engine::Project::from_yaml_str(&text).unwrap();
    assert_eq!(
        parsed.state,
        Some(rollout_engine::project::StateBackend::DataStore)
    );
    assert!(!parsed.sections.contains_key("state"));
    assert!(!project.0.join(".rollout").exists());

    // A project made from it plans against the data store: the state, then the lock.
    let t = FakeDataStore::default();
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    let result = run(&project, &["plan"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    announced(&result);
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn transfer_rejects_serial_overflow_and_releases_the_destination_lock() {
    let project = Project::with("");
    let t = FakeDataStore::default();
    let source = sample(7);
    runtime()
        .block_on(project.store().write(&source, None))
        .unwrap();
    let destination = sample(u64::MAX);
    t.seed(&destination);
    t.acquire();
    t.expect(Method::Get, "/state");
    t.release();
    let result = run(&project, &["state", "push", "--force"], &t);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("serial cannot be increased"));
    assert_eq!(t.state(), Some(destination));
    assert!(t.0.lock().unwrap().lock.is_none());
    assert_eq!(
        runtime()
            .block_on(project.store().read())
            .unwrap()
            .unwrap()
            .value,
        source
    );
}

#[test]
fn transfer_reports_a_lock_release_failure_after_a_successful_copy() {
    let project = Project::with("");
    let t = FakeDataStore::default();
    runtime()
        .block_on(project.store().write(&sample(7), None))
        .unwrap();
    t.acquire();
    t.expect(Method::Get, "/state");
    t.expect(Method::Post, "?id=state");
    t.expect(Method::Get, "/lock");
    t.expect(Method::Get, "/lock");
    t.json(
        Method::Patch,
        &format!("{ROOT}/lock"),
        403,
        json!({"message": format!("rejected {KEY}")}),
    );
    let result = run(&project, &["state", "push"], &t);
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("state was copied, but the destination lock could not be released")
    );
    assert!(result.out.is_empty());
    assert_eq!(t.state().unwrap().serial, 1);
    assert_eq!(t.state().unwrap().resources, sample(7).resources);
    assert!(t.0.lock().unwrap().lock.is_some());
}

#[test]
fn transfer_reports_a_lost_destination_lock_after_copying() {
    let project = Project::with("");
    let t = FakeDataStore::default();
    runtime()
        .block_on(project.store().write(&sample(7), None))
        .unwrap();
    t.acquire();
    t.expect(Method::Get, "/state");
    t.expect(Method::Post, "?id=state");
    t.json(
        Method::Get,
        &format!("{ROOT}/lock"),
        200,
        json!({"value": {"owner": "another-run", "acquiredAt": NOW, "expiresAt": NOW+600}}),
    );
    let result = run(&project, &["state", "push"], &t);
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("state was copied, but the destination lock is no longer owned")
    );
    assert!(result.out.is_empty());
    assert_eq!(t.state().unwrap().serial, 1);
}

#[test]
fn datastore_apply_reads_state_then_lock_and_stops_at_a_held_lock_before_reading_roblox() {
    let project = remote_project(
        "passes:
  vip:
    forSale: true
",
    );
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.0.lock().unwrap().lock = Some(json!({
        "owner": "other-run",
        "acquiredAt": NOW,
        "expiresAt": NOW + 600,
        "note": null
    }));
    // Nothing else is scripted: a read of Roblox after the lock would be an unexpected request.
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    let result = run(&project, &["apply", "--yes"], &t);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(
        result
            .err
            .contains("error: another apply is running on production (owner other-run, until "),
        "{}",
        result.err
    );
    assert!(result.err.contains("Wait for it to finish and run again."));
    assert!(!result.err.contains("Some changes may have been made"));
    t.done();
}

#[test]
fn datastore_plan_under_a_held_lock_warns_and_still_reads_roblox() {
    let project = remote_project(
        "passes:
  vip:
    forSale: true
",
    );
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.0.lock().unwrap().lock = Some(json!({
        "owner": "other-run",
        "acquiredAt": NOW,
        "expiresAt": NOW + 600,
        "note": null
    }));
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.json(
        Method::Get,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "isForSale": true}),
    );
    let result = run(&project, &["plan", "--json"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.err.contains(
            "warning: another apply is running on production; this plan may be out of date before it is read"
        ),
        "{}",
        result.err
    );
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert!(value["resources"].is_array());
    t.done();
}

// ---------------------------------------------------------------- the data store is the default

/// The words that stop a project that has state in its folder and none in its data store.
fn stop_message(env: &str) -> String {
    format!(
        "This project has state in .rollout/state/{env}/ and none in its data store. Leaving out `state` in rollout.yml now means the data store.\nTo keep the state where it is, add `state: local` to rollout.yml.\nTo move it, run: rollout state push --env {env}\n"
    )
}

/// What a command says when the API key cannot use the state's data store.
const WAYS_OUT: &str = "grant the key read and write on the experience's data stores, or add `state: local` to rollout.yml to keep state in the project folder";

/// The state a project that predates the default has in its folder.
fn put_local_state(project: &Project, state: &State) {
    runtime()
        .block_on(project.store().write(state, None))
        .unwrap();
}

/// Every file under `dir` with its bytes, so a test can say that a command left a folder as it was.
fn folder_listing(dir: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(path) = stack.pop() {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push((path.clone(), std::fs::read(path).unwrap()));
            }
        }
    }
    found.sort();
    found
}

fn local_state(project: &Project) -> Option<State> {
    runtime()
        .block_on(project.store().read())
        .unwrap()
        .map(|versioned| versioned.value)
}

#[test]
fn a_project_that_leaves_out_state_uses_the_data_store_and_prints_no_warning() {
    let project = Project::undecided("");
    let t = FakeDataStore::default();
    // The data store has no state, and nothing is in the folder either: the state, then the lock.
    // The project asks nothing of Roblox.
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    let result = run(&project, &["plan"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    announced(&result);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn local_state_and_an_empty_data_store_stop_a_project_that_left_out_state() {
    let project = Project::undecided("auth: key-only\npasses:\n  vip:\n    forSale: true\n");
    let local = sample(7);
    put_local_state(&project, &local);
    let folder_before = folder_listing(&project.0);
    let t = FakeDataStore::default();
    for args in [
        vec!["plan"],
        vec!["apply", "--yes"],
        vec!["import", "--no-files"],
        vec!["outputs"],
        vec!["state", "show"],
        vec!["state", "history"],
        vec!["state", "unlock"],
        vec!["state", "mv", "passes.vip", "passes.founder"],
        vec!["state", "bind", "passes.extra", "999"],
        vec!["state", "unbind", "passes.vip"],
        vec!["state", "rollback", "0000000007", "--yes"],
    ] {
        // The data store's state is the one request. Nothing is asked of Roblox, and nothing is
        // written: a request the script does not list fails the test.
        t.expect(Method::Get, "/state");
        let result = run(&project, &args, &t);
        assert_eq!(result.code, 1, "{args:?}: {}", result.err);
        assert!(result.out.is_empty(), "{args:?}: {}", result.out);
        assert!(
            result
                .err
                .ends_with(&format!("error: {}", stop_message("production"))),
            "{args:?}: {}",
            result.err
        );
        assert_eq!(result.err.matches("This project has state").count(), 1);
    }
    // The folder was looked at and nothing more: every file is as it was, and none was made.
    assert_eq!(folder_listing(&project.0), folder_before);
    assert_eq!(local_state(&project), Some(local.clone()));
    assert!(!project.0.join(".rollout/rollback").exists());
    assert!(t.state().is_none());

    // `state push` names its own directions, whatever `state` says, so it works from here.
    t.acquire();
    t.expect(Method::Get, "/state");
    t.expect(Method::Post, "?id=state");
    t.release();
    let result = run(&project, &["state", "push"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "Copied state for production (serial 1, 1 resources) from local to data store.\n"
    );
    assert_eq!(t.state().unwrap().resources, local.resources);

    // The next run uses the data store, and says nothing about the folder.
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.json(
        Method::Get,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "isForSale": true}),
    );
    let result = run(&project, &["plan", "--json"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    announced(&result);
    assert!(!result.err.contains("This project has state"));
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value["summary"]["create"], 0);
    assert_eq!(local_state(&project), Some(local));
}

#[test]
fn state_in_the_data_store_means_local_state_is_not_a_reason_to_stop() {
    let project = Project::undecided("auth: key-only\npasses:\n  vip:\n    forSale: true\n");
    put_local_state(&project, &sample(3));
    let t = FakeDataStore::default();
    t.seed(&sample(7));
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    t.json(
        Method::Get,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "isForSale": true}),
    );
    let result = run(&project, &["plan", "--json"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    announced(&result);
    assert!(!result.err.contains("This project has state"));
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value["summary"]["create"], 0);
    // The older copy in the folder was not used and was not changed.
    assert_eq!(local_state(&project), Some(sample(3)));
}

#[test]
fn state_local_makes_no_data_store_request() {
    let project =
        Project::with("state: local\nauth: key-only\npasses:\n  vip:\n    forSale: true\n");
    put_local_state(&project, &sample(7));
    let t = FakeDataStore::default();
    // Roblox's pass is the only request the script lists.
    t.json(
        Method::Get,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "isForSale": true}),
    );
    let result = run(&project, &["plan", "--json"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.err.matches("state: local (").count(), 1);
    assert!(!result.err.contains("state: data store"));
    assert!(!result.err.contains(OLD_WARNING));
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value["summary"]["create"], 0);
}

#[test]
fn only_local_state_for_the_environment_in_use_stops_a_project() {
    let project = Project::undecided("");
    // Production has state in the folder. Staging does not, so it goes on with its own data store.
    put_local_state(&project, &sample(7));
    let t = FakeDataStore::default();
    let root = ROOT.replace("universes/100/", "universes/200/");
    for suffix in ["state", "lock"] {
        t.json(
            Method::Get,
            &format!("{root}/{suffix}"),
            404,
            json!({"message": "missing"}),
        );
    }
    let result = run(&project, &["plan", "--env", "staging"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .err
            .contains("state: data store `rollout` in universe 200\n"),
        "{}",
        result.err
    );
    assert!(!result.err.contains("This project has state"));
}

#[test]
fn a_local_state_that_cannot_be_read_still_stops_the_project_rather_than_switching_it() {
    let project = Project::undecided("");
    project.write(".rollout/state/production/state.json", "not a state");
    let t = FakeDataStore::default();
    t.expect(Method::Get, "/state");
    let result = run(&project, &["plan"], &t);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(
        result
            .err
            .ends_with(&format!("error: {}", stop_message("production"))),
        "{}",
        result.err
    );
    assert_eq!(
        std::fs::read_to_string(project.0.join(".rollout/state/production/state.json")).unwrap(),
        "not a state"
    );
}

#[test]
fn the_stop_names_the_environment_it_was_made_for() {
    let project = Project::undecided("");
    project.write(
        ".rollout/state/staging/state.json",
        &sample(7).to_json_string(),
    );
    let t = FakeDataStore::default();
    let root = ROOT.replace("universes/100/", "universes/200/");
    t.json(
        Method::Get,
        &format!("{root}/state"),
        404,
        json!({"message": "missing"}),
    );
    let result = run(&project, &["plan", "--env", "staging"], &t);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(
        result
            .err
            .ends_with(&format!("error: {}", stop_message("staging"))),
        "{}",
        result.err
    );
}

/// Every command that needs the key says both ways out when it is missing, for a project that
/// leaves out `state` and for one that asks for the data store by name.
#[test]
fn without_a_key_a_data_store_project_is_told_both_ways_out() {
    for project in [Project::undecided(""), remote_project("")] {
        for args in [
            vec!["plan"],
            vec!["apply", "--yes"],
            vec!["import", "--no-files"],
            vec!["outputs"],
            vec!["state", "show"],
            vec!["state", "unlock"],
            vec!["state", "push"],
            vec!["state", "pull"],
        ] {
            let t = FakeDataStore::default();
            // A cookie is not a substitute for the API key.
            let result = run_with(&project, &args, &t, &|name| {
                (name == "ROBLOSECURITY").then(|| COOKIE.to_owned())
            });
            assert_eq!(result.code, 1, "{args:?}: {}", result.out);
            assert_eq!(
                result.err,
                format!("error: {DATA_STORE_KEY_ERROR}\n"),
                "{args:?}"
            );
            for needle in ["ROLLOUT_API_KEY", WAYS_OUT] {
                assert!(
                    result.err.contains(needle),
                    "{args:?} does not say `{needle}`: {}",
                    result.err
                );
            }
            assert!(t.0.lock().unwrap().requests.is_empty());
        }
        assert!(!project.0.join(".rollout").exists());
    }
}

#[test]
fn when_roblox_refuses_the_key_for_the_data_store_the_error_says_what_to_do() {
    for project in [Project::undecided(""), remote_project("")] {
        for status in [401, 403] {
            // The first request each command makes to the data store is the one refused.
            for (args, suffix) in [
                (vec!["plan"], "/state"),
                (vec!["apply", "--yes"], "/state"),
                (vec!["import", "--no-files"], "/state"),
                (vec!["outputs"], "/state"),
                (vec!["state", "show"], "/state"),
                (vec!["state", "history"], "/state:listRevisions"),
                (vec!["state", "unlock"], "/lock"),
            ] {
                let t = FakeDataStore::default();
                t.json(
                    Method::Get,
                    &format!("{ROOT}{suffix}"),
                    status,
                    json!({"message": "Insufficient scope"}),
                );
                let result = run(&project, &args, &t);
                assert_eq!(result.code, 1, "{args:?}: {}", result.out);
                assert!(
                    result.err.contains(&format!("HTTP {status}")),
                    "{args:?}: {}",
                    result.err
                );
                assert!(
                    result.err.contains(WAYS_OUT),
                    "{args:?} {status} does not say what to do: {}",
                    result.err
                );
                assert_eq!(result.err.matches(WAYS_OUT).count(), 1, "{}", result.err);
            }
        }
    }
}

/// The advice is for a refusal. Another failure keeps its own words.
#[test]
fn other_data_store_failures_do_not_say_to_grant_the_key_or_use_local_state() {
    let project = Project::undecided("");
    for status in [400, 409] {
        let t = FakeDataStore::default();
        t.json(
            Method::Get,
            &format!("{ROOT}/state"),
            status,
            json!({"message": "something else"}),
        );
        let result = run(&project, &["state", "show"], &t);
        assert_eq!(result.code, 1);
        assert!(
            result.err.contains(&format!("HTTP {status}")),
            "{}",
            result.err
        );
        assert!(!result.err.contains("state: local"), "{}", result.err);
        assert!(!result.err.contains("grant"), "{}", result.err);
    }
}

#[test]
fn a_first_import_into_an_empty_folder_makes_a_project_that_says_nothing_of_state() {
    // No rollout.yml yet: the project import makes has no `state` key, so it means the data store,
    // and the state import saves goes there.
    let project = Project::new();
    let t = FakeDataStore::default();
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    script_an_empty_experience(&t);
    t.acquire();
    t.expect(Method::Get, "/state");
    t.expect(Method::Post, "?id=state");
    t.release();
    // The key alone, as the other import tests here have it: what only a cookie reads is skipped.
    let result = run_with(
        &project,
        &["import", "--no-files", "--universe", "100"],
        &t,
        &|name| (name == "ROLLOUT_API_KEY").then(|| KEY.to_owned()),
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    announced(&result);
    assert_eq!(t.state().unwrap().resource("experience").unwrap().id, "100");
    assert!(!project.0.join(".rollout").exists());
    let saved = std::fs::read_to_string(project.0.join("rollout.yml")).unwrap();
    assert!(!saved.contains("state:"), "{saved}");
    let parsed = rollout_engine::Project::from_yaml_str(&saved).unwrap();
    assert_eq!(parsed.state, None);
    assert_eq!(
        parsed.state_backend(),
        rollout_engine::project::StateBackend::DataStore
    );
}

/// A project that says `state: local` is written back saying it, whatever import adds. Left out,
/// the next run would read a project that says nothing, and take it to the data store.
#[test]
fn an_import_that_writes_the_file_again_keeps_the_state_setting_it_found() {
    for setting in ["local", "datastore"] {
        let project = Project::with(&format!("auth: key-only\nstate: {setting}\n"));
        let t = FakeDataStore::default();
        if setting == "datastore" {
            t.expect(Method::Get, "/state");
            t.expect(Method::Get, "/lock");
        }
        script_an_empty_experience(&t);
        if setting == "datastore" {
            t.acquire();
            t.expect(Method::Get, "/state");
            t.expect(Method::Post, "?id=state");
            t.release();
        }
        let result = run(&project, &["import", "--no-files"], &t);
        assert_eq!(result.code, 0, "{setting}: {}\n{}", result.out, result.err);
        let saved = std::fs::read_to_string(project.0.join("rollout.yml")).unwrap();
        assert!(
            saved.contains(&format!("\nstate: {setting}\n")),
            "{setting}: {saved}"
        );
    }
}

/// Doctor and every other command say the same thing to someone whose key cannot use the data
/// store: it is one sentence, kept in one place.
#[test]
fn the_missing_key_error_gives_the_advice_doctor_gives() {
    assert!(DATA_STORE_KEY_ERROR.contains("ROLLOUT_API_KEY"));
    assert!(DATA_STORE_KEY_ERROR.contains(rollout_engine::doctor::STATE_STORE_ADVICE));
    assert!(DATA_STORE_KEY_ERROR.contains(WAYS_OUT));
    assert_eq!(rollout_engine::doctor::STATE_STORE_ADVICE, WAYS_OUT);
}

// ---------------------------------------------------------- the schema line (round 64, L9)

/// What `rollout init` writes first, which import writes first into a `rollout.yml` it makes.
fn init_schema_line() -> &'static str {
    concat!(
        "# yaml-language-server: $schema=https://raw.githubusercontent.com/nightcycle/rollout/v",
        env!("CARGO_PKG_VERSION"),
        "/schema/rollout.schema.json\n"
    )
}

/// An import of a project whose file is these comment lines, then the base project, with nothing on Roblox, and the
/// file it writes.
fn written_by_an_import_over(head: &str) -> String {
    let project = Project::new();
    project.write(
        "rollout.yml",
        &format!(
            "{head}{}auth: key-only\nstate: local\n",
            crate::apply_tests::BASE
        ),
    );
    let t = FakeDataStore::default();
    script_an_empty_experience(&t);
    let result = run(&project, &["import", "--no-files"], &t);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    std::fs::read_to_string(project.0.join("rollout.yml")).unwrap()
}

#[test]
fn an_import_keeps_the_schema_line_of_the_file_it_rewrites_byte_for_byte_as_the_first_line() {
    let line = "# yaml-language-server: $schema=./rollout.schema.json  \n";
    let saved = written_by_an_import_over(&format!("{line}# another comment\n"));
    assert!(saved.starts_with(line), "{saved}");
    // Other comments are still dropped.
    assert!(!saved.contains("another comment"), "{saved}");
    assert_eq!(saved.matches("yaml-language-server").count(), 1, "{saved}");
}

#[test]
fn an_import_keeps_the_schema_line_that_follows_a_byte_order_mark_and_writes_no_mark() {
    let line = "# yaml-language-server: $schema=./rollout.schema.json";
    let saved = written_by_an_import_over(&format!("\u{FEFF}{line}\n# another comment\n"));
    assert!(saved.starts_with(&format!("{line}\n")), "{saved}");
    assert!(!saved.contains('\u{FEFF}'), "{saved}");
    assert!(!saved.contains("another comment"), "{saved}");
    assert_eq!(saved.matches("yaml-language-server").count(), 1, "{saved}");
    // A mark before a first line that is no schema line gives none.
    let saved = written_by_an_import_over("\u{FEFF}# my notes\n");
    assert!(!saved.contains("yaml-language-server"), "{saved}");
    assert!(!saved.contains('\u{FEFF}'), "{saved}");
}

#[test]
fn an_import_ends_the_kept_schema_line_with_a_line_feed_when_the_file_used_crlf() {
    let line = "# yaml-language-server: $schema=./rollout.schema.json";
    for head in [
        format!("{line}\r\n# another comment\r\n"),
        format!("\u{FEFF}{line}\r\n# another comment\r\n"),
        format!("{line}\r\n"),
    ] {
        let saved = written_by_an_import_over(&head);
        assert!(
            saved.starts_with(&format!("{line}\nenvironments:")),
            "{saved:?}"
        );
        assert!(!saved.contains('\r'), "{saved:?}");
        assert!(!saved.starts_with('\u{FEFF}'), "{saved:?}");
    }
    // A file that used LF is as it was.
    let saved = written_by_an_import_over(&format!("{line}\n"));
    assert!(saved.starts_with(&format!("{line}\n")), "{saved:?}");
}

#[test]
fn an_import_adds_no_schema_line_to_a_file_that_has_none() {
    let saved = written_by_an_import_over("# my notes\n");
    assert!(!saved.contains("yaml-language-server"), "{saved}");
    assert!(!saved.contains("my notes"), "{saved}");
}

#[test]
fn an_import_that_makes_the_file_starts_it_with_the_line_init_writes() {
    let project = Project::new();
    let t = FakeDataStore::default();
    t.expect(Method::Get, "/state");
    t.expect(Method::Get, "/lock");
    script_an_empty_experience(&t);
    t.acquire();
    t.expect(Method::Get, "/state");
    t.expect(Method::Post, "?id=state");
    t.release();
    let result = run_with(
        &project,
        &["import", "--no-files", "--universe", "100"],
        &t,
        &|name| (name == "ROLLOUT_API_KEY").then(|| KEY.to_owned()),
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    let saved = std::fs::read_to_string(project.0.join("rollout.yml")).unwrap();
    assert!(saved.starts_with(init_schema_line()), "{saved}");
    assert_eq!(crate::init::SCHEMA_LINE, init_schema_line());
}
