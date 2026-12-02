//! Tests for the built-in kinds that manage ad campaigns (`adCampaign`) and the image assets
//! registered for them (`adCreative`), through the engine: the guard on spending, the key that
//! makes a create sent twice one campaign, a budget cut that Roblox applies at midnight, a list of
//! creatives that can only grow, what can be set only when a campaign is created, and what
//! removing one does.
//!
//! Nothing here is run against Roblox: every client is over a `RoutedTransport` with a
//! `FakeClock`, every store is a memory store, and every response carries every field the kind
//! reads. Every test that applies checks that each request that is not a GET is one it expected,
//! with its exact body.

use std::path::Path;

use rollout_http::testing::RoutedTransport;
use rollout_http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::idempotency::key;
use crate::plan::{Action, Plan, PlanInput, ResourcePlan};
use crate::testing::{RoutedClient, definition, routed_client};

const CAMPAIGNS: &str = "ads-management/v1/campaigns";
const CREATIVES: &str = "ads-management/v1/creatives";
const SPENDING: &str = "this spends money; pass --allow-spending";
const WHEN: &str = "2026-12-02T08:00:00Z";

fn campaign_kind() -> Definition {
    definition("adCampaign")
}

fn creative_kind() -> Definition {
    definition("adCreative")
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
}

impl Env {
    fn new() -> Self {
        let (client, transport) = routed_client();
        Self { client, transport }
    }

    /// Campaign 555 as Roblox reads it now, and as it reads after a write.
    fn campaign_reads(&self, before: Value, after: Value) {
        self.transport
            .route_json_times(Method::Get, &format!("{CAMPAIGNS}/555"), 200, before, 1);
        self.transport
            .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, after);
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    fn assert_matched(&self) {
        assert!(
            self.transport.unmatched().is_empty(),
            "requests matched no route: {:?}",
            self.transport
                .unmatched()
                .iter()
                .map(|r| format!("{} {}", r.method, r.url))
                .collect::<Vec<_>>()
        );
    }

    /// The writes were exactly these, in order, with exactly these bodies.
    fn assert_writes(&self, expected: &[(Method, &str, Value)]) {
        let writes = self.writes();
        assert_eq!(
            writes
                .iter()
                .map(|r| format!("{} {}", r.method, r.url))
                .collect::<Vec<_>>(),
            expected
                .iter()
                .map(|(method, path, _)| format!("{method} https://apis.roblox.com/{path}"))
                .collect::<Vec<_>>()
        );
        for (request, (_, path, body)) in writes.iter().zip(expected) {
            match request.body.as_ref() {
                Some(Body::Json(found)) => assert_eq!(found, body, "{path}"),
                other => panic!("{path}: expected a JSON body, found {other:?}"),
            }
        }
        self.assert_matched();
    }
}

/// Campaign 555 as Roblox reads it, with every field the kind reads.
fn live() -> Value {
    json!({
        "id": "555",
        "name": "Summer Sale",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
        "status": "ACTIVE",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "IMAGE_ONLY"},
        "deliveryStatus": "SERVING"
    })
}

/// What the project says of campaign 555: the live values, as the project writes them.
fn summer() -> Value {
    json!({
        "name": "Summer Sale",
        "objective": "plays",
        "paymentType": "creditCard",
        "billingAccountId": "7",
        "budget": {"type": "daily", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
        "status": "active",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "imageOnly"}
    })
}

fn with(mut base: Value, path: &[&str], value: Value) -> Value {
    let mut at = &mut base;
    for segment in &path[..path.len() - 1] {
        at = &mut at[*segment];
    }
    at[path[path.len() - 1]] = value;
    base
}

fn project(campaign: Value) -> Value {
    json!({"adCampaigns": {"summer": campaign}})
}

fn bound() -> State {
    let mut state = State::new();
    state.bind("adCampaigns.summer", "555");
    state
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

fn options<'a>(allow_spending: bool) -> ApplyOptions<'a> {
    ApplyOptions {
        allow_purchases: false,
        allow_spending,
        publish: false,
        written_by: "test",
        written_at: "2026-12-01T00:00:00Z",
        lock_owner: "me",
        now: 1_000,
        lock_seconds: 600,
    }
}

async fn run_plan(env: &Env, definitions: &[Definition], project: Value, state: &State) -> Plan {
    let sections = sections(project);
    crate::testing::plan(
        &env.client,
        &PlanInput {
            definitions,
            sections: &sections,
            state,
            universe: "100",
            project_dir: Path::new("unused"),
        },
    )
    .await
    .unwrap()
}

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply(
    env: &Env,
    definitions: &[Definition],
    project: Value,
    state: State,
    allow_spending: bool,
) -> Applied {
    let sections = sections(project);
    let input = ApplyInput {
        definitions,
        sections: &sections,
        universe: "100",
        project_dir: Path::new("unused"),
        options: options(allow_spending),
    };
    let mut state = state;
    let mut version = None;
    let report = apply(
        &env.client,
        &input,
        &mut state,
        &mut version,
        &MemoryStore::new(),
    )
    .await
    .unwrap();
    Applied { report, state }
}

fn result<'a>(applied: &'a Applied, address: &str) -> &'a ResourceResult {
    applied
        .report
        .resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

fn resource<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

/// The POST a create of the campaign made, without the key in it, and the key.
fn split_key(body: &Value) -> (Value, String) {
    let mut without = body.clone();
    let key = without
        .as_object_mut()
        .unwrap()
        .remove("idempotencyKey")
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    (without, key)
}

/// What a create of `summer()` sends, but for the key.
fn created_body() -> Value {
    json!({
        "targetUniverseId": "100",
        "name": "Summer Sale",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "IMAGE_ONLY"}
    })
}

/// A new campaign made from `campaign`, applied with the flag: the body of the one POST.
async fn created(campaign: Value) -> Value {
    let env = Env::new();
    env.transport
        .route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    // `status` can only be written by an update, after the create: the read shows it as it is.
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(campaign),
        State::new(),
        true,
    )
    .await;
    assert_eq!(
        result(&applied, "adCampaigns.summer").outcome,
        Outcome::Created
    );
    let posts: Vec<HttpRequest> = env
        .writes()
        .into_iter()
        .filter(|r| r.method == Method::Post)
        .collect();
    assert_eq!(posts.len(), 1);
    match posts[0].body.as_ref() {
        Some(Body::Json(body)) => body.clone(),
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

// ------------------------------------------------------------------ creating

#[tokio::test]
async fn a_create_without_allow_spending_is_skipped_with_the_reason_and_sends_nothing() {
    let env = Env::new();
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(summer()),
        State::new(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "(create)");
    assert_eq!(r.skipped[0].reason, SPENDING);
    assert!(env.transport.requests().is_empty());
    assert!(applied.state.resources.is_empty());
    assert!(!applied.state.is_pending("adCampaigns.summer"));
    assert!(applied.report.succeeded());
}

#[tokio::test]
async fn a_create_with_allow_spending_sends_one_post_with_exactly_the_planned_body() {
    let env = Env::new();
    env.transport
        .route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    // Roblox does not take a status on a create, so a project that says `active` has it written
    // by an update straight after.
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(summer()),
        State::new(),
        true,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Created, "{r:?}");
    assert_eq!(r.id.as_deref(), Some("555"));
    assert!(r.unconfirmed.is_empty() && r.skipped.is_empty(), "{r:?}");
    assert_eq!(
        applied.state.resource("adCampaigns.summer").unwrap().id,
        "555"
    );

    let writes = env.writes();
    assert_eq!(writes.len(), 2, "{writes:?}");
    assert_eq!(writes[0].method, Method::Post);
    assert_eq!(
        writes[0].url,
        format!("https://apis.roblox.com/{CAMPAIGNS}")
    );
    let Some(Body::Json(body)) = writes[0].body.as_ref() else {
        panic!("expected a JSON body");
    };
    let (without, made) = split_key(body);
    assert_eq!(without, created_body());
    // The key is the one the engine makes from the experience, the address and that body.
    assert_eq!(
        made,
        key(
            "100",
            "adCampaigns.summer",
            &created_body(),
            "/idempotencyKey"
        )
    );
    // The status is the update that follows, and carries nothing else.
    assert_eq!(writes[1].method, Method::Patch);
    let Some(Body::Json(update)) = writes[1].body.as_ref() else {
        panic!("expected a JSON body");
    };
    assert_eq!(update, &json!({"status": "ACTIVE"}));
    env.assert_matched();
}

#[tokio::test]
async fn the_same_project_makes_the_same_key_again_and_a_changed_budget_another() {
    let first = created(summer()).await;
    let second = created(summer()).await;
    assert_eq!(first["idempotencyKey"], second["idempotencyKey"]);
    let cheaper = created(with(
        summer(),
        &["budget", "amountMicros"],
        json!("4000000"),
    ))
    .await;
    assert_ne!(first["idempotencyKey"], cheaper["idempotencyKey"]);
    assert_eq!(cheaper["budget"]["amountMicros"], json!("4000000"));
}

// ------------------------------------------------------------------ the budget

#[tokio::test]
async fn a_budget_raised_without_the_flag_is_skipped_and_with_it_is_one_patch_with_the_budget_only()
{
    let raised = with(summer(), &["budget", "amountMicros"], json!("8000000"));
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(raised.clone()),
        bound(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "budget.amountMicros");
    assert_eq!(r.skipped[0].reason, SPENDING);
    env.assert_writes(&[]);

    let env = Env::new();
    env.campaign_reads(
        live(),
        with(live(), &["budget", "amountMicros"], json!("8000000")),
    );
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(&env, &[campaign_kind()], project(raised), bound(), true).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["budget.amountMicros"]);
    assert!(r.unconfirmed.is_empty() && r.notes.is_empty(), "{r:?}");
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"budget": {"amountMicros": "8000000"}}),
    )]);
}

#[tokio::test]
async fn a_budget_lowered_has_the_same_guard_and_is_confirmed_as_scheduled_when_roblox_queues_it() {
    let lowered = with(summer(), &["budget", "amountMicros"], json!("3000000"));
    // Without the flag it is skipped, whichever way the amount moves.
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(lowered.clone()),
        bound(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped[0].reason, SPENDING);
    env.assert_writes(&[]);

    // With it, Roblox keeps the running amount and queues the lower one for midnight.
    let queued = with(
        with(
            live(),
            &["budget", "scheduledAmountMicros"],
            json!("3000000"),
        ),
        &["budget", "scheduledEffectiveTime"],
        json!(WHEN),
    );
    let env = Env::new();
    env.campaign_reads(live(), queued.clone());
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(lowered.clone()),
        bound(),
        true,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["budget.amountMicros"]);
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    assert_eq!(r.notes.len(), 1);
    assert_eq!(r.notes[0].name, "budget.amountMicros");
    assert_eq!(
        r.notes[0].text,
        format!("scheduled: takes effect at {WHEN}")
    );
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"budget": {"amountMicros": "3000000"}}),
    )]);

    // Then the next plan reads the old amount with the new one queued: no change, and the note.
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, queued);
    let definitions = [campaign_kind()];
    let plan = run_plan(&env, &definitions, project(lowered), &bound()).await;
    let r = resource(&plan, "adCampaigns.summer");
    assert_eq!(r.action, Action::None, "{r:?}");
    assert!(r.changes.is_empty() && r.skipped.is_empty(), "{r:?}");
    assert_eq!(r.notes.len(), 1);
    assert_eq!(r.notes[0].name, "budget.amountMicros");
    assert_eq!(
        r.notes[0].text,
        format!("scheduled: takes effect at {WHEN}")
    );
    assert!(!plan.has_changes());
}

#[tokio::test]
async fn a_free_change_is_sent_without_the_flag_while_the_budget_waits_for_it() {
    // The name and the budget are written by two calls, so that what costs nothing is not held up.
    let both = with(
        with(summer(), &["name"], json!("Autumn Sale")),
        &["budget", "amountMicros"],
        json!("9000000"),
    );
    let env = Env::new();
    env.campaign_reads(live(), with(live(), &["name"], json!("Autumn Sale")));
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(&env, &[campaign_kind()], project(both), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["name"]);
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "budget.amountMicros");
    assert_eq!(r.skipped[0].reason, SPENDING);
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"name": "Autumn Sale"}),
    )]);
}

#[tokio::test]
async fn automatic_reload_of_ad_credit_is_guarded_as_the_budget_is() {
    let reload = with(summer(), &["autoReloadAdCreditEnabled"], json!(true));
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(&env, &[campaign_kind()], project(reload), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped[0].name, "autoReloadAdCreditEnabled");
    assert_eq!(r.skipped[0].reason, SPENDING);
    env.assert_writes(&[]);
}

// ----------------------------------------------------------------- the creatives

// ------------------------------------------------ resuming a campaign (round 11, fix 5)

fn paused() -> Value {
    with(live(), &["status"], json!("PAUSED"))
}

#[tokio::test]
async fn the_plan_says_a_resume_commits_money_and_a_pause_does_not() {
    let definitions = [campaign_kind()];
    // Paused, and the project says active: setting `active` runs the campaign, which spends.
    let env = Env::new();
    env.campaign_reads(paused(), live());
    let planned = run_plan(&env, &definitions, project(summer()), &bound()).await;
    let update = resource(&planned, "adCampaigns.summer");
    assert_eq!(update.action, Action::Update);
    assert!(crate::spends_money(&definitions[0], update));
    let money = crate::money_changes(&definitions[0], update);
    assert_eq!(money.len(), 1);
    assert_eq!(money[0].name, "status");
    assert_eq!(money[0].value, &json!("active"));

    // Active, and the project says paused: that saves money, and nothing is committed.
    let env = Env::new();
    env.campaign_reads(live(), paused());
    let planned = run_plan(
        &env,
        &definitions,
        project(with(summer(), &["status"], json!("paused"))),
        &bound(),
    )
    .await;
    let update = resource(&planned, "adCampaigns.summer");
    assert_eq!(update.action, Action::Update);
    assert!(!crate::spends_money(&definitions[0], update));
    assert!(crate::money_changes(&definitions[0], update).is_empty());
}

#[tokio::test]
async fn a_resume_is_skipped_without_the_flag_and_is_one_patch_with_it() {
    let env = Env::new();
    env.campaign_reads(paused(), live());
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(&env, &[campaign_kind()], project(summer()), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "status");
    assert_eq!(r.skipped[0].reason, SPENDING);
    env.assert_writes(&[]);

    let env = Env::new();
    env.campaign_reads(paused(), live());
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(&env, &[campaign_kind()], project(summer()), bound(), true).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["status"]);
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"status": "ACTIVE"}),
    )]);
}

#[tokio::test]
async fn a_pause_is_one_patch_without_the_flag() {
    let env = Env::new();
    env.campaign_reads(live(), paused());
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(with(summer(), &["status"], json!("paused"))),
        bound(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["status"]);
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"status": "PAUSED"}),
    )]);
}

#[tokio::test]
async fn a_resume_holds_back_what_is_written_in_its_call_and_a_pause_does_not() {
    // `name` and `status` are written by one call, and a call is held as a whole: a rename sent
    // with a resume waits for the flag with it. Sent with a pause, it does not wait.
    let renamed = |status: &str| {
        with(
            with(summer(), &["name"], json!("Autumn Sale")),
            &["status"],
            json!(status),
        )
    };
    let env = Env::new();
    env.campaign_reads(paused(), live());
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(renamed("active")),
        bound(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    let held: Vec<&str> = r.skipped.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(held, ["name", "status"]);
    env.assert_writes(&[]);

    let env = Env::new();
    env.campaign_reads(live(), with(paused(), &["name"], json!("Autumn Sale")));
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(renamed("paused")),
        bound(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"name": "Autumn Sale", "status": "PAUSED"}),
    )]);
}

#[tokio::test]
async fn a_create_that_sets_active_is_covered_by_the_creates_own_guard_alone() {
    // Without the flag the create is skipped, and the update that would set the status after it is
    // never made. With it, the status goes in the update that follows, which is guarded too, and
    // the flag passes both.
    let env = Env::new();
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(summer()),
        State::new(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "(create)");
    assert_eq!(r.skipped[0].reason, SPENDING);
    env.assert_writes(&[]);
    // The plan lists `status` among what the create commits money to, beside the budget.
    let env = Env::new();
    let definitions = [campaign_kind()];
    let planned = run_plan(&env, &definitions, project(summer()), &State::new()).await;
    let create = resource(&planned, "adCampaigns.summer");
    let money: Vec<&str> = crate::money_changes(&definitions[0], create)
        .iter()
        .map(|change| change.name)
        .collect();
    assert_eq!(
        money,
        ["budget.amountMicros", "status", "autoReloadAdCreditEnabled"]
    );
    // A create that sets `paused` commits money by the create alone.
    let planned = run_plan(
        &env,
        &definitions,
        project(with(summer(), &["status"], json!("paused"))),
        &State::new(),
    )
    .await;
    let create = resource(&planned, "adCampaigns.summer");
    let money: Vec<&str> = crate::money_changes(&definitions[0], create)
        .iter()
        .map(|change| change.name)
        .collect();
    assert_eq!(money, ["budget.amountMicros", "autoReloadAdCreditEnabled"]);
    assert!(crate::spends_money(&definitions[0], create));
}

#[tokio::test]
async fn a_creative_added_sends_only_the_new_asset_id() {
    let more = with(summer(), &["creativeAssetIds"], json!(["111", "222"]));
    let env = Env::new();
    env.campaign_reads(
        live(),
        with(live(), &["creativeAssetIds"], json!(["111", "222"])),
    );
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    // Adding a creative commits no money, so it needs no flag.
    let applied = run_apply(&env, &[campaign_kind()], project(more), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["creativeAssetIds"]);
    assert!(r.unconfirmed.is_empty() && r.skipped.is_empty(), "{r:?}");
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"creativeAssetIds": ["222"]}),
    )]);
}

#[tokio::test]
async fn a_creative_taken_out_of_the_project_sends_nothing_and_the_plan_says_so() {
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}/555"),
        200,
        with(live(), &["creativeAssetIds"], json!(["111", "222"])),
    );
    let definitions = [campaign_kind()];
    let plan = run_plan(&env, &definitions, project(summer()), &bound()).await;
    let r = resource(&plan, "adCampaigns.summer");
    assert_eq!(r.action, Action::None, "{r:?}");
    assert!(r.changes.is_empty() && r.skipped.is_empty(), "{r:?}");
    assert_eq!(r.notes.len(), 1);
    assert_eq!(r.notes[0].name, "creativeAssetIds");
    assert_eq!(
        r.notes[0].text,
        "1 on Roblox not in the project; Roblox cannot remove them"
    );

    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}/555"),
        200,
        with(live(), &["creativeAssetIds"], json!(["111", "222"])),
    );
    let applied = run_apply(&env, &[campaign_kind()], project(summer()), bound(), true).await;
    assert_eq!(
        result(&applied, "adCampaigns.summer").outcome,
        Outcome::Unchanged
    );
    env.assert_writes(&[]);
}

// ------------------------------------------------- what is fixed when it is created

#[tokio::test]
async fn what_can_only_be_set_when_a_campaign_is_created_is_a_skip_and_never_a_create() {
    for (path, value) in [
        (vec!["objective"], json!("engagement")),
        (vec!["paymentType"], json!("invoice")),
        (vec!["billingAccountId"], json!("8")),
        (vec!["budget", "type"], json!("lifetime")),
        (
            vec!["targeting"],
            json!({"audienceType": "ALL_PLAYERS", "devices": ["TABLET"]}),
        ),
    ] {
        let name = path.join(".");
        let env = Env::new();
        env.transport
            .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
        let definitions = [campaign_kind()];
        let changed = with(summer(), &path, value);
        let plan = run_plan(&env, &definitions, project(changed.clone()), &bound()).await;
        let r = resource(&plan, "adCampaigns.summer");
        assert_eq!(r.action, Action::None, "{name}: {r:?}");
        assert_eq!(r.skipped.len(), 1, "{name}: {r:?}");
        assert_eq!(r.skipped[0].name, name);
        assert_eq!(
            r.skipped[0].reason,
            format!("{name} can only be set when the item is created")
        );
        assert!(r.changes.is_empty());

        // Applying it sends nothing, even with the flag, and makes no second campaign.
        let env = Env::new();
        env.transport
            .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
        let applied = run_apply(&env, &definitions, project(changed), bound(), true).await;
        assert_eq!(
            result(&applied, "adCampaigns.summer").outcome,
            Outcome::Unchanged,
            "{name}"
        );
        env.assert_writes(&[]);
    }
}

// --------------------------------------------------------------------- removing

#[tokio::test]
async fn a_campaign_taken_out_of_the_project_is_cancelled_by_one_patch_without_the_flag() {
    let env = Env::new();
    env.transport.route_json(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        200,
        with(live(), &["status"], json!("CANCELLED")),
    );
    // Cancelling saves money, so it needs no flag.
    let applied = run_apply(&env, &[campaign_kind()], json!({}), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Removed, "{r:?}");
    assert!(applied.state.resource("adCampaigns.summer").is_none());
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"status": "CANCELLED"}),
    )]);
}

// -------------------------------------------------------------------- creatives

fn creative(asset: &str) -> Value {
    json!({
        "id": "0b1f4f8e-1c1e-4c8e-9a53-6f0a1f2b3c4d",
        "assetId": asset,
        "assetName": "Summer banner",
        "assetType": "IMAGE",
        "billingAccountId": "7",
        "isArchived": false,
        "moderationStatus": "APPROVED",
        "source": "UPLOAD",
        "universeId": "100",
        "width": 1280,
        "height": 720
    })
}

fn creatives(items: Vec<Value>) -> Value {
    json!({"creatives": items})
}

fn creative_project(labels: &[&str]) -> Value {
    let mut section = Map::new();
    for label in labels {
        section.insert((*label).to_owned(), json!({}));
    }
    json!({"adCreatives": section})
}

#[tokio::test]
async fn a_creative_the_experience_lacks_is_registered_with_the_experiences_id() {
    let env = Env::new();
    env.transport.route_json_times(
        Method::Get,
        &format!("{CREATIVES}?"),
        200,
        creatives(vec![]),
        1,
    );
    env.transport.route_json(
        Method::Get,
        &format!("{CREATIVES}?"),
        200,
        creatives(vec![creative("1234567890")]),
    );
    env.transport
        .route_json(Method::Post, CREATIVES, 201, creative("1234567890"));
    let applied = run_apply(
        &env,
        &[creative_kind()],
        creative_project(&["1234567890"]),
        State::new(),
        false,
    )
    .await;
    let r = result(&applied, "adCreatives.1234567890");
    assert_eq!(r.outcome, Outcome::Created, "{r:?}");
    assert_eq!(r.id.as_deref(), Some("1234567890"));
    assert!(r.unconfirmed.is_empty() && r.skipped.is_empty(), "{r:?}");
    assert_eq!(
        applied.state.resource("adCreatives.1234567890").unwrap().id,
        "1234567890"
    );
    // Registering commits no money: no flag was needed.
    env.assert_writes(&[(
        Method::Post,
        CREATIVES,
        json!({"assetId": "1234567890", "universeId": "100"}),
    )]);
}

#[tokio::test]
async fn a_creative_that_is_already_registered_sends_nothing() {
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        &format!("{CREATIVES}?"),
        200,
        creatives(vec![creative("1234567890")]),
    );
    let applied = run_apply(
        &env,
        &[creative_kind()],
        creative_project(&["1234567890"]),
        State::new(),
        false,
    )
    .await;
    assert_eq!(
        result(&applied, "adCreatives.1234567890").outcome,
        Outcome::Unchanged
    );
    env.assert_writes(&[]);
}

#[tokio::test]
async fn a_creative_taken_out_of_the_project_is_archived_by_a_patch_with_the_flag_alone() {
    let env = Env::new();
    env.transport
        .route_json(Method::Patch, &format!("{CREATIVES}/1234567890"), 200, {
            let mut archived = creative("1234567890");
            archived["isArchived"] = json!(true);
            archived
        });
    let mut state = State::new();
    state.bind("adCreatives.1234567890", "1234567890");
    let applied = run_apply(&env, &[creative_kind()], json!({}), state, false).await;
    let r = result(&applied, "adCreatives.1234567890");
    assert_eq!(r.outcome, Outcome::Removed, "{r:?}");
    assert!(applied.state.resource("adCreatives.1234567890").is_none());
    // `isArchived` is the only field: Roblox refuses it beside any other.
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CREATIVES}/1234567890"),
        json!({"isArchived": true}),
    )]);
}

#[tokio::test]
async fn the_reported_fields_of_a_creative_are_read_only_and_cannot_be_set() {
    let env = Env::new();
    let definitions = [creative_kind()];
    let sections =
        sections(json!({"adCreatives": {"1234567890": {"moderationStatus": "approved"}}}));
    let error = crate::testing::plan(
        &env.client,
        &PlanInput {
            definitions: &definitions,
            sections: &sections,
            state: &State::new(),
            universe: "100",
            project_dir: Path::new("unused"),
        },
    )
    .await
    .unwrap_err();
    match error {
        crate::EngineError::Invalid { location, message } => {
            assert_eq!(location, "adCreatives.1234567890.moderationStatus");
            assert!(message.contains("read-only"), "{message}");
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
    assert!(env.transport.requests().is_empty());
}

#[tokio::test]
async fn a_creative_registered_before_a_campaign_exists_when_the_campaign_is_created() {
    // The two kinds are applied in the order they are built in: the creative first.
    let env = Env::new();
    env.transport.route_json_times(
        Method::Get,
        &format!("{CREATIVES}?"),
        200,
        creatives(vec![]),
        1,
    );
    env.transport.route_json(
        Method::Get,
        &format!("{CREATIVES}?"),
        200,
        creatives(vec![creative("111")]),
    );
    env.transport
        .route_json(Method::Post, CREATIVES, 201, creative("111"));
    env.transport
        .route_json(Method::Post, CAMPAIGNS, 200, json!({"id": "555"}));
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, live());
    let mut both = project(summer());
    both["adCreatives"] = json!({"111": {}});
    let definitions = [creative_kind(), campaign_kind()];
    let applied = run_apply(&env, &definitions, both, State::new(), true).await;
    assert_eq!(
        result(&applied, "adCreatives.111").outcome,
        Outcome::Created
    );
    assert_eq!(
        result(&applied, "adCampaigns.summer").outcome,
        Outcome::Created
    );
    let order: Vec<String> = env
        .writes()
        .iter()
        .map(|r| {
            r.url
                .trim_start_matches("https://apis.roblox.com/")
                .to_owned()
        })
        .collect();
    assert_eq!(order[0], CREATIVES);
    assert_eq!(order[1], CAMPAIGNS);
}
