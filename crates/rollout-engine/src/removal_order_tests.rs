//! Round 19, finding 1: removals run last, children first.
//!
//! Seen live on 2026-12-02 (L7): apply removed in the order of the kinds, the order creates need, parents
//! first. A player attribute's delete was refused while custom signals still used it (`HTTP 412:
//! Component still referenced`), and two scoring configurations were deleted before their signals, whose
//! removals then found them gone and were forgotten with a warning: the clean-up needed a second apply.
//!
//! Every removal now runs after every create, update and replacement of the apply, and the removals run in
//! the reverse of the order creates run in: the last kind first and, within a kind, the item planned last
//! first. A replacement keeps its place. The plan lists the changes in the order apply makes them.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock`, or over a small simulation of Roblox's
//! matchmaking that answers each call as Roblox does (a delete of an attribute that a signal uses is refused,
//! a delete of a configuration takes its signals with it), and every store is a memory store: nothing here can
//! open a connection. Every request that is not a GET is checked with its method and its path, in order.

use std::path::Path;
use std::sync::{Arc, Mutex};

use rbx_web::client::{Client, CookiePolicy};
use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, HttpRequest, HttpResponse, Method, Transport, TransportError};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{
    ApplyInput, ApplyOptions, ApplyReport, OrderOutcome, Outcome, ResourceResult, apply,
};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::testing::{client_over, definition};

const MATCHMAKING: &str = "matchmaking-api/v1/matchmaking/";
const CONFIGURATIONS: &str = "scoring-configurations/100";

fn project_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

fn state_with(bindings: &[(&str, &str)]) -> State {
    let mut state = State::new();
    for (address, id) in bindings {
        state.bind(address, id);
    }
    state
}

// ------------------------------------------------------------------ a simulation of Roblox's matchmaking

/// One custom signal of a scoring configuration, a player-numerical one that uses a player attribute.
#[derive(Debug, Clone)]
struct Signal {
    name: String,
    attribute: String,
    description: String,
}

#[derive(Debug, Clone)]
struct Configuration {
    id: String,
    signals: Vec<Signal>,
}

/// What Roblox holds: the player attributes, and the scoring configurations with their signals.
#[derive(Debug, Default)]
struct World {
    attributes: Vec<String>,
    configurations: Vec<Configuration>,
    /// Every request that is not a GET, as `METHOD path-after-matchmaking/`, in the order it arrived.
    calls: Vec<String>,
}

fn message(text: &str) -> Value {
    json!({"code": "FAILED_PRECONDITION", "message": text})
}

impl World {
    fn listed(&self) -> Value {
        let configurations: Vec<Value> = self
            .configurations
            .iter()
            .map(|configuration| {
                let signals: Map<String, Value> = configuration
                    .signals
                    .iter()
                    .map(|signal| {
                        (
                            signal.name.clone(),
                            json!({
                                "name": signal.name,
                                "weight": 0.0,
                                "customSignalType": "PlayerNumerical",
                                "description": signal.description,
                                "playerCategoricalSignalConfiguration": null,
                                "serverCategoricalSignalConfiguration": null,
                                "serverNumericalSignalConfiguration": null,
                                "playerNumericalSignalConfiguration": {
                                    "playerAttribute": {"id": signal.attribute},
                                    "aggregation": {"aggregationFunction": "Average"},
                                    "comparisonType": "AbsoluteDifferentToConstant",
                                    "maxRelevantDifference": 5.0,
                                    "constantValue": 1500.0
                                },
                            }),
                        )
                    })
                    .collect();
                json!({
                    "id": configuration.id,
                    "name": configuration.id,
                    "signalWeights": {"Occupancy": {"weight": 1.0, "signalType": "Occupancy"}},
                    "customSignals": signals,
                    "createdTime": "2026-12-01T00:00:00Z",
                    "updatedTime": "2026-12-01T00:00:00Z"
                })
            })
            .collect();
        json!({ "scoringConfigurations": configurations })
    }

    /// Roblox takes a signal away from its configuration, and answers 404 for one it does not have.
    fn delete_signal(&mut self, configuration: &str, name: &str) -> (u16, Value) {
        let Some(found) = self
            .configurations
            .iter_mut()
            .find(|c| c.id == configuration)
        else {
            return (404, message("no such scoring configuration"));
        };
        let before = found.signals.len();
        found.signals.retain(|s| s.name != name);
        if found.signals.len() == before {
            return (404, message("no such signal"));
        }
        (200, json!({}))
    }

    /// Roblox deletes a configuration, and its signals with it (seen live on 2026-12-02, L7).
    fn delete_configuration(&mut self, configuration: &str) -> (u16, Value) {
        let before = self.configurations.len();
        self.configurations.retain(|c| c.id != configuration);
        if self.configurations.len() == before {
            return (404, message("no such scoring configuration"));
        }
        (200, json!({}))
    }

    /// Roblox refuses to delete an attribute that a signal still uses (seen live on 2026-12-02, L7:
    /// `HTTP 412: Component still referenced`).
    fn delete_attribute(&mut self, attribute: &str) -> (u16, Value) {
        if !self.attributes.iter().any(|a| a == attribute) {
            return (404, message("no such player attribute"));
        }
        let used = self
            .configurations
            .iter()
            .flat_map(|c| &c.signals)
            .any(|s| s.attribute == attribute);
        if used {
            return (412, message("Component still referenced"));
        }
        self.attributes.retain(|a| a != attribute);
        (200, json!({}))
    }

    /// A signal's update: the attribute it uses and its description.
    fn patch_signal(&mut self, configuration: &str, name: &str, body: &Value) -> (u16, Value) {
        let Some(signal) = self
            .configurations
            .iter_mut()
            .find(|c| c.id == configuration)
            .and_then(|c| c.signals.iter_mut().find(|s| s.name == name))
        else {
            return (404, message("no such signal"));
        };
        let sent = &body["signalConfiguration"];
        if let Some(attribute) =
            sent["playerNumericalSignalConfiguration"]["playerAttribute"]["id"].as_str()
        {
            signal.attribute = attribute.to_owned();
        }
        if let Some(description) = sent["description"].as_str() {
            signal.description = description.to_owned();
        }
        (200, json!({}))
    }

    /// A signal's create: Roblox refuses a name the configuration already has (seen live on 2026-12-02, P5).
    fn post_signal(&mut self, configuration: &str, body: &Value) -> (u16, Value) {
        let Some(found) = self
            .configurations
            .iter_mut()
            .find(|c| c.id == configuration)
        else {
            return (404, message("no such scoring configuration"));
        };
        let sent = &body["signalConfiguration"];
        let name = sent["name"].as_str().unwrap_or_default().to_owned();
        if found.signals.iter().any(|s| s.name == name) {
            return (
                400,
                json!({"message": "Key already exists in map (Parameter 'key')"}),
            );
        }
        found.signals.push(Signal {
            name,
            attribute: sent["playerNumericalSignalConfiguration"]["playerAttribute"]["id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            description: sent["description"].as_str().unwrap_or_default().to_owned(),
        });
        (200, json!({}))
    }
}

/// Roblox's matchmaking as a transport. Whatever it does not simulate goes to `routes`.
#[derive(Clone, Default)]
struct Matchmaking {
    world: Arc<Mutex<World>>,
    routes: RoutedTransport,
}

impl Matchmaking {
    fn with(attributes: &[&str], configurations: &[(&str, &[(&str, &str)])]) -> Self {
        let world = World {
            attributes: attributes.iter().map(|a| (*a).to_owned()).collect(),
            configurations: configurations
                .iter()
                .map(|(id, signals)| Configuration {
                    id: (*id).to_owned(),
                    signals: signals
                        .iter()
                        .map(|(name, attribute)| Signal {
                            name: (*name).to_owned(),
                            attribute: (*attribute).to_owned(),
                            description: "Ours".to_owned(),
                        })
                        .collect(),
                })
                .collect(),
            calls: Vec::new(),
        };
        Self {
            world: Arc::new(Mutex::new(world)),
            routes: RoutedTransport::new(),
        }
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every write the run made, in order.
    fn calls(&self) -> Vec<String> {
        self.world().calls.clone()
    }
}

impl Transport for Matchmaking {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let url = request.url.split('?').next().unwrap_or_default();
        let Some(rest) = url.split(MATCHMAKING).nth(1) else {
            return self.routes.send(request).await;
        };
        let parts: Vec<&str> = rest.split('/').collect();
        let sent = match &request.body {
            Some(Body::Json(value)) => value.clone(),
            _ => Value::Null,
        };
        // The world answers in a block of its own: its lock is never held across an await.
        let answered = {
            let mut world = self.world();
            if request.method != Method::Get {
                world.calls.push(format!("{} {rest}", request.method));
            }
            match (request.method, parts.as_slice()) {
                (Method::Get, ["scoring-configurations", _]) => Some((200, world.listed())),
                (Method::Delete, ["scoring-configuration", configuration, "signals", name]) => {
                    Some(world.delete_signal(configuration, name))
                }
                (Method::Delete, ["scoring-configuration", configuration]) => {
                    Some(world.delete_configuration(configuration))
                }
                (Method::Delete, ["player-attribute", attribute]) => {
                    Some(world.delete_attribute(attribute))
                }
                (Method::Patch, ["scoring-configuration", configuration, "signals", name]) => {
                    Some(world.patch_signal(configuration, name, &sent))
                }
                (Method::Post, ["scoring-configuration", configuration, "signals"]) => {
                    Some(world.post_signal(configuration, &sent))
                }
                _ => None,
            }
        };
        let Some((status, body)) = answered else {
            return self.routes.send(request).await;
        };
        Ok(HttpResponse {
            status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: serde_json::to_vec(&body).unwrap_or_default(),
        })
    }
}

// ------------------------------------------------------------------ running a plan and an apply

async fn run_plan<T: Transport>(
    client: &Client<T, FakeClock>,
    definitions: &[Definition],
    project: Value,
    state: &State,
) -> Plan {
    plan(
        client,
        &PlanInput {
            definitions,
            sections: &sections(project),
            state,
            universe: "100",
            project_dir: project_dir(),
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

async fn run_apply<T: Transport>(
    client: &Client<T, FakeClock>,
    definitions: &[Definition],
    project: Value,
    state: State,
) -> Applied {
    let store = MemoryStore::new();
    let mut state = state;
    let report = apply(
        client,
        &ApplyInput {
            definitions,
            sections: &sections(project),
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "test",
                written_at: "2026-12-02T18:00:00Z",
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

fn addresses(found: &Plan) -> Vec<&str> {
    found.resources.iter().map(|r| r.address.as_str()).collect()
}

fn reported(applied: &Applied) -> Vec<&str> {
    applied
        .report
        .resources
        .iter()
        .map(|r| r.address.as_str())
        .collect()
}

fn matchmaking_definitions() -> Vec<Definition> {
    vec![
        definition("playerAttribute"),
        definition("scoringConfiguration"),
        definition("customSignal"),
    ]
}

fn on_the_wire(world: &Matchmaking) -> Client<Matchmaking, FakeClock> {
    client_over(world.clone(), CookiePolicy::Allow)
}

// ------------------------------------------------------------------ the live finding: L7

/// L7. A player attribute, a scoring configuration and two signals that use the attribute, all taken out of
/// the project in one apply. The signals go first, each from its own configuration, then the configuration,
/// then the attribute, which no signal uses by then: Roblox answers every delete as it did live, and the
/// whole clean-up is one apply. The signals are the last of their kind planned first, so `casualSkill` goes
/// before `casualRank`.
#[tokio::test]
async fn l7_an_attribute_a_configuration_and_its_signals_taken_out_in_one_apply_go_children_first()
{
    let roblox = Matchmaking::with(
        &["attr-p"],
        &[("cfg-0", &[("skill", "attr-p"), ("rank", "attr-p")])],
    );
    let client = on_the_wire(&roblox);
    let definitions = matchmaking_definitions();
    let state = state_with(&[
        ("playerAttributes.skill", "attr-p"),
        ("scoringConfigurations.casual", "cfg-0"),
        ("customSignals.casualRank", "cfg-0/rank"),
        ("customSignals.casualSkill", "cfg-0/skill"),
    ]);
    let planned = run_plan(&client, &definitions, json!({}), &state).await;
    let applied = run_apply(&client, &definitions, json!({}), state).await;
    // The signals, each from its own configuration, then the configuration, then the attribute.
    assert_eq!(
        roblox.calls(),
        [
            "DELETE scoring-configuration/cfg-0/signals/skill",
            "DELETE scoring-configuration/cfg-0/signals/rank",
            "DELETE scoring-configuration/cfg-0",
            "DELETE player-attribute/attr-p",
        ]
    );
    // Every one was removed, none refused and none found gone.
    for address in [
        "customSignals.casualSkill",
        "customSignals.casualRank",
        "scoringConfigurations.casual",
        "playerAttributes.skill",
    ] {
        let removed = result(&applied, address);
        assert_eq!(removed.outcome, Outcome::Removed, "{address}: {removed:?}");
        assert!(removed.error.is_none(), "{address}: {removed:?}");
    }
    assert!(applied.report.succeeded());
    assert!(
        applied.report.warnings.is_empty(),
        "nothing was found already gone: {:?}",
        applied.report.warnings
    );
    assert!(applied.state.resources.is_empty(), "{:?}", applied.state);
    // Nothing of the run is left on Roblox, and a second apply has nothing to do.
    {
        let world = roblox.world();
        assert!(world.attributes.is_empty());
        assert!(world.configurations.is_empty());
    }
    let again = run_plan(&client, &definitions, json!({}), &applied.state).await;
    assert!(!again.has_changes());
    // What the plan says is what apply did, and the report follows the plan.
    assert_eq!(
        addresses(&planned),
        [
            "customSignals.casualSkill",
            "customSignals.casualRank",
            "scoringConfigurations.casual",
            "playerAttributes.skill",
        ]
    );
    assert!(planned.resources.iter().all(|r| r.action == Action::Remove));
    assert_eq!(reported(&applied), addresses(&planned));
}

// ------------------------------------------------------------------ the order the plan lists

/// The plan lists every create, update and replacement first, in the order of the kinds and of the project,
/// and then every removal, in the reverse: the last kind first and, within a kind, the item planned last
/// first. `--json` says the same, resource for resource.
#[tokio::test]
async fn the_plan_lists_the_removals_after_every_other_change_and_children_first() {
    let transport = RoutedTransport::new();
    let client = client_over(transport.clone(), CookiePolicy::Allow);
    // `kept` is bound and has a changed description, so the list is read; the other signals are taken out.
    let signals = json!({"skill": {
        "name": "skill", "weight": 0.0, "customSignalType": "PlayerNumerical", "description": "Before",
        "playerCategoricalSignalConfiguration": null, "serverCategoricalSignalConfiguration": null,
        "serverNumericalSignalConfiguration": null,
        "playerNumericalSignalConfiguration": {
            "playerAttribute": {"id": "attr-p"}, "aggregation": {"aggregationFunction": "Average"},
            "comparisonType": "AbsoluteDifferentToConstant", "maxRelevantDifference": 5.0,
            "constantValue": 1500.0
        }
    }});
    transport.route_json(
        Method::Get,
        CONFIGURATIONS,
        200,
        // The experience has both configurations (`cfg-0` is about to be removed): a signal is only taken out
        // of a configuration the list returned.
        json!({"scoringConfigurations": [{
            "id": "cfg-0", "name": "Old", "signalWeights": {}, "customSignals": {},
            "createdTime": "2026-12-01T00:00:00Z", "updatedTime": "2026-12-01T00:00:00Z"
        }, {
            "id": "cfg-1", "name": "Ranked", "signalWeights": {}, "customSignals": signals,
            "createdTime": "2026-12-01T00:00:00Z", "updatedTime": "2026-12-01T00:00:00Z"
        }]}),
    );
    transport.route_json(
        Method::Get,
        "matchmaking/scoring-configuration/cfg-1",
        200,
        json!({"scoringConfiguration": {
            "id": "cfg-1", "name": "Ranked", "signalWeights": {}, "customSignals": {},
            "createdTime": "2026-12-01T00:00:00Z", "updatedTime": "2026-12-01T00:00:00Z"
        }}),
    );
    let definitions = matchmaking_definitions();
    let state = state_with(&[
        ("playerAttributes.old", "attr-old"),
        ("scoringConfigurations.old", "cfg-0"),
        ("scoringConfigurations.ranked", "cfg-1"),
        ("customSignals.gone", "cfg-0/skill"),
        ("customSignals.kept", "cfg-1/skill"),
        ("customSignals.vanished", "cfg-0/rank"),
    ]);
    let project = json!({
        "scoringConfigurations": {"ranked": {"name": "Ranked"}, "fresh": {"name": "Fresh"}},
        "customSignals": {"kept": {
            "name": "skill", "scoringConfiguration": "cfg-1", "description": "After"
        }},
    });
    let found = run_plan(&client, &definitions, project, &state).await;
    let listed = addresses(&found);
    assert_eq!(
        listed,
        [
            // the creates and updates, in the order of the kinds and of the project
            "scoringConfigurations.ranked",
            "scoringConfigurations.fresh",
            "customSignals.kept",
            // then the removals: the last kind first, and within a kind the last planned first
            "customSignals.vanished",
            "customSignals.gone",
            "scoringConfigurations.old",
            "playerAttributes.old",
        ]
    );
    let actions: Vec<Action> = found.resources.iter().map(|r| r.action).collect();
    assert_eq!(
        actions,
        [
            Action::None,
            Action::Create,
            Action::Update,
            Action::Remove,
            Action::Remove,
            Action::Remove,
            Action::Remove
        ]
    );
    // The JSON form lists the same resources in the same order.
    let value = found.to_json();
    let in_json: Vec<&str> = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["address"].as_str().unwrap())
        .collect();
    assert_eq!(in_json, listed);
}

/// A create of one kind and a removal of an earlier kind. The removal used to go first, because its kind
/// comes first; it goes last now.
#[tokio::test]
async fn a_create_of_one_kind_and_a_removal_of_another_run_creates_first() {
    let transport = RoutedTransport::new();
    let client = client_over(transport.clone(), CookiePolicy::Allow);
    transport.route_json(
        Method::Post,
        "matchmaking/scoring-configuration",
        200,
        json!({"scoringConfiguration": {"id": "cfg-9"}}),
    );
    transport.route_json(
        Method::Delete,
        "matchmaking/player-attribute/attr-old",
        200,
        json!({}),
    );
    transport.route_json(
        Method::Get,
        CONFIGURATIONS,
        200,
        json!({"scoringConfigurations": [{
            "id": "cfg-9", "name": "Fresh", "signalWeights": {}, "customSignals": {},
            "createdTime": "2026-12-01T00:00:00Z", "updatedTime": "2026-12-01T00:00:00Z"
        }]}),
    );
    transport.route_json(
        Method::Get,
        "matchmaking/scoring-configuration/cfg-9",
        200,
        json!({"scoringConfiguration": {
            "id": "cfg-9", "name": "Fresh", "signalWeights": {}, "customSignals": {},
            "createdTime": "2026-12-01T00:00:00Z", "updatedTime": "2026-12-01T00:00:00Z"
        }}),
    );
    let definitions = matchmaking_definitions();
    let state = state_with(&[("playerAttributes.old", "attr-old")]);
    let project = json!({"scoringConfigurations": {"fresh": {"name": "Fresh"}}});
    let found = run_plan(&client, &definitions, project.clone(), &state).await;
    assert_eq!(
        addresses(&found),
        ["scoringConfigurations.fresh", "playerAttributes.old"]
    );
    let applied = run_apply(&client, &definitions, project, state).await;
    let writes: Vec<String> = transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| {
            format!(
                "{} {}",
                r.method,
                r.url.split(MATCHMAKING).nth(1).unwrap_or("")
            )
        })
        .collect();
    assert_eq!(
        writes,
        [
            "POST scoring-configuration",
            "DELETE player-attribute/attr-old"
        ]
    );
    assert_eq!(
        result(&applied, "scoringConfigurations.fresh").outcome,
        Outcome::Created
    );
    assert_eq!(
        result(&applied, "playerAttributes.old").outcome,
        Outcome::Removed
    );
    assert_eq!(
        reported(&applied),
        ["scoringConfigurations.fresh", "playerAttributes.old"]
    );
}

/// An update that stops a signal using an attribute, and the removal of that attribute, in one apply: the
/// update goes first, so Roblox no longer finds the attribute used. Removals run after every update.
#[tokio::test]
async fn a_signal_moved_off_an_attribute_is_updated_before_the_attribute_is_removed() {
    let roblox = Matchmaking::with(
        &["attr-old", "attr-new"],
        &[("cfg-0", &[("skill", "attr-old")])],
    );
    let client = on_the_wire(&roblox);
    let definitions = matchmaking_definitions();
    let state = state_with(&[
        ("playerAttributes.old", "attr-old"),
        ("customSignals.skill", "cfg-0/skill"),
    ]);
    let project = json!({
        "customSignals": {"skill": {
            "name": "skill",
            "scoringConfiguration": "cfg-0",
            "type": "PlayerNumerical",
            "description": "Ours",
            "playerNumerical": {
                "playerAttribute": "attr-new",
                "aggregation": "Average",
                "comparison": "AbsoluteDifferentToConstant",
                "maxRelevantDifference": 5,
                "constant": 1500
            }
        }},
    });
    let applied = run_apply(&client, &definitions, project, state).await;
    assert_eq!(
        roblox.calls(),
        [
            "PATCH scoring-configuration/cfg-0/signals/skill",
            "DELETE player-attribute/attr-old",
        ]
    );
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Updated
    );
    assert_eq!(
        result(&applied, "playerAttributes.old").outcome,
        Outcome::Removed
    );
    assert!(applied.report.succeeded());
}

/// A replacement keeps its place: it makes the new item, records it, then removes the old one, in the
/// creates and updates, before any removal of an earlier kind.
#[tokio::test]
async fn a_replacement_keeps_its_place_and_the_removals_follow_it() {
    let roblox = Matchmaking::with(
        &["attr-p", "attr-old"],
        &[("cfg-0", &[("skill", "attr-p")])],
    );
    let client = on_the_wire(&roblox);
    let definitions = matchmaking_definitions();
    let state = state_with(&[
        ("playerAttributes.old", "attr-old"),
        ("customSignals.skill", "cfg-0/skill"),
    ]);
    // The signal's name changes, so it is replaced: the new signal is made, then the old one is deleted.
    let project = json!({"customSignals": {"skill": {
        "name": "rank",
        "scoringConfiguration": "cfg-0",
        "type": "PlayerNumerical",
        "description": "Ours",
        "playerNumerical": {
            "playerAttribute": "attr-p",
            "aggregation": "Average",
            "comparison": "AbsoluteDifferentToConstant",
            "maxRelevantDifference": 5,
            "constant": 1500
        }
    }}});
    let found = run_plan(&client, &definitions, project.clone(), &state).await;
    assert_eq!(
        addresses(&found),
        ["customSignals.skill", "playerAttributes.old"]
    );
    assert_eq!(found.resources[0].action, Action::Replace);
    let applied = run_apply(&client, &definitions, project, state).await;
    assert_eq!(
        roblox.calls(),
        [
            "POST scoring-configuration/cfg-0/signals",
            "DELETE scoring-configuration/cfg-0/signals/skill",
            "DELETE player-attribute/attr-old",
        ]
    );
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Replaced
    );
    assert_eq!(
        result(&applied, "playerAttributes.old").outcome,
        Outcome::Removed
    );
}

// ------------------------------------------------------------------ an apply with no removals is as it was

/// Nothing is taken out: the creates run in the order of the kinds and, within a kind, of the project, as
/// they always did, and the plan lists them in that order.
#[tokio::test]
async fn an_apply_with_no_removals_runs_in_the_order_it_always_did() {
    let transport = RoutedTransport::new();
    let client = client_over(transport.clone(), CookiePolicy::Allow);
    transport.route_json(
        Method::Post,
        "matchmaking/player-attribute",
        200,
        json!({"playerAttributeDefinition": {"id": "attr-1"}}),
    );
    transport.route_json(
        Method::Get,
        "player-attributes/100",
        200,
        json!({"playerAttributeSchema": [
            {"id": "attr-1", "name": "first", "dataType": "Number", "defaultValue": {"numericValue": 1}}
        ]}),
    );
    transport.route_json(
        Method::Post,
        "matchmaking/scoring-configuration",
        200,
        json!({"scoringConfiguration": {"id": "cfg-1"}}),
    );
    transport.route_json(
        Method::Get,
        "matchmaking/scoring-configuration/cfg-1",
        200,
        json!({"scoringConfiguration": {
            "id": "cfg-1", "name": "Main", "signalWeights": {}, "customSignals": {},
            "createdTime": "2026-12-01T00:00:00Z", "updatedTime": "2026-12-01T00:00:00Z"
        }}),
    );
    let definitions = matchmaking_definitions();
    let project = json!({
        "playerAttributes": {
            "first": {"name": "first", "dataType": "Number", "defaultValue": {"numericValue": 1}},
        },
        "scoringConfigurations": {"main": {"name": "Main"}},
    });
    let found = run_plan(&client, &definitions, project.clone(), &State::new()).await;
    assert_eq!(
        addresses(&found),
        ["playerAttributes.first", "scoringConfigurations.main"]
    );
    assert!(found.resources.iter().all(|r| r.action == Action::Create));
    let applied = run_apply(&client, &definitions, project, State::new()).await;
    let writes: Vec<String> = transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| {
            format!(
                "{} {}",
                r.method,
                r.url.split(MATCHMAKING).nth(1).unwrap_or("")
            )
        })
        .collect();
    assert_eq!(
        writes,
        ["POST player-attribute", "POST scoring-configuration"]
    );
    assert_eq!(
        reported(&applied),
        ["playerAttributes.first", "scoringConfigurations.main"]
    );
}

// ------------------------------------------------------------------ a kind's order goes after its removals

/// A kind whose items are shown in order has its order written once everything else of the kind is done,
/// its removals included. The removals run last now, so the order is not written when the kind's other
/// resources are over (a later kind's create comes between them and the removal): it is written after the
/// kind's last removal.
const ORDERED: &str = r#"
kind: thumbnail
section: thumbnails
parent: experience
label:
  from: item:/altText
list:
  op: GET games/v2/games/{universeId}/media
  params: { universeId: $experience.id }
  items: /data
  id: /imageId
  where: { /assetType: Image }
remove:
  op: DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}
  params: { gameId: $experience.id, languageCode: en-us, imageId: $id }
  body: none
order:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order
  params: { gameId: $experience.id, languageCode: en-us }
  ids: /mediaAssetIds
  type: integer
properties:
  altText:
    type: string
    read: item:/altText
"#;

fn image(id: u64, alt: &str) -> Value {
    json!({
        "id": id, "assetTypeId": 1, "assetType": "Image", "imageId": id, "approved": true, "altText": alt
    })
}

#[tokio::test]
async fn a_kinds_order_is_written_after_its_last_removal_though_removals_run_last() {
    let transport = RoutedTransport::new();
    let client = client_over(transport.clone(), CookiePolicy::Allow);
    transport.route_json(
        Method::Post,
        "matchmaking/player-attribute",
        200,
        json!({"playerAttributeDefinition": {"id": "attr-1"}}),
    );
    transport.route_json(
        Method::Get,
        "player-attributes/100",
        200,
        json!({"playerAttributeSchema": [
            {"id": "attr-1", "name": "rank", "dataType": "Number", "defaultValue": {"numericValue": 1}}
        ]}),
    );
    transport.route_json(
        Method::Delete,
        "language-codes/en-us/images/30",
        200,
        json!({}),
    );
    transport.route_json(
        Method::Post,
        "language-codes/en-us/images/order",
        200,
        json!({}),
    );
    // Roblox lists the thumbnails with the old one until it is deleted, and without it after.
    transport.route_json_times(
        Method::Get,
        "v2/games/100/media",
        200,
        json!({"data": [image(30, "Old"), image(10, "Hero"), image(99, "Other")]}),
        1,
    );
    transport.route_json(
        Method::Get,
        "v2/games/100/media",
        200,
        json!({"data": [image(10, "Hero"), image(99, "Other")]}),
    );
    let ordered = Definition::from_yaml_str(ORDERED).unwrap();
    // The thumbnails come first among the kinds, and a create of a later kind comes after them.
    let definitions = [ordered, definition("playerAttribute")];
    let state = state_with(&[("thumbnails.hero", "10"), ("thumbnails.old", "30")]);
    let project = json!({
        "thumbnails": {"hero": {"altText": "Hero"}},
        "playerAttributes": {"rank": {"name": "rank", "dataType": "Number", "defaultValue": {"numericValue": 1}}},
    });
    let found = run_plan(&client, &definitions, project.clone(), &state).await;
    assert_eq!(
        addresses(&found),
        ["thumbnails.hero", "playerAttributes.rank", "thumbnails.old"]
    );
    let applied = run_apply(&client, &definitions, project, state).await;
    let writes: Vec<String> = transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| {
            let url = r.url.split('?').next().unwrap_or_default().to_owned();
            format!(
                "{} {}",
                r.method,
                url.rsplit_once("/").map_or(url.as_str(), |(_, last)| last)
            )
        })
        .collect();
    // The creates, then the removal, and the order after the removal: the item the order leaves out is
    // gone when it is written.
    assert_eq!(
        writes,
        ["POST player-attribute", "DELETE 30", "POST order",]
    );
    assert_eq!(result(&applied, "thumbnails.old").outcome, Outcome::Removed);
    assert_eq!(
        applied.report.orders.len(),
        1,
        "{:?}",
        applied.report.orders
    );
    assert_eq!(applied.report.orders[0].outcome, OrderOutcome::Written);
    let order = transport
        .requests()
        .into_iter()
        .find(|r| r.url.contains("images/order"))
        .unwrap();
    assert!(matches!(
        &order.body,
        Some(Body::Json(body)) if body == &json!({"mediaAssetIds": [10, 99]})
    ));
}

// ------------------------------------------------------------------ a run that goes on after a held create

/// An earlier run started a create and never recorded it, and its label is still in the project: the plan
/// holds that resource where it stands, and the removals still come last. A run that goes on from there makes
/// the creates it can, then the removals, and still exits 1 for the entry that needs settling.
#[tokio::test]
async fn a_run_that_finds_a_started_create_goes_on_with_the_rest_and_removes_last() {
    let roblox = Matchmaking::with(&["attr-old"], &[]);
    let client = on_the_wire(&roblox);
    let definitions = matchmaking_definitions();
    let mut state = state_with(&[("playerAttributes.old", "attr-old")]);
    // `scoringConfigurations.held` was started by a run that died, and is in the project still.
    state.add_pending("scoringConfigurations.held", "2026-12-02T17:00:00Z");
    let project = json!({"scoringConfigurations": {
        "held": {"name": "Held"},
    }});
    let found = run_plan(&client, &definitions, project.clone(), &state).await;
    assert_eq!(
        addresses(&found),
        ["scoringConfigurations.held", "playerAttributes.old"]
    );
    assert!(found.resources[0].is_held_for_pending_create());
    assert_eq!(found.pending_creates(), ["scoringConfigurations.held"]);
    assert_eq!(found.resources[1].action, Action::Remove);
    let applied = run_apply(&client, &definitions, project, state).await;
    assert_eq!(roblox.calls(), ["DELETE player-attribute/attr-old"]);
    assert_eq!(
        result(&applied, "playerAttributes.old").outcome,
        Outcome::Removed
    );
    assert_eq!(
        reported(&applied),
        ["scoringConfigurations.held", "playerAttributes.old"]
    );
    // The held create is still unsettled after the run, and the entry is still there.
    assert!(applied.state.is_pending("scoringConfigurations.held"));
}
