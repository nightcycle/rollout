//! Tests for `add-only` lists ("A list that can only be added to" in `docs/13`), through the engine:
//! what the plan calls a change and what it only notes, the one call that adds the missing
//! elements, and the read that confirms them.
//!
//! The kind is written inline over the pinned spec's campaign operations. Every client is over a
//! `RoutedTransport` with a `FakeClock` and every store is a memory store. Every test that applies
//! checks that each request that is not a GET is one it expected, with its exact body.

use std::path::Path;

use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan};
use crate::testing::{RoutedClient, routed_client};

const ROOT: &str = "ads-management/v1/campaigns";

/// A campaign kind whose creative list can only be added to.
const ADD: &str = r#"
kind: listed
section: listeds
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
  fixed: { /targetUniverseId: $experience.id }
update:
  main:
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
    write: create:/budget/amountMicros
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
    add-only: true
    read: main:/creativeAssetIds
    write: [create:/creativeAssetIds, main:/creativeAssetIds]
"#;

const EXTRA_NOTE: &str = "on Roblox not in the project; Roblox cannot remove them";

fn add() -> Definition {
    Definition::from_yaml_str(ADD).unwrap()
}

struct Env {
    client: RoutedClient,
    transport: rbx_web::http::testing::RoutedTransport,
}

impl Env {
    fn new() -> Self {
        let (client, transport) = routed_client();
        Self { client, transport }
    }

    /// Roblox's answer for campaign 555 now, and the one a read after a write gets.
    fn lives(&self, before: &[&str], after: &[&str]) {
        self.transport
            .route_json_times(Method::Get, &format!("{ROOT}/555"), 200, live(before), 1);
        self.transport
            .route_json(Method::Get, &format!("{ROOT}/555"), 200, live(after));
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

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
}

/// Campaign 555 as Roblox reads it, holding these creatives.
fn live(creatives: &[&str]) -> Value {
    json!({
        "id": "555",
        "name": "Summer",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
        "creativeAssetIds": creatives
    })
}

/// What the project says of campaign 555: the live values, with these creatives.
fn project(creatives: &[&str]) -> Value {
    let mut campaign = live(creatives);
    campaign.as_object_mut().unwrap().remove("id");
    json!({"listeds": {"summer": campaign}})
}

fn bound() -> State {
    let mut state = State::new();
    state.bind("listeds.summer", "555");
    state
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Result<Plan, crate::EngineError> {
    let definitions = [add()];
    let sections = sections(project);
    crate::testing::plan(
        &env.client,
        &PlanInput {
            definitions: &definitions,
            sections: &sections,
            state,
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
}

struct Applied {
    report: ApplyReport,
}

async fn run_apply(env: &Env, project: Value, state: State) -> Applied {
    let definitions = [add()];
    let sections = sections(project);
    let input = ApplyInput {
        definitions: &definitions,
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
    Applied { report }
}

fn result(applied: &Applied) -> &ResourceResult {
    applied
        .report
        .resources
        .iter()
        .find(|r| r.address == "listeds.summer")
        .unwrap()
}

fn resource(plan: &Plan) -> &ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == "listeds.summer")
        .unwrap()
}

fn texts(resource: &ResourcePlan) -> Vec<(&str, &str)> {
    resource
        .notes
        .iter()
        .map(|note| (note.name.as_str(), note.text.as_str()))
        .collect()
}

// ---------------------------------------------------------------------- plan

#[tokio::test]
async fn a_list_the_live_list_contains_is_no_change_and_the_extras_are_noted_once() {
    let env = Env::new();
    env.lives(&["111", "222", "333"], &["111", "222", "333"]);
    let plan = run_plan(&env, project(&["111"]), &bound()).await.unwrap();
    let r = resource(&plan);
    assert_eq!(r.action, Action::None, "{r:?}");
    assert!(r.changes.is_empty() && r.skipped.is_empty(), "{r:?}");
    // One note for the property, counting the elements, and not one for each.
    assert_eq!(
        texts(r),
        [("creativeAssetIds", &*format!("2 {EXTRA_NOTE}"))]
    );
    assert!(!plan.has_changes());
}

#[tokio::test]
async fn a_list_with_nothing_extra_has_no_note() {
    let env = Env::new();
    env.lives(&["111", "222"], &["111", "222"]);
    let plan = run_plan(&env, project(&["222", "111"]), &bound())
        .await
        .unwrap();
    let r = resource(&plan);
    assert_eq!(r.action, Action::None);
    assert!(r.notes.is_empty(), "{r:?}");
}

#[tokio::test]
async fn an_empty_project_list_adds_nothing_and_notes_what_roblox_has() {
    let env = Env::new();
    env.lives(&["111"], &["111"]);
    let plan = run_plan(&env, project(&[]), &bound()).await.unwrap();
    let r = resource(&plan);
    assert_eq!(r.action, Action::None, "{r:?}");
    assert_eq!(
        texts(r),
        [("creativeAssetIds", &*format!("1 {EXTRA_NOTE}"))]
    );
}

#[tokio::test]
async fn a_missing_element_is_a_change_that_adds_only_it_and_what_else_is_there_is_still_noted() {
    let env = Env::new();
    env.lives(&["111", "333"], &["111", "222", "333"]);
    let plan = run_plan(&env, project(&["111", "222"]), &bound())
        .await
        .unwrap();
    let r = resource(&plan);
    assert_eq!(r.action, Action::Update, "{r:?}");
    assert_eq!(r.changes.len(), 1);
    let change = &r.changes[0];
    assert_eq!(change.name, "creativeAssetIds");
    assert_eq!(change.from, Some(json!(["111", "333"])));
    // The change is what is added, not the list the project holds.
    assert_eq!(change.to, json!(["222"]));
    assert_eq!(
        change.note.as_deref(),
        Some("adds these to the list on Roblox; it cannot remove an element")
    );
    assert_eq!(
        texts(r),
        [("creativeAssetIds", &*format!("1 {EXTRA_NOTE}"))]
    );
}

#[tokio::test]
async fn a_project_value_that_is_not_a_list_is_refused_with_its_location_before_any_read() {
    let env = Env::new();
    let mut value = project(&["111"]);
    value["listeds"]["summer"]["creativeAssetIds"] = json!("111");
    let error = run_plan(&env, value, &bound()).await.unwrap_err();
    match error {
        crate::EngineError::Invalid { location, message } => {
            assert_eq!(location, "listeds.summer.creativeAssetIds");
            assert!(
                message.starts_with("expected a list, which Roblox can only add to;"),
                "{message}"
            );
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
    assert!(env.transport.requests().is_empty());
}

#[tokio::test]
async fn the_json_of_the_plan_carries_the_notes() {
    let env = Env::new();
    env.lives(&["111", "222"], &["111", "222"]);
    let plan = run_plan(&env, project(&["111"]), &bound()).await.unwrap();
    let value = plan.to_json();
    assert_eq!(
        value["resources"][0]["notes"],
        json!([{"name": "creativeAssetIds", "text": format!("1 {EXTRA_NOTE}")}])
    );
}

// --------------------------------------------------------------------- apply

#[tokio::test]
async fn apply_sends_only_the_missing_element_and_the_read_that_follows_confirms_it() {
    let env = Env::new();
    env.lives(&["111", "333"], &["111", "222", "333"]);
    env.transport
        .route_json(Method::Patch, &format!("{ROOT}/555"), 200, json!({}));
    let applied = run_apply(&env, project(&["111", "222"]), bound()).await;
    let r = result(&applied);
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["creativeAssetIds"]);
    assert!(r.unconfirmed.is_empty() && r.skipped.is_empty(), "{r:?}");
    // Only 222: not 111 or 333, which Roblox has, and no call that would remove 333.
    env.assert_writes(&[(
        Method::Patch,
        &format!("{ROOT}/555"),
        json!({"creativeAssetIds": ["222"]}),
    )]);
}

#[tokio::test]
async fn a_write_after_which_the_list_still_lacks_the_element_is_unconfirmed() {
    let env = Env::new();
    env.lives(&["111"], &["111"]);
    env.transport
        .route_json(Method::Patch, &format!("{ROOT}/555"), 200, json!({}));
    let applied = run_apply(&env, project(&["111", "222"]), bound()).await;
    let r = result(&applied);
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.unconfirmed.len(), 1);
    assert_eq!(r.unconfirmed[0].name, "creativeAssetIds");
    assert_eq!(
        r.unconfirmed[0].reason,
        "written, but the live value did not change"
    );
}

#[tokio::test]
async fn a_list_that_already_holds_what_the_project_lists_sends_nothing() {
    let env = Env::new();
    env.lives(&["111", "222"], &["111", "222"]);
    let applied = run_apply(&env, project(&["222"]), bound()).await;
    let r = result(&applied);
    assert_eq!(r.outcome, Outcome::Unchanged, "{r:?}");
    env.assert_writes(&[]);
}

#[tokio::test]
async fn a_create_sends_the_whole_list() {
    let env = Env::new();
    env.transport
        .route_json(Method::Post, ROOT, 200, json!({"id": "555"}));
    env.transport.route_json(
        Method::Get,
        &format!("{ROOT}/555"),
        200,
        live(&["111", "222", "333"]),
    );
    let applied = run_apply(&env, project(&["111", "222", "333"]), State::new()).await;
    let r = result(&applied);
    assert_eq!(r.outcome, Outcome::Created, "{r:?}");
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    let mut expected = project(&["111", "222", "333"])["listeds"]["summer"].clone();
    expected["targetUniverseId"] = json!("100");
    env.assert_writes(&[(Method::Post, ROOT, expected)]);
}

#[tokio::test]
async fn a_list_that_cannot_be_read_is_skipped_and_nothing_is_guessed() {
    let env = Env::new();
    let mut body = live(&["111"]);
    body.as_object_mut().unwrap().remove("creativeAssetIds");
    env.transport
        .route_json(Method::Get, &format!("{ROOT}/555"), 200, body);
    let plan = run_plan(&env, project(&["111", "222"]), &bound())
        .await
        .unwrap();
    let r = resource(&plan);
    assert_eq!(r.action, Action::None, "{r:?}");
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "creativeAssetIds");
    assert!(r.notes.is_empty(), "{r:?}");
}
