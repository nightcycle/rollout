//! Tests for the rest of matchmaking, through the engine, over the built-in definitions: the scoring
//! configuration a place uses (`places.<label>.scoringConfiguration`, assigned, changed and taken
//! away), a scoring configuration's custom signals (`customSignals`, created, changed and deleted),
//! the one owner of a signal's weight, the credentials the doctor finds the place's two calls need,
//! and an import of a configuration with its signals and the places it is assigned to.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Every test that applies checks each request that is not a
//! GET: its method, its path and its exact body, and that no request fell outside the routes.

use std::path::Path;

use rollout_http::testing::RoutedTransport;
use rollout_http::{Body, HttpRequest, Method};
use rollout_resources::{Definition, builtin, builtin_with_patches};
use rollout_spec::Spec;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::EngineError;
use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::doctor::{AuthNeed, CookieWrite, cookie_writes, write_operations_for};
use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const ASSIGNMENTS: &str = "scoring-configurations/100/places";
const CONFIGURATIONS: &str = "scoring-configurations/100";
const ONE: &str = "scoring-configuration/cfg-1";
const ASSIGN: &str = "scoring-configuration/place";
const UNASSIGN: &str = "scoring-configuration/place/7001";
const SIGNALS: &str = "scoring-configuration/cfg-1/signals";
const SIGNAL: &str = "scoring-configuration/cfg-1/signals/skill";

/// No file is read or written by anything here, so the project is the crate's own directory.
fn project_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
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

    fn route(&self, method: Method, fragment: &str, body: Value) {
        self.transport.route_json(method, fragment, 200, body);
    }

    /// The first read of `fragment` answers `first`, every later one `later`.
    fn then(&self, fragment: &str, first: Value, later: Value) {
        self.transport
            .route_json_times(Method::Get, fragment, 200, first, 1);
        self.route(Method::Get, fragment, later);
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

    /// The writes were exactly these, in order, and no request fell outside the routes.
    fn assert_writes(&self, expected: &[(Method, &str)]) {
        let writes = self.writes();
        assert_eq!(
            writes.len(),
            expected.len(),
            "unexpected writes: {:?}",
            writes
                .iter()
                .map(|r| format!("{} {}", r.method, r.url))
                .collect::<Vec<_>>()
        );
        for (request, (method, suffix)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request
                    .url
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .ends_with(suffix),
                "{} does not end with {suffix}",
                request.url
            );
        }
        self.assert_matched();
    }
}

fn body(request: &HttpRequest) -> Option<&Value> {
    match request.body.as_ref()? {
        Body::Json(value) => Some(value),
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(
    env: &Env,
    definitions: &[Definition],
    project: Value,
    state: &State,
) -> Result<Plan, EngineError> {
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions,
            sections: &sections,
            state,
            universe: "100",
            project_dir: project_dir(),
        },
    )
    .await
}

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply(env: &Env, definitions: &[Definition], project: Value, state: State) -> Applied {
    let sections = sections(project);
    let input = ApplyInput {
        definitions,
        sections: &sections,
        universe: "100",
        project_dir: project_dir(),
        options: ApplyOptions {
            allow_purchases: false,
            allow_spending: false,
            publish: false,
            written_by: "test",
            written_at: "2026-12-02T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let store = MemoryStore::new();
    let mut state = state;
    let mut version = None;
    let report = apply(&env.client, &input, &mut state, &mut version, &store)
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
        .unwrap_or_else(|| panic!("no result for {address}"))
}

fn resource<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap_or_else(|| panic!("no resource {address}"))
}

fn state_with(bindings: &[(&str, &str)]) -> State {
    let mut state = State::new();
    for (address, id) in bindings {
        state.bind(address, id);
    }
    state
}

/// The place kind with a patch that says again what the built-in definition says since the live read
/// of 2026-12-02 (the pointer form of `omitted-when-unset`): a patch to the same effect changes nothing.
fn place_that_roblox_leaves_out() -> Definition {
    let patch = json!({"properties": {"scoringConfiguration": {
        "omitted-when-unset": "/placeScoringConfigurations/$id"
    }}});
    builtin_with_patches(&[("place", &patch)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "place")
        .unwrap()
}

/// The place kind as it was before the live read of 2026-12-02, with no word on a missing member,
/// for the engine's behaviour with a property that cannot be read as unset.
fn place_with_no_word_on_a_missing_member() -> Definition {
    let mut place = definition("place");
    for (name, property) in &mut place.properties {
        if name == "scoringConfiguration" {
            property.omitted_at = None;
        }
    }
    place
}

// ------------------------------------------------------------------ a place's configuration

/// What the assignments are when each of these places uses the configuration named.
fn assignments(places: &[(&str, &str)]) -> Value {
    let members: Map<String, Value> = places
        .iter()
        .map(|(place, id)| ((*place).to_owned(), json!({"id": id, "name": id})))
        .collect();
    json!({ "placeScoringConfigurations": members })
}

fn start_project(configuration: Value) -> Value {
    json!({"places": {"start": {"scoringConfiguration": configuration}}})
}

#[tokio::test]
async fn a_place_with_no_assignment_is_not_written_while_nothing_says_roblox_leaves_it_out() {
    let env = Env::new();
    env.route(Method::Get, ASSIGNMENTS, assignments(&[("7002", "other")]));
    let state = state_with(&[("places.start", "7001")]);
    let found = run_plan(
        &env,
        &[place_with_no_word_on_a_missing_member()],
        start_project(json!("cfg-1")),
        &state,
    )
    .await
    .unwrap();
    // The document describes the map as the places that have a configuration, and nothing marks a
    // missing member as no assignment, so the place's value is unknown and is not written: read
    // before write.
    let start = resource(&found, "places.start");
    assert_eq!(start.action, Action::None);
    assert!(start.changes.is_empty());
    assert_eq!(start.skipped.len(), 1);
    assert_eq!(start.skipped[0].name, "scoringConfiguration");
    assert!(
        start.skipped[0]
            .reason
            .contains("no member of /placeScoringConfigurations is named 7001"),
        "{}",
        start.skipped[0].reason
    );
    // One read of the assignments, and nothing else: the place's own sources are not asked for.
    let reads: Vec<String> = env
        .transport
        .requests()
        .iter()
        .map(|r| r.url.clone())
        .collect();
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert!(reads[0].ends_with(ASSIGNMENTS), "{reads:?}");
    let applied = run_apply(
        &env,
        &[place_with_no_word_on_a_missing_member()],
        start_project(json!("cfg-1")),
        state,
    )
    .await;
    // Nothing is sent, and the run says which property it left alone and why.
    let start = result(&applied, "places.start");
    assert_eq!(start.outcome, Outcome::Unchanged);
    assert!(start.written.is_empty(), "{:?}", start.written);
    assert_eq!(start.skipped.len(), 1, "{:?}", start.skipped);
    assert_eq!(start.skipped[0].name, "scoringConfiguration");
    assert!(
        start.skipped[0]
            .reason
            .contains("no member of /placeScoringConfigurations is named 7001"),
        "{}",
        start.skipped[0].reason
    );
    env.assert_writes(&[]);
}

#[tokio::test]
async fn a_plan_and_an_apply_assign_a_places_configuration() {
    let env = Env::new();
    env.then(
        ASSIGNMENTS,
        assignments(&[]),
        assignments(&[("7001", "cfg-1")]),
    );
    env.route(
        Method::Post,
        ASSIGN,
        json!({"scoringConfiguration": {"id": "cfg-1"}}),
    );
    let state = state_with(&[("places.start", "7001")]);
    let definitions = [place_that_roblox_leaves_out()];
    let applied = run_apply(&env, &definitions, start_project(json!("cfg-1")), state).await;
    let start = result(&applied, "places.start");
    assert_eq!(start.outcome, Outcome::Updated);
    assert_eq!(start.written, ["scoringConfiguration"]);
    assert!(start.unconfirmed.is_empty(), "{:?}", start.unconfirmed);
    assert!(start.skipped.is_empty(), "{:?}", start.skipped);
    env.assert_writes(&[(Method::Post, ASSIGN)]);
    // The place's ID is a number in the body, and the configuration's ID is text.
    assert_eq!(
        body(&env.writes()[0]),
        Some(&json!({"placeId": 7001, "scoringConfigurationId": "cfg-1"}))
    );
}

#[tokio::test]
async fn the_plan_shows_the_assignment_as_one_change_with_nothing_sent_along() {
    let env = Env::new();
    env.route(Method::Get, ASSIGNMENTS, assignments(&[]));
    let state = state_with(&[("places.start", "7001")]);
    let found = run_plan(
        &env,
        &[place_that_roblox_leaves_out()],
        start_project(json!("cfg-1")),
        &state,
    )
    .await
    .unwrap();
    let start = resource(&found, "places.start");
    assert_eq!(start.action, Action::Update);
    assert_eq!(start.changes.len(), 1);
    assert_eq!(start.changes[0].name, "scoringConfiguration");
    assert_eq!(start.changes[0].from, None);
    assert_eq!(start.changes[0].to, json!("cfg-1"));
    assert!(start.skipped.is_empty());
    let shown = found.to_json();
    assert_eq!(shown["resources"][0]["changes"][0]["sentWith"], json!([]));
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_places_configuration_is_changed_by_the_same_post_with_the_new_one() {
    let env = Env::new();
    env.then(
        ASSIGNMENTS,
        assignments(&[("7001", "cfg-1"), ("7002", "other")]),
        assignments(&[("7001", "cfg-2"), ("7002", "other")]),
    );
    env.route(
        Method::Post,
        ASSIGN,
        json!({"scoringConfiguration": {"id": "cfg-2"}}),
    );
    let state = state_with(&[("places.start", "7001")]);
    let definitions = [place_that_roblox_leaves_out()];
    let found = run_plan(&env, &definitions, start_project(json!("cfg-2")), &state)
        .await
        .unwrap();
    let change = &resource(&found, "places.start").changes[0];
    assert_eq!(change.from, Some(json!("cfg-1")));
    assert_eq!(change.to, json!("cfg-2"));
    let env = Env::new();
    env.then(
        ASSIGNMENTS,
        assignments(&[("7001", "cfg-1"), ("7002", "other")]),
        assignments(&[("7001", "cfg-2"), ("7002", "other")]),
    );
    env.route(
        Method::Post,
        ASSIGN,
        json!({"scoringConfiguration": {"id": "cfg-2"}}),
    );
    let applied = run_apply(
        &env,
        &definitions,
        start_project(json!("cfg-2")),
        state_with(&[("places.start", "7001")]),
    )
    .await;
    let start = result(&applied, "places.start");
    assert_eq!(start.outcome, Outcome::Updated);
    assert!(start.unconfirmed.is_empty(), "{:?}", start.unconfirmed);
    env.assert_writes(&[(Method::Post, ASSIGN)]);
    assert_eq!(
        body(&env.writes()[0]),
        Some(&json!({"placeId": 7001, "scoringConfigurationId": "cfg-2"}))
    );
}

#[tokio::test]
async fn a_places_configuration_is_taken_away_by_a_delete_that_names_the_place() {
    let state = state_with(&[("places.start", "7001")]);
    let definitions = [place_that_roblox_leaves_out()];
    // The plan shows the change from the configuration the place has to none, and sends nothing.
    let planning = Env::new();
    planning.route(Method::Get, ASSIGNMENTS, assignments(&[("7001", "cfg-2")]));
    let found = run_plan(&planning, &definitions, start_project(Value::Null), &state)
        .await
        .unwrap();
    let start = resource(&found, "places.start");
    assert_eq!(start.action, Action::Update);
    assert_eq!(start.changes.len(), 1);
    assert_eq!(start.changes[0].name, "scoringConfiguration");
    assert_eq!(start.changes[0].from, Some(json!("cfg-2")));
    assert_eq!(start.changes[0].to, Value::Null);
    assert!(planning.writes().is_empty());
    let env = Env::new();
    env.then(
        ASSIGNMENTS,
        assignments(&[("7001", "cfg-2")]),
        assignments(&[]),
    );
    env.route(Method::Delete, UNASSIGN, json!({}));
    let applied = run_apply(&env, &definitions, start_project(Value::Null), state).await;
    let start = result(&applied, "places.start");
    assert_eq!(start.outcome, Outcome::Updated);
    assert_eq!(start.written, ["scoringConfiguration"]);
    // The read afterwards has no member for the place, which the pointer form reads as none.
    assert!(start.unconfirmed.is_empty(), "{:?}", start.unconfirmed);
    env.assert_writes(&[(Method::Delete, UNASSIGN)]);
    // The assign is not called with a null: the delete is the whole of it, and has no body.
    assert_eq!(body(&env.writes()[0]), None);
}

#[tokio::test]
async fn a_null_for_a_place_with_no_assignment_is_no_change() {
    let env = Env::new();
    env.route(Method::Get, ASSIGNMENTS, assignments(&[("7002", "other")]));
    let state = state_with(&[("places.start", "7001")]);
    let found = run_plan(
        &env,
        &[place_that_roblox_leaves_out()],
        start_project(Value::Null),
        &state,
    )
    .await
    .unwrap();
    let start = resource(&found, "places.start");
    assert_eq!(start.action, Action::None);
    assert!(start.changes.is_empty() && start.skipped.is_empty());
    assert!(!found.has_changes());
}

#[tokio::test]
async fn without_the_patch_taking_a_configuration_away_is_written_and_cannot_be_confirmed() {
    // A definition that does not say Roblox leaves the member out (the built-in one did not, before the
    // live read of 2026-12-02): the read after the delete is unknown, and the report says the property
    // is unconfirmed, with the reason.
    let env = Env::new();
    env.then(
        ASSIGNMENTS,
        assignments(&[("7001", "cfg-2")]),
        assignments(&[]),
    );
    env.route(Method::Delete, UNASSIGN, json!({}));
    let state = state_with(&[("places.start", "7001")]);
    let applied = run_apply(
        &env,
        &[place_with_no_word_on_a_missing_member()],
        start_project(Value::Null),
        state,
    )
    .await;
    let start = result(&applied, "places.start");
    assert_eq!(start.outcome, Outcome::Updated);
    assert_eq!(start.written, ["scoringConfiguration"]);
    assert_eq!(start.unconfirmed.len(), 1);
    assert!(
        start.unconfirmed[0]
            .reason
            .contains("no member of /placeScoringConfigurations is named 7001"),
        "{}",
        start.unconfirmed[0].reason
    );
    env.assert_writes(&[(Method::Delete, UNASSIGN)]);
}

#[tokio::test]
async fn a_project_does_not_have_to_name_the_configuration_of_every_place() {
    // What the project does not write is not managed: no call asks for the assignments.
    let env = Env::new();
    let state = state_with(&[("places.start", "7001")]);
    let found = run_plan(
        &env,
        &[definition("place")],
        json!({"places": {"start": {}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(resource(&found, "places.start").action, Action::None);
    assert!(env.transport.requests().is_empty());
}

// ------------------------------------------------------------------ custom signals

/// One custom signal as Roblox returns it, every field of the schema there, the unset ones null.
fn signal(name: &str, weight: f64, kind: &str, configuration: (&str, Value)) -> Value {
    let mut signal = json!({
        "name": name,
        "weight": weight,
        "customSignalType": kind,
        "description": null,
        "playerCategoricalSignalConfiguration": null,
        "serverCategoricalSignalConfiguration": null,
        "serverNumericalSignalConfiguration": null,
        "playerNumericalSignalConfiguration": null,
    });
    signal[configuration.0] = configuration.1;
    signal
}

fn skill(weight: f64) -> Value {
    let mut skill = signal(
        "skill",
        weight,
        "ServerNumerical",
        (
            "serverNumericalSignalConfiguration",
            json!({
                "serverAttribute": {"id": "attr-s"},
                "playerAttribute": {"id": "attr-p"},
                "comparisonType": "AbsoluteDifferentToPlayer",
                "maxRelevantDifference": 10.0,
                "constantValue": null
            }),
        ),
    );
    skill["description"] = json!("How far apart");
    skill
}

fn rank() -> Value {
    signal(
        "rank",
        2.0,
        "PlayerNumerical",
        (
            "playerNumericalSignalConfiguration",
            json!({
                "playerAttribute": {"id": "attr-r"},
                "aggregation": {"aggregationFunction": "Average"},
                "comparisonType": "AbsoluteDifferentToConstant",
                "maxRelevantDifference": 5.0,
                "constantValue": 1500.0
            }),
        ),
    )
}

/// A scoring configuration as Roblox returns it, with these custom signals.
fn configuration(id: &str, name: &str, signals: Value) -> Value {
    json!({
        "id": id,
        "name": name,
        "signalWeights": {"Occupancy": {"weight": 1.0, "signalType": "Occupancy"}},
        "customSignals": signals,
        "createdTime": "2026-12-01T00:00:00Z",
        "updatedTime": "2026-12-01T00:00:00Z"
    })
}

fn listed(configurations: Vec<Value>) -> Value {
    json!({ "scoringConfigurations": configurations })
}

fn skill_project(weight: f64) -> Value {
    json!({"customSignals": {"skill": {
        "scoringConfiguration": "cfg-1",
        "type": "ServerNumerical",
        "weight": weight,
        "description": "How far apart",
        "serverNumerical": {
            "serverAttribute": "attr-s",
            "playerAttribute": "attr-p",
            "comparison": "AbsoluteDifferentToPlayer",
            "maxRelevantDifference": 10
        }
    }}})
}

#[tokio::test]
async fn a_plan_and_an_apply_create_a_custom_signal_in_its_configuration() {
    // The plan creates it, in the configuration the project names, and sends nothing.
    let planning = Env::new();
    planning.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![configuration("cfg-1", "Casual", json!({}))]),
    );
    let found = run_plan(
        &planning,
        &[definition("customSignal")],
        skill_project(8.0),
        &State::new(),
    )
    .await
    .unwrap();
    let planned = resource(&found, "customSignals.skill");
    assert_eq!(planned.action, Action::Create);
    // The label is the signal's name, which is its ID, so the plan knows it before the signal is made.
    assert_eq!(planned.id.as_deref(), Some("skill"));
    let mut names: Vec<&str> = planned.changes.iter().map(|c| c.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "description",
            "scoringConfiguration",
            "serverNumerical.comparison",
            "serverNumerical.maxRelevantDifference",
            "serverNumerical.playerAttribute",
            "serverNumerical.serverAttribute",
            "type",
            "weight",
        ]
    );
    assert!(planned.skipped.is_empty(), "{:?}", planned.skipped);
    assert!(planning.writes().is_empty());
    let env = Env::new();
    env.then(
        CONFIGURATIONS,
        listed(vec![configuration("cfg-1", "Casual", json!({}))]),
        listed(vec![configuration(
            "cfg-1",
            "Casual",
            json!({"skill": skill(8.0)}),
        )]),
    );
    env.route(Method::Post, SIGNALS, listed(vec![]));
    let definitions = [definition("customSignal")];
    let applied = run_apply(&env, &definitions, skill_project(8.0), State::new()).await;
    let created = result(&applied, "customSignals.skill");
    assert_eq!(created.outcome, Outcome::Created);
    assert_eq!(created.id.as_deref(), Some("skill"));
    assert!(created.unconfirmed.is_empty(), "{:?}", created.unconfirmed);
    assert!(created.skipped.is_empty(), "{:?}", created.skipped);
    env.assert_writes(&[(Method::Post, SIGNALS)]);
    assert_eq!(
        body(&env.writes()[0]),
        Some(&json!({
            "scoringConfigurationId": "cfg-1",
            "signalConfiguration": {
                "name": "skill",
                "customSignalType": "ServerNumerical",
                "weight": 8,
                "description": "How far apart",
                "serverNumericalSignalConfiguration": {
                    "serverAttribute": {"id": "attr-s"},
                    "playerAttribute": {"id": "attr-p"},
                    "comparisonType": "AbsoluteDifferentToPlayer",
                    "maxRelevantDifference": 10
                }
            }
        }))
    );
    // Its name is its ID, and state now says the label is managed.
    assert_eq!(
        applied
            .state
            .resource("customSignals.skill")
            .map(|r| r.id.as_str()),
        Some("skill")
    );
}

#[tokio::test]
async fn a_signal_the_project_does_not_name_a_configuration_for_is_not_created() {
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![configuration("cfg-1", "Casual", json!({}))]),
    );
    let definitions = [definition("customSignal")];
    let project = json!({"customSignals": {"skill": {"weight": 8}}});
    let found = run_plan(&env, &definitions, project, &State::new())
        .await
        .unwrap();
    let skill = resource(&found, "customSignals.skill");
    assert_eq!(skill.action, Action::None);
    assert_eq!(skill.skipped.len(), 1);
    assert_eq!(skill.skipped[0].name, "scoringConfiguration");
    assert_eq!(
        skill.skipped[0].reason,
        "a customSignal cannot be created without it: Roblox's call takes it in a parameter; set customSignals.skill.scoringConfiguration"
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_signals_weight_is_changed_by_an_update_that_carries_the_rest_of_the_signal() {
    let env = Env::new();
    env.then(
        CONFIGURATIONS,
        listed(vec![configuration(
            "cfg-1",
            "Casual",
            json!({"skill": skill(8.0), "rank": rank()}),
        )]),
        listed(vec![configuration(
            "cfg-1",
            "Casual",
            json!({"skill": skill(9.0), "rank": rank()}),
        )]),
    );
    env.route(Method::Patch, SIGNAL, listed(vec![]));
    let definitions = [definition("customSignal")];
    // Only the weight is written, and only the weight changes.
    let project = json!({"customSignals": {"skill": {"weight": 9}}});
    let found = run_plan(&env, &definitions, project.clone(), &State::new())
        .await
        .unwrap();
    let skill_plan = resource(&found, "customSignals.skill");
    assert_eq!(skill_plan.action, Action::Update);
    assert_eq!(skill_plan.changes.len(), 1);
    assert_eq!(skill_plan.changes[0].name, "weight");
    assert_eq!(skill_plan.changes[0].from, Some(json!(8)));
    assert_eq!(skill_plan.changes[0].to, json!(9));
    // What the update sends with it comes from Roblox, and the plan says so.
    let shown = found.to_json();
    let along: Vec<String> = shown["resources"][0]["changes"][0]["sentWith"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            assert_eq!(entry["from"], "roblox", "{entry}");
            entry["name"].as_str().unwrap().to_owned()
        })
        .collect();
    for name in ["type", "description", "serverNumerical.serverAttribute"] {
        assert!(along.iter().any(|n| n == name), "{name} not in {along:?}");
    }
    assert!(
        !along.iter().any(|n| n.starts_with("playerNumerical.")),
        "{along:?}"
    );
    env.assert_matched();
    let env = Env::new();
    env.then(
        CONFIGURATIONS,
        listed(vec![configuration(
            "cfg-1",
            "Casual",
            json!({"skill": skill(8.0), "rank": rank()}),
        )]),
        listed(vec![configuration(
            "cfg-1",
            "Casual",
            json!({"skill": skill(9.0), "rank": rank()}),
        )]),
    );
    env.route(Method::Patch, SIGNAL, listed(vec![]));
    let applied = run_apply(&env, &definitions, project, State::new()).await;
    let updated = result(&applied, "customSignals.skill");
    assert_eq!(updated.outcome, Outcome::Updated);
    // The call replaces the signal whole, so everything it sent counts as written, and each of those
    // was read back: the weight changed, and the rest is what it was.
    assert_eq!(
        updated.written,
        [
            "type",
            "weight",
            "description",
            "serverNumerical.serverAttribute",
            "serverNumerical.playerAttribute",
            "serverNumerical.comparison",
            "serverNumerical.maxRelevantDifference"
        ]
    );
    assert!(updated.unconfirmed.is_empty(), "{:?}", updated.unconfirmed);
    env.assert_writes(&[(Method::Patch, SIGNAL)]);
    assert_eq!(
        body(&env.writes()[0]),
        Some(&json!({
            "signalConfiguration": {
                "name": "skill",
                "customSignalType": "ServerNumerical",
                "weight": 9,
                "description": "How far apart",
                "serverNumericalSignalConfiguration": {
                    "serverAttribute": {"id": "attr-s"},
                    "playerAttribute": {"id": "attr-p"},
                    "comparisonType": "AbsoluteDifferentToPlayer",
                    "maxRelevantDifference": 10
                }
            }
        }))
    );
}

#[tokio::test]
async fn a_signal_whose_unused_configurations_are_left_out_of_the_response_is_not_updated() {
    // Nothing says that Roblox leaves a field out of a signal while it is unset, so a response with
    // no field for the other types' configurations is a response rollout cannot carry the whole
    // signal from: the update is skipped, and nothing is sent that might clear what it cannot see.
    let env = Env::new();
    let mut thin = skill(8.0);
    thin.as_object_mut().unwrap().retain(|name, _| {
        !matches!(
            name.as_str(),
            "playerCategoricalSignalConfiguration"
                | "serverCategoricalSignalConfiguration"
                | "playerNumericalSignalConfiguration"
        )
    });
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![configuration(
            "cfg-1",
            "Casual",
            json!({"skill": thin}),
        )]),
    );
    let definitions = [definition("customSignal")];
    let project = json!({"customSignals": {"skill": {"weight": 9}}});
    let found = run_plan(&env, &definitions, project, &State::new())
        .await
        .unwrap();
    let skill_plan = resource(&found, "customSignals.skill");
    assert_eq!(skill_plan.action, Action::None);
    assert_eq!(skill_plan.skipped.len(), 1);
    assert_eq!(skill_plan.skipped[0].name, "weight");
    assert!(
        skill_plan.skipped[0].reason.contains("could not be read"),
        "{}",
        skill_plan.skipped[0].reason
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_signal_is_not_moved_to_another_configuration_by_an_update() {
    // The configuration is in the path of every call and in the body of the create only, so naming
    // another one for a signal that exists is a skip that says so, and nothing is sent.
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            configuration("cfg-1", "Casual", json!({"skill": skill(8.0)})),
            configuration("cfg-2", "Ranked", json!({})),
        ]),
    );
    let definitions = [definition("customSignal")];
    let project = json!({"customSignals": {"skill": {"scoringConfiguration": "cfg-2"}}});
    let found = run_plan(&env, &definitions, project, &State::new())
        .await
        .unwrap();
    let skill_plan = resource(&found, "customSignals.skill");
    assert_eq!(skill_plan.action, Action::None);
    assert!(skill_plan.changes.is_empty(), "{:?}", skill_plan.changes);
    assert_eq!(skill_plan.skipped.len(), 1, "{:?}", skill_plan.skipped);
    assert_eq!(skill_plan.skipped[0].name, "scoringConfiguration");
    assert_eq!(
        skill_plan.skipped[0].reason,
        "scoringConfiguration can only be set when the item is created"
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_signal_taken_out_of_the_project_is_deleted_from_the_configuration_it_is_in() {
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            configuration("cfg-0", "Other", json!({"rank": rank()})),
            configuration("cfg-1", "Casual", json!({"skill": skill(8.0)})),
        ]),
    );
    env.route(Method::Delete, SIGNAL, listed(vec![]));
    let state = state_with(&[("customSignals.skill", "skill")]);
    let definitions = [definition("customSignal")];
    let found = run_plan(&env, &definitions, json!({}), &state)
        .await
        .unwrap();
    assert_eq!(
        resource(&found, "customSignals.skill").action,
        Action::Remove
    );
    let applied = run_apply(&env, &definitions, json!({}), state).await;
    let removed = result(&applied, "customSignals.skill");
    assert_eq!(removed.outcome, Outcome::Removed);
    // The configuration is the one Roblox says the signal is in, read for the call.
    env.assert_writes(&[(Method::Delete, SIGNAL)]);
    assert_eq!(body(&env.writes()[0]), None);
    assert!(applied.state.resource("customSignals.skill").is_none());
}

#[tokio::test]
async fn a_signal_that_is_already_gone_is_forgotten_without_a_call() {
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![configuration("cfg-1", "Casual", json!({}))]),
    );
    let state = state_with(&[("customSignals.skill", "skill")]);
    let applied = run_apply(&env, &[definition("customSignal")], json!({}), state).await;
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Removed
    );
    env.assert_writes(&[]);
    assert!(applied.state.resource("customSignals.skill").is_none());
}

#[tokio::test]
async fn a_name_two_configurations_both_hold_fails_the_signals_and_nothing_is_sent() {
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            configuration("cfg-0", "Other", json!({"skill": skill(1.0)})),
            configuration("cfg-1", "Casual", json!({"skill": skill(8.0)})),
        ]),
    );
    let definitions = [definition("customSignal")];
    let found = run_plan(&env, &definitions, skill_project(9.0), &State::new())
        .await
        .unwrap();
    let skill_plan = resource(&found, "customSignals.skill");
    assert_eq!(skill_plan.action, Action::None);
    assert!(
        skill_plan
            .skipped
            .iter()
            .any(|s| s.reason.contains("two groups")),
        "{:?}",
        skill_plan.skipped
    );
    assert!(env.writes().is_empty());
}

// ------------------------------------------------------------------ the weight has one owner

/// The configuration `cfg-1` as the read of one returns it, with the signal `skill` at weight 8.
fn cfg_one(name: &str, weight: f64) -> Value {
    json!({"scoringConfiguration": configuration(
        "cfg-1",
        name,
        json!({"skill": skill(weight)}),
    )})
}

/// Roblox with the configuration `cfg-1` called `Old` and its signal `skill` at weight 8; once the
/// calls are made, the configuration is called `Main` and the signal is at weight 9.
fn old_configuration() -> Env {
    let env = Env::new();
    env.then(ONE, cfg_one("Old", 8.0), cfg_one("Main", 9.0));
    env.then(
        CONFIGURATIONS,
        listed(vec![configuration(
            "cfg-1",
            "Old",
            json!({"skill": skill(8.0)}),
        )]),
        listed(vec![configuration(
            "cfg-1",
            "Main",
            json!({"skill": skill(9.0)}),
        )]),
    );
    env.route(Method::Patch, ONE, json!({}));
    env.route(Method::Patch, SIGNAL, json!({}));
    env
}

fn both_kinds() -> (Vec<Definition>, Value, State) {
    let definitions = vec![
        definition("scoringConfiguration"),
        definition("customSignal"),
    ];
    let project = json!({
        "scoringConfigurations": {"main": {"name": "Main"}},
        "customSignals": {"skill": {"weight": 9}}
    });
    let state = state_with(&[("scoringConfigurations.main", "cfg-1")]);
    (definitions, project, state)
}

#[tokio::test]
async fn a_plan_of_both_kinds_sends_each_weight_once() {
    let env = old_configuration();
    let (definitions, project, state) = both_kinds();
    let found = run_plan(&env, &definitions, project, &state).await.unwrap();
    let main = resource(&found, "scoringConfigurations.main");
    assert_eq!(main.action, Action::Update);
    assert_eq!(main.changes.len(), 1);
    assert_eq!(main.changes[0].name, "name");
    // The weights the configuration sends along are the ones Roblox has, and the plan says so.
    let shown = found.to_json();
    let along = shown["resources"][0]["changes"][0]["sentWith"]
        .as_array()
        .unwrap();
    let carried = along
        .iter()
        .find(|entry| entry["name"] == "customSignalWeights")
        .unwrap_or_else(|| panic!("customSignalWeights is not sent along: {along:?}"));
    assert_eq!(carried["from"], "roblox");
    assert_eq!(carried["value"], json!({"skill": 8}));
    // The signal's change is the weight, and it is the only place the new weight is.
    let skill = resource(&found, "customSignals.skill");
    assert_eq!(skill.action, Action::Update);
    assert_eq!(skill.changes.len(), 1);
    assert_eq!(skill.changes[0].name, "weight");
    assert_eq!(skill.changes[0].from, Some(json!(8)));
    assert_eq!(skill.changes[0].to, json!(9));
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn an_apply_of_both_kinds_sends_each_weight_once() {
    let env = old_configuration();
    let (definitions, project, state) = both_kinds();
    let applied = run_apply(&env, &definitions, project, state).await;
    assert_eq!(
        result(&applied, "scoringConfigurations.main").outcome,
        Outcome::Updated
    );
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Updated
    );
    // The configuration's update goes first, and carries the weight Roblox has, not the new one: the
    // configuration does not set it. The signal's update carries the weight the project sets.
    env.assert_writes(&[(Method::Patch, ONE), (Method::Patch, SIGNAL)]);
    let writes = env.writes();
    assert_eq!(
        body(&writes[0]),
        Some(&json!({
            "scoringConfigurationId": "cfg-1",
            "name": "Main",
            "matchmakingSignalWeights": {"Occupancy": 1},
            "customSignalWeights": {"skill": 8}
        }))
    );
    assert_eq!(
        body(&writes[1]).unwrap()["signalConfiguration"]["weight"],
        json!(9)
    );
    // Each value is sent once: the new weight is in the signal's body and not the configuration's.
    let nines: Vec<usize> = writes
        .iter()
        .enumerate()
        .filter(|(_, w)| body(w).unwrap().to_string().contains("\"weight\":9"))
        .map(|(at, _)| at)
        .collect();
    assert_eq!(nines, [1]);
    let first = body(&writes[0]).unwrap().to_string();
    assert!(!first.contains('9'), "{first}");
}

#[tokio::test]
async fn a_project_that_sets_the_custom_weights_of_a_configuration_is_refused() {
    let env = Env::new();
    let definitions = [definition("scoringConfiguration")];
    let project = json!({"scoringConfigurations": {"main": {
        "name": "Main",
        "customSignalWeights": {"skill": 8}
    }}});
    let error = run_plan(&env, &definitions, project, &State::new())
        .await
        .unwrap_err();
    let EngineError::Invalid { location, message } = error else {
        panic!("expected an invalid project");
    };
    assert_eq!(location, "scoringConfigurations.main.customSignalWeights");
    assert!(message.contains("read-only"), "{message}");
    // Nothing was read, and nothing sent.
    assert!(env.transport.requests().is_empty());
}

// ------------------------------------------------------------------ credentials

#[test]
fn the_doctor_lists_both_calls_a_places_configuration_goes_through() {
    let spec = Spec::embedded().unwrap();
    let only = [("place".to_owned(), "scoringConfiguration".to_owned())];
    let uses = write_operations_for(&builtin().unwrap(), &spec, &only);
    // The assign call and the unassign call, and nothing of the place's other writes.
    let find = |used_by: &str| {
        uses.iter()
            .find(|u| u.used_by == [used_by])
            .unwrap_or_else(|| panic!("no operation used by {used_by}: {uses:?}"))
    };
    assert_eq!(uses.len(), 2, "{uses:?}");
    let assign = find("place (update assign)");
    assert_eq!(
        assign.operation,
        "POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/place"
    );
    let unassign = find("place (update unassign)");
    assert_eq!(
        unassign.operation,
        "DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/place/{placeId}"
    );
    // Roblox's document gives both a key's scope, and a cookie as the other way in.
    for call in [assign, unassign] {
        assert!(call.known, "{call:?}");
        assert_eq!(call.auth, AuthNeed::Key, "{call:?}");
        assert_eq!(
            call.scopes,
            ["universe.matchmaking-configuration:write"],
            "{call:?}"
        );
    }
}

#[test]
fn a_call_that_takes_a_value_away_is_a_write_the_doctor_checks_for_a_cookie() {
    let spec = Spec::embedded().unwrap();
    let cookie_op = spec
        .operation("PATCH develop/v2/universes/{universeId}/configuration")
        .unwrap()
        .id
        .clone();
    let definition = Definition::from_yaml_str(
        "
kind: sample
singleton: true
read:
  main:
    op: GET apis/cloud/v2/universes/{universeId}
update:
  set:
    op: PATCH apis/cloud/v2/universes/{universeId}
    body: json
  take:
    op: PATCH develop/v2/universes/{universeId}/configuration
    body: none
properties:
  setting:
    type: string
    read: main:/a
    write: set:/a
    unset: take
  plain:
    type: string
    read: main:/b
    write: set:/b
",
    )
    .unwrap();
    // The key sets the value, and only the cookie takes it away: the second is reported.
    assert_eq!(
        cookie_writes(std::slice::from_ref(&definition), &spec, None),
        [CookieWrite {
            kind: "sample".to_owned(),
            property: "setting".to_owned(),
            operation: cookie_op.clone(),
            target: "take".to_owned(),
        }]
    );
    // And a project that sets the property goes through both calls.
    let only = [("sample".to_owned(), "setting".to_owned())];
    let uses = write_operations_for(std::slice::from_ref(&definition), &spec, &only);
    let used_by: Vec<&str> = uses
        .iter()
        .flat_map(|u| u.used_by.iter().map(String::as_str))
        .collect();
    assert_eq!(used_by.len(), 2, "{uses:?}");
    assert!(used_by.contains(&"sample (update set)"), "{used_by:?}");
    assert!(used_by.contains(&"sample (update take)"), "{used_by:?}");
    // A property with no such call goes through its own only.
    let only = [("sample".to_owned(), "plain".to_owned())];
    let uses = write_operations_for(std::slice::from_ref(&definition), &spec, &only);
    assert_eq!(uses.len(), 1, "{uses:?}");
    assert_eq!(uses[0].used_by, ["sample (update set)"]);
}

// ------------------------------------------------------------------ import

fn place_row(id: u64, name: &str) -> Value {
    json!({"id": id, "universeId": 100, "name": name, "description": ""})
}

#[tokio::test]
async fn an_import_of_a_configuration_with_two_signals_and_two_assigned_places() {
    let env = Env::new();
    let casual = configuration(
        "cfg-1",
        "Casual",
        json!({"skill": skill(8.0), "rank": rank()}),
    );
    env.route(
        Method::Get,
        "develop.roblox.com/v1/universes/100/places",
        json!({"data": [place_row(7001, "Lobby"), place_row(7002, "Arena")], "nextPageCursor": null}),
    );
    env.route(
        Method::Get,
        "cloud/v2/universes/100/places/7001",
        json!({"displayName": "Lobby", "description": "", "serverSize": 10, "root": true}),
    );
    env.route(
        Method::Get,
        "cloud/v2/universes/100/places/7002",
        json!({"displayName": "Arena", "description": "", "serverSize": 24, "root": false}),
    );
    env.route(
        Method::Get,
        ASSIGNMENTS,
        json!({"placeScoringConfigurations": {"7001": casual, "7002": casual}}),
    );
    env.route(Method::Get, ONE, json!({"scoringConfiguration": casual}));
    env.route(Method::Get, CONFIGURATIONS, listed(vec![casual.clone()]));
    let definitions = [
        definition("place"),
        definition("scoringConfiguration"),
        definition("customSignal"),
    ];
    let result: ImportResult = import(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: project_dir(),
            state: &State::new(),
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap();
    // Both places use the configuration: it is the ID Roblox gave it, as text.
    let places = result.sections["places"].as_object().unwrap();
    assert_eq!(places.len(), 2);
    for (label, place) in places {
        assert_eq!(place["scoringConfiguration"], "cfg-1", "{label}");
    }
    assert!(
        places.contains_key("start") && places.contains_key("arena"),
        "{places:?}"
    );
    // The configuration, without the weights that are the signals': a read-only value is not imported.
    let configurations = result.sections["scoringConfigurations"]
        .as_object()
        .unwrap();
    assert_eq!(configurations.len(), 1);
    assert_eq!(configurations["casual"]["name"], "Casual");
    assert!(
        configurations["casual"]
            .get("customSignalWeights")
            .is_none()
    );
    // Each signal by its name, with the configuration it is in and the configuration of its type.
    let signals = result.sections["customSignals"].as_object().unwrap();
    assert_eq!(signals.len(), 2);
    assert_eq!(
        signals["skill"],
        json!({
            "scoringConfiguration": "cfg-1",
            "type": "ServerNumerical",
            "weight": 8,
            "description": "How far apart",
            "serverNumerical": {
                "serverAttribute": "attr-s",
                "playerAttribute": "attr-p",
                "comparison": "AbsoluteDifferentToPlayer",
                "maxRelevantDifference": 10
            }
        })
    );
    assert_eq!(
        signals["rank"],
        json!({
            "scoringConfiguration": "cfg-1",
            "type": "PlayerNumerical",
            "weight": 2,
            "playerNumerical": {
                "playerAttribute": "attr-r",
                "aggregation": "Average",
                "comparison": "AbsoluteDifferentToConstant",
                "maxRelevantDifference": 5,
                "constant": 1500
            }
        })
    );
    let bound: Vec<(&str, &str)> = result
        .bindings
        .iter()
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    for expected in [
        ("places.start", "7001"),
        ("places.arena", "7002"),
        ("scoringConfigurations.casual", "cfg-1"),
        ("customSignals.skill", "skill"),
        ("customSignals.rank", "rank"),
    ] {
        assert!(bound.contains(&expected), "{expected:?} not in {bound:?}");
    }
    // Nothing was written, and the reads of the places' other sources, which no route gave, are the
    // only requests that fell outside the routes.
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn an_import_writes_no_configuration_for_a_place_with_none_and_skips_nothing() {
    let env = Env::new();
    env.route(
        Method::Get,
        "develop.roblox.com/v1/universes/100/places",
        json!({"data": [place_row(7003, "Hub")], "nextPageCursor": null}),
    );
    env.route(
        Method::Get,
        "cloud/v2/universes/100/places/7003",
        json!({"displayName": "Hub", "description": "", "serverSize": 10, "root": true}),
    );
    env.route(
        Method::Get,
        ASSIGNMENTS,
        json!({"placeScoringConfigurations": {}}),
    );
    let result = import(
        &env.client,
        &ImportInput {
            definitions: &[definition("place")],
            universe: "100",
            project_dir: project_dir(),
            state: &State::new(),
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap();
    let hub = &result.sections["places"]["start"];
    // Roblox leaves a place with no configuration out of the map (seen live on 2026-12-02), so the
    // place has none: nothing is written for it, and nothing is skipped.
    assert!(hub.get("scoringConfiguration").is_none(), "{hub}");
    assert!(
        result
            .skipped
            .iter()
            .all(|s| s.property.as_deref() != Some("scoringConfiguration")),
        "{:?}",
        result.skipped
    );
}
