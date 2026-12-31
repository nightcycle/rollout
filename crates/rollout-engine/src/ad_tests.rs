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

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, HttpResponse, Method, Transport, TransportError};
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
            other_tables: &[],
            unknown_tables: &[],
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
        other_tables: &[],
        unknown_tables: &[],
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

/// Round 12, fix 3. This was `a_resume_holds_back_what_is_written_in_its_call_and_a_pause_does_not`,
/// which pinned that a rename waits for the flag with the resume it was sent with, and that a
/// pause and a rename were one call. The status has a call of its own now: a resume is held on its
/// own, the rename beside it is not, and a pause and a rename are two calls.
#[tokio::test]
async fn a_resume_is_held_on_its_own_and_the_rename_beside_it_goes_without_the_flag() {
    let renamed = |status: &str| {
        with(
            with(summer(), &["name"], json!("Autumn Sale")),
            &["status"],
            json!(status),
        )
    };
    let env = Env::new();
    env.campaign_reads(paused(), with(paused(), &["name"], json!("Autumn Sale")));
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(renamed("active")),
        bound(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["name"]);
    let held: Vec<(&str, &str)> = r
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(held, [("status", SPENDING)]);
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"name": "Autumn Sale"}),
    )]);

    // A pause and a rename are two calls, the status first, neither held.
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
    assert_eq!(r.written, ["status", "name"]);
    env.assert_writes(&[
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"status": "PAUSED"}),
        ),
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"name": "Autumn Sale"}),
        ),
    ]);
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
    // The plan lists `status` among what the create commits money to, beside the budget, the
    // schedule and the creatives (round 12, fix 1: the last three were not there before).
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
        [
            "budget.amountMicros",
            "schedule.startTime",
            "schedule.durationInDays",
            "status",
            "autoReloadAdCreditEnabled",
            "creativeAssetIds"
        ]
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
    assert_eq!(
        money,
        [
            "budget.amountMicros",
            "schedule.startTime",
            "schedule.durationInDays",
            "autoReloadAdCreditEnabled",
            "creativeAssetIds"
        ]
    );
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
    // Adding a creative adds an ad, which can serve and spend (round 12, fix 1: it was sent
    // without the flag before), so this run is given it.
    let applied = run_apply(&env, &[campaign_kind()], project(more), bound(), true).await;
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
            other_tables: &[],
            unknown_tables: &[],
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

// ======================================================= round 12: the guard on spending
//
// The eleventh reading found that the guard did not yet hold: a campaign's schedule and creatives
// were free, a cancel answered 404 was forgotten, a pause shared its call with other changes, and
// import wrote values that a project cannot hold. Each test below is one of its scenarios.

fn project_error(error: crate::EngineError) -> (String, String) {
    match error {
        crate::EngineError::Invalid { location, message } => (location, message),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

// ----------------------------------- fix 1: the schedule and the creatives are money

/// The s1 scenario: the campaign has not started (it starts on 2027-01-01, for 7 days), and the
/// project starts it a month sooner and gives it no end.
fn sooner_and_endless() -> Value {
    with(
        with(summer(), &["schedule", "durationInDays"], json!(0)),
        &["schedule", "startTime"],
        json!("2026-12-03T00:00:00Z"),
    )
}

fn live_sooner_and_endless() -> Value {
    with(
        with(live(), &["schedule", "durationInDays"], json!(0)),
        &["schedule", "startTime"],
        json!("2026-12-03T00:00:00Z"),
    )
}

#[tokio::test]
async fn a_start_moved_earlier_and_a_run_with_no_end_are_held_without_the_flag() {
    let definitions = [campaign_kind()];
    // The plan says what would be committed: each change, on a line of its own.
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let planned = run_plan(&env, &definitions, project(sooner_and_endless()), &bound()).await;
    let update = resource(&planned, "adCampaigns.summer");
    assert_eq!(update.action, Action::Update);
    assert!(crate::spends_money(&definitions[0], update));
    let money: Vec<(&str, &Value)> = crate::money_changes(&definitions[0], update)
        .iter()
        .map(|change| (change.name, change.value))
        .collect();
    assert_eq!(
        money,
        [
            ("schedule.startTime", &json!("2026-12-03T00:00:00Z")),
            ("schedule.durationInDays", &json!(0))
        ]
    );

    // Applied without the flag it is skipped, each with the reason, and nothing is sent.
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(
        &env,
        &definitions,
        project(sooner_and_endless()),
        bound(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    let held: Vec<(&str, &str)> = r
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(
        held,
        [
            ("schedule.startTime", SPENDING),
            ("schedule.durationInDays", SPENDING)
        ]
    );
    assert!(r.written.is_empty() && r.error.is_none(), "{r:?}");
    assert!(applied.report.succeeded());
    env.assert_writes(&[]);
}

#[tokio::test]
async fn with_the_flag_the_same_schedule_is_one_patch_and_is_confirmed() {
    let env = Env::new();
    env.campaign_reads(live(), live_sooner_and_endless());
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(sooner_and_endless()),
        bound(),
        true,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["schedule.startTime", "schedule.durationInDays"]);
    assert!(r.unconfirmed.is_empty() && r.skipped.is_empty(), "{r:?}");
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"schedule": {"startTime": "2026-12-03T00:00:00Z", "durationInDays": 0}}),
    )]);
}

#[tokio::test]
async fn a_schedule_change_is_held_whichever_way_it_goes() {
    // A later start and a shorter run save money, but rollout holds every change to the schedule
    // as it holds every change to the budget: it does not judge which way a change goes.
    let later = with(
        with(summer(), &["schedule", "durationInDays"], json!(3)),
        &["schedule", "startTime"],
        json!("2027-02-01T00:00:00Z"),
    );
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(&env, &[campaign_kind()], project(later), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    let held: Vec<&str> = r.skipped.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(held, ["schedule.startTime", "schedule.durationInDays"]);
    env.assert_writes(&[]);
}

#[tokio::test]
async fn a_creative_added_is_held_without_the_flag() {
    let more = with(summer(), &["creativeAssetIds"], json!(["111", "222"]));
    let definitions = [campaign_kind()];
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let planned = run_plan(&env, &definitions, project(more.clone()), &bound()).await;
    let update = resource(&planned, "adCampaigns.summer");
    assert!(crate::spends_money(&definitions[0], update));
    let money: Vec<(&str, &Value)> = crate::money_changes(&definitions[0], update)
        .iter()
        .map(|change| (change.name, change.value))
        .collect();
    // The plan names the elements it would add, as it does for any change to this list.
    assert_eq!(money, [("creativeAssetIds", &json!(["222"]))]);

    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(&env, &definitions, project(more), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    let held: Vec<(&str, &str)> = r
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(held, [("creativeAssetIds", SPENDING)]);
    env.assert_writes(&[]);
}

#[tokio::test]
async fn the_name_and_the_video_setting_are_the_changes_that_need_no_flag() {
    let both = with(
        with(summer(), &["name"], json!("Autumn Sale")),
        &["video", "source"],
        json!("previewVideo"),
    );
    let after = with(
        with(live(), &["name"], json!("Autumn Sale")),
        &["video", "source"],
        json!("PREVIEW_VIDEO"),
    );
    let env = Env::new();
    env.campaign_reads(live(), after);
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(&env, &[campaign_kind()], project(both), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["name", "video.source"]);
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"name": "Autumn Sale", "video": {"source": "PREVIEW_VIDEO"}}),
    )]);
}

// ------------------------------------------- fix 2: a cancel answered 404 is not a cancel

#[tokio::test]
async fn a_cancel_answered_404_fails_the_removal_and_the_campaign_stays_bound() {
    // The s2 scenario. Roblox's document gives 404 for a campaign that "does not exist or the
    // caller can't manage it", and a campaign is never deleted: this is not "already gone".
    let env = Env::new();
    env.transport.route_json(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        404,
        json!({"code": "NOT_FOUND", "message": "Campaign not found"}),
    );
    let applied = run_apply(&env, &[campaign_kind()], json!({}), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    let error = r.error.as_deref().unwrap();
    assert!(error.contains("HTTP 404"), "{error}");
    assert!(error.contains("Campaign not found"), "{error}");
    // What a 404 means for a campaign, and that nothing was cancelled.
    assert!(error.contains("can't manage it"), "{error}");
    assert!(error.contains("was not cancelled"), "{error}");
    assert!(
        error.contains("rollout state unbind adCampaigns.summer"),
        "{error}"
    );
    // The campaign is still rollout's, so the next run asks again.
    assert_eq!(
        applied.state.resource("adCampaigns.summer").unwrap().id,
        "555"
    );
    assert!(!applied.report.succeeded());
    assert!(
        applied
            .report
            .warnings
            .iter()
            .all(|w| !w.to_string().contains("already gone")),
        "{:?}",
        applied.report.warnings
    );
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"status": "CANCELLED"}),
    )]);
}

#[tokio::test]
async fn an_archive_answered_404_still_forgets_the_creative_as_every_other_kind_does() {
    // Only the campaign says a 404 is not "gone". The creative's archive does not, and keeps what
    // a 404 to a removal has always meant: the item is not there, so state forgets it, aloud.
    let env = Env::new();
    env.transport.route_json(
        Method::Patch,
        &format!("{CREATIVES}/1234567890"),
        404,
        json!({"code": "NOT_FOUND", "message": "Creative not found"}),
    );
    let mut state = State::new();
    state.bind("adCreatives.1234567890", "1234567890");
    let applied = run_apply(&env, &[creative_kind()], json!({}), state, false).await;
    let r = result(&applied, "adCreatives.1234567890");
    assert_eq!(r.outcome, Outcome::Removed, "{r:?}");
    assert!(applied.state.resource("adCreatives.1234567890").is_none());
    assert!(
        applied
            .report
            .warnings
            .iter()
            .any(|w| w.to_string().contains("already gone")),
        "{:?}",
        applied.report.warnings
    );
    assert!(applied.report.succeeded());
}

// ------------------------------------ fix 3: a pause is never held up by another change

/// A campaign that has started: Roblox allows no change to its schedule.
fn started() -> Value {
    with(
        with(
            live(),
            &["schedule", "startTime"],
            json!("2026-11-01T00:00:00Z"),
        ),
        &["deliveryStatus"],
        json!("SERVING"),
    )
}

fn refused(message: &str) -> Value {
    json!({"code": "FAILED_PRECONDITION", "message": message})
}

/// What the project says to pause the started campaign and lengthen its run.
fn pause_and_lengthen() -> Value {
    with(
        with(
            with(
                summer(),
                &["schedule", "startTime"],
                json!("2026-11-01T00:00:00Z"),
            ),
            &["schedule", "durationInDays"],
            json!(14),
        ),
        &["status"],
        json!("paused"),
    )
}

#[tokio::test]
async fn a_pause_goes_out_first_and_alone_when_the_schedule_beside_it_is_refused() {
    // The s4 scenario: the project pauses the campaign and lengthens its run, and Roblox refuses
    // a schedule change once a campaign has started. The pause is its own call, sent first.
    let env = Env::new();
    env.campaign_reads(started(), with(started(), &["status"], json!("PAUSED")));
    env.transport.route_json_times(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        200,
        json!({}),
        1,
    );
    env.transport.route_json(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        400,
        refused("schedule can only be changed before the campaign starts"),
    );
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(pause_and_lengthen()),
        bound(),
        true,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    // The schedule's failure is reported.
    let error = r.error.as_deref().unwrap();
    assert!(
        error.contains("schedule can only be changed before the campaign starts"),
        "{error}"
    );
    // The pause was made, and read back as made.
    assert_eq!(r.written, ["status"]);
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    env.assert_writes(&[
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"status": "PAUSED"}),
        ),
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"schedule": {"durationInDays": 14}}),
        ),
    ]);
}

#[tokio::test]
async fn a_pause_is_not_held_up_by_a_rename_that_roblox_refuses() {
    let wanted = with(
        with(summer(), &["name"], json!("Autumn Sale")),
        &["status"],
        json!("paused"),
    );
    let env = Env::new();
    env.campaign_reads(live(), with(live(), &["status"], json!("PAUSED")));
    env.transport.route_json_times(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        200,
        json!({}),
        1,
    );
    env.transport.route_json(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        400,
        json!({"code": "INVALID_ARGUMENT", "message": "name is too long"}),
    );
    let applied = run_apply(&env, &[campaign_kind()], project(wanted), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert!(r.error.as_deref().unwrap().contains("name is too long"));
    assert_eq!(r.written, ["status"]);
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    env.assert_writes(&[
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"status": "PAUSED"}),
        ),
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"name": "Autumn Sale"}),
        ),
    ]);
}

#[tokio::test]
async fn a_pause_is_sent_when_the_schedule_beside_it_is_held_for_want_of_the_flag() {
    let env = Env::new();
    env.campaign_reads(started(), with(started(), &["status"], json!("PAUSED")));
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(
        &env,
        &[campaign_kind()],
        project(pause_and_lengthen()),
        bound(),
        false,
    )
    .await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["status"]);
    let held: Vec<(&str, &str)> = r
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(held, [("schedule.durationInDays", SPENDING)]);
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"status": "PAUSED"}),
    )]);
}

/// Round 14, fix 1. This was `a_resume_with_the_flag_and_a_new_name_is_two_calls_with_the_status_first`,
/// which pinned that the resume goes before the name. A pause goes first, as it did; a resume goes
/// last, after every other call of the campaign (the twelfth reading's finding 1), so the name is
/// sent, and the resume after it.
#[tokio::test]
async fn a_resume_with_the_flag_and_a_new_name_is_two_calls_with_the_resume_last() {
    let wanted = with(summer(), &["name"], json!("Autumn Sale"));
    let env = Env::new();
    env.campaign_reads(paused(), with(live(), &["name"], json!("Autumn Sale")));
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(&env, &[campaign_kind()], project(wanted), bound(), true).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["name", "status"]);
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    env.assert_writes(&[
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"name": "Autumn Sale"}),
        ),
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"status": "ACTIVE"}),
        ),
    ]);
}

#[tokio::test]
async fn a_campaigns_calls_go_out_in_the_order_its_definition_writes_its_targets() {
    // Every kind of change at once, with the flag: the status, then the budget, then what costs
    // nothing, then the rest of what commits money. The order is the order of the targets under
    // `update`, which the definition's author controls (`update_targets` sorts by it); a test pins
    // the definition's. The budget has a call of its own, straight after the status (round 13, fix
    // 6), so that what Roblox refuses of the schedule cannot refuse a budget cut with it.
    let wanted = with(
        with(
            with(
                with(summer(), &["name"], json!("Autumn Sale")),
                &["budget", "amountMicros"],
                json!("8000000"),
            ),
            &["status"],
            json!("paused"),
        ),
        &["schedule", "durationInDays"],
        json!(14),
    );
    let after = with(
        with(
            with(
                with(live(), &["name"], json!("Autumn Sale")),
                &["budget", "amountMicros"],
                json!("8000000"),
            ),
            &["status"],
            json!("PAUSED"),
        ),
        &["schedule", "durationInDays"],
        json!(14),
    );
    let env = Env::new();
    env.campaign_reads(live(), after);
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(&env, &[campaign_kind()], project(wanted), bound(), true).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(
        r.written,
        [
            "status",
            "budget.amountMicros",
            "name",
            "schedule.durationInDays"
        ]
    );
    env.assert_writes(&[
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"status": "PAUSED"}),
        ),
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"budget": {"amountMicros": "8000000"}}),
        ),
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"name": "Autumn Sale"}),
        ),
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"schedule": {"durationInDays": 14}}),
        ),
    ]);
}

/// A transport that answers as Roblox does about a schedule, by its document: a call that changes a
/// campaign's schedule is refused (400) once the campaign has started, whatever else the same call
/// carries. The request is recorded all the same, and every other call is answered by the routes.
#[derive(Clone)]
struct RefusesTheSchedule {
    inner: RoutedTransport,
}

impl Transport for RefusesTheSchedule {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let response = self.inner.send(request).await?;
        let changes_the_schedule = request.method == Method::Patch
            && matches!(&request.body, Some(Body::Json(body)) if body.get("schedule").is_some());
        if !changes_the_schedule {
            return Ok(response);
        }
        Ok(HttpResponse {
            status: 400,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: serde_json::to_vec(&refused(
                "schedule can only be changed before the campaign starts",
            ))
            .unwrap(),
        })
    }
}

#[tokio::test]
async fn a_budget_cut_is_sent_and_confirmed_when_the_schedule_change_beside_it_is_refused() {
    // The eleventh review's finding on the calls of a campaign: a budget cut and a schedule change
    // were one call, so a schedule change that Roblox refuses (it allows one only before the
    // campaign starts) refused the cut too, on every run, while the campaign spent. The cut is
    // sent first, on its own, and read back as scheduled; the schedule's refusal is reported.
    let wanted = with(
        with(
            with(
                summer(),
                &["schedule", "startTime"],
                json!("2026-11-01T00:00:00Z"),
            ),
            &["schedule", "durationInDays"],
            json!(14),
        ),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    // Roblox keeps the running amount and queues the lower one for midnight.
    let queued = with(
        with(
            started(),
            &["budget", "scheduledAmountMicros"],
            json!("3000000"),
        ),
        &["budget", "scheduledEffectiveTime"],
        json!(WHEN),
    );
    let env = Env::new();
    env.campaign_reads(started(), queued);
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let client = crate::testing::client_over(
        RefusesTheSchedule {
            inner: env.transport.clone(),
        },
        rbx_web::client::CookiePolicy::Allow,
    );
    let definitions = [campaign_kind()];
    let project = project(wanted);
    let sections = sections(project);
    let mut state = bound();
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &definitions,
            sections: &sections,
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(true),
        },
        &mut state,
        &mut None,
        &MemoryStore::new(),
    )
    .await
    .unwrap();
    let r = report
        .resources
        .iter()
        .find(|r| r.address == "adCampaigns.summer")
        .unwrap();
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    // The schedule's refusal is what the resource says went wrong.
    let error = r.error.as_deref().unwrap();
    assert!(
        error.contains("schedule can only be changed before the campaign starts"),
        "{error}"
    );
    // The cut was made, and confirmed as Roblox says it is made: queued for midnight.
    assert_eq!(r.written, ["budget.amountMicros"]);
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    assert_eq!(r.notes.len(), 1, "{r:?}");
    assert_eq!(r.notes[0].name, "budget.amountMicros");
    assert_eq!(
        r.notes[0].text,
        format!("scheduled: takes effect at {WHEN}")
    );
    // The cut went first and alone; the schedule went after it, and was refused.
    env.assert_writes(&[
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"budget": {"amountMicros": "3000000"}}),
        ),
        (
            Method::Patch,
            &format!("{CAMPAIGNS}/555"),
            json!({"schedule": {"durationInDays": 14}}),
        ),
    ]);
}

#[tokio::test]
async fn without_the_flag_a_budget_cut_and_a_schedule_change_are_each_held_and_nothing_is_sent() {
    // Each call that carries a `money` property is held as a whole, and is reported under each
    // property it carries.
    let wanted = with(
        with(summer(), &["budget", "amountMicros"], json!("3000000")),
        &["schedule", "durationInDays"],
        json!(14),
    );
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(&env, &[campaign_kind()], project(wanted), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    let held: Vec<(&str, &str)> = r
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(
        held,
        [
            ("budget.amountMicros", SPENDING),
            ("schedule.durationInDays", SPENDING)
        ]
    );
    env.assert_writes(&[]);
}

// ----------------------------------------------- fix 6: creative IDs are text

#[tokio::test]
async fn creative_ids_written_as_numbers_equal_the_text_roblox_returns() {
    // The s3 scenario: `creativeAssetIds: [111]` is a number to YAML and text to Roblox.
    let definitions = [campaign_kind()];
    let numbers = with(summer(), &["creativeAssetIds"], json!([111]));
    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let planned = run_plan(&env, &definitions, project(numbers.clone()), &bound()).await;
    let r = resource(&planned, "adCampaigns.summer");
    assert_eq!(r.action, Action::None, "{r:?}");
    assert!(
        r.changes.is_empty() && r.skipped.is_empty() && r.notes.is_empty(),
        "{r:?}"
    );
    assert!(!planned.has_changes());

    let env = Env::new();
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live());
    let applied = run_apply(&env, &definitions, project(numbers), bound(), true).await;
    assert_eq!(
        result(&applied, "adCampaigns.summer").outcome,
        Outcome::Unchanged
    );
    env.assert_writes(&[]);
}

#[tokio::test]
async fn a_creative_written_as_a_number_is_sent_as_text_and_confirmed() {
    let numbers = with(summer(), &["creativeAssetIds"], json!([111, 222]));
    let env = Env::new();
    env.campaign_reads(
        live(),
        with(live(), &["creativeAssetIds"], json!(["111", "222"])),
    );
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(&env, &[campaign_kind()], project(numbers), bound(), true).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["creativeAssetIds"]);
    assert!(r.unconfirmed.is_empty() && r.skipped.is_empty(), "{r:?}");
    // The spec types an ID as text here; the body carries text, and only the one Roblox lacks.
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"creativeAssetIds": ["222"]}),
    )]);
}

#[tokio::test]
async fn numeric_creative_ids_no_longer_ride_with_a_pause_or_hold_it_up() {
    // The second half of s3: the pause shared its call with the numbers, and Roblox refused them.
    let wanted = with(
        with(summer(), &["creativeAssetIds"], json!([111])),
        &["status"],
        json!("paused"),
    );
    let env = Env::new();
    env.campaign_reads(live(), paused());
    env.transport
        .route_json(Method::Patch, &format!("{CAMPAIGNS}/555"), 200, json!({}));
    let applied = run_apply(&env, &[campaign_kind()], project(wanted), bound(), false).await;
    let r = result(&applied, "adCampaigns.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["status"]);
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    env.assert_writes(&[(
        Method::Patch,
        &format!("{CAMPAIGNS}/555"),
        json!({"status": "PAUSED"}),
    )]);
}

#[tokio::test]
async fn a_creative_list_that_holds_a_fraction_or_a_map_is_refused_before_anything_is_read() {
    for bad in [json!([1.5]), json!([{}]), json!(["111", true])] {
        let env = Env::new();
        let definitions = [campaign_kind()];
        let sections = sections(project(with(summer(), &["creativeAssetIds"], bad.clone())));
        let error = crate::testing::plan(
            &env.client,
            &PlanInput {
                definitions: &definitions,
                sections: &sections,
                state: &bound(),
                universe: "100",
                project_dir: Path::new("unused"),
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await
        .unwrap_err();
        let (location, message) = project_error(error);
        assert_eq!(location, "adCampaigns.summer.creativeAssetIds", "{bad}");
        assert!(
            message.contains("expected text or a whole number"),
            "{bad}: {message}"
        );
        assert!(env.transport.requests().is_empty(), "{bad}");
    }
}

// ---------------------- fixes 5 and 7: what import writes, and what it leaves out

async fn run_import(env: &Env, state: &State) -> crate::import::ImportResult {
    crate::import::import(
        &env.client,
        &crate::import::ImportInput {
            definitions: &[campaign_kind()],
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            state,
            options: crate::import::ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap()
}

fn campaigns_listed(env: &Env, campaigns: &[(&str, &str)]) {
    let listed: Vec<Value> = campaigns
        .iter()
        .map(|(id, name)| json!({"id": id, "name": name}))
        .collect();
    env.transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}?"),
        200,
        json!({"campaigns": listed}),
    );
}

/// The state an import's bindings make.
fn bound_by(imported: &crate::import::ImportResult) -> State {
    let mut state = State::new();
    for binding in &imported.bindings {
        state.bind(&binding.address, &binding.id);
    }
    state
}

#[tokio::test]
async fn import_leaves_out_the_values_a_project_cannot_set_and_says_so_for_each() {
    // The s6 scenario: Roblox lists a campaign made in Ads Manager with an objective the API does
    // not create, and one that was cancelled.
    let env = Env::new();
    campaigns_listed(&env, &[("555", "Summer Sale"), ("556", "Old Sale")]);
    let awareness = with(live(), &["objective"], json!("AWARENESS"));
    let cancelled = with(
        with(live(), &["id"], json!("556")),
        &["status"],
        json!("CANCELLED"),
    );
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, awareness);
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/556"), 200, cancelled);
    let imported = run_import(&env, &State::new()).await;

    // Neither value is written, and everything else of both is.
    let section = imported.sections["adCampaigns"].as_object().unwrap();
    let summer = section["summerSale"].as_object().unwrap();
    let old = section["oldSale"].as_object().unwrap();
    assert!(!summer.contains_key("objective"), "{summer:?}");
    assert!(!old.contains_key("status"), "{old:?}");
    assert_eq!(summer["status"], json!("active"));
    assert_eq!(old["objective"], json!("plays"));
    assert_eq!(summer["name"], json!("Summer Sale"));

    // Each is said, as the address, the property and why.
    let said: Vec<(&str, Option<&str>, &str)> = imported
        .skipped
        .iter()
        .map(|s| (s.address.as_str(), s.property.as_deref(), s.reason.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (
                "adCampaigns.summerSale",
                Some("objective"),
                "awareness is set by Roblox and cannot be written; left out of rollout.yml"
            ),
            (
                "adCampaigns.oldSale",
                Some("status"),
                "cancelled is set by Roblox and cannot be written; left out of rollout.yml"
            ),
        ]
    );
    // The bindings are made all the same.
    let mut bound: Vec<(&str, &str)> = imported
        .bindings
        .iter()
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    bound.sort();
    assert_eq!(
        bound,
        [
            ("adCampaigns.oldSale", "556"),
            ("adCampaigns.summerSale", "555")
        ]
    );

    // The plan after the import has no change and no error for them.
    let planned = run_plan(
        &env,
        &[campaign_kind()],
        Value::Object(imported.sections.clone()),
        &bound_by(&imported),
    )
    .await;
    assert!(!planned.has_changes(), "{:?}", planned.resources);
    for r in &planned.resources {
        assert!(r.skipped.is_empty(), "{r:?}");
    }
}

#[tokio::test]
async fn import_leaves_out_a_value_that_is_not_the_kind_of_value_the_property_takes() {
    // Another way a value can be one a project cannot set: Roblox answers with a map where the
    // list of creatives, which can only be added to, should be.
    let env = Env::new();
    campaigns_listed(&env, &[("555", "Summer Sale")]);
    env.transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}/555"),
        200,
        with(live(), &["creativeAssetIds"], json!({"first": "111"})),
    );
    let imported = run_import(&env, &State::new()).await;
    let summer = imported.sections["adCampaigns"]["summerSale"]
        .as_object()
        .unwrap();
    assert!(!summer.contains_key("creativeAssetIds"), "{summer:?}");
    let said: Vec<(&str, Option<&str>, &str)> = imported
        .skipped
        .iter()
        .map(|s| (s.address.as_str(), s.property.as_deref(), s.reason.as_str()))
        .collect();
    assert_eq!(
        said,
        [(
            "adCampaigns.summerSale",
            Some("creativeAssetIds"),
            "expected a list, which Roblox can only add to; found {\"first\":\"111\"}; left out of rollout.yml"
        )]
    );
}

#[tokio::test]
async fn import_writes_creative_ids_as_text_even_when_roblox_returns_a_number() {
    // Roblox types the IDs as text. A number in its answer is read as the text it is, so the
    // project gets `["111", "222"]`, which is what a plan will find equal.
    let env = Env::new();
    campaigns_listed(&env, &[("555", "Summer Sale")]);
    env.transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}/555"),
        200,
        with(live(), &["creativeAssetIds"], json!([111, "222"])),
    );
    let imported = run_import(&env, &State::new()).await;
    assert_eq!(
        imported.sections["adCampaigns"]["summerSale"]["creativeAssetIds"],
        json!(["111", "222"])
    );
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
}

#[tokio::test]
async fn import_writes_the_budget_roblox_has_queued_and_says_so() {
    // The q2 scenario: a cut from $5 to $3 a day is queued for midnight.
    let env = Env::new();
    campaigns_listed(&env, &[("555", "Summer Sale")]);
    let queued = with(
        with(
            live(),
            &["budget", "scheduledAmountMicros"],
            json!("3000000"),
        ),
        &["budget", "scheduledEffectiveTime"],
        json!("2026-12-03T05:00:00Z"),
    );
    env.transport
        .route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, queued);
    let imported = run_import(&env, &State::new()).await;
    assert_eq!(
        imported.sections["adCampaigns"]["summerSale"]["budget"]["amountMicros"],
        json!("3000000")
    );
    assert_eq!(imported.notes.len(), 1, "{:?}", imported.notes);
    let note = &imported.notes[0];
    assert_eq!(note.address, "adCampaigns.summerSale");
    assert_eq!(note.property, "budget.amountMicros");
    assert_eq!(
        note.text,
        "Roblox has \"5000000\" now and \"3000000\" queued (from 2026-12-03T05:00:00Z); rollout.yml gets the queued value"
    );
    // It is a note and not a skip: the property is brought in.
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);

    // Still queued: the plan sees the project's value queued, and has no change.
    let definitions = [campaign_kind()];
    let project_now = Value::Object(imported.sections.clone());
    let state = bound_by(&imported);
    let planned = run_plan(&env, &definitions, project_now.clone(), &state).await;
    assert!(!planned.has_changes(), "{:?}", planned.resources);
    // After midnight Roblox reads $3 and nothing queued: still no change, which is what the
    // eleventh reading found missing (the plan offered to raise it back to $5, which spends).
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}/555"),
        200,
        with(live(), &["budget", "amountMicros"], json!("3000000")),
    );
    let planned = run_plan(&env, &definitions, project_now, &state).await;
    assert!(!planned.has_changes(), "{:?}", planned.resources);
    assert!(
        planned
            .resources
            .iter()
            .all(|r| !crate::spends_money(&definitions[0], r))
    );
}

#[tokio::test]
async fn import_names_no_time_when_roblox_gives_none_and_no_note_when_nothing_is_queued() {
    let env = Env::new();
    campaigns_listed(&env, &[("555", "Summer Sale"), ("556", "Other Sale")]);
    env.transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}/555"),
        200,
        with(
            live(),
            &["budget", "scheduledAmountMicros"],
            json!("3000000"),
        ),
    );
    env.transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}/556"),
        200,
        with(live(), &["id"], json!("556")),
    );
    let imported = run_import(&env, &State::new()).await;
    assert_eq!(imported.notes.len(), 1, "{:?}", imported.notes);
    assert_eq!(imported.notes[0].address, "adCampaigns.summerSale");
    assert_eq!(
        imported.notes[0].text,
        "Roblox has \"5000000\" now and \"3000000\" queued; rollout.yml gets the queued value"
    );
    // The other campaign has nothing queued: its own amount is written, with no word said.
    assert_eq!(
        imported.sections["adCampaigns"]["otherSale"]["budget"]["amountMicros"],
        json!("5000000")
    );
}
