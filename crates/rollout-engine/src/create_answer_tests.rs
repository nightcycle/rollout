//! Round 16, fixes 1 and 2: what apply does with the answer of a create (the thirteenth reading's
//! findings 1 and 2).
//!
//! Fix 1: Roblox cannot create a campaign paused, so a campaign the project says is paused is made
//! running and paused by an update straight after. When the save of the new ID failed, the run
//! stopped before that update, and the entry that holds the address kept every later run from
//! pausing the campaign: it went from review to serving. A run that has the ID and still holds the
//! lock now sends the calls the definition says go out even then (`even-if-unsaved`), and then
//! stops as it did.
//!
//! Fix 2: a create that Roblox answers with an item that another label of the section is bound to
//! (a campaign's key gives back the same campaign within a day) is not bound a second time.
//!
//! Nothing here is run against Roblox: every client is over a `RoutedTransport` with a `FakeClock`,
//! every store is a memory store or a wrapper of one, every request that is not a GET is checked
//! with its exact body, and every response carries every field the test reads.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rbx_web::client::{Client, Credentials, Secret};
use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{
    Clock, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rollout_resources::Definition;
use rollout_state::{LockRecord, MemoryStore, Revision, State, StateStore, StoreError, Versioned};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, apply};
use crate::idempotency::key;
use crate::testing::{COOKIE, KEY, definition, routed_client};

const CAMPAIGNS: &str = "ads-management/v1/campaigns";
const CAMPAIGN: &str = "ads-management/v1/campaigns/555";
const PASSES: &str = "game-passes/v1/universes/100/game-passes";

/// What a run says when its only reason to say anything is a sentence of the definition's.
const CANNOT_WAIT: &str = "what the definition says cannot wait for the save";

fn options<'a>(allow_spending: bool) -> ApplyOptions<'a> {
    ApplyOptions {
        allow_purchases: false,
        allow_spending,
        publish: false,
        written_by: "round-16",
        written_at: "2026-12-02T09:00:00Z",
        lock_owner: "me",
        now: 1000,
        lock_seconds: 600,
    }
}

/// Campaign `id` as Roblox reads it, running.
fn live(id: &str) -> Value {
    json!({
        "id": id,
        "name": "Summer Sale",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-06-01T00:00:00Z", "durationInDays": 14},
        "status": "ACTIVE",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "IMAGE_ONLY"},
        "deliveryStatus": "IN_REVIEW"
    })
}

/// The project's campaign, with `status` when there is one: a start that is still ahead.
fn summer(status: Option<&str>) -> Value {
    let mut campaign = json!({
        "name": "Summer Sale",
        "objective": "plays",
        "paymentType": "creditCard",
        "billingAccountId": "7",
        "budget": {"type": "daily", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-06-01T00:00:00Z", "durationInDays": 14},
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "imageOnly"}
    });
    if let Some(status) = status {
        campaign["status"] = json!(status);
    }
    campaign
}

/// What the create of `summer` sends, but for the key (which `writes` replaces by `(key)`).
fn created_body() -> Value {
    json!({
        "targetUniverseId": "100",
        "name": "Summer Sale",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-06-01T00:00:00Z", "durationInDays": 14},
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "IMAGE_ONLY"},
        "idempotencyKey": "(key)"
    })
}

/// Every request that was not a GET, as `METHOD path` and its exact JSON body. A create's key is
/// checked against the one the engine makes from the request, and shown as `(key)`.
fn writes(transport: &RoutedTransport, address: &str) -> Vec<(String, Value)> {
    transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| {
            let body = match r.body {
                Some(rbx_web::http::Body::Json(body)) => body,
                other => panic!("expected a JSON body, found {other:?}"),
            };
            let name = format!(
                "{} {}",
                r.method,
                r.url.trim_start_matches("https://apis.roblox.com/")
            );
            (name, with_the_key_checked(body, address))
        })
        .collect()
}

fn with_the_key_checked(mut body: Value, address: &str) -> Value {
    let Some(made) = body.get("idempotencyKey").and_then(Value::as_str) else {
        return body;
    };
    let made = made.to_owned();
    body.as_object_mut().unwrap().remove("idempotencyKey");
    assert_eq!(made, key("100", address, &body, "/idempotencyKey"));
    body["idempotencyKey"] = json!("(key)");
    body
}

fn assert_matched(transport: &RoutedTransport) {
    assert!(
        transport.unmatched().is_empty(),
        "requests matched no route: {:?}",
        transport
            .unmatched()
            .iter()
            .map(|r| format!("{} {}", r.method, r.url))
            .collect::<Vec<_>>()
    );
}

/// A memory store that refuses every save after the first `allowed` with `error`.
struct RefusingStore {
    inner: MemoryStore,
    allowed: usize,
    error: StoreError,
    saves: AtomicUsize,
}

impl RefusingStore {
    fn new(allowed: usize, error: StoreError) -> Self {
        Self {
            inner: MemoryStore::new(),
            allowed,
            error,
            saves: AtomicUsize::new(0),
        }
    }
}

impl StateStore for RefusingStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }
    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let nth = self.saves.fetch_add(1, Ordering::SeqCst) + 1;
        if nth > self.allowed {
            return Err(self.error.clone());
        }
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
}

/// A store that refuses to save, as a data store that answered 503 does.
fn saves_that_are_not_known() -> StoreError {
    StoreError::SaveUnknown {
        reason: "PATCH state: HTTP 503: service unavailable".to_owned(),
        another_state_stored: false,
    }
}

/// What a run came to.
struct Ran {
    result: Result<ApplyReport, String>,
    stored: State,
    lock: Option<LockRecord>,
}

impl Ran {
    /// The message of the error the run ended with (what the binary prints after `error: `).
    fn error(&self) -> &str {
        match &self.result {
            Err(message) => message.strip_prefix("state: ").unwrap_or(message),
            Ok(report) => panic!("the run was not stopped by an error: {report:?}"),
        }
    }
}

/// Apply `project` over `store`, which holds no state yet, with `client`.
async fn apply_over<T: Transport, S: StateStore>(
    client: &Client<T, FakeClock>,
    store: &S,
    inner: &MemoryStore,
    definitions: &[Definition],
    project: &Value,
    allow_spending: bool,
) -> Ran {
    let mut state = State::new();
    let result = apply(
        client,
        &ApplyInput {
            definitions,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(allow_spending),
        },
        &mut state,
        &mut None,
        store,
    )
    .await
    .map_err(|error| error.to_string());
    Ran {
        result,
        stored: inner
            .read()
            .await
            .unwrap()
            .map(|v| v.value)
            .unwrap_or_else(State::new),
        lock: inner.read_lock().await.unwrap(),
    }
}

// ------------------------------------------------------------------------ fix 1: the pause

/// The thirteenth review's q3. A campaign the project wants paused is created (it comes back
/// running, in review), and the save of its ID fails with its outcome not known (a 503 from the data
/// store). The run used to stop there, and nothing paused the campaign, then or later: the pending
/// entry holds the address, so the next plan skips it.
#[tokio::test]
async fn a_new_campaign_is_paused_even_when_the_save_of_its_id_could_not_be_made() {
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    transport.route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    // The first save is the one that records the create as started; the second is the new ID's.
    let store = RefusingStore::new(1, saves_that_are_not_known());
    let ran = apply_over(
        &client,
        &store,
        &store.inner,
        &[definition("adCampaign")],
        &json!({"adCampaigns": {"summer": summer(Some("paused"))}}),
        true,
    )
    .await;

    // The create, and then the pause, to the ID that was answered: nothing else.
    assert_eq!(
        writes(&transport, "adCampaigns.summer"),
        [
            (
                "POST ads-management/v1/campaigns".to_owned(),
                created_body()
            ),
            (
                "PATCH ads-management/v1/campaigns/555".to_owned(),
                json!({"status": "PAUSED"})
            ),
        ]
    );
    assert_matched(&transport);
    // The run stops with the error it stopped with, which says that the pause was sent, and for what.
    let error = ran.error();
    assert!(error.starts_with("could not save the state: "), "{error}");
    assert!(error.contains("HTTP 503"), "{error}");
    // The save's outcome is not known, so the ID is said to be one to look for, not to be missing.
    assert!(
        error.contains("Whether the state was saved is not known"),
        "{error}"
    );
    assert!(
        error.contains("adCampaigns.summer is ID 555 (if rollout state show does not list it, rollout state bind adCampaigns.summer 555)"),
        "{error}"
    );
    assert!(
        error.ends_with(&format!(
            ". Before it stopped, apply sent {CANNOT_WAIT} of adCampaigns.summer (ID 555): status paused."
        )),
        "{error}"
    );
    assert!(!error.contains(".."), "{error}");
    // The entry stays, and nothing is bound: the stop is as it was.
    assert!(ran.stored.is_pending("adCampaigns.summer"));
    assert!(ran.stored.resource("adCampaigns.summer").is_none());
    // The lock is let go.
    assert_eq!(ran.lock, None);
}

/// A store that says another run saved, and one that refuses the save outright, are failures to
/// save too: the run holds its lock still, and has the ID.
#[tokio::test]
async fn the_pause_goes_out_whichever_way_the_save_failed() {
    for (label, error) in [
        (
            "someone else saved",
            StoreError::Conflict {
                expected: Some("v1".to_owned()),
                found: Some("v9".to_owned()),
            },
        ),
        (
            "refused",
            StoreError::Io("PATCH state: HTTP 403: Insufficient scope".to_owned()),
        ),
    ] {
        let (client, transport) = routed_client();
        transport.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
        transport.route_json(Method::Patch, CAMPAIGN, 200, json!({}));
        let store = RefusingStore::new(1, error);
        let ran = apply_over(
            &client,
            &store,
            &store.inner,
            &[definition("adCampaign")],
            &json!({"adCampaigns": {"summer": summer(Some("paused"))}}),
            true,
        )
        .await;
        let sent = writes(&transport, "adCampaigns.summer");
        assert_eq!(sent.len(), 2, "{label}: {sent:?}");
        assert_eq!(
            sent[1],
            (
                "PATCH ads-management/v1/campaigns/555".to_owned(),
                json!({"status": "PAUSED"})
            ),
            "{label}"
        );
        let message = ran.error();
        assert!(
            message.ends_with(&format!(
                "Before it stopped, apply sent {CANNOT_WAIT} of adCampaigns.summer (ID 555): status paused."
            )),
            "{label}: {message}"
        );
        assert!(ran.stored.is_pending("adCampaigns.summer"), "{label}");
        assert!(
            ran.stored.resource("adCampaigns.summer").is_none(),
            "{label}"
        );
    }
}

/// Roblox refuses the pause: the message says it was not sent, and why, and the run stops all the
/// same. Nothing else is sent.
#[tokio::test]
async fn a_pause_that_roblox_refuses_is_said_and_the_run_still_stops() {
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    transport.route_json(
        Method::Patch,
        CAMPAIGN,
        400,
        json!({"code": "INVALID_ARGUMENT", "message": "refused"}),
    );
    let store = RefusingStore::new(1, saves_that_are_not_known());
    let ran = apply_over(
        &client,
        &store,
        &store.inner,
        &[definition("adCampaign")],
        &json!({"adCampaigns": {"summer": summer(Some("paused"))}}),
        true,
    )
    .await;
    // The pause was tried once, and the run did not go on.
    assert_eq!(writes(&transport, "adCampaigns.summer").len(), 2);
    let error = ran.error();
    assert!(error.starts_with("could not save the state: "), "{error}");
    assert!(
        error.contains(&format!(
            "Apply could not send {CANNOT_WAIT} of adCampaigns.summer (ID 555): "
        )),
        "{error}"
    );
    assert!(error.contains("HTTP 400"), "{error}");
    assert!(error.contains("refused"), "{error}");
    assert!(!error.contains("Before it stopped, apply sent"), "{error}");
    assert!(ran.stored.is_pending("adCampaigns.summer"));
}

/// The save that is the late renewal is a lost lock, and a lost lock sends nothing. The create takes
/// 350 seconds of the 600 the lease lasts, so the renewal falls due at the save, and it takes 300
/// seconds more: it lands after the lease it renews has ended.
///
/// Round 17 (the fourteenth reading's `x7`): the message says what became of the pause, as the
/// message of a lost lock at the same save does (below), in the same words. This test used to assert
/// that it said nothing of it (`!contains("apply sent")`, `!contains("could not send")`).
#[tokio::test]
async fn a_save_that_meets_a_late_renewal_sends_no_pause() {
    let ran = with_a_slow_create(RenewalGoes::Late).await;
    assert_eq!(
        ran.writes,
        [(
            "POST ads-management/v1/campaigns".to_owned(),
            created_body()
        )]
    );
    // The resource is reported, as any failed one is, with the message of a late renewal.
    let report = ran.ran.result.as_ref().unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    let error = r.error.as_deref().unwrap();
    assert!(
        error.starts_with("the lease ended while the lock was being renewed"),
        "{error}"
    );
    // It says that the pause the project wanted was not sent, and why, in the words a lost lock at
    // the same save uses, and it ends with them.
    assert!(
        error.ends_with(&format!(
            "Run rollout plan. Apply could not send {CANNOT_WAIT} of adCampaigns.summer (ID 555): status paused (the lease ended while the lock was being renewed, so nothing more was sent)."
        )),
        "{error}"
    );
    assert!(
        error.contains("adCampaigns.summer is ID 555 (rollout state bind adCampaigns.summer 555)"),
        "{error}"
    );
    // The pause was not sent, so it is not said to have been.
    assert!(!error.contains("Before it stopped, apply sent"), "{error}");
    // The entry stays and the ID is not bound.
    assert!(ran.ran.stored.is_pending("adCampaigns.summer"));
    assert!(ran.ran.stored.resource("adCampaigns.summer").is_none());
    // The run released the record it had renewed: it is its own.
    assert_eq!(ran.ran.lock, None);
}

/// A campaign the project wants running has no call that cannot wait for the save: a late renewal at
/// the save of its ID says what it said, and nothing of a pause.
#[tokio::test]
async fn a_late_renewal_at_the_save_of_a_campaign_to_be_running_says_nothing_of_a_pause() {
    let routes = RoutedTransport::new();
    routes.set_request_limit(Duration::from_secs(60));
    routes.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    let clock = FakeClock::new();
    clock.set_wall(1000);
    let transport = SlowCreate {
        inner: routes.clone(),
        clock: clock.clone(),
        slow: Arc::new(Mutex::new(VecDeque::from([350]))),
    };
    let client = Client::new(
        Arc::new(rbx_web::spec::Spec::embedded().unwrap()),
        Sender::new(transport, clock.clone(), RetryPolicy::default()),
        Credentials {
            api_key: Some(Secret::new(KEY)),
            cookie: Some(Secret::new(COOKIE)),
            ..rollout_web::no_credentials()
        },
    );
    let store = WrongRenewal {
        inner: MemoryStore::new(),
        clock: clock.clone(),
        goes: RenewalGoes::Late,
        armed: AtomicBool::new(true),
    };
    let ran = apply_over(
        &client,
        &store,
        &store.inner,
        &[definition("adCampaign")],
        &json!({"adCampaigns": {"summer": summer(Some("active"))}}),
        true,
    )
    .await;
    assert_eq!(
        writes(&routes, "adCampaigns.summer"),
        [(
            "POST ads-management/v1/campaigns".to_owned(),
            created_body()
        )]
    );
    assert_matched(&routes);
    let r = &ran.result.as_ref().unwrap().resources[0];
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    let error = r.error.as_deref().unwrap();
    assert!(
        error.starts_with("the lease ended while the lock was being renewed"),
        "{error}"
    );
    assert!(error.ends_with("Run rollout plan."), "{error}");
    assert!(!error.contains(CANNOT_WAIT), "{error}");
    assert!(!error.contains("paus"), "{error}");
}

/// The renewal answers that the lock is not this run's: the lock is lost, the save is not made, and
/// the pause is not sent. The message says so.
#[tokio::test]
async fn a_lost_lock_sends_no_pause_and_the_message_says_why() {
    let ran = with_a_slow_create(RenewalGoes::Lost).await;
    assert_eq!(
        ran.writes,
        [(
            "POST ads-management/v1/campaigns".to_owned(),
            created_body()
        )]
    );
    let error = ran.ran.error();
    assert!(error.starts_with("the state lock was lost"), "{error}");
    assert!(
        error.contains("adCampaigns.summer is ID 555 (rollout state bind adCampaigns.summer 555)"),
        "{error}"
    );
    assert!(
        error.ends_with(&format!(
            "Apply could not send {CANNOT_WAIT} of adCampaigns.summer (ID 555): the state lock was lost, so another run may be writing; apply stopped before its next write."
        )),
        "{error}"
    );
    assert!(ran.ran.stored.is_pending("adCampaigns.summer"));
    assert!(ran.ran.stored.resource("adCampaigns.summer").is_none());
}

/// Round 17: the renewal that falls due at the save fails with an error, and nobody can say whether
/// it was made. The lock is not said to be lost, and no pause is sent all the same (the run cannot
/// tell that the lock is its own): the message says that the pause was not sent, and why, and the
/// run releases the record, which is its own or not.
#[tokio::test]
async fn a_renewal_that_cannot_be_confirmed_at_the_save_of_a_new_id_sends_no_pause_and_says_so() {
    let ran = with_a_slow_create(RenewalGoes::Unconfirmed).await;
    assert_eq!(
        ran.writes,
        [(
            "POST ads-management/v1/campaigns".to_owned(),
            created_body()
        )]
    );
    let error = ran.ran.error();
    assert!(
        error.starts_with(
            "the state lock could not be renewed, and whether the renewal was made is not known, so apply stopped before its next write. These items were created in this run and are not in the saved state: "
        ),
        "{error}"
    );
    assert!(
        error.contains("adCampaigns.summer is ID 555 (rollout state bind adCampaigns.summer 555)"),
        "{error}"
    );
    assert!(
        error.ends_with(&format!(
            "Apply could not send {CANNOT_WAIT} of adCampaigns.summer (ID 555): the state lock could not be renewed, and whether the renewal was made is not known, so apply stopped before its next write."
        )),
        "{error}"
    );
    assert!(!error.contains("another run may be writing"), "{error}");
    assert!(ran.ran.stored.is_pending("adCampaigns.summer"));
    assert!(ran.ran.stored.resource("adCampaigns.summer").is_none());
    assert_eq!(ran.ran.lock, None);
}

/// A patch file that names `paused` in a campaign's `money` makes the pause a call that commits
/// money, and the definition loads and means it (the contract check says the call is not one to
/// mark). Such a call is not sent when the save failed, whatever the flag: it waits for the save.
#[tokio::test]
async fn a_pause_that_a_patch_made_commit_money_waits_for_the_save_whatever_the_flag() {
    let patch = json!({"properties": {"status": {"money": ["active", "paused"]}}});
    let patched = rollout_resources::builtin_with_patches(&[("adCampaign", &patch)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "adCampaign")
        .unwrap();
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    transport.route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let store = RefusingStore::new(1, saves_that_are_not_known());
    let ran = apply_over(
        &client,
        &store,
        &store.inner,
        &[patched],
        &json!({"adCampaigns": {"summer": summer(Some("paused"))}}),
        true,
    )
    .await;
    assert_eq!(
        writes(&transport, "adCampaigns.summer"),
        [(
            "POST ads-management/v1/campaigns".to_owned(),
            created_body()
        )]
    );
    let error = ran.error();
    assert!(
        error.ends_with(&format!(
            "Apply did not send {CANNOT_WAIT} of adCampaigns.summer (ID 555): status paused (this spends money, so it waits for the save)."
        )),
        "{error}"
    );
}

/// A kind with no such call is as it was: the error says what it said, and nothing else is sent.
#[tokio::test]
async fn a_kind_with_no_call_of_the_kind_fails_as_it_did() {
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, PASSES, 200, json!({"gamePassId": 11}));
    let store = RefusingStore::new(1, saves_that_are_not_known());
    let ran = apply_over(
        &client,
        &store,
        &store.inner,
        &[definition("pass")],
        &json!({"passes": {"vip": {"name": "VIP"}}}),
        false,
    )
    .await;
    let error = ran.error();
    assert!(error.starts_with("could not save the state: "), "{error}");
    assert!(
        error.contains("passes.vip is ID 11 (if rollout state show does not list it, rollout state bind passes.vip 11)"),
        "{error}"
    );
    assert!(!error.contains(".."), "{error}");
    assert!(!error.contains(CANNOT_WAIT), "{error}");
    assert!(!error.contains("Before it stopped"), "{error}");
    // Only the create was sent.
    let sent: Vec<(Method, String)> = transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| (r.method, r.url))
        .collect();
    assert_eq!(
        sent,
        [(Method::Post, format!("https://apis.roblox.com/{PASSES}"))]
    );
}

/// A campaign the project wants running has no such call: the resume is not marked, so it is not
/// sent when the save fails, and the error is as it was.
#[tokio::test]
async fn a_new_campaign_that_is_to_be_running_has_nothing_to_send_and_fails_as_it_did() {
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    transport.route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let store = RefusingStore::new(1, saves_that_are_not_known());
    let ran = apply_over(
        &client,
        &store,
        &store.inner,
        &[definition("adCampaign")],
        &json!({"adCampaigns": {"summer": summer(Some("active"))}}),
        true,
    )
    .await;
    assert_eq!(
        writes(&transport, "adCampaigns.summer"),
        [(
            "POST ads-management/v1/campaigns".to_owned(),
            created_body()
        )]
    );
    let error = ran.error();
    assert!(!error.contains(CANNOT_WAIT), "{error}");
    assert!(ran.stored.is_pending("adCampaigns.summer"));
}

/// A campaign with no status in the project has nothing to pause: the same.
#[tokio::test]
async fn a_new_campaign_with_no_status_in_the_project_has_nothing_to_send_either() {
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    let store = RefusingStore::new(1, saves_that_are_not_known());
    let ran = apply_over(
        &client,
        &store,
        &store.inner,
        &[definition("adCampaign")],
        &json!({"adCampaigns": {"summer": summer(None)}}),
        true,
    )
    .await;
    assert_eq!(writes(&transport, "adCampaigns.summer").len(), 1);
    assert!(!ran.error().contains(CANNOT_WAIT), "{}", ran.error());
}

// ------------------------------------------------- a create that takes long, and a renewal that goes wrong

/// What the renewal of the lock that falls due at the save does.
#[derive(Clone, Copy)]
enum RenewalGoes {
    /// It lands 300 seconds later, on both clocks: after the lease it renews has ended.
    Late,
    /// It finds the lock is not this run's.
    Lost,
    /// It fails with an error, and nobody can say whether it was made (round 17).
    Unconfirmed,
}

/// A memory store whose first renewal by `me` goes wrong as `goes` says.
struct WrongRenewal {
    inner: MemoryStore,
    clock: FakeClock,
    goes: RenewalGoes,
    armed: AtomicBool,
}

impl StateStore for WrongRenewal {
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
            match self.goes {
                RenewalGoes::Lost => return Ok(false),
                RenewalGoes::Unconfirmed => {
                    return Err(StoreError::Io(
                        "PATCH lock: HTTP 503: service unavailable".to_owned(),
                    ));
                }
                RenewalGoes::Late => {
                    self.clock.advance(Duration::from_secs(300));
                    let wall = self.clock.wall_secs().unwrap();
                    self.clock.set_wall(wall + 300);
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

/// Routes whose first write takes 350 seconds on both clocks once it has been answered: the lease
/// is 600, so less than half of it is left at the save of the new ID.
#[derive(Clone)]
struct SlowCreate {
    inner: RoutedTransport,
    clock: FakeClock,
    slow: Arc<Mutex<VecDeque<u64>>>,
}

impl Transport for SlowCreate {
    fn request_limit(&self) -> Duration {
        self.inner.request_limit()
    }

    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let response = self.inner.send(request).await;
        if request.method != Method::Get {
            let seconds = self.slow.lock().unwrap().pop_front().unwrap_or(0);
            self.clock.advance(Duration::from_secs(seconds));
            let wall = self.clock.wall_secs().unwrap();
            self.clock.set_wall(wall + seconds);
        }
        response
    }
}

struct Slow {
    ran: Ran,
    writes: Vec<(String, Value)>,
}

/// A paused campaign is created, in 350 seconds, and the renewal that falls due at the save of its
/// ID goes wrong as `goes` says. The pause would answer 200 if it were sent.
async fn with_a_slow_create(goes: RenewalGoes) -> Slow {
    let routes = RoutedTransport::new();
    routes.set_request_limit(Duration::from_secs(60));
    routes.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    routes.route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let clock = FakeClock::new();
    clock.set_wall(1000);
    let transport = SlowCreate {
        inner: routes.clone(),
        clock: clock.clone(),
        slow: Arc::new(Mutex::new(VecDeque::from([350]))),
    };
    let client = Client::new(
        Arc::new(rbx_web::spec::Spec::embedded().unwrap()),
        Sender::new(transport, clock.clone(), RetryPolicy::default()),
        Credentials {
            api_key: Some(Secret::new(KEY)),
            cookie: Some(Secret::new(COOKIE)),
            ..rollout_web::no_credentials()
        },
    );
    let store = WrongRenewal {
        inner: MemoryStore::new(),
        clock: clock.clone(),
        goes,
        armed: AtomicBool::new(true),
    };
    let ran = apply_over(
        &client,
        &store,
        &store.inner,
        &[definition("adCampaign")],
        &json!({"adCampaigns": {"summer": summer(Some("paused"))}}),
        true,
    )
    .await;
    assert_matched(&routes);
    Slow {
        ran,
        writes: writes(&routes, "adCampaigns.summer"),
    }
}

// ----------------------------------------------- fix 2: an ID that another label of the section holds

fn campaign_state(bound: &[(&str, &str)]) -> State {
    let mut state = State::new();
    for (address, id) in bound {
        state.bind(address, id);
    }
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    state
}

/// The thirteenth review's q6. `summerSale` is the campaign 555, and the project has `summer` too:
/// a person had followed the advice for a waiting `summer` and cleared its record, so the next apply
/// creates it again. Roblox answers the create with the same campaign (the key gives it back within
/// a day). Apply bound `summer` to 555 beside `summerSale`, two labels for one campaign, which
/// `state bind` refuses and which makes taking either out of the project cancel the other's.
#[tokio::test]
async fn a_create_answered_with_an_id_another_label_holds_binds_nothing_and_says_so() {
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, CAMPAIGNS, 200, live("555"));
    transport.route_json(Method::Get, CAMPAIGN, 200, live("555"));
    transport.route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let store = MemoryStore::new();
    let seeded = campaign_state(&[("adCampaigns.summerSale", "555")]);
    let version = store.write(&seeded, None).await.unwrap();
    let mut state = seeded;
    let mut version = Some(version);
    let project = json!({"adCampaigns": {
        "summer": summer(Some("active")),
        "summerSale": summer(Some("active"))
    }});
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &[definition("adCampaign")],
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(true),
        },
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();

    // The create was sent, and nothing after it: no resume, and no second label bound to 555.
    assert_eq!(
        writes(&transport, "adCampaigns.summer"),
        [(
            "POST ads-management/v1/campaigns".to_owned(),
            created_body()
        )]
    );
    let summer_result = report
        .resources
        .iter()
        .find(|r| r.address == "adCampaigns.summer")
        .unwrap();
    assert_eq!(summer_result.outcome, Outcome::Failed, "{summer_result:?}");
    assert_eq!(summer_result.id, None);
    let error = summer_result.error.as_deref().unwrap();
    assert!(
        error.starts_with(
            "Roblox answered the create of adCampaigns.summer with the ID 555, which adCampaigns.summerSale is bound to already"
        ),
        "{error}"
    );
    assert!(
        error.contains("the item is already managed under adCampaigns.summerSale"),
        "{error}"
    );
    assert!(
        error.contains("so nothing was bound to adCampaigns.summer"),
        "{error}"
    );
    assert!(
        error.contains("clear the record with rollout state unbind adCampaigns.summer"),
        "{error}"
    );
    assert!(!report.succeeded());
    // What is stored: the one binding, and the create that was started, still waiting.
    let stored = store.read().await.unwrap().unwrap().value;
    assert_eq!(stored.resource("adCampaigns.summerSale").unwrap().id, "555");
    assert!(stored.resource("adCampaigns.summer").is_none());
    assert!(
        stored.is_pending("adCampaigns.summer"),
        "{:?}",
        stored.pending
    );
    assert!(state.resource("adCampaigns.summer").is_none());
    assert_eq!(store.read_lock().await.unwrap(), None);
    // The other campaign was left as it was.
    let sale = report
        .resources
        .iter()
        .find(|r| r.address == "adCampaigns.summerSale")
        .unwrap();
    assert_eq!(sale.outcome, Outcome::Unchanged, "{sale:?}");
}

/// Round 17 (the fourteenth reading's small inconsistency). The second option of the message cleared
/// the record (`state unbind`) while the label was still in `rollout.yml`, the order that
/// `rollout state bind`'s advice warns against: an apply between the two commands creates the label
/// again, and Roblox answers with the same item or makes another. It gives that advice's order: take
/// the label out of `rollout.yml` first.
#[tokio::test]
async fn the_second_option_of_the_message_takes_the_label_out_of_the_file_before_the_record_is_cleared()
 {
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, CAMPAIGNS, 200, live("555"));
    let store = MemoryStore::new();
    let seeded = campaign_state(&[("adCampaigns.summerSale", "555")]);
    let version = store.write(&seeded, None).await.unwrap();
    let mut state = seeded;
    let mut version = Some(version);
    let project = json!({"adCampaigns": {
        "summer": summer(Some("active")),
        "summerSale": summer(Some("active"))
    }});
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &[definition("adCampaign")],
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(true),
        },
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    // Only the create was sent.
    assert_eq!(
        writes(&transport, "adCampaigns.summer"),
        [(
            "POST ads-management/v1/campaigns".to_owned(),
            created_body()
        )]
    );
    let error = report
        .resources
        .iter()
        .find(|r| r.address == "adCampaigns.summer")
        .and_then(|r| r.error.as_deref())
        .unwrap();
    assert_eq!(
        error,
        "Roblox answered the create of adCampaigns.summer with the ID 555, which adCampaigns.summerSale is bound to already: the item is already managed under adCampaigns.summerSale, so nothing was bound to adCampaigns.summer. The create stays recorded as started, so that nothing makes adCampaigns.summer again until it is settled: if adCampaigns.summer is a copy of adCampaigns.summerSale, take it out of rollout.yml and clear the record with rollout state unbind adCampaigns.summer; if it is the label the item should have, take adCampaigns.summer out of rollout.yml first, clear the record with rollout state unbind adCampaigns.summer, run rollout state mv adCampaigns.summerSale adCampaigns.summer, and rename adCampaigns.summerSale to adCampaigns.summer in rollout.yml."
    );
}

/// An ID that only an address of another section is bound to is not in the way: a pass and a
/// campaign with the same number are two different items.
#[tokio::test]
async fn an_id_bound_in_another_section_is_not_in_the_way() {
    let (client, transport) = routed_client();
    transport.route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    transport.route_json(Method::Get, CAMPAIGN, 200, live("555"));
    transport.route_json(
        Method::Get,
        "game-passes/555/creator",
        200,
        json!({"name": "VIP"}),
    );
    let store = MemoryStore::new();
    let seeded = campaign_state(&[("passes.vip", "555")]);
    let version = store.write(&seeded, None).await.unwrap();
    let mut state = seeded;
    let mut version = Some(version);
    let project = json!({
        "passes": {"vip": {"name": "VIP"}},
        "adCampaigns": {"summer": summer(None)}
    });
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &[definition("pass"), definition("adCampaign")],
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(true),
        },
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    let summer_result = report
        .resources
        .iter()
        .find(|r| r.address == "adCampaigns.summer")
        .unwrap();
    assert_eq!(summer_result.outcome, Outcome::Created, "{summer_result:?}");
    let stored = store.read().await.unwrap().unwrap().value;
    assert_eq!(stored.resource("adCampaigns.summer").unwrap().id, "555");
    assert_eq!(stored.resource("passes.vip").unwrap().id, "555");
    assert!(stored.pending.is_empty(), "{:?}", stored.pending);
    assert_eq!(
        writes(&transport, "adCampaigns.summer"),
        [(
            "POST ads-management/v1/campaigns".to_owned(),
            created_body()
        )]
    );
}
