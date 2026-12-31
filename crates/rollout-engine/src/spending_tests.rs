//! Tests for the guard on spending money ("A guard on spending" in `docs/13`), through the engine:
//! what apply skips without `allow_spending` and sends with it, what the plan says would commit
//! money, and that the guard and the guard on Robux are two.
//!
//! The kind is written inline over the pinned spec's advertising operations: a stand-in for any
//! kind whose create or whose properties commit money. Every client is over a `RoutedTransport`
//! with a `FakeClock` and every store is a memory store. Every test that applies checks that each
//! request that is not a GET is one it expected, with its exact body.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan};
use crate::testing::{RoutedClient, routed_client};

const ROOT: &str = "ads-management/v1/campaigns";

/// A campaign-like kind. The create spends money by its own key; `main` carries what costs nothing
/// and `money` what does.
const SPEND: &str = r#"
kind: spend
section: spends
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
  spends-money: true
  fixed: { /targetUniverseId: $experience.id }
update:
  main:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
  money:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
properties:
  name:
    type: string
    read: main:/name
    write: [create:/name, main:/name]
  objective:
    type: string
    read: main:/objective
    write: create:/objective
  paymentType:
    type: string
    read: main:/paymentType
    write: create:/paymentType
  budget.type:
    type: string
    read: main:/budget/type
    write: create:/budget/type
  budget.amountMicros:
    type: string
    read: main:/budget/amountMicros
    money: true
    write: [create:/budget/amountMicros, money:/budget/amountMicros]
  schedule.startTime:
    type: time
    read: main:/schedule/startTime
    write: create:/schedule/startTime
  schedule.durationInDays:
    type: integer
    read: main:/schedule/durationInDays
    write: create:/schedule/durationInDays
  creativeAssetIds:
    type: json
    read: main:/creativeAssetIds
    write: create:/creativeAssetIds
  autoReloadAdCreditEnabled:
    type: boolean
    read: main:/autoReloadAdCreditEnabled
    money: true
    write: [create:/autoReloadAdCreditEnabled, money:/autoReloadAdCreditEnabled]
"#;

const SPENDING_REASON: &str = "this spends money; pass --allow-spending";
const PURCHASE_REASON: &str = "creating this can cost Robux; pass --allow-purchases";

fn spend() -> Definition {
    Definition::from_yaml_str(SPEND).unwrap()
}

fn with(from: &str, to: &str) -> Definition {
    assert!(SPEND.contains(from), "`{from}` is not in the definition");
    Definition::from_yaml_str(&SPEND.replacen(from, to, 1)).unwrap()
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
                .map(|(method, url, _)| format!("{method} https://apis.roblox.com/{url}"))
                .collect::<Vec<_>>()
        );
        for (request, (_, url, body)) in writes.iter().zip(expected) {
            match request.body.as_ref() {
                Some(Body::Json(found)) => assert_eq!(found, body, "{url}"),
                other => panic!("{url}: expected a JSON body, found {other:?}"),
            }
        }
        self.assert_matched();
    }
}

fn options<'a>(allow_purchases: bool, allow_spending: bool) -> ApplyOptions<'a> {
    ApplyOptions {
        allow_purchases,
        allow_spending,
        publish: false,
        written_by: "test",
        written_at: "2026-12-01T00:00:00Z",
        lock_owner: "me",
        now: 1_000,
        lock_seconds: 600,
    }
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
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
    flags: (bool, bool),
) -> Applied {
    let sections = sections(project);
    let input = ApplyInput {
        definitions,
        sections: &sections,
        universe: "100",
        project_dir: Path::new("unused"),
        other_tables: &[],
        unknown_tables: &[],
        options: options(flags.0, flags.1),
    };
    let store = MemoryStore::new();
    let mut state = state;
    let mut version = None;
    let report = apply(&env.client, &input, &mut state, &mut version, &store)
        .await
        .unwrap();
    Applied { report, state }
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

fn bound(address: &str, id: &str) -> State {
    let mut state = State::new();
    state.bind(address, id);
    state
}

/// A campaign as Roblox reads it, with every field the inline kind reads.
fn campaign(name: &str, amount: &str) -> Value {
    json!({
        "id": "555",
        "name": name,
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "budget": {"type": "DAILY", "amountMicros": amount},
        "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
        "creativeAssetIds": ["111"],
        "autoReloadAdCreditEnabled": false
    })
}

/// Everything a new campaign needs, as the project writes it.
fn new_campaign() -> Value {
    json!({
        "name": "Summer",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
        "creativeAssetIds": ["111"]
    })
}

fn project(campaign: Value) -> Value {
    json!({"spends": {"summer": campaign}})
}

fn read_route(env: &Env, amount: &str) {
    env.transport.route_json(
        Method::Get,
        &format!("{ROOT}/555"),
        200,
        campaign("Summer", amount),
    );
}

// ------------------------------------------------------------------ creating

#[tokio::test]
async fn a_create_that_spends_money_is_skipped_without_the_flag_and_sends_nothing() {
    let env = Env::new();
    let applied = run_apply(
        &env,
        &[spend()],
        project(new_campaign()),
        State::new(),
        (false, false),
    )
    .await;
    let r = result(&applied, "spends.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "(create)");
    assert_eq!(r.skipped[0].reason, SPENDING_REASON);
    assert!(r.error.is_none() && r.written.is_empty());
    // Nothing was sent, and nothing is recorded as created or as started.
    assert!(env.transport.requests().is_empty());
    assert!(applied.state.resources.is_empty());
    assert!(!applied.state.is_pending("spends.summer"));
    // A skip is not a failure: apply's exit code is the same as for any other skip.
    assert!(applied.report.succeeded());
}

#[tokio::test]
async fn a_create_that_spends_money_is_sent_with_the_flag_exactly_as_planned() {
    let env = Env::new();
    env.transport
        .route_json(Method::Post, ROOT, 200, json!({"id": "555"}));
    read_route(&env, "5000000");
    let applied = run_apply(
        &env,
        &[spend()],
        project(new_campaign()),
        State::new(),
        (false, true),
    )
    .await;
    let r = result(&applied, "spends.summer");
    assert_eq!(r.outcome, Outcome::Created, "{r:?}");
    assert_eq!(r.id.as_deref(), Some("555"));
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    assert_eq!(applied.state.resource("spends.summer").unwrap().id, "555");
    env.assert_writes(&[(
        Method::Post,
        ROOT,
        json!({
            "targetUniverseId": "100",
            "name": "Summer",
            "objective": "PLAYS",
            "paymentType": "CREDIT_CARD",
            "budget": {"type": "DAILY", "amountMicros": "5000000"},
            "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
            "creativeAssetIds": ["111"]
        }),
    )]);
}

#[tokio::test]
async fn a_create_that_carries_a_money_property_is_guarded_even_when_its_target_is_not_marked() {
    // The target says nothing; the budget the create carries is a money property, and that is
    // enough.
    let unmarked = with("  spends-money: true\n", "");
    let env = Env::new();
    let applied = run_apply(
        &env,
        std::slice::from_ref(&unmarked),
        project(new_campaign()),
        State::new(),
        (false, false),
    )
    .await;
    let r = result(&applied, "spends.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped[0].reason, SPENDING_REASON);
    assert!(env.transport.requests().is_empty());
}

// ------------------------------------------------------------------ changing

#[tokio::test]
async fn a_change_to_a_money_property_is_skipped_without_the_flag_and_sent_alone_with_it() {
    // Without the flag: the budget is a change, and nothing is sent.
    let env = Env::new();
    read_route(&env, "5000000");
    let mut changed = new_campaign();
    changed["budget"]["amountMicros"] = json!("7000000");
    let applied = run_apply(
        &env,
        &[spend()],
        project(changed.clone()),
        bound("spends.summer", "555"),
        (false, false),
    )
    .await;
    let r = result(&applied, "spends.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "budget.amountMicros");
    assert_eq!(r.skipped[0].reason, SPENDING_REASON);
    assert!(r.written.is_empty() && r.error.is_none());
    env.assert_writes(&[]);

    // With it: one call, carrying the budget and nothing else.
    let env = Env::new();
    env.transport.route_json_times(
        Method::Get,
        &format!("{ROOT}/555"),
        200,
        campaign("Summer", "5000000"),
        1,
    );
    env.transport.route_json(
        Method::Get,
        &format!("{ROOT}/555"),
        200,
        campaign("Summer", "7000000"),
    );
    env.transport
        .route_json(Method::Patch, &format!("{ROOT}/555"), 200, json!({}));
    let applied = run_apply(
        &env,
        &[spend()],
        project(changed),
        bound("spends.summer", "555"),
        (false, true),
    )
    .await;
    let r = result(&applied, "spends.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["budget.amountMicros"]);
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    env.assert_writes(&[(
        Method::Patch,
        &format!("{ROOT}/555"),
        json!({"budget": {"amountMicros": "7000000"}}),
    )]);
}

#[tokio::test]
async fn a_change_that_spends_nothing_goes_through_without_the_flag() {
    let env = Env::new();
    env.transport.route_json_times(
        Method::Get,
        &format!("{ROOT}/555"),
        200,
        campaign("Summer", "5000000"),
        1,
    );
    env.transport.route_json(
        Method::Get,
        &format!("{ROOT}/555"),
        200,
        campaign("Autumn", "5000000"),
    );
    env.transport
        .route_json(Method::Patch, &format!("{ROOT}/555"), 200, json!({}));
    let mut renamed = new_campaign();
    renamed["name"] = json!("Autumn");
    renamed["budget"]["amountMicros"] = json!("5000000");
    let applied = run_apply(
        &env,
        &[spend()],
        project(renamed),
        bound("spends.summer", "555"),
        (false, false),
    )
    .await;
    let r = result(&applied, "spends.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["name"]);
    assert!(r.skipped.is_empty(), "{r:?}");
    env.assert_writes(&[(
        Method::Patch,
        &format!("{ROOT}/555"),
        json!({"name": "Autumn"}),
    )]);
}

#[tokio::test]
async fn a_free_change_and_a_costly_one_in_separate_calls_are_held_apart() {
    // `main` carries the name and `money` the budget: without the flag the first is sent and the
    // second is skipped, so the resource is updated in part and says what it left.
    let env = Env::new();
    env.transport.route_json_times(
        Method::Get,
        &format!("{ROOT}/555"),
        200,
        campaign("Summer", "5000000"),
        1,
    );
    env.transport.route_json(
        Method::Get,
        &format!("{ROOT}/555"),
        200,
        campaign("Autumn", "5000000"),
    );
    env.transport
        .route_json(Method::Patch, &format!("{ROOT}/555"), 200, json!({}));
    let mut both = new_campaign();
    both["name"] = json!("Autumn");
    both["budget"]["amountMicros"] = json!("9000000");
    let applied = run_apply(
        &env,
        &[spend()],
        project(both),
        bound("spends.summer", "555"),
        (false, false),
    )
    .await;
    let r = result(&applied, "spends.summer");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["name"]);
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "budget.amountMicros");
    assert_eq!(r.skipped[0].reason, SPENDING_REASON);
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    env.assert_writes(&[(
        Method::Patch,
        &format!("{ROOT}/555"),
        json!({"name": "Autumn"}),
    )]);
    assert!(applied.report.succeeded());
}

// ------------------------------------------------------------ two guards

#[tokio::test]
async fn the_guard_on_spending_and_the_guard_on_robux_are_two() {
    let both = with(
        "  spends-money: true\n",
        "  spends-money: true\n  costs-robux: true\n",
    );
    for (flags, reason) in [
        // The purchases flag does not stand for the spending one, nor the reverse.
        ((true, false), SPENDING_REASON),
        ((false, true), PURCHASE_REASON),
        ((false, false), PURCHASE_REASON),
    ] {
        let env = Env::new();
        let applied = run_apply(
            &env,
            std::slice::from_ref(&both),
            project(new_campaign()),
            State::new(),
            flags,
        )
        .await;
        let r = result(&applied, "spends.summer");
        assert_eq!(r.outcome, Outcome::Skipped, "{flags:?}: {r:?}");
        assert_eq!(r.skipped[0].reason, reason, "{flags:?}");
        assert!(env.transport.requests().is_empty(), "{flags:?}");
    }
    let env = Env::new();
    env.transport
        .route_json(Method::Post, ROOT, 200, json!({"id": "555"}));
    read_route(&env, "5000000");
    let applied = run_apply(
        &env,
        std::slice::from_ref(&both),
        project(new_campaign()),
        State::new(),
        (true, true),
    )
    .await;
    assert_eq!(result(&applied, "spends.summer").outcome, Outcome::Created);
}

#[tokio::test]
async fn a_replacement_that_spends_money_is_guarded_as_a_creation_is_and_the_old_item_stands() {
    let replacing = with(
        "  objective:\n    type: string\n",
        "  objective:\n    type: string\n    recreate: true\n",
    );
    let mut changed = new_campaign();
    changed["objective"] = json!("ENGAGEMENT");
    let env = Env::new();
    read_route(&env, "5000000");
    let applied = run_apply(
        &env,
        std::slice::from_ref(&replacing),
        project(changed),
        bound("spends.summer", "555"),
        (false, false),
    )
    .await;
    let r = result(&applied, "spends.summer");
    assert_eq!(r.outcome, Outcome::Skipped, "{r:?}");
    assert_eq!(r.skipped[0].name, "(create)");
    assert_eq!(r.skipped[0].reason, SPENDING_REASON);
    // The new campaign was not made and the old one was not touched.
    assert_eq!(applied.state.resource("spends.summer").unwrap().id, "555");
    env.assert_writes(&[]);
}

// -------------------------------------------------------------------- the plan

#[tokio::test]
async fn the_plan_has_the_create_whatever_the_flags_and_says_which_properties_commit_money() {
    let env = Env::new();
    let definitions = [spend()];
    let mut project_value = new_campaign();
    project_value["autoReloadAdCreditEnabled"] = json!(true);
    let planned = run_plan(&env, &definitions, project(project_value), &State::new()).await;
    let create = resource(&planned, "spends.summer");
    assert_eq!(create.action, Action::Create);
    assert!(crate::spends_money(&definitions[0], create));
    let money: Vec<&str> = crate::money_changes(&definitions[0], create)
        .iter()
        .map(|change| change.name)
        .collect();
    assert_eq!(money, ["budget.amountMicros", "autoReloadAdCreditEnabled"]);
    assert!(env.transport.requests().is_empty());
}

#[tokio::test]
async fn an_update_commits_money_only_through_a_changed_money_property() {
    let definitions = [spend()];
    // The name changes and the budget does not: nothing is committed.
    let env = Env::new();
    read_route(&env, "5000000");
    let mut renamed = new_campaign();
    renamed["name"] = json!("Autumn");
    let planned = run_plan(
        &env,
        &definitions,
        project(renamed),
        &bound("spends.summer", "555"),
    )
    .await;
    let update = resource(&planned, "spends.summer");
    assert_eq!(update.action, Action::Update);
    assert!(!crate::spends_money(&definitions[0], update));
    assert!(crate::money_changes(&definitions[0], update).is_empty());

    // The budget changes: that is a commitment, and it is the only one.
    let env = Env::new();
    read_route(&env, "5000000");
    let mut raised = new_campaign();
    raised["budget"]["amountMicros"] = json!("8000000");
    let planned = run_plan(
        &env,
        &definitions,
        project(raised),
        &bound("spends.summer", "555"),
    )
    .await;
    let update = resource(&planned, "spends.summer");
    assert!(crate::spends_money(&definitions[0], update));
    let money = crate::money_changes(&definitions[0], update);
    assert_eq!(money.len(), 1);
    assert_eq!(money[0].name, "budget.amountMicros");
    assert_eq!(money[0].value, &json!("8000000"));
}

#[tokio::test]
async fn nothing_to_do_and_a_removal_commit_nothing() {
    let definitions = [spend()];
    let env = Env::new();
    read_route(&env, "5000000");
    let planned = run_plan(
        &env,
        &definitions,
        project(new_campaign()),
        &bound("spends.summer", "555"),
    )
    .await;
    let same = resource(&planned, "spends.summer");
    assert_eq!(same.action, Action::None, "{same:?}");
    assert!(!crate::spends_money(&definitions[0], same));

    let env = Env::new();
    let planned = run_plan(
        &env,
        &definitions,
        json!({}),
        &bound("spends.summer", "555"),
    )
    .await;
    let removal = resource(&planned, "spends.summer");
    assert_eq!(removal.action, Action::Remove);
    assert!(!crate::spends_money(&definitions[0], removal));
}

#[tokio::test]
async fn a_create_the_plan_skips_commits_nothing() {
    // Without the amount the spec requires, the plan holds the create back: nothing would be sent.
    let definitions = [spend()];
    let env = Env::new();
    let mut thin = new_campaign();
    thin["budget"] = json!({"type": "DAILY"});
    let planned = run_plan(&env, &definitions, project(thin), &State::new()).await;
    let held = resource(&planned, "spends.summer");
    assert_eq!(held.action, Action::None);
    assert!(!held.skipped.is_empty());
    assert!(!crate::spends_money(&definitions[0], held));
}
