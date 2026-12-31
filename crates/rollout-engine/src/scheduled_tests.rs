//! Tests for changes Roblox applies later ("A change Roblox applies later" in `docs/13`), through
//! the engine: a live value that differs from the project's while the value Roblox has queued is
//! the project's is no change, and a write after which the read shows the queued value is
//! confirmed and said to be scheduled.
//!
//! The kind is written inline over the pinned spec's campaign operations. Every client is over a
//! `RoutedTransport` with a `FakeClock` and every store is a memory store. Every test that applies
//! checks that each request that is not a GET is one it expected, with its exact body.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan};
use crate::testing::{RoutedClient, routed_client};

const ROOT: &str = "ads-management/v1/campaigns";
const WHEN: &str = "2026-12-02T08:00:00Z";

/// A campaign whose budget decrease Roblox applies at the next midnight and reports as queued.
const SCHEDULED: &str = r#"
kind: scheduled
section: scheduleds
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
  main:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
properties:
  name:
    type: string
    read: main:/name
    write: main:/name
  budget.amountMicros:
    type: string
    read: main:/budget/amountMicros
    scheduled: main:/budget/scheduledAmountMicros
    scheduled-at: main:/budget/scheduledEffectiveTime
    write: main:/budget/amountMicros
"#;

fn definition(text: &str) -> Definition {
    Definition::from_yaml_str(text).unwrap()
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

    /// What Roblox says of campaign 555 now, and what it says after a write.
    fn lives(&self, before: Value, after: Value) {
        self.transport
            .route_json_times(Method::Get, &format!("{ROOT}/555"), 200, before, 1);
        self.transport
            .route_json(Method::Get, &format!("{ROOT}/555"), 200, after);
    }

    fn writes(&self) -> Vec<(Method, String, Option<Value>)> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .map(|r| {
                let body = match r.body {
                    Some(Body::Json(value)) => Some(value),
                    _ => None,
                };
                (r.method, r.url, body)
            })
            .collect()
    }
}

/// Campaign 555 with this budget, and this decrease queued: its amount and when.
fn live(amount: &str, queued: Option<(&str, Option<&str>)>) -> Value {
    let mut budget = json!({"type": "DAILY", "amountMicros": amount});
    if let Some((next, at)) = queued {
        budget["scheduledAmountMicros"] = json!(next);
        if let Some(at) = at {
            budget["scheduledEffectiveTime"] = json!(at);
        }
    }
    json!({"id": "555", "name": "Summer", "budget": budget})
}

fn project(amount: &str) -> Value {
    json!({"scheduleds": {"summer": {"name": "Summer", "budget": {"amountMicros": amount}}}})
}

fn bound() -> State {
    let mut state = State::new();
    state.bind("scheduleds.summer", "555");
    state
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, definition: &Definition, project: Value) -> Plan {
    let definitions = std::slice::from_ref(definition);
    let sections = sections(project);
    crate::testing::plan(
        &env.client,
        &PlanInput {
            definitions,
            sections: &sections,
            state: &bound(),
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

async fn run_apply(env: &Env, definition: &Definition, project: Value) -> ApplyReport {
    let definitions = std::slice::from_ref(definition);
    let sections = sections(project);
    let input = ApplyInput {
        definitions,
        sections: &sections,
        universe: "100",
        project_dir: Path::new("unused"),
        other_tables: &[],
        unknown_tables: &[],
        options: ApplyOptions {
            allow_purchases: false,
            allow_spending: false,
            publish: false,
            written_by: "test",
            written_at: "2026-12-01T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let mut state = bound();
    let mut version = None;
    apply(
        &env.client,
        &input,
        &mut state,
        &mut version,
        &MemoryStore::new(),
    )
    .await
    .unwrap()
}

fn resource(plan: &Plan) -> &ResourcePlan {
    &plan.resources[0]
}

fn result(report: &ApplyReport) -> &ResourceResult {
    &report.resources[0]
}

fn texts(resource: &ResourcePlan) -> Vec<(&str, &str)> {
    resource
        .notes
        .iter()
        .map(|n| (n.name.as_str(), n.text.as_str()))
        .collect()
}

// ---------------------------------------------------------------------- plan

#[tokio::test]
async fn a_value_roblox_has_queued_that_is_the_projects_is_no_change_and_the_plan_says_when() {
    let env = Env::new();
    env.lives(live("5000000", Some(("3000000", Some(WHEN)))), Value::Null);
    let plan = run_plan(&env, &definition(SCHEDULED), project("3000000")).await;
    let r = resource(&plan);
    assert_eq!(r.action, Action::None, "{r:?}");
    assert!(r.changes.is_empty() && r.skipped.is_empty(), "{r:?}");
    assert_eq!(
        texts(r),
        [(
            "budget.amountMicros",
            &*format!("scheduled: takes effect at {WHEN}")
        )]
    );
    assert!(!plan.has_changes());
}

#[tokio::test]
async fn without_a_time_to_name_the_note_says_later() {
    // The property has no `scheduled-at`, and the response gives none: either way it is later.
    let env = Env::new();
    env.lives(live("5000000", Some(("3000000", None))), Value::Null);
    let plan = run_plan(&env, &definition(SCHEDULED), project("3000000")).await;
    assert_eq!(
        texts(resource(&plan)),
        [("budget.amountMicros", "scheduled: takes effect later")]
    );
    let plain = definition(&SCHEDULED.replace(
        "    scheduled-at: main:/budget/scheduledEffectiveTime\n",
        "",
    ));
    let env = Env::new();
    env.lives(live("5000000", Some(("3000000", Some(WHEN)))), Value::Null);
    let plan = run_plan(&env, &plain, project("3000000")).await;
    assert_eq!(
        texts(resource(&plan)),
        [("budget.amountMicros", "scheduled: takes effect later")]
    );
    assert_eq!(resource(&plan).action, Action::None);
}

#[tokio::test]
async fn a_queued_value_that_is_not_the_projects_is_still_a_change() {
    let env = Env::new();
    env.lives(live("5000000", Some(("4000000", Some(WHEN)))), Value::Null);
    let plan = run_plan(&env, &definition(SCHEDULED), project("3000000")).await;
    let r = resource(&plan);
    assert_eq!(r.action, Action::Update, "{r:?}");
    assert_eq!(r.changes.len(), 1);
    assert_eq!(r.changes[0].from, Some(json!("5000000")));
    assert_eq!(r.changes[0].to, json!("3000000"));
    assert!(r.notes.is_empty(), "{r:?}");
}

#[tokio::test]
async fn nothing_queued_makes_a_difference_a_change() {
    let env = Env::new();
    env.lives(live("5000000", None), Value::Null);
    let plan = run_plan(&env, &definition(SCHEDULED), project("3000000")).await;
    let r = resource(&plan);
    assert_eq!(r.action, Action::Update, "{r:?}");
    assert!(r.notes.is_empty(), "{r:?}");
}

#[tokio::test]
async fn a_live_value_the_project_already_has_is_no_change_and_needs_no_note() {
    let env = Env::new();
    env.lives(live("5000000", None), Value::Null);
    let plan = run_plan(&env, &definition(SCHEDULED), project("5000000")).await;
    let r = resource(&plan);
    assert_eq!(r.action, Action::None, "{r:?}");
    assert!(r.notes.is_empty(), "{r:?}");
}

#[tokio::test]
async fn a_property_with_no_scheduled_key_ignores_a_queued_value() {
    let plain = definition(
        &SCHEDULED
            .replace("    scheduled: main:/budget/scheduledAmountMicros\n", "")
            .replace(
                "    scheduled-at: main:/budget/scheduledEffectiveTime\n",
                "",
            ),
    );
    let env = Env::new();
    env.lives(live("5000000", Some(("3000000", Some(WHEN)))), Value::Null);
    let plan = run_plan(&env, &plain, project("3000000")).await;
    let r = resource(&plan);
    assert_eq!(r.action, Action::Update, "{r:?}");
    assert!(r.notes.is_empty(), "{r:?}");
}

// --------------------------------------------------------------------- apply

#[tokio::test]
async fn a_write_after_which_the_read_shows_the_value_queued_is_confirmed_and_said_to_be_scheduled()
{
    let env = Env::new();
    env.lives(
        live("5000000", None),
        live("5000000", Some(("3000000", Some(WHEN)))),
    );
    env.transport
        .route_json(Method::Patch, &format!("{ROOT}/555"), 200, json!({}));
    let report = run_apply(&env, &definition(SCHEDULED), project("3000000")).await;
    let r = result(&report);
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["budget.amountMicros"]);
    // The value that is read is the old one, and that is no failure to confirm.
    assert!(r.unconfirmed.is_empty() && r.skipped.is_empty(), "{r:?}");
    assert_eq!(r.notes.len(), 1);
    assert_eq!(r.notes[0].name, "budget.amountMicros");
    assert_eq!(
        r.notes[0].text,
        format!("scheduled: takes effect at {WHEN}")
    );
    assert!(report.succeeded());
    assert_eq!(
        env.writes(),
        [(
            Method::Patch,
            format!("https://apis.roblox.com/{ROOT}/555"),
            Some(json!({"budget": {"amountMicros": "3000000"}}))
        )]
    );
    assert!(env.transport.unmatched().is_empty());
    assert_eq!(
        report.to_json()["resources"][0]["notes"],
        json!([{"name": "budget.amountMicros", "text": format!("scheduled: takes effect at {WHEN}")}])
    );
}

#[tokio::test]
async fn a_write_that_took_effect_at_once_is_confirmed_with_no_note() {
    let env = Env::new();
    env.lives(live("5000000", None), live("7000000", None));
    env.transport
        .route_json(Method::Patch, &format!("{ROOT}/555"), 200, json!({}));
    let report = run_apply(&env, &definition(SCHEDULED), project("7000000")).await;
    let r = result(&report);
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert!(r.unconfirmed.is_empty() && r.notes.is_empty(), "{r:?}");
}

#[tokio::test]
async fn a_write_after_which_nothing_is_queued_and_the_value_is_old_is_unconfirmed() {
    let env = Env::new();
    env.lives(live("5000000", None), live("5000000", None));
    env.transport
        .route_json(Method::Patch, &format!("{ROOT}/555"), 200, json!({}));
    let report = run_apply(&env, &definition(SCHEDULED), project("3000000")).await;
    let r = result(&report);
    assert_eq!(r.unconfirmed.len(), 1);
    assert_eq!(r.unconfirmed[0].name, "budget.amountMicros");
    assert_eq!(
        r.unconfirmed[0].reason,
        "written, but the live value did not change"
    );
    assert!(r.notes.is_empty(), "{r:?}");
}

#[tokio::test]
async fn a_queued_value_that_is_not_what_was_written_does_not_confirm_it() {
    let env = Env::new();
    env.lives(
        live("5000000", None),
        live("5000000", Some(("4000000", Some(WHEN)))),
    );
    env.transport
        .route_json(Method::Patch, &format!("{ROOT}/555"), 200, json!({}));
    let report = run_apply(&env, &definition(SCHEDULED), project("3000000")).await;
    let r = result(&report);
    assert_eq!(r.unconfirmed.len(), 1, "{r:?}");
    assert!(r.notes.is_empty(), "{r:?}");
}
