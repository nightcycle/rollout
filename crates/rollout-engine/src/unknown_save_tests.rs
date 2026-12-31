//! Round 16, fix 4: after a save of state whose outcome is not known, apply stops (the thirteenth
//! reading's finding 4, its `q5`).
//!
//! The save before the first write is a conditional PATCH. Roblox may carry it out and answer 503;
//! the sender sends it again, and the retry meets the version the first attempt made. Round 15 found
//! that save made. When the retries are refused another way (the rate limit, until they are spent),
//! nobody can say, and the store says so (`StoreError::SaveUnknown`). Apply went on all the same:
//! the next resource's write was preceded by a save again, which met the version this run's own
//! first attempt had made and was refused on its first try, and apply said that someone else had
//! saved the state, which was false.
//!
//! The state is saved through the real data store backend, its client and its sender, over a scripted
//! data store: nothing opens a connection, and the clock is a fake one.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use rbx_web::client::{Client, Credentials, Secret};
use rbx_web::http::testing::FakeClock;
use rbx_web::http::{
    Body, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rbx_web::spec::Spec;
use rollout_state::{DataStoreBackend, DataStoreNames, State, StateStore};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, apply};
use crate::testing::{definition, routed_client};

const CAMPAIGNS: &str = "ads-management/v1/campaigns";

fn spec() -> Arc<Spec> {
    static SPEC: OnceLock<Arc<Spec>> = OnceLock::new();
    Arc::clone(SPEC.get_or_init(|| Arc::new(Spec::embedded().unwrap())))
}

/// What one PATCH of the state entry does, in the order they come; past the script, a plain
/// conditional write.
#[derive(Clone, Debug)]
enum Attempt {
    /// The write is carried out and the answer is this failure.
    CarriedOut(u16),
    /// The write is not carried out, and the answer is this status.
    Answered(u16),
    /// Another writer saves just before this attempt, so the version it carries is stale.
    Overtaken,
}

#[derive(Default)]
struct Entries {
    /// Entry name to its version and value.
    values: BTreeMap<String, (u64, Value)>,
    script: VecDeque<Attempt>,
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
                let attempt = if id == "state" {
                    store.script.pop_front()
                } else {
                    None
                };
                if matches!(attempt, Some(Attempt::Overtaken))
                    && let Some(entry) = store.values.get_mut(&id)
                {
                    entry.0 += 1;
                }
                let current = store.values.get(&id).map(|(v, _)| format!("{id}-{v}"));
                let stale = current.as_deref() != body["etag"].as_str();
                match attempt {
                    Some(Attempt::Answered(status)) => {
                        store
                            .log
                            .push(format!("PATCH {id}: not carried out, {status}"));
                        return Ok(reply(status, json!({"message": "no"})));
                    }
                    Some(Attempt::CarriedOut(status)) if !stale => {
                        let Some(entry) = store.values.get_mut(&id) else {
                            return Ok(reply(404, json!({"message": "not found"})));
                        };
                        entry.0 += 1;
                        entry.1 = body["value"].clone();
                        store
                            .log
                            .push(format!("PATCH {id}: carried out, answered {status}"));
                        return Ok(reply(status, json!({"message": "failed after it wrote"})));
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

fn backend(store: &DataStore) -> DataStoreBackend<DataStore, FakeClock> {
    let sender = Sender::new(store.clone(), FakeClock::new(), RetryPolicy::default());
    let client = Arc::new(Client::new(
        spec(),
        sender,
        Credentials {
            api_key: Some(Secret::new("sk-rollout-fake-round-16")),
            cookie: None,
            ..rollout_web::no_credentials()
        },
    ));
    DataStoreBackend::new(client, "100", DataStoreNames::default())
}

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

/// What a run came to.
struct Ran {
    result: Result<ApplyReport, String>,
    /// The requests to Roblox that were not GETs.
    roblox_writes: Vec<String>,
    /// What the data store was asked, in order.
    log: Vec<String>,
    /// The serial of the state the data store holds.
    serial: Option<u64>,
    /// What the data store holds for the lock.
    lock: Option<Value>,
}

impl Ran {
    fn report(&self) -> &ApplyReport {
        match &self.result {
            Ok(report) => report,
            Err(error) => panic!("the run ended in an error: {error}"),
        }
    }

    fn state_saves(&self) -> usize {
        self.log
            .iter()
            .filter(|line| line.starts_with("PATCH state"))
            .count()
    }
}

/// Apply two renamed campaigns, each a PATCH that commits no money, from a state that holds both,
/// with the saves of the state answered as `script` says.
async fn run(script: Vec<Attempt>) -> Ran {
    let definitions = [definition("adCampaign")];
    let project = json!({"adCampaigns": {
        "a": {"name": "A2"},
        "b": {"name": "B2"}
    }});
    let (client, transport) = routed_client();
    transport.route_json_times(
        Method::Get,
        &format!("{CAMPAIGNS}/555"),
        200,
        live("555", "A1"),
        1,
    );
    transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}/555"),
        200,
        live("555", "A2"),
    );
    transport.route_json_times(
        Method::Get,
        &format!("{CAMPAIGNS}/556"),
        200,
        live("556", "B1"),
        1,
    );
    transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}/556"),
        200,
        live("556", "B2"),
    );
    transport.route_json(Method::Patch, CAMPAIGNS, 200, json!({}));
    let store = DataStore::default();
    let state_store = backend(&store);
    let mut seeded = State::new();
    seeded.bind("adCampaigns.a", "555");
    seeded.bind("adCampaigns.b", "556");
    seeded.stamp("an earlier run", "2026-12-01T08:00:00Z");
    let mut version = Some(state_store.write(&seeded, None).await.unwrap());
    store.0.lock().unwrap().script.extend(script);
    store.0.lock().unwrap().log.clear();
    let mut state = seeded.clone();
    let result = apply(
        &client,
        &ApplyInput {
            definitions: &definitions,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "round-16",
                written_at: "2026-12-02T09:00:00Z",
                lock_owner: "me",
                now: 1000,
                lock_seconds: 600,
            },
        },
        &mut state,
        &mut version,
        &state_store,
    )
    .await
    .map_err(|error| error.to_string());
    let roblox_writes = transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| format!("{} {}", r.method, r.url))
        .collect();
    let entries = store.0.lock().unwrap();
    Ran {
        result,
        roblox_writes,
        log: entries.log.clone(),
        serial: entries
            .values
            .get("state")
            .and_then(|(_, v)| v["serial"].as_u64()),
        lock: entries.values.get("lock").map(|(_, v)| v.clone()),
    }
}

fn error_of<'a>(ran: &'a Ran, address: &str) -> &'a str {
    ran.report()
        .resources
        .iter()
        .find(|r| r.address == address)
        .and_then(|r| r.error.as_deref())
        .unwrap_or_else(|| panic!("{address} did not fail: {:?}", ran.report()))
}

/// The thirteenth review's q5. The first save is carried out and answered 503, and the retries meet
/// the rate limit until they are spent: its outcome is not known.
#[tokio::test]
async fn after_a_save_whose_outcome_is_not_known_apply_sends_nothing_and_saves_nothing_more() {
    let ran = run(vec![
        Attempt::CarriedOut(503),
        Attempt::Answered(429),
        Attempt::Answered(429),
        Attempt::Answered(429),
    ])
    .await;
    // Nothing was sent to Roblox: the first campaign's write waited for the save, and the second's
    // was not begun.
    assert_eq!(ran.roblox_writes, Vec::<String>::new());
    // One save, as the sender sends it (four attempts), and no second one for the next resource.
    assert_eq!(ran.state_saves(), 4, "{:#?}", ran.log);
    // The first resource fails with what the save says and what to check.
    let first = error_of(&ran, "adCampaigns.a");
    assert!(first.contains("could not save the state: "), "{first}");
    assert!(first.contains("HTTP 429"), "{first}");
    assert!(
        first.contains("Whether the state was saved is not known"),
        "{first}"
    );
    assert!(first.contains("rollout state show"), "{first}");
    assert!(first.contains("serial 2 or later"), "{first}");
    assert!(!first.contains("someone else saved it"), "{first}");
    // The next one is not begun: it is stopped, with a reason that says why, and is not told that
    // someone else saved the state either.
    let second = error_of(&ran, "adCampaigns.b");
    assert!(
        second.contains("an earlier save of the state may or may not have been made"),
        "{second}"
    );
    assert!(second.contains("rollout state show"), "{second}");
    assert!(!second.contains("someone else saved it"), "{second}");
    assert!(!ran.report().succeeded());
    // The run still holds its lock, so it lets it go.
    assert_eq!(
        ran.lock
            .as_ref()
            .and_then(|lock| lock["released"].as_bool()),
        Some(true),
        "{:?}",
        ran.lock
    );
}

/// The state that was saved is the first attempt's: the serial moved, and nothing else did.
#[tokio::test]
async fn the_state_is_as_the_first_attempt_left_it_and_nothing_wrote_over_it() {
    let ran = run(vec![
        Attempt::CarriedOut(503),
        Attempt::Answered(429),
        Attempt::Answered(429),
        Attempt::Answered(429),
    ])
    .await;
    assert_eq!(ran.serial, Some(2));
}

/// A save that is found made is still a save that was made, and the run goes on (round 15).
#[tokio::test]
async fn a_save_that_is_found_made_does_not_stop_the_run() {
    let ran = run(vec![Attempt::CarriedOut(503)]).await;
    let report = ran.report();
    assert!(
        report
            .resources
            .iter()
            .all(|r| r.outcome == Outcome::Updated),
        "{report:?}"
    );
    assert_eq!(ran.roblox_writes.len(), 2, "{:?}", ran.roblox_writes);
    assert!(report.succeeded());
}

/// A save refused for good (another run saved) is as it was: each resource's save meets the version
/// that run made, and each says that someone else saved the state, which is true. This is not a save
/// of unknown outcome, and nothing stops the run beyond the failures.
#[tokio::test]
async fn a_save_that_was_refused_outright_is_still_someone_elses() {
    let ran = run(vec![Attempt::Overtaken]).await;
    for address in ["adCampaigns.a", "adCampaigns.b"] {
        let error = error_of(&ran, address);
        assert!(
            error.contains("the state changed while apply was running; someone else saved it"),
            "{address}: {error}"
        );
        assert!(!error.contains("is not known"), "{address}: {error}");
    }
    assert_eq!(ran.roblox_writes, Vec::<String>::new());
    assert!(!ran.report().succeeded());
}
