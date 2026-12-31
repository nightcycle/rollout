//! The fifteenth reading's finding 3, through the engine: a scoring configuration's `customSignalWeights`
//! is a map that Roblox merges an update into (seen live on 2026-12-02: the update sets the weight of each
//! signal the map names, and keeps the weight of a signal it leaves out). It was compared and sent as one
//! value, so a map that left out a signal Roblox has was a change on every run, written and reported
//! unconfirmed every time, and `rollout plan --detailed-exitcode` exited 2 for ever. It is now compared as
//! "the live map has every entry the project sets, at that value", and a write sends the entries that
//! differ.
//!
//! The kind is the built-in scoring configuration. Every client is over a `RoutedTransport` with a
//! `FakeClock` and every store is a memory store: nothing here can open a connection. Every request that
//! is not a GET is checked with its method, its path and its exact body.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const ONE: &str = "scoring-configuration/cfg-1";

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
}

impl Env {
    /// Roblox has the configuration `cfg-1` as `before` says until a call is made, and as `after` says
    /// from then on.
    fn new(before: Value, after: Value) -> Self {
        let (client, transport) = routed_client();
        transport.route_json_times(Method::Get, ONE, 200, before, 1);
        transport.route_json(Method::Get, ONE, 200, after);
        transport.route_json(Method::Patch, ONE, 200, json!({}));
        Self { client, transport }
    }

    /// Roblox has the configuration as `held` says, and keeps it so.
    fn still(held: Value) -> Self {
        Self::new(held.clone(), held)
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }
}

/// The configuration `cfg-1` as the read of one returns it, with these weights of custom signals: the
/// signals are listed by name, each holding its weight, as Roblox lists them.
fn configuration(name: &str, weights: &[(&str, f64)]) -> Value {
    let signals: Map<String, Value> = weights
        .iter()
        .map(|(signal, weight)| {
            (
                (*signal).to_owned(),
                json!({"name": signal, "weight": weight, "customSignalType": "PlayerNumerical"}),
            )
        })
        .collect();
    json!({"scoringConfiguration": {
        "id": "cfg-1",
        "name": name,
        "signalWeights": {"Occupancy": {"weight": 1.0, "signalType": "Occupancy"}},
        "customSignals": signals,
        "createdTime": "2026-12-01T00:00:00Z",
        "updatedTime": "2026-12-01T00:00:00Z"
    }})
}

fn project(weights: Value) -> Map<String, Value> {
    json!({"scoringConfigurations": {"main": {"name": "Main", "customSignalWeights": weights}}})
        .as_object()
        .cloned()
        .unwrap()
}

fn state() -> State {
    let mut state = State::new();
    state.bind("scoringConfigurations.main", "cfg-1");
    state
}

async fn planned(env: &Env, sections: &Map<String, Value>) -> Plan {
    plan(
        &env.client,
        &PlanInput {
            definitions: &[definition("scoringConfiguration")],
            sections,
            state: &state(),
            universe: "100",
            project_dir: Path::new(env!("CARGO_MANIFEST_DIR")),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

async fn applied(env: &Env, sections: &Map<String, Value>) -> ApplyReport {
    let store = MemoryStore::new();
    let mut state = state();
    apply(
        &env.client,
        &ApplyInput {
            definitions: &[definition("scoringConfiguration")],
            sections,
            universe: "100",
            project_dir: Path::new(env!("CARGO_MANIFEST_DIR")),
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "test",
                written_at: "2026-12-02T15:00:00Z",
                lock_owner: "me",
                now: 1_000,
                lock_seconds: 600,
            },
        },
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap()
}

fn main_of(plan: &Plan) -> &ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == "scoringConfigurations.main")
        .unwrap()
}

fn main_result(report: &ApplyReport) -> &ResourceResult {
    report
        .resources
        .iter()
        .find(|r| r.address == "scoringConfigurations.main")
        .unwrap()
}

fn body(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

/// `r4`: Roblox has `skill` and `rank`, and the project sets `skill` only. The map is no change, run
/// after run, and the plan says once how many entries Roblox holds that the project does not set.
#[tokio::test]
async fn a_map_that_leaves_out_a_signal_roblox_has_is_no_change_run_after_run() {
    let held = configuration("Main", &[("skill", 1.0), ("rank", 0.0)]);
    for run in 1..=2 {
        let env = Env::still(held.clone());
        let sections = project(json!({"skill": 1}));
        let found = planned(&env, &sections).await;
        let main = main_of(&found);
        assert_eq!(main.action, Action::None, "run {run}: {:?}", main.changes);
        assert!(main.changes.is_empty(), "run {run}: {:?}", main.changes);
        assert!(main.skipped.is_empty(), "run {run}: {:?}", main.skipped);
        assert!(!found.has_changes(), "run {run}");
        // What the project leaves out is said once, for the property.
        assert_eq!(main.notes.len(), 1, "run {run}: {:?}", main.notes);
        assert_eq!(main.notes[0].name, "customSignalWeights");
        assert_eq!(
            main.notes[0].text,
            "1 on Roblox not in the project; Roblox keeps them"
        );
        // In `--json` it is in the resource's `notes`.
        assert_eq!(
            found.to_json()["resources"][0]["notes"],
            json!([{
                "name": "customSignalWeights",
                "text": "1 on Roblox not in the project; Roblox keeps them"
            }]),
            "run {run}"
        );
        // And apply sends nothing.
        let env = Env::still(held.clone());
        let report = applied(&env, &sections).await;
        assert!(env.writes().is_empty(), "run {run}: {:?}", env.writes());
        assert_eq!(main_result(&report).outcome, Outcome::Unchanged);
    }
}

/// A weight that differs is a change by that entry alone: the plan shows what Roblox has for it and what
/// is to be set, and the update sends it, with the rest of the configuration as a whole call does. Roblox
/// keeps `rank`, and the read afterwards confirms the entry.
#[tokio::test]
async fn a_changed_weight_is_one_write_of_that_entry_and_is_confirmed() {
    let before = configuration("Main", &[("skill", 1.0), ("rank", 0.0)]);
    let after = configuration("Main", &[("skill", 8.0), ("rank", 0.0)]);
    let sections = project(json!({"skill": 8}));
    let env = Env::new(before.clone(), after.clone());
    let found = planned(&env, &sections).await;
    let main = main_of(&found);
    assert_eq!(main.action, Action::Update);
    assert_eq!(main.changes.len(), 1, "{:?}", main.changes);
    assert_eq!(main.changes[0].name, "customSignalWeights");
    assert_eq!(main.changes[0].from, Some(json!({"skill": 1})));
    assert_eq!(main.changes[0].to, json!({"skill": 8}));
    assert_eq!(
        main.changes[0].note.as_deref(),
        Some("sets these entries on Roblox; it keeps every other entry and cannot take one away")
    );
    assert!(env.writes().is_empty());

    let env = Env::new(before, after);
    let report = applied(&env, &sections).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].method, Method::Patch);
    assert!(writes[0].url.ends_with(ONE), "{}", writes[0].url);
    assert_eq!(
        body(&writes[0]),
        &json!({
            "scoringConfigurationId": "cfg-1",
            "name": "Main",
            "matchmakingSignalWeights": {"Occupancy": 1},
            "customSignalWeights": {"skill": 8}
        })
    );
    let main = main_result(&report);
    assert_eq!(main.outcome, Outcome::Updated);
    assert!(
        main.written.contains(&"customSignalWeights".to_owned()),
        "{:?}",
        main.written
    );
    // Roblox lists `skill` at 8 afterwards and `rank` where it was: the entry sent is there.
    assert!(main.unconfirmed.is_empty(), "{:?}", main.unconfirmed);
    assert!(env.transport.unmatched().is_empty());
}

/// A write that Roblox did not take is still unconfirmed: the read afterwards must have every entry
/// that was sent.
#[tokio::test]
async fn a_weight_the_read_afterwards_does_not_show_is_unconfirmed() {
    let held = configuration("Main", &[("skill", 1.0), ("rank", 0.0)]);
    let env = Env::still(held);
    let report = applied(&env, &project(json!({"skill": 8}))).await;
    assert_eq!(env.writes().len(), 1);
    let main = main_result(&report);
    assert_eq!(main.unconfirmed.len(), 1, "{:?}", main.unconfirmed);
    assert_eq!(main.unconfirmed[0].name, "customSignalWeights");
    assert_eq!(
        main.unconfirmed[0].reason,
        "written, but the live value did not change"
    );
}

/// What the live record showed (step S4): a map that is empty, with a signal at weight 1 on Roblox, is
/// no change, where it was a write that Roblox took and left as it was, reported unconfirmed.
#[tokio::test]
async fn an_empty_map_does_not_take_a_weight_away_and_is_no_change() {
    let env = Env::still(configuration("Main", &[("skill", 1.0)]));
    let sections = project(json!({}));
    let found = planned(&env, &sections).await;
    let main = main_of(&found);
    assert_eq!(main.action, Action::None, "{:?}", main.changes);
    assert!(!found.has_changes());
    assert_eq!(main.notes.len(), 1, "{:?}", main.notes);
    assert_eq!(
        main.notes[0].text,
        "1 on Roblox not in the project; Roblox keeps them"
    );
    let env = Env::still(configuration("Main", &[("skill", 1.0)]));
    let report = applied(&env, &sections).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(main_result(&report).outcome, Outcome::Unchanged);
}

/// A map that sets every weight Roblox has, at those weights, is no change and has nothing to say.
#[tokio::test]
async fn a_map_equal_to_what_roblox_lists_is_no_change_and_says_nothing() {
    let env = Env::still(configuration("Main", &[("skill", 1.0), ("rank", 2.0)]));
    let found = planned(&env, &project(json!({"rank": 2, "skill": 1}))).await;
    let main = main_of(&found);
    assert_eq!(main.action, Action::None);
    assert!(main.notes.is_empty(), "{:?}", main.notes);
}

/// An entry for a signal Roblox does not list is a change every run: Roblox has nothing to set it on. The
/// plan shows it as what is to be added to an empty map.
#[tokio::test]
async fn an_entry_for_a_signal_roblox_does_not_have_is_still_a_change() {
    let env = Env::still(configuration("Main", &[("skill", 1.0)]));
    let found = planned(&env, &project(json!({"skill": 1, "ghost": 3}))).await;
    let main = main_of(&found);
    assert_eq!(main.action, Action::Update);
    assert_eq!(main.changes.len(), 1);
    assert_eq!(main.changes[0].from, Some(json!({})));
    assert_eq!(main.changes[0].to, json!({"ghost": 3}));
}

/// A change to another property carries the map the project sets, whole, and one it does not set carries
/// what Roblox has: the call replaces the item, and Roblox refuses it without the map.
#[tokio::test]
async fn a_change_to_another_property_carries_the_map_and_sets_nothing_new_by_it() {
    let held = configuration("Old", &[("skill", 1.0), ("rank", 0.0)]);
    // The project renames the configuration, and sets one of the two weights, at what it is.
    let env = Env::new(
        held.clone(),
        configuration("Main", &[("skill", 1.0), ("rank", 0.0)]),
    );
    let report = applied(&env, &project(json!({"skill": 1}))).await;
    assert_eq!(env.writes().len(), 1);
    assert_eq!(
        body(&env.writes()[0]),
        &json!({
            "scoringConfigurationId": "cfg-1",
            "name": "Main",
            "matchmakingSignalWeights": {"Occupancy": 1},
            "customSignalWeights": {"skill": 1}
        })
    );
    let main = main_result(&report);
    assert!(main.unconfirmed.is_empty(), "{:?}", main.unconfirmed);
    // A project that sets no map sends the weights Roblox has.
    let env = Env::new(
        held,
        configuration("Main", &[("skill", 1.0), ("rank", 0.0)]),
    );
    let sections: Map<String, Value> = json!({"scoringConfigurations": {"main": {"name": "Main"}}})
        .as_object()
        .cloned()
        .unwrap();
    applied(&env, &sections).await;
    assert_eq!(
        body(&env.writes()[0])["customSignalWeights"],
        json!({"skill": 1, "rank": 0})
    );
}

/// An import writes the weights a configuration has, and leaves out a map that is empty (the default).
/// A map that is merged into is compared as "has every entry", which the empty map is in any map, so
/// the import asks of the default for equality: asking it as the plan does left every map out.
#[tokio::test]
async fn an_import_writes_the_weights_roblox_has_and_leaves_out_an_empty_map() {
    use crate::import::{ImportInput, ImportOptions, import};
    for (weights, expected) in [
        (
            vec![("skill", 8.0), ("rank", 2.0)],
            Some(json!({"skill": 8, "rank": 2})),
        ),
        (vec![], None),
    ] {
        let held = configuration("Main", &weights);
        let (client, transport) = routed_client();
        transport.route_json(
            Method::Get,
            "scoring-configurations/100",
            200,
            json!({"scoringConfigurations": [held["scoringConfiguration"].clone()]}),
        );
        transport.route_json(Method::Get, ONE, 200, held);
        let imported = import(
            &client,
            &ImportInput {
                definitions: &[definition("scoringConfiguration")],
                universe: "100",
                project_dir: Path::new(env!("CARGO_MANIFEST_DIR")),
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
        let main = &imported.sections["scoringConfigurations"]["main"];
        assert_eq!(
            main.get("customSignalWeights"),
            expected.as_ref(),
            "{weights:?}"
        );
    }
}
