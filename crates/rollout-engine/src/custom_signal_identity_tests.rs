//! The fifteenth reading's finding 1, through the engine: a custom signal is the signal of its
//! configuration, not any signal of its name. Roblox addresses a signal by its configuration and its
//! name, and nothing says a name is unique across configurations. The kind used to be named by the
//! project (its label was the signal's name) and to list the members of every configuration's map, so a
//! project's `skill` in one configuration was matched to a `skill` in another that the project never
//! named: rollout overwrote it, recorded it, and a later removal deleted it.
//!
//! A signal's identity is now its configuration's ID and its name together (`cfg-1/skill`), the label is
//! the project's own, and the name is a property. Every call names the configuration and the signal
//! through the item the binding names, so an update or a removal reaches only the signal the binding was
//! made for.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing
//! here can open a connection. Every request that is not a GET is checked with its method, its path and
//! its exact body.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{
    ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply, apply_plan,
};
use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const CONFIGURATIONS: &str = "scoring-configurations/100";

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

    /// The first read of the configurations answers `first`, every later one `later`.
    fn then(&self, first: Value, later: Value) {
        self.transport
            .route_json_times(Method::Get, CONFIGURATIONS, 200, first, 1);
        self.route(Method::Get, CONFIGURATIONS, later);
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    /// Every request that is not a GET, as `METHOD path-after-the-host`.
    fn lines(&self) -> Vec<String> {
        self.writes()
            .iter()
            .map(|r| {
                format!(
                    "{} {}",
                    r.method,
                    r.url.trim_start_matches("https://apis.roblox.com/")
                )
            })
            .collect()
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

fn project_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

async fn run_plan(env: &Env, definitions: &[Definition], project: Value, state: &State) -> Plan {
    plan(
        &env.client,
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

async fn run_apply(env: &Env, definitions: &[Definition], project: Value, state: State) -> Applied {
    let store = MemoryStore::new();
    let mut state = state;
    let report = apply(
        &env.client,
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

/// A signal as Roblox lists it, in the shape of a player-numerical one: every field of the schema, the
/// unset ones null.
fn signal(name: &str, description: &str) -> Value {
    json!({
        "name": name,
        "weight": 1.0,
        "customSignalType": "PlayerNumerical",
        "description": description,
        "playerCategoricalSignalConfiguration": null,
        "serverCategoricalSignalConfiguration": null,
        "serverNumericalSignalConfiguration": null,
        "playerNumericalSignalConfiguration": {
            "playerAttribute": {"id": "attr-p"},
            "aggregation": {"aggregationFunction": "Average"},
            "comparisonType": "AbsoluteDifferentToConstant",
            "maxRelevantDifference": 5.0,
            "constantValue": 1500.0
        },
    })
}

fn configuration(id: &str, signals: Value) -> Value {
    json!({
        "id": id,
        "name": id,
        "signalWeights": {"Occupancy": {"weight": 1.0, "signalType": "Occupancy"}},
        "customSignals": signals,
        "createdTime": "2026-12-01T00:00:00Z",
        "updatedTime": "2026-12-01T00:00:00Z"
    })
}

fn listed(configurations: Vec<Value>) -> Value {
    json!({ "scoringConfigurations": configurations })
}

/// What the project says of a signal in a configuration: the same fields for each, so that a test can
/// vary the description to tell the signals apart.
fn skill_in(configuration: &str, description: &str) -> Value {
    json!({
        "name": "skill",
        "scoringConfiguration": configuration,
        "type": "PlayerNumerical",
        "description": description,
        "playerNumerical": {
            "playerAttribute": "attr-p",
            "aggregation": "Average",
            "comparison": "AbsoluteDifferentToConstant",
            "maxRelevantDifference": 5,
            "constant": 1500
        }
    })
}

/// `r1`: the project's `skill` is for the configuration `cfg-0`, which has no such signal. Another
/// configuration, `cfg-1`, which the project never names, has a `skill` of its own. The signal is made
/// in `cfg-0`, and nothing is sent to the other configuration's signal.
#[tokio::test]
async fn a_signal_named_for_one_configuration_is_not_matched_to_a_same_named_one_of_another() {
    let definitions = [definition("customSignal")];
    let roblox = |after: bool| {
        listed(vec![
            configuration(
                "cfg-0",
                if after {
                    json!({"skill": signal("skill", "Ours")})
                } else {
                    json!({})
                },
            ),
            configuration(
                "cfg-1",
                json!({"skill": signal("skill", "Their own signal")}),
            ),
        ])
    };
    let project = json!({"customSignals": {"skill": skill_in("cfg-0", "Ours")}});
    // The plan makes a create, in `cfg-0`.
    let planning = Env::new();
    planning.route(Method::Get, CONFIGURATIONS, roblox(false));
    let found = run_plan(&planning, &definitions, project.clone(), &State::new()).await;
    let skill = resource(&found, "customSignals.skill");
    assert_eq!(skill.action, Action::Create, "{:?}", skill.skipped);
    assert!(planning.writes().is_empty());

    let env = Env::new();
    env.then(roblox(false), roblox(true));
    env.route(
        Method::Post,
        "scoring-configuration/cfg-0/signals",
        listed(vec![]),
    );
    env.route(
        Method::Patch,
        "scoring-configuration/cfg-1/signals/skill",
        json!({}),
    );
    let applied = run_apply(&env, &definitions, project, State::new()).await;
    // One write, the create, in the configuration the project names: nothing reached `cfg-1`.
    assert_eq!(
        env.lines(),
        ["POST matchmaking-api/v1/matchmaking/scoring-configuration/cfg-0/signals"]
    );
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Created
    );
    // The label is bound to the signal that was made.
    assert_eq!(
        applied
            .state
            .resource("customSignals.skill")
            .map(|r| r.id.as_str()),
        Some("cfg-0/skill")
    );
}

/// `r2`: the project's configuration and its signal are both taken out in one run, and another
/// configuration has a signal of the same name. Removals run children first, so the signal goes first,
/// from the configuration its binding names (`cfg-0`), and the configuration's delete follows. It never
/// reaches the other configuration's signal.
///
/// This test once had the configuration go first (the removals ran in the order of the kinds), Roblox take
/// its signals with it, and the removal of the signal find nothing under its binding and be forgotten.
#[tokio::test]
async fn removing_a_configuration_and_its_signal_does_not_delete_a_same_named_signal_of_another() {
    let definitions = [
        definition("scoringConfiguration"),
        definition("customSignal"),
    ];
    let state = state_with(&[
        ("scoringConfigurations.zero", "cfg-0"),
        ("customSignals.skill", "cfg-0/skill"),
    ]);
    let env = Env::new();
    env.route(Method::Delete, "scoring-configuration/cfg-0", json!({}));
    env.route(
        Method::Delete,
        "scoring-configuration/cfg-1/signals/skill",
        json!({}),
    );
    env.route(
        Method::Delete,
        "scoring-configuration/cfg-0/signals/skill",
        json!({}),
    );
    // Roblox lists both configurations and both signals while the signal is removed.
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            configuration("cfg-0", json!({"skill": signal("skill", "Ours")})),
            configuration(
                "cfg-1",
                json!({"skill": signal("skill", "Their own signal")}),
            ),
        ]),
    );
    let applied = run_apply(&env, &definitions, json!({}), state).await;
    assert_eq!(
        env.lines(),
        [
            "DELETE matchmaking-api/v1/matchmaking/scoring-configuration/cfg-0/signals/skill",
            "DELETE matchmaking-api/v1/matchmaking/scoring-configuration/cfg-0",
        ]
    );
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Removed
    );
    assert_eq!(
        result(&applied, "scoringConfigurations.zero").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("customSignals.skill").is_none());
}

/// `r2b`: the project's own signal was deleted in Creator Hub, and another configuration has a signal of
/// the same name. Taking the label out of the project forgets the binding without a call.
#[tokio::test]
async fn removing_a_signal_that_is_gone_does_not_delete_a_same_named_signal_of_another_configuration()
 {
    let definitions = [definition("customSignal")];
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            configuration("cfg-0", json!({})),
            configuration(
                "cfg-1",
                json!({"skill": signal("skill", "Their own signal")}),
            ),
        ]),
    );
    env.route(
        Method::Delete,
        "scoring-configuration/cfg-1/signals/skill",
        json!({}),
    );
    let state = state_with(&[("customSignals.skill", "cfg-0/skill")]);
    let applied = run_apply(&env, &definitions, json!({}), state).await;
    assert_eq!(env.lines(), Vec::<String>::new());
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("customSignals.skill").is_none());
}

/// The signal `skill` of `configuration` as the update sends it: the whole signal, with the
/// configuration's ID and the signal's name, and the description it is given.
fn sent_for(configuration: &str, name: &str, description: &str) -> Value {
    json!({
        "scoringConfigurationId": configuration,
        "signalConfiguration": {
            "name": name,
            "customSignalType": "PlayerNumerical",
            "description": description,
            "playerNumericalSignalConfiguration": {
                "playerAttribute": {"id": "attr-p"},
                "aggregation": {"aggregationFunction": "Average"},
                "comparisonType": "AbsoluteDifferentToConstant",
                "maxRelevantDifference": 5,
                "constantValue": 1500
            }
        }
    })
}

const PATH: &str = "matchmaking-api/v1/matchmaking/scoring-configuration";

/// Two configurations each hold a signal called `skill`, and the project manages both under labels of
/// its own. Each is its own item: each is read, updated and confirmed in its own configuration, and the
/// list does not fail for the name they share.
#[tokio::test]
async fn two_configurations_each_with_a_managed_skill_are_each_updated_in_their_own() {
    let definitions = [definition("customSignal")];
    let before = listed(vec![
        configuration("cfg-0", json!({"skill": signal("skill", "A old")})),
        configuration("cfg-1", json!({"skill": signal("skill", "B old")})),
    ]);
    let after = listed(vec![
        configuration("cfg-0", json!({"skill": signal("skill", "A new")})),
        configuration("cfg-1", json!({"skill": signal("skill", "B new")})),
    ]);
    let project = json!({"customSignals": {
        "skillA": skill_in("cfg-0", "A new"),
        "skillB": skill_in("cfg-1", "B new"),
    }});
    let state = || {
        state_with(&[
            ("customSignals.skillA", "cfg-0/skill"),
            ("customSignals.skillB", "cfg-1/skill"),
        ])
    };
    // The plan has one change for each, to the description of its own signal.
    let planning = Env::new();
    planning.route(Method::Get, CONFIGURATIONS, before.clone());
    let found = run_plan(&planning, &definitions, project.clone(), &state()).await;
    for (address, from, to) in [
        ("customSignals.skillA", "A old", "A new"),
        ("customSignals.skillB", "B old", "B new"),
    ] {
        let signal = resource(&found, address);
        assert_eq!(
            signal.action,
            Action::Update,
            "{address}: {:?}",
            signal.skipped
        );
        assert_eq!(signal.changes.len(), 1, "{address}: {:?}", signal.changes);
        assert_eq!(signal.changes[0].name, "description");
        assert_eq!(signal.changes[0].from, Some(json!(from)), "{address}");
        assert_eq!(signal.changes[0].to, json!(to), "{address}");
        assert!(signal.skipped.is_empty(), "{address}: {:?}", signal.skipped);
    }
    assert!(planning.writes().is_empty());

    let env = Env::new();
    env.then(before, after);
    env.route(
        Method::Patch,
        "scoring-configuration/cfg-0/signals/skill",
        json!({}),
    );
    env.route(
        Method::Patch,
        "scoring-configuration/cfg-1/signals/skill",
        json!({}),
    );
    let applied = run_apply(&env, &definitions, project, state()).await;
    assert_eq!(
        env.lines(),
        [
            format!("PATCH {PATH}/cfg-0/signals/skill"),
            format!("PATCH {PATH}/cfg-1/signals/skill"),
        ]
    );
    let writes = env.writes();
    assert_eq!(body(&writes[0]), Some(&sent_for("cfg-0", "skill", "A new")));
    assert_eq!(body(&writes[1]), Some(&sent_for("cfg-1", "skill", "B new")));
    for address in ["customSignals.skillA", "customSignals.skillB"] {
        let updated = result(&applied, address);
        assert_eq!(updated.outcome, Outcome::Updated, "{address}: {updated:?}");
        assert!(
            updated.unconfirmed.is_empty(),
            "{address}: {:?}",
            updated.unconfirmed
        );
    }
    assert!(env.transport.unmatched().is_empty());
}

/// Taking one of the two labels out of the project deletes that configuration's signal, and only that
/// one: the other configuration's signal of the same name stays, and stays managed.
#[tokio::test]
async fn taking_one_of_two_same_named_signals_out_deletes_only_its_own() {
    let definitions = [definition("customSignal")];
    let both = listed(vec![
        configuration("cfg-0", json!({"skill": signal("skill", "A")})),
        configuration("cfg-1", json!({"skill": signal("skill", "B")})),
    ]);
    let env = Env::new();
    env.route(Method::Get, CONFIGURATIONS, both);
    env.route(
        Method::Delete,
        "scoring-configuration/cfg-1/signals/skill",
        json!({}),
    );
    env.route(
        Method::Delete,
        "scoring-configuration/cfg-0/signals/skill",
        json!({}),
    );
    let state = state_with(&[
        ("customSignals.skillA", "cfg-0/skill"),
        ("customSignals.skillB", "cfg-1/skill"),
    ]);
    let project = json!({"customSignals": {"skillA": skill_in("cfg-0", "A")}});
    let applied = run_apply(&env, &definitions, project, state).await;
    assert_eq!(env.lines(), [format!("DELETE {PATH}/cfg-1/signals/skill")]);
    assert_eq!(body(&env.writes()[0]), None);
    assert_eq!(
        result(&applied, "customSignals.skillB").outcome,
        Outcome::Removed
    );
    assert_eq!(
        applied
            .state
            .resource("customSignals.skillA")
            .map(|r| r.id.as_str()),
        Some("cfg-0/skill")
    );
    assert!(applied.state.resource("customSignals.skillB").is_none());
}

/// A signal's name is part of what it is: a changed name is a new signal, so it is a replacement, and the
/// old signal is deleted by the name it has on Roblox, read afresh, from the configuration it is in.
///
/// The new name is one the configuration does not have: the plan looks the new signal's ID up, and a name
/// Roblox lists already is no replacement (see `signal_id_tests`). Once the new signal is made, Roblox lists
/// both until the old one is deleted.
#[tokio::test]
async fn a_changed_name_is_a_replacement_that_makes_the_new_signal_and_deletes_the_old_by_its_name()
{
    let definitions = [definition("customSignal")];
    let roblox = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "Ours")}),
    )]);
    let after_the_create = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "Ours"), "rank": signal("rank", "Ours")}),
    )]);
    let mut renamed = skill_in("cfg-0", "Ours");
    renamed["name"] = json!("rank");
    let project = json!({"customSignals": {"skill": renamed}});
    let state = || state_with(&[("customSignals.skill", "cfg-0/skill")]);
    let planning = Env::new();
    planning.route(Method::Get, CONFIGURATIONS, roblox.clone());
    let found = run_plan(&planning, &definitions, project.clone(), &state()).await;
    let skill = resource(&found, "customSignals.skill");
    assert_eq!(skill.action, Action::Replace, "{:?}", skill.skipped);
    assert!(
        skill
            .changes
            .iter()
            .any(|c| c.name == "name" && c.from == Some(json!("skill")) && c.to == json!("rank")),
        "{:?}",
        skill.changes
    );
    let env = Env::new();
    env.then(roblox, after_the_create);
    env.route(
        Method::Post,
        "scoring-configuration/cfg-0/signals",
        json!({}),
    );
    env.route(
        Method::Delete,
        "scoring-configuration/cfg-0/signals/skill",
        json!({}),
    );
    let applied = run_apply(&env, &definitions, project, state()).await;
    assert_eq!(
        env.lines(),
        [
            format!("POST {PATH}/cfg-0/signals"),
            format!("DELETE {PATH}/cfg-0/signals/skill"),
        ]
    );
    // The new signal is made with the new name, in the project's configuration.
    assert_eq!(
        body(&env.writes()[0]),
        Some(&json!({
            "scoringConfigurationId": "cfg-0",
            "signalConfiguration": {
                "name": "rank",
                "customSignalType": "PlayerNumerical",
                "description": "Ours",
                "playerNumericalSignalConfiguration": {
                    "playerAttribute": {"id": "attr-p"},
                    "aggregation": {"aggregationFunction": "Average"},
                    "comparisonType": "AbsoluteDifferentToConstant",
                    "maxRelevantDifference": 5,
                    "constantValue": 1500
                }
            }
        }))
    );
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Replaced
    );
    assert_eq!(
        applied
            .state
            .resource("customSignals.skill")
            .map(|r| r.id.as_str()),
        Some("cfg-0/rank")
    );
}

/// A removal whose item the list does not show says nothing when the list was not complete: a group
/// that lacks its map may hold it. The removal is not made, and not forgotten either.
#[tokio::test]
async fn a_removal_is_not_forgotten_while_a_group_of_the_list_may_hold_the_signal() {
    let definitions = [definition("customSignal")];
    let env = Env::new();
    let mut bare = configuration("cfg-0", json!({}));
    bare.as_object_mut().unwrap().remove("customSignals");
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            bare,
            configuration(
                "cfg-1",
                json!({"skill": signal("skill", "Their own signal")}),
            ),
        ]),
    );
    env.route(
        Method::Delete,
        "scoring-configuration/cfg-1/signals/skill",
        json!({}),
    );
    env.route(
        Method::Delete,
        "scoring-configuration/cfg-0/signals/skill",
        json!({}),
    );
    let state = state_with(&[("customSignals.skill", "cfg-0/skill")]);
    let applied = run_apply(&env, &definitions, json!({}), state).await;
    assert_eq!(env.lines(), Vec::<String>::new());
    let removal = result(&applied, "customSignals.skill");
    assert_eq!(removal.outcome, Outcome::Failed, "{removal:?}");
    assert!(removal.error.is_some());
    assert!(applied.state.resource("customSignals.skill").is_some());
}

/// A binding made before the ID was the configuration's and the name together (the name alone) names no
/// signal now: it is not matched to the signal of that name in any configuration. Its properties are
/// skipped, nothing is sent, and taking the label out forgets it without a call.
#[tokio::test]
async fn a_binding_by_the_name_alone_matches_no_signal_in_any_configuration() {
    let definitions = [definition("customSignal")];
    let roblox = listed(vec![configuration(
        "cfg-1",
        json!({"skill": signal("skill", "Their own signal")}),
    )]);
    let state = || state_with(&[("customSignals.skill", "skill")]);
    let env = Env::new();
    env.route(Method::Get, CONFIGURATIONS, roblox.clone());
    env.route(
        Method::Patch,
        "scoring-configuration/cfg-1/signals/skill",
        json!({}),
    );
    let project = json!({"customSignals": {"skill": skill_in("cfg-1", "New")}});
    let found = run_plan(&env, &definitions, project.clone(), &state()).await;
    let skill = resource(&found, "customSignals.skill");
    assert_eq!(skill.action, Action::None);
    assert!(skill.changes.is_empty(), "{:?}", skill.changes);
    assert!(!skill.skipped.is_empty());
    applied_nothing(&env, &definitions, project, state()).await;
    // Taking the label out is a removal that finds no signal under the binding.
    let env = Env::new();
    env.route(Method::Get, CONFIGURATIONS, roblox);
    env.route(
        Method::Delete,
        "scoring-configuration/cfg-1/signals/skill",
        json!({}),
    );
    let applied = run_apply(&env, &definitions, json!({}), state()).await;
    assert_eq!(env.lines(), Vec::<String>::new());
    assert_eq!(
        result(&applied, "customSignals.skill").outcome,
        Outcome::Removed
    );
}

async fn applied_nothing(env: &Env, definitions: &[Definition], project: Value, state: State) {
    run_apply(env, definitions, project, state).await;
    assert_eq!(env.lines(), Vec::<String>::new());
}

/// An import of two configurations that each hold a signal called `skill`: each becomes a label of its
/// own, named from the signal (`skill`, `skill2`), and each is bound to its own signal by its
/// configuration's ID and the name.
#[tokio::test]
async fn an_import_of_two_configurations_with_one_name_in_both_gives_two_labels_and_two_bindings() {
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            configuration("cfg-0", json!({"skill": signal("skill", "A")})),
            configuration("cfg-1", json!({"skill": signal("skill", "B")})),
        ]),
    );
    let definitions = [definition("customSignal")];
    let imported: ImportResult = import(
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
    let signals = imported.sections["customSignals"].as_object().unwrap();
    assert_eq!(
        signals.keys().map(String::as_str).collect::<Vec<_>>(),
        ["skill", "skill2"]
    );
    assert_eq!(signals["skill"]["scoringConfiguration"], "cfg-0");
    assert_eq!(signals["skill"]["name"], "skill");
    assert_eq!(signals["skill"]["description"], "A");
    assert_eq!(signals["skill2"]["scoringConfiguration"], "cfg-1");
    assert_eq!(signals["skill2"]["name"], "skill");
    assert_eq!(signals["skill2"]["description"], "B");
    let bound: Vec<(&str, &str)> = imported
        .bindings
        .iter()
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert_eq!(
        bound,
        [
            ("customSignals.skill", "cfg-0/skill"),
            ("customSignals.skill2", "cfg-1/skill"),
        ]
    );
    assert!(env.writes().is_empty());
}

/// Two labels for one signal would make taking either out of the project delete what the other wants, so
/// the create that answers with an ID another label holds binds nothing: the ID the project's values give
/// the signal is the ID the other label holds.
///
/// The plan looks that ID up and makes no such create (see `signal_id_tests`), so this is the check at
/// apply, which stays as the backstop. A plan cannot see a binding made after it: it is made when the other
/// label is not bound, and apply meets the binding when it comes to bind the new ID.
#[tokio::test]
async fn a_second_label_for_a_signal_that_is_managed_already_is_not_bound_a_second_time() {
    let definitions = [definition("customSignal")];
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![configuration("cfg-0", json!({}))]),
    );
    env.route(
        Method::Post,
        "scoring-configuration/cfg-0/signals",
        json!({}),
    );
    let project = json!({"customSignals": {"second": skill_in("cfg-0", "Ours")}});
    let sections = sections(project);
    let planned = crate::testing::plan(
        &env.client,
        &PlanInput {
            definitions: &definitions,
            sections: &sections,
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
            state: &State::new(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        resource(&planned, "customSignals.second").action,
        Action::Create
    );
    // By the time apply binds the new ID, another label is bound to it.
    let mut state = state_with(&[("customSignals.first", "cfg-0/skill")]);
    let report = apply_plan(
        &env.client,
        &ApplyInput {
            definitions: &definitions,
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
                written_at: "2026-12-02T15:00:00Z",
                lock_owner: "me",
                now: 1_000,
                lock_seconds: 600,
            },
        },
        &planned,
        &mut state,
        &mut None,
        &MemoryStore::new(),
    )
    .await
    .unwrap();
    let second = report
        .resources
        .iter()
        .find(|r| r.address == "customSignals.second")
        .unwrap();
    assert_eq!(second.outcome, Outcome::Failed, "{second:?}");
    let error = second.error.as_deref().unwrap_or_default();
    assert!(error.contains("customSignals.first"), "{error}");
    assert!(error.contains("cfg-0/skill"), "{error}");
    assert!(state.resource("customSignals.second").is_none());
    assert_eq!(
        state.resource("customSignals.first").map(|r| r.id.as_str()),
        Some("cfg-0/skill")
    );
}

/// The rule that an item's ID belongs to one group holds for the ID the pieces make: two different rows
/// whose pieces join to one text (a configuration whose ID holds a `/`, and a name that holds one too)
/// are one ID in two places, which fails the list, since a call that names the signal names its
/// configuration and rollout could not tell which is meant. Two configurations with a signal of one name
/// are two IDs, and no clash; one configuration listed twice is the same row again, and is listed once.
#[tokio::test]
async fn one_id_that_two_groups_make_fails_the_list_and_two_ids_do_not() {
    let read = |configurations: Vec<Value>| async move {
        let env = Env::new();
        env.route(Method::Get, CONFIGURATIONS, listed(configurations));
        crate::reader::list_read(
            &env.client,
            &definition("customSignal"),
            &crate::reader::ReadContext {
                experience_id: "100",
                parent_id: Some("100"),
            },
            &Default::default(),
            &mut rbx_web::lenient::Warnings::new(),
        )
        .await
    };
    // `a/b` and `c`, against `a` and `b/c`: two pairs, one text.
    let clash = read(vec![
        configuration("a/b", json!({"c": signal("c", "A")})),
        configuration("a", json!({"b/c": signal("b/c", "B")})),
    ])
    .await;
    match clash {
        Err(crate::EngineError::List { message, .. }) => {
            assert!(
                message.contains("`a/b/c`") && message.contains("two groups"),
                "{message}"
            );
        }
        other => panic!("the list was not refused: {other:?}"),
    }
    let two = read(vec![
        configuration("cfg-0", json!({"skill": signal("skill", "A")})),
        configuration("cfg-1", json!({"skill": signal("skill", "B")})),
    ])
    .await
    .unwrap();
    let ids: Vec<&str> = two.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["cfg-0/skill", "cfg-1/skill"]);
    assert!(two.complete && two.gap.is_none());
    // The same configuration listed twice makes the same row twice: it is the row already listed.
    let again = read(vec![
        configuration("cfg-1", json!({"skill": signal("skill", "A")})),
        configuration("cfg-1", json!({"skill": signal("skill", "A")})),
    ])
    .await
    .unwrap();
    assert_eq!(again.items.len(), 1);
}

/// The project's `skill` is for `cfg-0`, which has no such signal yet; `cfg-1` has one called `skill`. Import
/// gives the signal it finds another label: `skill` is the project's, for a signal still to be made, and
/// binding the other configuration's to it would make the next plan replace that signal, and delete it. A
/// project label whose values make the found signal's ID is the one it gets.
#[tokio::test]
async fn import_never_binds_a_found_signal_to_the_label_of_another_one_still_to_be_made() {
    let definitions = [definition("customSignal")];
    let run = |project: Value| {
        let env = Env::new();
        env.route(
            Method::Get,
            CONFIGURATIONS,
            listed(vec![
                configuration("cfg-0", json!({})),
                configuration("cfg-1", json!({"skill": signal("skill", "Theirs")})),
            ]),
        );
        let definitions = definitions.clone();
        async move {
            let imported = crate::import::import_in_project(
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
                &sections(project),
            )
            .await
            .unwrap();
            imported
                .bindings
                .iter()
                .map(|b| (b.address.clone(), b.id.clone()))
                .collect::<Vec<_>>()
        }
    };
    // `skill` is the project's own, for `cfg-0`.
    let bound = run(json!({"customSignals": {"skill": skill_in("cfg-0", "Ours")}})).await;
    assert_eq!(
        bound,
        [("customSignals.skill2".to_owned(), "cfg-1/skill".to_owned())]
    );
    // A label of the project whose values make the found signal's ID is the label it gets.
    let bound = run(json!({"customSignals": {"theirs": skill_in("cfg-1", "Theirs")}})).await;
    assert_eq!(
        bound,
        [("customSignals.theirs".to_owned(), "cfg-1/skill".to_owned())]
    );
}
