//! Round 14, fixes 1 and 3: a campaign's calls, and a change that cannot be judged.
//!
//! Fix 1 (the twelfth reading's finding 1): a pause goes first and alone, as it did, and a resume
//! goes last, after every other call the run makes for the campaign, and only if each of them was
//! made. A resume beside a call that was refused, or held, is held, and says why.
//!
//! Fix 3 (the twelfth reading's finding 5): a property marked `money` that the project sets and
//! whose live value is unknown (the campaign cannot be read, or its field is missing) is not
//! written, and the resource fails, so that the run does not pass.
//!
//! Nothing here is run against Roblox: every client is over a `RoutedTransport` with a `FakeClock`,
//! every store is a memory store, every response carries every field the kind reads, and every
//! request that is not a GET is checked with its exact body.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, HttpResponse, Method, Transport, TransportError};
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::Skipped;
use crate::testing::{RoutedClient, definition, routed_client};

const CAMPAIGN: &str = "ads-management/v1/campaigns/555";
const SPENDING: &str = "this spends money; pass --allow-spending";
/// What the built-in campaign says resuming first would do, as the reason of a held resume ends.
const RESUMING_FIRST: &str = "resuming first would spend on the old values";
const WHEN: &str = "2026-12-03T08:00:00Z";

/// Campaign 555 as Roblox reads it: started on 2026-11-01, no end date, $5 a day.
fn live(status: &str) -> Value {
    json!({
        "id": "555",
        "name": "Summer Sale",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2026-11-01T00:00:00Z", "durationInDays": 0},
        "status": status,
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "IMAGE_ONLY"},
        "deliveryStatus": "NOT_SERVING"
    })
}

/// What the project says of campaign 555: the live values, with the status it is given.
fn summer(status: &str) -> Value {
    json!({
        "name": "Summer Sale",
        "objective": "plays",
        "paymentType": "creditCard",
        "billingAccountId": "7",
        "budget": {"type": "daily", "amountMicros": "5000000"},
        "schedule": {"startTime": "2026-11-01T00:00:00Z", "durationInDays": 0},
        "status": status,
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

/// Roblox's answer to a request it refuses.
fn refusal(message: &str) -> Value {
    json!({"code": "FAILED_PRECONDITION", "message": message})
}

/// Campaign 555 after a cut of the budget to `amount`: Roblox keeps the running amount and queues
/// the lower one for midnight.
fn with_cut_queued(campaign: Value, amount: &str) -> Value {
    with(
        with(
            campaign,
            &["budget", "scheduledAmountMicros"],
            json!(amount),
        ),
        &["budget", "scheduledEffectiveTime"],
        json!(WHEN),
    )
}

fn bound() -> State {
    let mut state = State::new();
    state.bind("adCampaigns.summer", "555");
    state
}

fn options<'a>(allow_spending: bool) -> ApplyOptions<'a> {
    ApplyOptions {
        allow_purchases: false,
        allow_spending,
        publish: false,
        written_by: "test",
        written_at: "2026-12-02T00:00:00Z",
        lock_owner: "me",
        now: 1_000,
        lock_seconds: 600,
    }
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

    /// Campaign 555 as Roblox reads it now, and as it reads after a write; every PATCH is accepted.
    fn reads(&self, before: Value, after: Value) {
        self.transport
            .route_json_times(Method::Get, CAMPAIGN, 200, before, 1);
        self.transport.route_json(Method::Get, CAMPAIGN, 200, after);
        self.transport
            .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    }

    /// Campaign 555 as Roblox reads it each time it is read, in order: the plan's read first, then
    /// one for each read the run makes. The last answer is the answer from then on. Every PATCH is
    /// accepted.
    fn reads_in_order(&self, answers: Vec<Value>) {
        let last = answers.len().saturating_sub(1);
        for (at, answer) in answers.into_iter().enumerate() {
            if at == last {
                self.transport
                    .route_json(Method::Get, CAMPAIGN, 200, answer);
            } else {
                self.transport
                    .route_json_times(Method::Get, CAMPAIGN, 200, answer, 1);
            }
        }
        self.transport
            .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    }

    /// How many times the campaign was read.
    fn reads_made(&self) -> usize {
        self.transport
            .requests()
            .iter()
            .filter(|r| r.method == Method::Get)
            .count()
    }

    /// The bodies of the requests that are not GETs, in order, after checking that each is a PATCH
    /// of the campaign.
    fn writes(&self) -> Vec<Value> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .map(|r| {
                assert_eq!(r.method, Method::Patch, "{}", r.url);
                assert_eq!(r.url, format!("https://apis.roblox.com/{CAMPAIGN}"));
                match r.body {
                    Some(Body::Json(body)) => body,
                    other => panic!("expected a JSON body, found {other:?}"),
                }
            })
            .collect()
    }
}

fn sections(project: Value) -> Map<String, Value> {
    json!({"adCampaigns": {"summer": project}})
        .as_object()
        .cloned()
        .unwrap()
}

/// Apply `project` (the campaign's properties) to campaign 555, bound, through `client`.
async fn apply_over<T: Transport>(
    client: &rbx_web::client::Client<T, rbx_web::http::testing::FakeClock>,
    project: Value,
    allow_spending: bool,
) -> ApplyReport {
    apply_with_definitions(client, &[definition("adCampaign")], project, allow_spending).await
}

/// As `apply_over`, with the definitions the test gives.
async fn apply_with_definitions<T: Transport>(
    client: &rbx_web::client::Client<T, rbx_web::http::testing::FakeClock>,
    definitions: &[rollout_resources::Definition],
    project: Value,
    allow_spending: bool,
) -> ApplyReport {
    let sections = sections(project);
    let mut state = bound();
    apply(
        client,
        &ApplyInput {
            definitions,
            sections: &sections,
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(allow_spending),
        },
        &mut state,
        &mut None,
        &MemoryStore::new(),
    )
    .await
    .unwrap()
}

async fn run(env: &Env, project: Value, allow_spending: bool) -> ResourceResult {
    let report = apply_over(&env.client, project, allow_spending).await;
    report
        .resources
        .into_iter()
        .find(|r| r.address == "adCampaigns.summer")
        .unwrap()
}

fn held(r: &ResourceResult) -> Vec<(&str, &str)> {
    r.skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect()
}

/// A transport that refuses (400) a PATCH whose body names `field`, whatever else the same call
/// carries, as Roblox does for a budget under its minimum and for a schedule once a campaign has
/// started. The request is recorded all the same, and every other call is answered by the routes.
#[derive(Clone)]
struct Refuses {
    inner: RoutedTransport,
    field: &'static str,
    why: &'static str,
}

impl Transport for Refuses {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let response = self.inner.send(request).await?;
        let names_it = request.method == Method::Patch
            && matches!(&request.body, Some(Body::Json(body)) if body.get(self.field).is_some());
        if !names_it {
            return Ok(response);
        }
        Ok(HttpResponse {
            status: 400,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: serde_json::to_vec(&refusal(self.why)).unwrap(),
        })
    }
}

/// Apply over a transport that refuses what names `field`. The routes answer every other call.
async fn run_refusing(
    env: &Env,
    field: &'static str,
    why: &'static str,
    project: Value,
) -> ResourceResult {
    let client = crate::testing::client_over(
        Refuses {
            inner: env.transport.clone(),
            field,
            why,
        },
        rbx_web::client::CookiePolicy::Allow,
    );
    let report = apply_over(&client, project, true).await;
    report
        .resources
        .into_iter()
        .find(|r| r.address == "adCampaigns.summer")
        .unwrap()
}

// ------------------------------------------------------------------------- fix 1: a resume goes last

/// The twelfth reading's a1. A paused campaign that the project resumes and whose budget it cuts, in a
/// run given the flag. The resume was sent first, so the cut was sent to a campaign that was
/// running, and by Roblox's document a cut on a running campaign is applied at the next midnight:
/// the campaign ran on the old budget until then. The cut goes first, while the campaign is paused,
/// and the resume after it.
#[tokio::test]
async fn a_resume_beside_a_budget_cut_is_sent_after_the_cut() {
    let env = Env::new();
    let wanted = with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    // Roblox applies the cut at once to a campaign that is paused, so the read before the resume
    // (round 16: "a resume waits for its changes to be in effect") shows it, and the resume goes.
    // The read that confirms shows the campaign running, with the cut in effect.
    env.reads_in_order(vec![
        live("PAUSED"),
        with(
            live("PAUSED"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
        with(
            live("ACTIVE"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
    ]);
    let r = run(&env, wanted, true).await;
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["budget.amountMicros", "status"]);
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    assert_eq!(
        env.writes(),
        [
            json!({"budget": {"amountMicros": "3000000"}}),
            json!({"status": "ACTIVE"})
        ]
    );
}

/// The twelfth reading's a2. The same resume and cut, and Roblox refuses the cut (an amount under its
/// minimum). The resume was sent first and stood: the campaign ran again on $5 a day, the resource
/// failed, and every later run sent the cut again, refused, with the campaign running. Now the cut
/// is sent first, and its refusal ends the calls of the campaign: no resume is sent, and the report
/// says the resume was held, and why.
#[tokio::test]
async fn a_refused_cut_leaves_the_campaign_paused_and_says_why_the_resume_was_not_sent() {
    let env = Env::new();
    let wanted = with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("100000"),
    );
    env.reads(live("PAUSED"), live("PAUSED"));
    let r = run_refusing(
        &env,
        "budget",
        "budget.amountMicros is below the minimum campaign budget of 1000000",
        wanted,
    )
    .await;
    // Only the cut was sent. No resume went out.
    assert_eq!(
        env.writes(),
        [json!({"budget": {"amountMicros": "100000"}})]
    );
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    // The resource fails with the cut's refusal...
    let error = r.error.as_deref().unwrap();
    assert!(
        error.contains("below the minimum campaign budget"),
        "{error}"
    );
    // ...and the report says what was held, and why.
    assert_eq!(
        held(&r),
        [(
            "status",
            format!("the change to budget.amountMicros was not made, and {RESUMING_FIRST}")
                .as_str()
        )]
    );
    assert!(r.written.is_empty(), "{r:?}");
}

/// The twelfth reading's a3. A paused campaign that has started and has no end date, which the project resumes
/// and gives 14 days. Roblox allows a schedule change only before a campaign starts, so the schedule
/// is refused. The resume, sent first, stood: the campaign ran with no end date, though the project
/// said 14 days. Now no resume is sent.
#[tokio::test]
async fn a_refused_schedule_leaves_the_campaign_paused_and_says_why_the_resume_was_not_sent() {
    let env = Env::new();
    let wanted = with(summer("active"), &["schedule", "durationInDays"], json!(14));
    env.reads(live("PAUSED"), live("PAUSED"));
    let r = run_refusing(
        &env,
        "schedule",
        "schedule changes are only allowed before the campaign starts",
        wanted,
    )
    .await;
    assert_eq!(env.writes(), [json!({"schedule": {"durationInDays": 14}})]);
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert!(
        r.error
            .as_deref()
            .unwrap()
            .contains("only allowed before the campaign starts"),
        "{r:?}"
    );
    assert_eq!(
        held(&r),
        [(
            "status",
            format!("the change to schedule.durationInDays was not made, and {RESUMING_FIRST}")
                .as_str()
        )]
    );
}

/// A resume beside a call that is held (for want of the flag) is held too: a budget raise without
/// the flag, a name change and a resume. The name, which costs nothing, is sent; the raise and the
/// resume are held, and the resume says it was held for the raise.
#[tokio::test]
async fn a_resume_beside_a_held_call_is_held_and_the_rename_beside_them_goes() {
    let env = Env::new();
    let wanted = with(
        with(summer("active"), &["name"], json!("Autumn Sale")),
        &["budget", "amountMicros"],
        json!("8000000"),
    );
    env.reads(
        live("PAUSED"),
        with(live("PAUSED"), &["name"], json!("Autumn Sale")),
    );
    let r = run(&env, wanted, false).await;
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["name"]);
    assert_eq!(
        held(&r),
        [
            ("budget.amountMicros", SPENDING),
            (
                "status",
                format!("the change to budget.amountMicros was not made, and {RESUMING_FIRST}")
                    .as_str()
            )
        ]
    );
    assert_eq!(env.writes(), [json!({"name": "Autumn Sale"})]);
}

/// More than one change held: the resume names each.
#[tokio::test]
async fn a_resume_names_every_change_that_was_not_made() {
    let env = Env::new();
    let wanted = with(
        with(
            summer("active"),
            &["budget", "amountMicros"],
            json!("8000000"),
        ),
        &["autoReloadAdCreditEnabled"],
        json!(true),
    );
    // The budget and the automatic reload are one call, which is held as a whole.
    env.reads(live("PAUSED"), live("PAUSED"));
    let r = run(&env, wanted, false).await;
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(
        held(&r),
        [
            ("budget.amountMicros", SPENDING),
            ("autoReloadAdCreditEnabled", SPENDING),
            (
                "status",
                format!(
                    "the changes to budget.amountMicros and autoReloadAdCreditEnabled were not made, and {RESUMING_FIRST}"
                )
                .as_str()
            )
        ]
    );
    assert!(env.writes().is_empty());
}

/// A pause with other changes: the pause goes first and alone, as it did, and is not held up by
/// anything after it (a schedule that is refused, a budget that is held).
#[tokio::test]
async fn a_pause_beside_other_changes_goes_first_and_alone() {
    let env = Env::new();
    let wanted = with(
        with(
            with(summer("paused"), &["name"], json!("Autumn Sale")),
            &["budget", "amountMicros"],
            json!("8000000"),
        ),
        &["schedule", "durationInDays"],
        json!(14),
    );
    env.reads(
        live("ACTIVE"),
        with(
            with(
                with(live("PAUSED"), &["name"], json!("Autumn Sale")),
                &["budget", "amountMicros"],
                json!("8000000"),
            ),
            &["schedule", "durationInDays"],
            json!(14),
        ),
    );
    let r = run(&env, wanted, true).await;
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
    assert_eq!(
        env.writes(),
        [
            json!({"status": "PAUSED"}),
            json!({"budget": {"amountMicros": "8000000"}}),
            json!({"name": "Autumn Sale"}),
            json!({"schedule": {"durationInDays": 14}})
        ]
    );
}

/// A pause is sent whatever becomes of the calls after it, and is not reported as held for them.
#[tokio::test]
async fn a_pause_is_sent_when_the_schedule_beside_it_is_refused_and_nothing_is_held_for_it() {
    let env = Env::new();
    let wanted = with(summer("paused"), &["schedule", "durationInDays"], json!(14));
    env.reads(live("ACTIVE"), live("PAUSED"));
    let r = run_refusing(
        &env,
        "schedule",
        "schedule changes are only allowed before the campaign starts",
        wanted,
    )
    .await;
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert_eq!(r.written, ["status"]);
    assert!(r.skipped.is_empty(), "{r:?}");
    assert_eq!(
        env.writes(),
        [
            json!({"status": "PAUSED"}),
            json!({"schedule": {"durationInDays": 14}})
        ]
    );
}

/// A resume alone is one PATCH with the flag, and is held for the flag, with the flag's reason and
/// no other, without it: nothing earlier was left unmade.
#[tokio::test]
async fn a_resume_alone_is_one_patch_with_the_flag_and_held_for_the_flag_without_it() {
    let env = Env::new();
    env.reads(live("PAUSED"), live("ACTIVE"));
    let r = run(&env, summer("active"), true).await;
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["status"]);
    assert!(r.skipped.is_empty(), "{r:?}");
    assert_eq!(env.writes(), [json!({"status": "ACTIVE"})]);

    let env = Env::new();
    env.reads(live("PAUSED"), live("ACTIVE"));
    let r = run(&env, summer("active"), false).await;
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(held(&r), [("status", SPENDING)]);
    assert!(env.writes().is_empty());
}

/// A resume with a rename: the rename first, then the resume, which nothing was left unmade for.
#[tokio::test]
async fn a_resume_beside_a_rename_is_sent_after_it_and_is_not_held() {
    let env = Env::new();
    env.reads(
        live("PAUSED"),
        with(live("ACTIVE"), &["name"], json!("Autumn Sale")),
    );
    let r = run(
        &env,
        with(summer("active"), &["name"], json!("Autumn Sale")),
        true,
    )
    .await;
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["name", "status"]);
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    assert_eq!(
        env.writes(),
        [json!({"name": "Autumn Sale"}), json!({"status": "ACTIVE"})]
    );
}

/// A resume that is held for a rename that Roblox refuses: any call of the campaign counts, not
/// only the ones that limit spending.
#[tokio::test]
async fn a_resume_is_held_when_even_a_rename_beside_it_is_refused() {
    let env = Env::new();
    env.reads(live("PAUSED"), live("PAUSED"));
    let r = run_refusing(
        &env,
        "name",
        "name is too long",
        with(summer("active"), &["name"], json!("Autumn Sale")),
    )
    .await;
    assert_eq!(env.writes(), [json!({"name": "Autumn Sale"})]);
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert_eq!(
        held(&r),
        [(
            "status",
            format!("the change to name was not made, and {RESUMING_FIRST}").as_str()
        )]
    );
}

/// A campaign that is created with `status: active` is created, and then resumed by an update that
/// goes after anything else the update carries.
#[tokio::test]
async fn a_new_campaign_that_is_active_is_created_and_then_resumed() {
    let env = Env::new();
    env.transport.route_json(
        Method::Post,
        "ads-management/v1/campaigns",
        200,
        json!({"id": "555"}),
    );
    env.transport
        .route_json(Method::Get, CAMPAIGN, 200, live("ACTIVE"));
    env.transport
        .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let definitions = [definition("adCampaign")];
    let sections = sections(summer("active"));
    let mut state = State::new();
    let report = apply(
        &env.client,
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
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Created, "{r:?}");
    let writes: Vec<(Method, String)> = env
        .transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| {
            (
                r.method,
                r.url
                    .trim_start_matches("https://apis.roblox.com/")
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(
        writes,
        [
            (Method::Post, "ads-management/v1/campaigns".to_owned()),
            (Method::Patch, CAMPAIGN.to_owned())
        ]
    );
    let patch = env
        .transport
        .requests()
        .into_iter()
        .find(|r| r.method == Method::Patch)
        .unwrap();
    assert_eq!(patch.body, Some(Body::Json(json!({"status": "ACTIVE"}))));
}

// ------------------------------------------- round 16, fix 3: a resume waits for its changes to be in effect

/// What a held resume says it was held for, after the clauses: the definition's sentence, and that a
/// later run makes the call.
const HELD_FOR_LATER: &str =
    ", and resuming first would spend on the old values; a later run makes this call";

/// The thirteenth review's q2. A paused campaign that has started, which the project resumes and whose
/// budget it cuts. The cut is sent first, while the campaign is paused, and Roblox queues it all the
/// same: its document says a decrease on a running campaign is applied at the next midnight, and
/// does not say what it does for a paused one. The resume went all the same, and the campaign ran on
/// the old budget until midnight. Before the call that goes last, the item is read afresh, and the
/// call is made only if every change this run made is in effect.
#[tokio::test]
async fn a_cut_that_roblox_queues_holds_the_resume_and_says_when_it_takes_effect() {
    let env = Env::new();
    let wanted = with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    // The plan's read; the read before the resume, which shows the cut queued; and the read that
    // confirms the cut.
    env.reads_in_order(vec![
        live("PAUSED"),
        with_cut_queued(live("PAUSED"), "3000000"),
        with_cut_queued(live("PAUSED"), "3000000"),
    ]);
    let r = run(&env, wanted, true).await;
    // Only the cut was sent. No resume went out.
    assert_eq!(
        env.writes(),
        [json!({"budget": {"amountMicros": "3000000"}})]
    );
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["budget.amountMicros"]);
    // The report says what was held, and why: the cut is queued, and until when.
    assert_eq!(
        held(&r),
        [(
            "status",
            format!("the change to budget.amountMicros is queued until {WHEN}{HELD_FOR_LATER}")
                .as_str()
        )]
    );
    // The cut itself is confirmed, as a change Roblox applies later.
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    assert_eq!(r.notes.len(), 1, "{r:?}");
    assert_eq!(r.notes[0].name, "budget.amountMicros");
    assert!(r.error.is_none(), "{r:?}");
}

/// The same cut and resume, and Roblox applies the cut at once to a campaign that is paused: the
/// read before the resume shows the new budget, so the resume is sent. (Until round 16 this was the
/// only case: the resume was sent without looking.)
#[tokio::test]
async fn a_cut_that_takes_effect_at_once_lets_the_resume_go() {
    let env = Env::new();
    let wanted = with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    env.reads_in_order(vec![
        live("PAUSED"),
        with(
            live("PAUSED"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
        with(
            live("ACTIVE"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
    ]);
    let r = run(&env, wanted, true).await;
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["budget.amountMicros", "status"]);
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    assert_eq!(
        env.writes(),
        [
            json!({"budget": {"amountMicros": "3000000"}}),
            json!({"status": "ACTIVE"})
        ]
    );
    // The plan read, the read before the resume, and the read that confirms.
    assert_eq!(env.reads_made(), 3);
}

/// The read before the resume fails: nobody can say whether the cut is in effect, so the resume is
/// not sent, and the report says why.
#[tokio::test]
async fn a_read_that_fails_before_the_resume_holds_it() {
    let env = Env::new();
    let wanted = with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    env.transport
        .route_json_times(Method::Get, CAMPAIGN, 200, live("PAUSED"), 1);
    env.transport
        .route_json(Method::Get, CAMPAIGN, 500, json!({"message": "internal"}));
    env.transport
        .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let r = run(&env, wanted, true).await;
    assert_eq!(
        env.writes(),
        [json!({"budget": {"amountMicros": "3000000"}})]
    );
    let held = held(&r);
    assert_eq!(held.len(), 1, "{r:?}");
    assert_eq!(held[0].0, "status");
    assert!(
        held[0]
            .1
            .starts_with("the change to budget.amountMicros could not be read back ("),
        "{}",
        held[0].1
    );
    assert!(held[0].1.contains("HTTP 500"), "{}", held[0].1);
    assert!(held[0].1.ends_with(HELD_FOR_LATER), "{}", held[0].1);
    // The read that confirms the cut fails too, and says so: nothing says the cut is in effect.
    assert_eq!(r.unconfirmed.len(), 1, "{r:?}");
}

/// Roblox neither applies the cut nor queues it: the read before the resume shows the old budget and
/// nothing queued. The campaign would run on the old budget, so the resume is not sent.
#[tokio::test]
async fn a_cut_that_is_neither_applied_nor_queued_holds_the_resume() {
    let env = Env::new();
    let wanted = with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    env.reads_in_order(vec![live("PAUSED"), live("PAUSED"), live("PAUSED")]);
    let r = run(&env, wanted, true).await;
    assert_eq!(
        env.writes(),
        [json!({"budget": {"amountMicros": "3000000"}})]
    );
    assert_eq!(
        held(&r),
        [(
            "status",
            format!(
                "the change to budget.amountMicros is not in effect (Roblox has \"5000000\", not \"3000000\"){HELD_FOR_LATER}"
            )
            .as_str()
        )]
    );
}

/// A queued time that Roblox does not give is said as "for later".
#[tokio::test]
async fn a_queued_cut_with_no_time_is_said_to_be_queued_for_later() {
    let env = Env::new();
    let wanted = with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    let mut queued = with_cut_queued(live("PAUSED"), "3000000");
    queued["budget"]
        .as_object_mut()
        .unwrap()
        .remove("scheduledEffectiveTime");
    env.reads_in_order(vec![live("PAUSED"), queued.clone(), queued]);
    let r = run(&env, wanted, true).await;
    assert_eq!(
        held(&r),
        [(
            "status",
            format!("the change to budget.amountMicros is queued for later{HELD_FOR_LATER}")
                .as_str()
        )]
    );
}

/// The read is made only when this run wrote something that Roblox may apply later: a resume alone,
/// a rename and a resume, and a pause make no read before the call, so there is nothing for it to
/// fail.
#[tokio::test]
async fn nothing_is_read_before_a_resume_when_nothing_written_can_be_queued() {
    // A resume alone: the plan's read, and the read that confirms it.
    let env = Env::new();
    env.reads(live("PAUSED"), live("ACTIVE"));
    let r = run(&env, summer("active"), true).await;
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(env.writes(), [json!({"status": "ACTIVE"})]);
    assert_eq!(env.reads_made(), 2);

    // A rename and a resume: the same two reads.
    let env = Env::new();
    env.reads(
        live("PAUSED"),
        with(live("ACTIVE"), &["name"], json!("Autumn Sale")),
    );
    let r = run(
        &env,
        with(summer("active"), &["name"], json!("Autumn Sale")),
        true,
    )
    .await;
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(
        env.writes(),
        [json!({"name": "Autumn Sale"}), json!({"status": "ACTIVE"})]
    );
    assert_eq!(env.reads_made(), 2);
}

/// A change that was not made holds the resume as it did, and without a read: what holds it first
/// is the first thing said.
#[tokio::test]
async fn a_change_that_was_not_made_holds_the_resume_before_any_read_is_made() {
    let env = Env::new();
    let wanted = with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("100000"),
    );
    env.reads(live("PAUSED"), live("PAUSED"));
    let r = run_refusing(
        &env,
        "budget",
        "budget.amountMicros is below the minimum campaign budget of 1000000",
        wanted,
    )
    .await;
    assert_eq!(
        held(&r),
        [(
            "status",
            format!("the change to budget.amountMicros was not made, and {RESUMING_FIRST}")
                .as_str()
        )]
    );
    // The plan's read, and nothing between the refusal and the end of the run.
    assert_eq!(env.reads_made(), 1);
}

// ----------------------------- what an earlier run left queued (the thirteenth reading's q1)

/// Campaign 555, paused, as an earlier run left it: its budget cut from $5 to $3, which Roblox has
/// queued for midnight, so that it reads $5 with the $3 beside it.
fn left_queued() -> Value {
    with_cut_queued(live("PAUSED"), "3000000")
}

/// The project that resumes campaign 555 with the budget the earlier run cut it to.
fn resuming_at_three_dollars() -> Value {
    with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("3000000"),
    )
}

/// The thirteenth review's q1. An earlier run cut the budget of the running campaign from $5 to $3
/// (Roblox queued it for midnight, as its document says of a cut on a running campaign) and paused
/// it. Now the project resumes it. The plan reads the queued $3 as the project's value ("a change
/// Roblox applies later") and makes no change to the budget, so nothing was left unmade, and the
/// resume went: the campaign ran on $5 until midnight, and the run was green. The plan knows the cut
/// is queued, from the read it made, so the resume is held for it, with no read of its own.
#[tokio::test]
async fn a_cut_an_earlier_run_left_queued_holds_the_resume_without_another_read() {
    let env = Env::new();
    env.reads_in_order(vec![left_queued()]);
    let r = run(&env, resuming_at_three_dollars(), true).await;
    // Nothing was sent: there is no change to make but the resume, and it is held.
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(
        held(&r),
        [(
            "status",
            format!("the change to budget.amountMicros is queued until {WHEN}{HELD_FOR_LATER}")
                .as_str()
        )]
    );
    assert!(r.error.is_none() && r.unconfirmed.is_empty(), "{r:?}");
    // The plan's read, and no other: the campaign was not read again for this.
    assert_eq!(env.reads_made(), 1);
}

/// The same project and the same resume, once the cut has taken effect: Roblox reads $3 and nothing
/// is queued, so the resume is sent.
#[tokio::test]
async fn the_same_after_the_cut_took_effect_lets_the_resume_go() {
    let env = Env::new();
    env.reads(
        with(
            live("PAUSED"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
        with(
            live("ACTIVE"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
    );
    let r = run(&env, resuming_at_three_dollars(), true).await;
    assert_eq!(env.writes(), [json!({"status": "ACTIVE"})]);
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["status"]);
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    // The plan's read and the read that confirms the resume.
    assert_eq!(env.reads_made(), 2);
}

/// A rename beside the held resume is made: only the call that goes last waits.
#[tokio::test]
async fn a_rename_beside_a_resume_held_for_a_queued_cut_is_sent() {
    let env = Env::new();
    env.reads_in_order(vec![
        left_queued(),
        with(left_queued(), &["name"], json!("Autumn Sale")),
    ]);
    let wanted = with(resuming_at_three_dollars(), &["name"], json!("Autumn Sale"));
    let r = run(&env, wanted, true).await;
    assert_eq!(env.writes(), [json!({"name": "Autumn Sale"})]);
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["name"]);
    assert_eq!(
        held(&r),
        [(
            "status",
            format!("the change to budget.amountMicros is queued until {WHEN}{HELD_FOR_LATER}")
                .as_str()
        )]
    );
}

/// A pause is not a call that goes last, and never waits: whatever is queued, it is sent.
#[tokio::test]
async fn a_pause_is_sent_whatever_an_earlier_run_left_queued() {
    let env = Env::new();
    let running = with_cut_queued(live("ACTIVE"), "3000000");
    env.reads_in_order(vec![running, left_queued()]);
    let wanted = with(
        summer("paused"),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    let r = run(&env, wanted, true).await;
    assert_eq!(env.writes(), [json!({"status": "PAUSED"})]);
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert!(r.skipped.is_empty(), "{r:?}");
}

/// A resume alone is held for the flag first when it has none, as it always was: what the plan found
/// queued is said once the call would otherwise be made.
#[tokio::test]
async fn a_resume_without_the_flag_says_the_flag_first_whatever_is_queued() {
    let env = Env::new();
    env.reads_in_order(vec![left_queued()]);
    let r = run(&env, resuming_at_three_dollars(), false).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(held(&r), [("status", SPENDING)]);
}

/// A queued change that Roblox gives no time for is said to be queued for later.
#[tokio::test]
async fn a_cut_left_queued_with_no_time_is_said_to_be_queued_for_later() {
    let env = Env::new();
    let mut queued = left_queued();
    queued["budget"]
        .as_object_mut()
        .unwrap()
        .remove("scheduledEffectiveTime");
    env.reads_in_order(vec![queued]);
    let r = run(&env, resuming_at_three_dollars(), true).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(
        held(&r),
        [(
            "status",
            format!("the change to budget.amountMicros is queued for later{HELD_FOR_LATER}")
                .as_str()
        )]
    );
}

/// A queued value that is not the project's is a change, as it always was: the plan offers the
/// project's value, and the cut this run makes is read back before the resume.
#[tokio::test]
async fn a_queued_value_that_is_not_the_projects_is_a_change_the_run_makes_and_checks() {
    let env = Env::new();
    // Roblox has $2 queued; the project says $3, and resumes.
    let other = with_cut_queued(live("PAUSED"), "2000000");
    env.reads_in_order(vec![
        other,
        with(
            live("PAUSED"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
        with(
            live("ACTIVE"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
    ]);
    let r = run(&env, resuming_at_three_dollars(), true).await;
    assert_eq!(
        env.writes(),
        [
            json!({"budget": {"amountMicros": "3000000"}}),
            json!({"status": "ACTIVE"})
        ]
    );
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
}

// ----------------------------------------------------------- fix 3: a change that cannot be judged

/// The twelfth reading's r1. The project says the campaign is paused, and Roblox answers the read without
/// `status` (a field it renamed, say), or fails it outright. Read before write: nothing is sent.
/// But the run used to pass, with a warning, while the campaign the project says is paused kept
/// spending. The resource fails, with the reason.
#[tokio::test]
async fn a_pause_that_cannot_be_read_fails_the_resource_and_sends_nothing() {
    let wanted = json!({"name": "Summer Sale", "status": "paused"});
    for (label, status, body) in [
        (
            "status missing",
            200,
            json!({"id": "555", "name": "Summer Sale", "state": "ACTIVE"}),
        ),
        ("read fails", 500, json!({"message": "internal"})),
    ] {
        let env = Env::new();
        env.transport
            .route_json(Method::Get, CAMPAIGN, status, body);
        env.transport
            .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
        let report = apply_over(&env.client, wanted.clone(), false).await;
        let r = &report.resources[0];
        assert_eq!(r.outcome, Outcome::Failed, "{label}: {r:?}");
        assert!(!report.succeeded(), "{label}");
        let error = r.error.as_deref().unwrap();
        assert!(error.contains("status"), "{label}: {error}");
        assert!(
            error.contains("could not be read") || error.contains("500"),
            "{label}: {error}"
        );
        assert!(env.writes().is_empty(), "{label}");
    }
}

/// Either form of `money`: a property marked `true` that the project sets and cannot be read
/// fails the resource too, and a resume that cannot be judged is not sent.
#[tokio::test]
async fn a_money_property_of_either_form_that_cannot_be_read_fails_the_resource() {
    // The budget (`money: true`): the answer has no `budget`. The project sets one.
    let env = Env::new();
    let mut answer = live("PAUSED");
    answer.as_object_mut().unwrap().remove("budget");
    env.transport.route_json(Method::Get, CAMPAIGN, 200, answer);
    env.transport
        .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let report = apply_over(&env.client, summer("paused"), true).await;
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert!(
        r.error.as_deref().unwrap().contains("budget.amountMicros"),
        "{r:?}"
    );
    assert!(env.writes().is_empty());

    // The status (`money: [active]`), and the project resumes: nothing is sent, and the run fails.
    let env = Env::new();
    let mut answer = live("PAUSED");
    answer.as_object_mut().unwrap().remove("status");
    env.transport.route_json(Method::Get, CAMPAIGN, 200, answer);
    env.transport
        .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let report = apply_over(&env.client, summer("active"), true).await;
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert!(r.error.as_deref().unwrap().contains("status"), "{r:?}");
    assert!(env.writes().is_empty());
}

/// A property that is not marked `money` and cannot be read is skipped, as it always was: the run
/// does not fail for it.
#[tokio::test]
async fn a_property_that_commits_no_money_and_cannot_be_read_is_skipped_as_before() {
    let env = Env::new();
    let mut answer = live("PAUSED");
    answer.as_object_mut().unwrap().remove("name");
    env.transport.route_json(Method::Get, CAMPAIGN, 200, answer);
    env.transport
        .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let report = apply_over(&env.client, json!({"name": "Summer Sale"}), true).await;
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Unchanged, "{r:?}");
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(r.skipped.len(), 1, "{r:?}");
    assert_eq!(r.skipped[0].name, "name");
    assert!(r.error.is_none());
    assert!(env.writes().is_empty());
}

/// The rest of the resource goes on: a change that can be judged is made, and the resource fails
/// at the end for the one that could not.
#[tokio::test]
async fn what_can_be_judged_is_still_made_and_the_resource_fails_for_what_could_not_be() {
    let env = Env::new();
    let mut answer = live("PAUSED");
    answer.as_object_mut().unwrap().remove("status");
    env.transport
        .route_json_times(Method::Get, CAMPAIGN, 200, answer.clone(), 1);
    env.transport.route_json(
        Method::Get,
        CAMPAIGN,
        200,
        with(answer, &["name"], json!("Autumn Sale")),
    );
    env.transport
        .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let wanted = with(summer("paused"), &["name"], json!("Autumn Sale"));
    let report = apply_over(&env.client, wanted, false).await;
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert_eq!(r.written, ["name"]);
    assert!(r.error.as_deref().unwrap().contains("status"), "{r:?}");
    assert_eq!(env.writes(), [json!({"name": "Autumn Sale"})]);
}

// ------------------------------------------------- fix 2: money is judged by what is sent

/// The twelfth reading's b1, through the engine. A definition whose `status` has a second name for
/// `ACTIVE` (it is built by hand here, so that nothing the loader checks stands in the way: the
/// load now refuses such an enum). The project's `status: running` sends `ACTIVE`: it resumes the
/// campaign, and without the flag it must not, and the plan must say it commits money.
#[tokio::test]
async fn a_second_name_for_active_does_not_resume_a_campaign_without_the_flag() {
    let mut campaign = definition("adCampaign");
    let (_, status) = campaign
        .properties
        .iter_mut()
        .find(|(name, _)| name == "status")
        .unwrap();
    let rollout_resources::PropertyKind::Enum { values } = &mut status.kind else {
        panic!("status is an enum");
    };
    values.push(rollout_resources::EnumValue {
        name: "running".to_owned(),
        wire: "ACTIVE".to_owned(),
        number: None,
        read_only: false,
    });
    // The value chooses the resume, as a patch that adds it would have it.
    status.write_when.push((
        json!("running"),
        rollout_resources::WriteRef {
            target: "resume".to_owned(),
            pointer: "/status".to_owned(),
        },
    ));
    let definitions = [campaign];

    let env = Env::new();
    env.reads(live("PAUSED"), live("PAUSED"));
    let sections = sections(summer("running"));
    let state = bound();
    let planned = crate::testing::plan(
        &env.client,
        &crate::PlanInput {
            definitions: &definitions,
            sections: &sections,
            state: &state,
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    let resource = &planned.resources[0];
    assert_eq!(resource.changes.len(), 1, "{resource:?}");
    assert!(
        crate::spends_money(&definitions[0], resource),
        "{resource:?}"
    );
    assert_eq!(
        crate::money_changes(&definitions[0], resource)
            .iter()
            .map(|change| change.name)
            .collect::<Vec<_>>(),
        ["status"]
    );

    // Applied without the flag it is held, with the reason, and nothing is sent.
    let report = apply_with_definitions(&env.client, &definitions, summer("running"), false).await;
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(held(r), [("status", SPENDING)]);
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

// ------------------------------------------- what the plan says of what could not be judged

/// The plan of `sections` over `definitions`, with `address` bound to 555.
async fn plan_of(
    env: &Env,
    definitions: &[rollout_resources::Definition],
    sections: &Map<String, Value>,
    address: &str,
) -> crate::Plan {
    let mut state = State::new();
    state.bind(address, "555");
    crate::testing::plan(
        &env.client,
        &crate::PlanInput {
            definitions,
            sections,
            state: &state,
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn the_plan_names_what_could_not_be_judged_counts_it_and_says_so_in_its_json() {
    let definitions = [definition("adCampaign")];
    let wanted = sections(summer("paused"));
    // `status` is not in the answer: it commits money, the project sets it, and it cannot be judged.
    let env = Env::new();
    let mut answer = live("PAUSED");
    answer.as_object_mut().unwrap().remove("status");
    env.transport.route_json(Method::Get, CAMPAIGN, 200, answer);
    let planned = plan_of(&env, &definitions, &wanted, "adCampaigns.summer").await;
    let resource = &planned.resources[0];
    let unread = Skipped {
        name: "status".to_owned(),
        reason: "the live value could not be read".to_owned(),
    };
    assert_eq!(resource.unjudged, std::slice::from_ref(&unread));
    // It is a skip too, as it always was.
    assert!(resource.skipped.contains(&unread), "{resource:?}");
    assert_eq!(planned.unjudged_resources(), 1);
    assert!(!planned.has_changes());
    assert_eq!(
        planned.to_json()["resources"][0]["unjudged"],
        json!([{"name": "status", "reason": "the live value could not be read"}])
    );
    assert!(
        resource
            .unjudged_message()
            .unwrap()
            .starts_with("a change that commits money could not be judged, and nothing was sent for it: status (the live value could not be read)."),
        "{:?}",
        resource.unjudged_message()
    );

    // A campaign that can be read has nothing unjudged, and its JSON has no such key.
    let env = Env::new();
    env.transport
        .route_json(Method::Get, CAMPAIGN, 200, live("PAUSED"));
    let planned = plan_of(&env, &definitions, &wanted, "adCampaigns.summer").await;
    assert!(planned.resources[0].unjudged.is_empty());
    assert_eq!(planned.unjudged_resources(), 0);
    assert!(planned.to_json()["resources"][0].get("unjudged").is_none());
}

/// A refused call and a change that could not be judged are both said, the refusal first.
#[tokio::test]
async fn a_refused_call_and_a_change_that_could_not_be_judged_are_both_in_the_error() {
    let env = Env::new();
    let mut answer = live("PAUSED");
    answer.as_object_mut().unwrap().remove("status");
    env.transport.route_json(Method::Get, CAMPAIGN, 200, answer);
    env.transport
        .route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let r = run_refusing(
        &env,
        "name",
        "name is too long",
        with(summer("paused"), &["name"], json!("Autumn Sale")),
    )
    .await;
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    let error = r.error.as_deref().unwrap();
    let refused = error.find("name is too long").unwrap();
    let unjudged = error
        .find("a change that commits money could not be judged")
        .unwrap();
    assert!(refused < unjudged, "{error}");
    assert_eq!(env.writes(), [json!({"name": "Autumn Sale"})]);
}

// ----------------------------------- stand-in kinds: what no campaign has, and what it does

/// A kind that can be replaced and has a property that commits money.
const WIDGET: &str = r#"
kind: widget
section: widgets
parent: experience
label:
  from: item:/name
list:
  op: GET apis/ads-management/v1/campaigns
  params: { targetUniverseIds: $experience.id }
  items: /campaigns
  id: /id
read:
  main:
    op: GET apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
create:
  op: POST apis/ads-management/v1/campaigns
  body: json
  id: /id
update:
  main:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
properties:
  name:
    type: string
    read: main:/name
    recreate: true
    write: [create:/name, main:/name]
  budget.amountMicros:
    type: string
    read: main:/budget/amountMicros
    money: true
    write: [create:/budget/amountMicros, main:/budget/amountMicros]
"#;

/// A replacement writes every value the project sets to the new item, whatever the old one held,
/// so a money property of the old item that could not be read judges nothing, and fails nothing.
#[tokio::test]
async fn a_replacement_has_nothing_unjudged_since_the_old_item_is_not_what_is_judged() {
    let widget = rollout_resources::Definition::from_yaml_str(WIDGET).unwrap();
    let definitions = [widget];
    let sections =
        json!({"widgets": {"w": {"name": "New", "budget": {"amountMicros": "5000000"}}}})
            .as_object()
            .cloned()
            .unwrap();
    // The old item has a name and no budget the project could compare with.
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        CAMPAIGN,
        200,
        json!({"id": "555", "name": "Old"}),
    );
    let planned = plan_of(&env, &definitions, &sections, "widgets.w").await;
    let resource = &planned.resources[0];
    assert_eq!(
        resource.action,
        crate::plan::Action::Replace,
        "{resource:?}"
    );
    assert!(resource.unjudged.is_empty(), "{resource:?}");
    // The skip is still said: nothing was compared.
    assert_eq!(resource.skipped.len(), 1, "{resource:?}");
    assert_eq!(resource.skipped[0].name, "budget.amountMicros");
    assert_eq!(planned.unjudged_resources(), 0);

    // With the name as it is, nothing is replaced, and the budget cannot be judged.
    let same = json!({"widgets": {"w": {"name": "Old", "budget": {"amountMicros": "5000000"}}}})
        .as_object()
        .cloned()
        .unwrap();
    let planned = plan_of(&env, &definitions, &same, "widgets.w").await;
    let resource = &planned.resources[0];
    assert_eq!(resource.action, crate::plan::Action::None, "{resource:?}");
    assert_eq!(resource.unjudged.len(), 1, "{resource:?}");
    assert_eq!(resource.unjudged[0].name, "budget.amountMicros");
}

/// A kind whose first call has a follow-up that cannot be completed, and whose second goes after
/// every other call.
const CHAIN: &str = r#"
kind: chain
section: chains
parent: experience
label:
  from: item:/name
list:
  op: GET apis/ads-management/v1/campaigns
  params: { targetUniverseIds: $experience.id }
  items: /campaigns
  id: /id
read:
  main:
    op: GET apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
update:
  first:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
    then:
      op: PATCH apis/ads-management/v1/campaigns/{id}
      params: { id: $id }
      body: json
      fixed:
        /name: $response:/nope
  last:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
    after-all: going last waits for the follow-up
properties:
  name:
    type: string
    read: main:/name
    write: first:/name
  status:
    type: string
    read: main:/status
    write: last:/status
"#;

/// A call that stops the calls in any way holds the call that goes last, and says so: here the first
/// call is made, and the follow-up it asks for cannot be built from its answer.
#[tokio::test]
async fn a_follow_up_that_cannot_be_completed_holds_the_call_that_goes_last() {
    let chain = rollout_resources::Definition::from_yaml_str(CHAIN).unwrap();
    let definitions = [chain];
    let sections = json!({"chains": {"c": {"name": "New", "status": "B"}}})
        .as_object()
        .cloned()
        .unwrap();
    let mut state = State::new();
    state.bind("chains.c", "555");
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        CAMPAIGN,
        200,
        json!({"id": "555", "name": "Old", "status": "A"}),
    );
    transport.route_json(Method::Patch, CAMPAIGN, 200, json!({}));
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &definitions,
            sections: &sections,
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(false),
        },
        &mut state,
        &mut None,
        &MemoryStore::new(),
    )
    .await
    .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert!(
        r.error
            .as_deref()
            .unwrap()
            .contains("The change may be half done"),
        "{r:?}"
    );
    assert_eq!(
        held(r),
        [(
            "status",
            "the change to name was not made, and going last waits for the follow-up"
        )]
    );
    // Only the first call was sent, and its follow-up was never built.
    let writes: Vec<Value> = transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| match r.body {
            Some(Body::Json(body)) => body,
            other => panic!("expected a JSON body, found {other:?}"),
        })
        .collect();
    assert_eq!(writes, [json!({"name": "New"})]);
}

// ------------------------------------ a resume waits for what could not be judged, too

/// Campaign 555 paused, with the budget's type and no amount: a cut of the budget, which commits
/// money, cannot be judged.
fn paused_with_no_budget_amount() -> Value {
    let mut answer = live("PAUSED");
    answer["budget"]
        .as_object_mut()
        .unwrap()
        .remove("amountMicros");
    answer
}

/// A resume beside a budget cut whose live budget cannot be read. The cut is not a call (nothing is
/// sent for what cannot be read), so nothing was left unmade, and the resume went ahead on whatever
/// budget the campaign has: the first finding again. It is held, for the property that could not be
/// judged, and the resource fails for it.
#[tokio::test]
async fn a_resume_beside_a_budget_cut_that_could_not_be_judged_is_held_and_the_resource_fails() {
    let env = Env::new();
    env.reads(
        paused_with_no_budget_amount(),
        paused_with_no_budget_amount(),
    );
    let wanted = with(
        summer("active"),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    let r = run(&env, wanted, true).await;
    // No resume was sent, and nothing else was.
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert_eq!(
        held(&r),
        [
            ("budget.amountMicros", "the live value could not be read"),
            (
                "status",
                format!("budget.amountMicros could not be judged, and {RESUMING_FIRST}").as_str()
            )
        ]
    );
    assert!(r.written.is_empty(), "{r:?}");
    let error = r.error.as_deref().unwrap();
    assert!(
        error.starts_with(
            "a change that commits money could not be judged, and nothing was sent for it: budget.amountMicros (the live value could not be read)."
        ),
        "{error}"
    );
}

/// Several properties that could not be judged are named together, and a change that was not made is
/// named beside them: each is a reason to wait.
#[tokio::test]
async fn a_resume_names_what_was_not_made_and_what_could_not_be_judged() {
    let env = Env::new();
    env.reads(
        paused_with_no_budget_amount(),
        paused_with_no_budget_amount(),
    );
    // The rename is refused: it was not made. The budget cannot be judged.
    let wanted = with(
        with(
            summer("active"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
        &["name"],
        json!("Autumn Sale"),
    );
    let r = run_refusing(&env, "name", "name is too long", wanted).await;
    assert_eq!(env.writes(), [json!({"name": "Autumn Sale"})]);
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert_eq!(
        held(&r),
        [
            ("budget.amountMicros", "the live value could not be read"),
            (
                "status",
                format!(
                    "the change to name was not made, budget.amountMicros could not be judged, and {RESUMING_FIRST}"
                )
                .as_str()
            )
        ]
    );
    // Both are in the error, the refusal first.
    let error = r.error.as_deref().unwrap();
    let refused = error.find("name is too long").unwrap();
    let unjudged = error
        .find("a change that commits money could not be judged")
        .unwrap();
    assert!(refused < unjudged, "{error}");
}

#[tokio::test]
async fn a_resume_names_every_property_that_could_not_be_judged() {
    let env = Env::new();
    // Neither the budget's amount nor the schedule can be read.
    let mut answer = paused_with_no_budget_amount();
    answer.as_object_mut().unwrap().remove("schedule");
    env.reads(answer.clone(), answer);
    let wanted = with(
        with(
            summer("active"),
            &["budget", "amountMicros"],
            json!("3000000"),
        ),
        &["schedule", "durationInDays"],
        json!(14),
    );
    let r = run(&env, wanted, true).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    let status = r
        .skipped
        .iter()
        .find(|s| s.name == "status")
        .unwrap_or_else(|| panic!("the resume was not held: {r:?}"));
    assert_eq!(
        status.reason,
        format!(
            "budget.amountMicros, schedule.startTime and schedule.durationInDays could not be judged, and {RESUMING_FIRST}"
        )
    );
}

/// A pause is not held by what could not be judged: it is the call that goes first, and saves
/// money. The resource still fails for the budget it could not read.
#[tokio::test]
async fn a_pause_beside_a_change_that_could_not_be_judged_is_still_sent() {
    let env = Env::new();
    let mut answer = live("ACTIVE");
    answer["budget"]
        .as_object_mut()
        .unwrap()
        .remove("amountMicros");
    env.reads(answer.clone(), with(answer, &["status"], json!("PAUSED")));
    let wanted = with(
        summer("paused"),
        &["budget", "amountMicros"],
        json!("3000000"),
    );
    let r = run(&env, wanted, true).await;
    assert_eq!(env.writes(), [json!({"status": "PAUSED"})]);
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert_eq!(r.written, ["status"]);
    assert!(held(&r).iter().all(|(name, _)| *name != "status"), "{r:?}");
}
