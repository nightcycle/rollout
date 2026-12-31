//! Tests for the rest of matchmaking, through the engine, over the built-in definitions: the scoring
//! configuration a place uses (`places.<label>.scoringConfiguration`, assigned, changed and taken
//! away), a scoring configuration's custom signals (`customSignals`, created, changed and deleted),
//! where a signal's weight is set (under its configuration, as `customSignalWeights`: the signal's
//! own `weight` is read-only), the credentials the doctor finds the place's two calls need, and an
//! import of a configuration with its signals and the places it is assigned to.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Every test that applies checks each request that is not a
//! GET: its method, its path and its exact body, and that no request fell outside the routes.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rbx_web::spec::Spec;
use rollout_resources::{Definition, builtin, builtin_with_patches};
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
            other_tables: &[],
            unknown_tables: &[],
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
        other_tables: &[],
        unknown_tables: &[],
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

/// The signal `skill` as Roblox lists it: its weight is the configuration's to set, and is only read here.
fn skill(weight: f64) -> Value {
    skill_described(weight, "How far apart")
}

fn skill_described(weight: f64, description: &str) -> Value {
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
    skill["description"] = json!(description);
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

/// A project that has a signal under the label `skill`, called `skill` on Roblox, in the configuration
/// `cfg-1`. It sets no weight: a project sets a signal's weight under the configuration, as
/// `customSignalWeights`.
fn skill_project() -> Value {
    json!({"customSignals": {"skill": {
        "name": "skill",
        "scoringConfiguration": "cfg-1",
        "type": "ServerNumerical",
        "description": "How far apart",
        "serverNumerical": {
            "serverAttribute": "attr-s",
            "playerAttribute": "attr-p",
            "comparison": "AbsoluteDifferentToPlayer",
            "maxRelevantDifference": 10
        }
    }}})
}

/// State once the label `skill` is bound to the signal called `skill` in the configuration `cfg-1`: a
/// signal's ID is its configuration's ID and its name joined.
fn skill_state() -> State {
    state_with(&[("customSignals.skill", "cfg-1/skill")])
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
        skill_project(),
        &State::new(),
    )
    .await
    .unwrap();
    let planned = resource(&found, "customSignals.skill");
    assert_eq!(planned.action, Action::Create);
    // The label is the project's own, and the signal's ID is its configuration's and its name: the
    // plan has none to name before the signal is made, and the apply makes it from the project's values.
    assert_eq!(planned.id, None);
    let mut names: Vec<&str> = planned.changes.iter().map(|c| c.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "description",
            "name",
            "scoringConfiguration",
            "serverNumerical.comparison",
            "serverNumerical.maxRelevantDifference",
            "serverNumerical.playerAttribute",
            "serverNumerical.serverAttribute",
            "type",
        ]
    );
    // The weight is not among them: it is read-only, and set under the configuration.
    assert!(planned.changes.iter().all(|c| c.name != "weight"));
    assert!(planned.skipped.is_empty(), "{:?}", planned.skipped);
    assert!(planning.writes().is_empty());
    // A label that is bound to nothing is a signal to make once the plan has looked up the ID the create
    // would give it (`cfg-1/skill`): the one request is the read of the list, which has no such signal.
    let reads: Vec<String> = planning
        .transport
        .requests()
        .iter()
        .map(|r| format!("{} {}", r.method, r.url))
        .collect();
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert!(
        reads[0].starts_with("GET ") && reads[0].contains(CONFIGURATIONS),
        "{reads:?}"
    );
    let env = Env::new();
    // The plan reads the list and finds no such signal; the read that confirms the create finds it.
    // Roblox lists the new signal at weight 0.0, as it did live on 2026-12-02: the create takes none.
    env.then(
        CONFIGURATIONS,
        listed(vec![configuration("cfg-1", "Casual", json!({}))]),
        listed(vec![configuration(
            "cfg-1",
            "Casual",
            json!({"skill": skill(0.0)}),
        )]),
    );
    env.route(Method::Post, SIGNALS, listed(vec![]));
    let definitions = [definition("customSignal")];
    let applied = run_apply(&env, &definitions, skill_project(), State::new()).await;
    let created = result(&applied, "customSignals.skill");
    assert_eq!(created.outcome, Outcome::Created);
    assert_eq!(created.id.as_deref(), Some("cfg-1/skill"));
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
    // Its configuration and its name are its ID, and state now says the label is managed.
    assert_eq!(
        applied
            .state
            .resource("customSignals.skill")
            .map(|r| r.id.as_str()),
        Some("cfg-1/skill")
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
    let project =
        json!({"customSignals": {"skill": {"name": "skill", "description": "How far apart"}}});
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
async fn a_signal_the_project_does_not_name_is_not_created_either() {
    // The signal's ID is made of its configuration's ID and its name, so a create without the name
    // cannot say which signal it makes: the plan says what to set, and sends nothing.
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![configuration("cfg-1", "Casual", json!({}))]),
    );
    let definitions = [definition("customSignal")];
    let project = json!({"customSignals": {"skill": {
        "scoringConfiguration": "cfg-1",
        "description": "How far apart"
    }}});
    let found = run_plan(&env, &definitions, project, &State::new())
        .await
        .unwrap();
    let skill = resource(&found, "customSignals.skill");
    assert_eq!(skill.action, Action::None);
    assert_eq!(skill.skipped.len(), 1, "{:?}", skill.skipped);
    assert_eq!(skill.skipped[0].name, "name");
    assert_eq!(
        skill.skipped[0].reason,
        "a customSignal cannot be created without it: the new item's ID is made of it; set customSignals.skill.name"
    );
    // Apply says the same, and sends nothing.
    let applied = run_apply(
        &env,
        &definitions,
        json!({"customSignals": {"skill": {
            "scoringConfiguration": "cfg-1",
            "description": "How far apart"
        }}}),
        State::new(),
    )
    .await;
    let skill = result(&applied, "customSignals.skill");
    assert_eq!(skill.skipped.len(), 1, "{:?}", skill.skipped);
    assert!(
        skill.skipped[0]
            .reason
            .ends_with("set customSignals.skill.name"),
        "{}",
        skill.skipped[0].reason
    );
    env.assert_writes(&[]);
}

/// Roblox with the configuration `cfg-1` and its two signals, the description of `skill` being
/// `before` until a call is made and `after` from then on, its weight 8 throughout.
fn two_signals(before: &str, after: &str) -> Env {
    let env = Env::new();
    env.then(
        CONFIGURATIONS,
        listed(vec![configuration(
            "cfg-1",
            "Casual",
            json!({"skill": skill_described(8.0, before), "rank": rank()}),
        )]),
        listed(vec![configuration(
            "cfg-1",
            "Casual",
            json!({"skill": skill_described(8.0, after), "rank": rank()}),
        )]),
    );
    env.route(Method::Patch, SIGNAL, listed(vec![]));
    env
}

#[tokio::test]
async fn a_signal_is_changed_by_an_update_that_carries_its_configuration_and_the_rest_of_it() {
    let env = two_signals("How far apart", "How near");
    let definitions = [definition("customSignal")];
    // Only the description is written, and only the description changes.
    let project = json!({"customSignals": {"skill": {"description": "How near"}}});
    let found = run_plan(&env, &definitions, project.clone(), &skill_state())
        .await
        .unwrap();
    let skill_plan = resource(&found, "customSignals.skill");
    assert_eq!(skill_plan.action, Action::Update);
    assert_eq!(skill_plan.changes.len(), 1);
    assert_eq!(skill_plan.changes[0].name, "description");
    assert_eq!(skill_plan.changes[0].from, Some(json!("How far apart")));
    assert_eq!(skill_plan.changes[0].to, json!("How near"));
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
    for name in ["type", "serverNumerical.serverAttribute"] {
        assert!(along.iter().any(|n| n == name), "{name} not in {along:?}");
    }
    assert!(
        !along.iter().any(|n| n.starts_with("playerNumerical.")),
        "{along:?}"
    );
    // The weight is not sent: it is read-only, and the update ignores it.
    assert!(!along.iter().any(|n| n == "weight"), "{along:?}");
    env.assert_matched();
    let env = two_signals("How far apart", "How near");
    let applied = run_apply(&env, &definitions, project, skill_state()).await;
    let updated = result(&applied, "customSignals.skill");
    assert_eq!(updated.outcome, Outcome::Updated);
    // The call replaces the signal whole, so everything it sent counts as written, and each of those
    // was read back: the description changed, and the rest is what it was.
    assert_eq!(
        updated.written,
        [
            "type",
            "description",
            "serverNumerical.serverAttribute",
            "serverNumerical.playerAttribute",
            "serverNumerical.comparison",
            "serverNumerical.maxRelevantDifference"
        ]
    );
    assert!(updated.unconfirmed.is_empty(), "{:?}", updated.unconfirmed);
    env.assert_writes(&[(Method::Patch, SIGNAL)]);
    // The configuration the signal is in is in the body, as Roblox lists it for the signal: the
    // update is refused without it (seen live on 2026-12-02). The weight is nowhere in the body.
    assert_eq!(
        body(&env.writes()[0]),
        Some(&json!({
            "scoringConfigurationId": "cfg-1",
            "signalConfiguration": {
                "name": "skill",
                "customSignalType": "ServerNumerical",
                "description": "How near",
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
async fn an_updates_body_names_the_configuration_roblox_says_the_signal_is_in_not_the_projects() {
    // Two configurations, and the label is bound to the signal that is in the second, while the
    // project names the first for it: the plan skips the change of configuration, and the update that
    // changes the description is addressed, in its path and in its body, to the configuration the
    // binding names, which is the one the signal is in.
    //
    // This test once held the other half of it too: with no binding, the same project was matched by
    // the signal's name alone to the signal of that name in the second configuration, which the project
    // never named, and overwrote it. A project's signal is the signal of its configuration now: with
    // no binding it is a signal to make, in the configuration the project names (see
    // `custom_signal_identity_tests`).
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            configuration("cfg-0", "Other", json!({})),
            configuration("cfg-1", "Casual", json!({"skill": skill(8.0)})),
        ]),
    );
    env.route(Method::Patch, SIGNAL, listed(vec![]));
    let project = json!({"customSignals": {"skill": {
        "scoringConfiguration": "cfg-0",
        "description": "How near"
    }}});
    let applied = run_apply(&env, &[definition("customSignal")], project, skill_state()).await;
    let updated = result(&applied, "customSignals.skill");
    assert_eq!(updated.skipped.len(), 1, "{:?}", updated.skipped);
    assert_eq!(updated.skipped[0].name, "scoringConfiguration");
    env.assert_writes(&[(Method::Patch, SIGNAL)]);
    let writes = env.writes();
    assert!(
        writes[0].url.contains("scoring-configuration/cfg-1/"),
        "{}",
        writes[0].url
    );
    assert_eq!(
        body(&writes[0]).unwrap()["scoringConfigurationId"],
        json!("cfg-1")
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
    let project = json!({"customSignals": {"skill": {"description": "How near"}}});
    let found = run_plan(&env, &definitions, project, &skill_state())
        .await
        .unwrap();
    let skill_plan = resource(&found, "customSignals.skill");
    assert_eq!(skill_plan.action, Action::None);
    assert_eq!(skill_plan.skipped.len(), 1);
    assert_eq!(skill_plan.skipped[0].name, "description");
    assert!(
        skill_plan.skipped[0].reason.contains("could not be read"),
        "{}",
        skill_plan.skipped[0].reason
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_signal_is_not_moved_to_another_configuration_by_an_update() {
    // The configuration is in the path of every call, in the body of the create (where the project's
    // value is written) and in the body of the update (where it is the item's own), so naming another
    // one for a signal that exists is a skip that says so, and nothing is sent.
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
    let found = run_plan(&env, &definitions, project, &skill_state())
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
    let state = skill_state();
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
    let state = skill_state();
    let applied = run_apply(&env, &[definition("customSignal")], json!({}), state).await;
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Removed
    );
    env.assert_writes(&[]);
    assert!(applied.state.resource("customSignals.skill").is_none());
}

#[tokio::test]
async fn a_name_two_configurations_both_hold_fails_nothing_and_each_signal_is_its_own() {
    // The document does not say that a signal's name is unique across configurations, and a signal is
    // the signal of its configuration: a name that two configurations both hold fails no list, and the
    // label is bound to the signal of the configuration it was made for.
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            configuration("cfg-0", "Other", json!({"skill": skill(1.0)})),
            configuration("cfg-1", "Casual", json!({"skill": skill(8.0)})),
        ]),
    );
    env.route(Method::Patch, SIGNAL, listed(vec![]));
    let definitions = [definition("customSignal")];
    let mut project = skill_project();
    project["customSignals"]["skill"]["description"] = json!("How near");
    let found = run_plan(&env, &definitions, project, &skill_state())
        .await
        .unwrap();
    let skill_plan = resource(&found, "customSignals.skill");
    assert_eq!(skill_plan.action, Action::Update);
    assert_eq!(skill_plan.changes.len(), 1, "{:?}", skill_plan.changes);
    assert_eq!(skill_plan.changes[0].name, "description");
    // The change is to the signal of `cfg-1`, whose description is `How far apart`.
    assert_eq!(skill_plan.changes[0].from, Some(json!("How far apart")));
    assert!(skill_plan.skipped.is_empty(), "{:?}", skill_plan.skipped);
    assert!(env.writes().is_empty());
}

// ------------------------------------------------------------------ a signal's weight is the configuration's

/// The configuration `cfg-1` as the read of one returns it, with this custom signal.
fn cfg_one(name: &str, skill: Value) -> Value {
    json!({"scoringConfiguration": configuration("cfg-1", name, json!({"skill": skill}))})
}

/// Roblox with the configuration `cfg-1` and its signal `skill`. Until a call is made the
/// configuration is called `Old`, and the signal is at weight 8 with the description `How far apart`;
/// from then on the configuration is called `Main`, and the signal is at weight `after` with the
/// description `described`.
fn old_configuration(after: f64, described: &str) -> Env {
    let env = Env::new();
    env.then(
        ONE,
        cfg_one("Old", skill(8.0)),
        cfg_one("Main", skill_described(after, described)),
    );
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
            json!({"skill": skill_described(after, described)}),
        )]),
    );
    env.route(Method::Patch, ONE, json!({}));
    env.route(Method::Patch, SIGNAL, json!({}));
    env
}

fn both_kinds(project: Value) -> (Vec<Definition>, Value, State) {
    let definitions = vec![
        definition("scoringConfiguration"),
        definition("customSignal"),
    ];
    let state = state_with(&[("scoringConfigurations.main", "cfg-1")]);
    (definitions, project, state)
}

/// As [`both_kinds`], when the signal `skill` exists and is bound.
fn both_kinds_with_the_signal_bound(project: Value) -> (Vec<Definition>, Value, State) {
    let (definitions, project, mut state) = both_kinds(project);
    state.bind("customSignals.skill", "cfg-1/skill");
    (definitions, project, state)
}

/// What a project says to set a signal's weight: under its configuration, by the signal's name.
fn weight_project(weight: f64) -> Value {
    json!({"scoringConfigurations": {"main": {
        "name": "Main",
        "customSignalWeights": {"skill": weight}
    }}})
}

#[tokio::test]
async fn a_signals_weight_is_set_by_the_configurations_update_and_by_no_call_of_the_signal() {
    let definitions = [
        definition("scoringConfiguration"),
        definition("customSignal"),
    ];
    let state = state_with(&[("scoringConfigurations.main", "cfg-1")]);
    // The plan changes the configuration's map of weights, as one value. (Roblox still calls the
    // configuration `Old`, so the project's name is a change too; the weights are what matters here.)
    let planning = old_configuration(9.0, "How far apart");
    let found = run_plan(&planning, &definitions, weight_project(9.0), &state)
        .await
        .unwrap();
    let main = resource(&found, "scoringConfigurations.main");
    assert_eq!(main.action, Action::Update);
    let weights = main
        .changes
        .iter()
        .find(|change| change.name == "customSignalWeights")
        .unwrap_or_else(|| panic!("no change to the weights: {:?}", main.changes));
    assert_eq!(weights.from, Some(json!({"skill": 8})));
    assert_eq!(weights.to, json!({"skill": 9}));
    assert!(planning.writes().is_empty());
    let env = old_configuration(9.0, "How far apart");
    let applied = run_apply(&env, &definitions, weight_project(9.0), state).await;
    let main = result(&applied, "scoringConfigurations.main");
    assert_eq!(main.outcome, Outcome::Updated);
    assert!(main.written.contains(&"customSignalWeights".to_owned()));
    // Seen live on 2026-12-02: this call sets the weight, and the signal is read at it afterwards.
    assert!(main.unconfirmed.is_empty(), "{:?}", main.unconfirmed);
    // One call, to the configuration, and none to the signal: its own calls would ignore a weight.
    env.assert_writes(&[(Method::Patch, ONE)]);
    assert_eq!(
        body(&env.writes()[0]),
        Some(&json!({
            "scoringConfigurationId": "cfg-1",
            "name": "Main",
            "matchmakingSignalWeights": {"Occupancy": 1},
            "customSignalWeights": {"skill": 9}
        }))
    );
}

#[tokio::test]
async fn an_apply_of_both_kinds_sends_the_weight_through_the_configuration_only() {
    let env = old_configuration(9.0, "How near");
    let project = json!({
        "scoringConfigurations": {"main": {
            "name": "Main",
            "customSignalWeights": {"skill": 9}
        }},
        "customSignals": {"skill": {"description": "How near"}}
    });
    let (definitions, project, state) = both_kinds_with_the_signal_bound(project);
    let applied = run_apply(&env, &definitions, project, state).await;
    assert_eq!(
        result(&applied, "scoringConfigurations.main").outcome,
        Outcome::Updated
    );
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Updated
    );
    // The configuration's update goes first, and carries the weight the project sets under it. The
    // signal's update carries its configuration's ID and its own description, and no weight.
    env.assert_writes(&[(Method::Patch, ONE), (Method::Patch, SIGNAL)]);
    let writes = env.writes();
    assert_eq!(
        body(&writes[0]),
        Some(&json!({
            "scoringConfigurationId": "cfg-1",
            "name": "Main",
            "matchmakingSignalWeights": {"Occupancy": 1},
            "customSignalWeights": {"skill": 9}
        }))
    );
    assert_eq!(
        body(&writes[1]),
        Some(&json!({
            "scoringConfigurationId": "cfg-1",
            "signalConfiguration": {
                "name": "skill",
                "customSignalType": "ServerNumerical",
                "description": "How near",
                "serverNumericalSignalConfiguration": {
                    "serverAttribute": {"id": "attr-s"},
                    "playerAttribute": {"id": "attr-p"},
                    "comparisonType": "AbsoluteDifferentToPlayer",
                    "maxRelevantDifference": 10
                }
            }
        }))
    );
    // The new weight is sent once, and not by the signal.
    assert!(!body(&writes[1]).unwrap().to_string().contains("weight"));
}

#[tokio::test]
async fn a_configuration_that_does_not_set_the_weights_sends_the_ones_roblox_has() {
    // Roblox refuses an update without the map (seen live on 2026-12-01), and a project need not
    // set it: the call carries what Roblox lists, from each signal's weight.
    let env = old_configuration(8.0, "How far apart");
    let project = json!({"scoringConfigurations": {"main": {"name": "Main"}}});
    let (definitions, project, state) = both_kinds(project);
    let applied = run_apply(&env, &definitions, project, state).await;
    assert_eq!(
        result(&applied, "scoringConfigurations.main").outcome,
        Outcome::Updated
    );
    env.assert_writes(&[(Method::Patch, ONE)]);
    assert_eq!(
        body(&env.writes()[0]),
        Some(&json!({
            "scoringConfigurationId": "cfg-1",
            "name": "Main",
            "matchmakingSignalWeights": {"Occupancy": 1},
            "customSignalWeights": {"skill": 8}
        }))
    );
}

#[tokio::test]
async fn a_project_that_sets_a_signals_own_weight_is_refused_and_told_where_to_set_it() {
    let env = Env::new();
    let definitions = [definition("customSignal")];
    let project = json!({"customSignals": {"skill": {
        "scoringConfiguration": "cfg-1",
        "weight": 9
    }}});
    let error = run_plan(&env, &definitions, project, &State::new())
        .await
        .unwrap_err();
    let EngineError::Invalid { location, message } = error else {
        panic!("expected an invalid project");
    };
    assert_eq!(location, "customSignals.skill.weight");
    assert!(message.contains("read-only"), "{message}");
    // It says where the weight is set, in the definition's own words.
    let note = definitions[0]
        .property("weight")
        .and_then(|weight| weight.read_only_note.clone())
        .unwrap();
    assert!(message.ends_with(&note), "{message}");
    assert!(message.contains("scoring configuration"), "{message}");
    assert!(message.contains("customSignalWeights"), "{message}");
    // Nothing was read, and nothing sent.
    assert!(env.transport.requests().is_empty());
}

#[tokio::test]
async fn a_map_of_custom_weights_equal_to_what_roblox_lists_is_no_change() {
    // Setting the map is no error: it is where a signal's weight is set. It is compared as one value.
    let env = old_configuration(9.0, "How far apart");
    let definitions = [definition("scoringConfiguration")];
    let state = state_with(&[("scoringConfigurations.main", "cfg-1")]);
    let found = run_plan(&env, &definitions, weight_project(8.0), &state)
        .await
        .unwrap();
    let main = resource(&found, "scoringConfigurations.main");
    assert!(
        main.changes.iter().all(|c| c.name != "customSignalWeights"),
        "{:?}",
        main.changes
    );
    assert!(main.skipped.is_empty(), "{:?}", main.skipped);
}

/// Roblox with the configuration `cfg-1` and no signal, as before the first apply.
fn no_signals_yet() -> Env {
    let env = Env::new();
    // Whatever Roblox does with an entry for a signal that does not exist yet was not tried: the
    // configuration reads as it did, and the test says nothing of what the report holds.
    env.route(
        Method::Get,
        ONE,
        json!({"scoringConfiguration": configuration("cfg-1", "Main", json!({}))}),
    );
    env.then(
        CONFIGURATIONS,
        listed(vec![configuration("cfg-1", "Main", json!({}))]),
        // Roblox lists the signal at weight 0.0 once it is made, whatever weight its create was sent.
        listed(vec![configuration(
            "cfg-1",
            "Main",
            json!({"skill": rank_named("skill", 0.0)}),
        )]),
    );
    env.route(Method::Patch, ONE, json!({}));
    env.route(Method::Post, SIGNALS, listed(vec![]));
    env
}

/// A signal of type `PlayerNumerical`, called `name`, at this weight.
fn rank_named(name: &str, weight: f64) -> Value {
    let mut rank = rank();
    rank["name"] = json!(name);
    rank["weight"] = json!(weight);
    rank
}

fn new_signal_with_a_weight() -> Value {
    json!({
        "scoringConfigurations": {"main": {
            "name": "Main",
            "customSignalWeights": {"skill": 1}
        }},
        "customSignals": {"skill": {
            "name": "skill",
            "scoringConfiguration": "cfg-1",
            "type": "PlayerNumerical",
            "playerNumerical": {
                "playerAttribute": "attr-r",
                "aggregation": "Average",
                "comparison": "AbsoluteDifferentToConstant",
                "maxRelevantDifference": 5,
                "constant": 1500
            }
        }}
    })
}

#[tokio::test]
async fn the_first_run_makes_the_signal_and_a_weight_for_it_waits_for_the_next() {
    // Kinds run in order, a configuration before its signals, so in the apply that makes a signal the
    // configuration's update goes first, when the signal is not there to be given a weight, and the
    // signal is then made with the weight Roblox gives a new one (0.0): "Kinds run in order" in
    // `docs/guide/project-file.md`.
    let planning = no_signals_yet();
    let (definitions, project, state) = both_kinds(new_signal_with_a_weight());
    let found = run_plan(&planning, &definitions, project.clone(), &state)
        .await
        .unwrap();
    let main = resource(&found, "scoringConfigurations.main");
    assert_eq!(main.action, Action::Update);
    let weights = main
        .changes
        .iter()
        .find(|change| change.name == "customSignalWeights")
        .unwrap_or_else(|| panic!("no change to the weights: {:?}", main.changes));
    assert_eq!(weights.from, Some(json!({})));
    assert_eq!(weights.to, json!({"skill": 1}));
    let skill = resource(&found, "customSignals.skill");
    assert_eq!(skill.action, Action::Create);
    // The signal's create carries no weight: it has none to carry.
    assert!(skill.changes.iter().all(|c| c.name != "weight"));
    assert!(planning.writes().is_empty());
    let env = no_signals_yet();
    let applied = run_apply(&env, &definitions, project, state).await;
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Created
    );
    env.assert_writes(&[(Method::Patch, ONE), (Method::Post, SIGNALS)]);
    let writes = env.writes();
    assert_eq!(
        body(&writes[0]).unwrap()["customSignalWeights"],
        json!({"skill": 1})
    );
    assert!(!body(&writes[1]).unwrap().to_string().contains("weight"));
}

#[tokio::test]
async fn the_second_run_plans_the_weight_of_the_signal_the_first_run_made() {
    // The signal exists now, at the weight 0.0 that Roblox gave it. The project still says 1 under
    // the configuration, and the plan shows the change, and none for the signal.
    let env = Env::new();
    let made = json!({"skill": rank_named("skill", 0.0)});
    env.route(
        Method::Get,
        ONE,
        json!({"scoringConfiguration": configuration("cfg-1", "Main", made.clone())}),
    );
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![configuration("cfg-1", "Main", made)]),
    );
    let (definitions, project, state) =
        both_kinds_with_the_signal_bound(new_signal_with_a_weight());
    let found = run_plan(&env, &definitions, project, &state).await.unwrap();
    let main = resource(&found, "scoringConfigurations.main");
    assert_eq!(main.action, Action::Update);
    assert_eq!(main.changes.len(), 1, "{:?}", main.changes);
    assert_eq!(main.changes[0].name, "customSignalWeights");
    assert_eq!(main.changes[0].from, Some(json!({"skill": 0})));
    assert_eq!(main.changes[0].to, json!({"skill": 1}));
    // The signal is as the project says, and its weight is not the signal's to set.
    let skill = resource(&found, "customSignals.skill");
    assert_eq!(skill.action, Action::None);
    assert!(skill.changes.is_empty(), "{:?}", skill.changes);
    assert!(skill.skipped.is_empty(), "{:?}", skill.skipped);
    assert!(env.writes().is_empty());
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
            other_tables: &[],
            unknown_tables: &[],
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
    // The configuration, with the weights of its signals: that is where a signal's weight is set.
    let configurations = result.sections["scoringConfigurations"]
        .as_object()
        .unwrap();
    assert_eq!(configurations.len(), 1);
    assert_eq!(configurations["casual"]["name"], "Casual");
    assert_eq!(
        configurations["casual"]["customSignalWeights"],
        json!({"skill": 8, "rank": 2})
    );
    // Each signal under a label suggested from its name, with the configuration it is in, its name and
    // the configuration of its type, and without its weight, which is read-only and is the
    // configuration's to set.
    let signals = result.sections["customSignals"].as_object().unwrap();
    assert_eq!(signals.len(), 2);
    assert_eq!(
        signals["skill"],
        json!({
            "scoringConfiguration": "cfg-1",
            "name": "skill",
            "type": "ServerNumerical",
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
            "name": "rank",
            "type": "PlayerNumerical",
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
        ("customSignals.skill", "cfg-1/skill"),
        ("customSignals.rank", "cfg-1/rank"),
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
            other_tables: &[],
            unknown_tables: &[],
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
