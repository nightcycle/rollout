//! Round 19, findings 2 and 3 of the sixteenth reading, through the engine, over the built-in custom signal.
//!
//! Finding 2. A custom signal's create makes the new signal's ID of the project's values
//! (`id: [$property.scoringConfiguration, $property.name]`), so the plan knows it before anything is sent.
//! A label bound to nothing was always a create, whatever Roblox had: for a signal the configuration lists
//! already (seen live, P5: `HTTP 400: Key already exists in map`, and nothing changed), for two labels with
//! one configuration and name, and for a rename onto a name another label manages. The plan now looks the ID
//! up: another label holds it in state, or two labels of the project make it, or the kind's list shows it, or
//! the list cannot tell, and in each case no create is planned and the skip says what to do. The check at
//! apply (a create answered with an ID another label holds) stays, as the backstop.
//!
//! Finding 3. A bound signal whose configuration is listed without its map of signals read as gone ("Roblox's
//! list no longer has it"), with no word that the list was incomplete, while a kind named by the project says
//! it could not tell. A bound item says so too now, and is never forgotten or removed on that evidence.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here
//! can open a connection. Every request that is not a GET is checked with its method and its path.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const CONFIGURATIONS: &str = "scoring-configurations/100";
const SIGNALS: &str = "matchmaking-api/v1/matchmaking/scoring-configuration/cfg-0/signals";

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

    /// Roblox as it is: this list, whatever is asked, and an answer for every write the tests might see.
    fn with(roblox: Value) -> Self {
        let env = Self::new();
        env.route(Method::Get, CONFIGURATIONS, roblox);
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
        env.route(
            Method::Delete,
            "scoring-configuration/cfg-0/signals/rank",
            json!({}),
        );
        env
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

    /// How many times the list of configurations was read.
    fn list_reads(&self) -> usize {
        self.transport
            .requests()
            .iter()
            .filter(|r| r.method == Method::Get && r.url.contains(CONFIGURATIONS))
            .count()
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

async fn run_plan(env: &Env, definitions: &[Definition], project: Value, state: &State) -> Plan {
    plan(
        &env.client,
        &PlanInput {
            definitions,
            sections: &sections(project),
            state,
            universe: "100",
            project_dir: Path::new(env!("CARGO_MANIFEST_DIR")),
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

fn options() -> ApplyOptions<'static> {
    ApplyOptions {
        allow_purchases: false,
        allow_spending: false,
        publish: false,
        written_by: "test",
        written_at: "2026-12-02T19:00:00Z",
        lock_owner: "me",
        now: 1_000,
        lock_seconds: 600,
    }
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
            project_dir: Path::new(env!("CARGO_MANIFEST_DIR")),
            other_tables: &[],
            unknown_tables: &[],
            options: options(),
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

/// A signal as Roblox lists it, a player-numerical one.
fn signal(name: &str, description: &str) -> Value {
    json!({
        "name": name,
        "weight": 4.0,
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

/// What the project says of a signal: the configuration, the name and the description.
fn signal_in(configuration: &str, name: &str, description: &str) -> Value {
    json!({
        "name": name,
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

fn the_skips(resource: &ResourcePlan) -> Vec<(&str, &str)> {
    resource
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect()
}

// ------------------------------------------------------------------ finding 2: the list shows the ID

/// `r16_unbound_label_for_a_listed_signal_sends_a_create`. A label bound to nothing, for a signal the
/// configuration lists under that name (made by hand, or a state that was lost). The ID the create would
/// record is `cfg-0/skill`, and the list shows it: no create is planned, the skip says Roblox has it and
/// gives the command that adopts it, and nothing is bound on its own.
#[tokio::test]
async fn an_unbound_label_for_a_signal_the_list_shows_is_a_skip_with_the_command_that_adopts_it() {
    let roblox = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "Made in Creator Hub")}),
    )]);
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "Ours")}});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox.clone());
    let found = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    let casual = resource(&found, "customSignals.casual");
    assert_eq!(casual.action, Action::None, "{:?}", casual.changes);
    assert!(casual.changes.is_empty());
    assert_eq!(
        the_skips(casual),
        [(
            "(create)",
            "Roblox has the customSignal cfg-0/skill already and no label stands for it, so nothing is created: adopt it with rollout state bind customSignals.casual cfg-0/skill, or change what makes the ID (the scoringConfiguration and the name) to make another one."
        )]
    );
    assert!(!found.has_changes());
    // The plan read the list once, to look the ID up, and sent nothing.
    assert_eq!(env.list_reads(), 1);
    assert!(env.writes().is_empty());
    // Apply sends nothing either, and binds nothing: a label is bound by import or by `state bind`.
    let applying = Env::with(roblox);
    let applied = run_apply(&applying, &definitions, project, State::new()).await;
    assert_eq!(applying.lines(), Vec::<String>::new());
    assert!(applied.state.resource("customSignals.casual").is_none());
    assert_eq!(
        result(&applied, "customSignals.casual").skipped[0].name,
        "(create)"
    );
}

/// The command in the skip does what it says: the label is bound to the signal, and the next plan reads it
/// as the signal it stands for and sees what differs.
#[tokio::test]
async fn binding_the_label_as_the_skip_says_makes_the_next_plan_an_update() {
    let roblox = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "Made in Creator Hub")}),
    )]);
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "Ours")}});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox);
    let found = run_plan(
        &env,
        &definitions,
        project,
        &state_with(&[("customSignals.casual", "cfg-0/skill")]),
    )
    .await;
    let casual = resource(&found, "customSignals.casual");
    assert_eq!(casual.action, Action::Update, "{:?}", casual.skipped);
    assert_eq!(casual.changes.len(), 1, "{:?}", casual.changes);
    assert_eq!(casual.changes[0].name, "description");
}

/// The ID is the configuration's and the name together: the same name in another configuration is another
/// signal, and no obstacle.
#[tokio::test]
async fn a_signal_of_the_same_name_in_another_configuration_is_no_obstacle() {
    let roblox = listed(vec![
        configuration("cfg-0", json!({})),
        configuration("cfg-1", json!({"skill": signal("skill", "Their own")})),
    ]);
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "Ours")}});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox);
    let found = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    let casual = resource(&found, "customSignals.casual");
    assert_eq!(casual.action, Action::Create, "{:?}", casual.skipped);
    assert!(casual.skipped.is_empty(), "{:?}", casual.skipped);
    assert_eq!(env.list_reads(), 1);
    // And apply makes it: one POST, to the configuration the project names.
    let applying = Env::with(listed(vec![
        configuration("cfg-0", json!({})),
        configuration("cfg-1", json!({"skill": signal("skill", "Their own")})),
    ]));
    let applied = run_apply(&applying, &definitions, project, State::new()).await;
    assert_eq!(applying.lines(), [format!("POST {SIGNALS}")]);
    assert!(body(&applying.writes()[0]).is_some());
    assert_eq!(
        result(&applied, "customSignals.casual").id.as_deref(),
        Some("cfg-0/skill")
    );
}

/// A list that does not show the ID and is complete: the create is as it was, and the plan has read the
/// list to know it.
#[tokio::test]
async fn a_complete_list_that_lacks_the_signal_leaves_the_create_as_it_was() {
    let roblox = listed(vec![configuration("cfg-0", json!({}))]);
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "Ours")}});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox.clone());
    let found = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    assert_eq!(
        resource(&found, "customSignals.casual").action,
        Action::Create
    );
    assert_eq!(env.list_reads(), 1);
    assert!(
        found.warnings.is_empty(),
        "no gap to warn of: {:?}",
        found.warnings
    );
    let applying = Env::with(roblox);
    let applied = run_apply(&applying, &definitions, project, State::new()).await;
    assert_eq!(applying.lines(), [format!("POST {SIGNALS}")]);
    assert_eq!(
        result(&applied, "customSignals.casual").outcome,
        Outcome::Created
    );
}

// ------------------------------------------------------------------ finding 2: another label holds the ID

/// `r16_second_label_posts_before_it_is_refused`. Two labels for one configuration and name, one of them
/// bound: the other would make the ID the first holds. The plan skips it and names the first, and the
/// POST is never sent.
#[tokio::test]
async fn a_second_label_for_a_signal_another_label_holds_is_a_skip_naming_that_label() {
    let roblox = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "First")}),
    )]);
    let project = json!({"customSignals": {
        "first": signal_in("cfg-0", "skill", "First"),
        "second": signal_in("cfg-0", "skill", "Second, different"),
    }});
    let definitions = [definition("customSignal")];
    let state = || state_with(&[("customSignals.first", "cfg-0/skill")]);
    let env = Env::with(roblox.clone());
    let found = run_plan(&env, &definitions, project.clone(), &state()).await;
    assert_eq!(
        resource(&found, "customSignals.first").action,
        Action::None,
        "the label that holds the ID is an ordinary update"
    );
    let second = resource(&found, "customSignals.second");
    assert_eq!(second.action, Action::None, "{:?}", second.changes);
    assert_eq!(
        the_skips(second),
        [(
            "(create)",
            "customSignals.first holds the ID cfg-0/skill, which this label would make from its scoringConfiguration and name, and two labels cannot stand for one customSignal, so nothing is created. If this label is customSignals.first under a new name, move the binding with rollout state mv customSignals.first customSignals.second and take customSignals.first out of rollout.yml; otherwise take one of the two labels out of rollout.yml, or change the scoringConfiguration or the name of one of them."
        )]
    );
    // Apply sends no POST, and the second label is bound to nothing.
    let applying = Env::with(roblox);
    let applied = run_apply(&applying, &definitions, project, state()).await;
    assert_eq!(applying.lines(), Vec::<String>::new());
    assert!(applied.state.resource("customSignals.second").is_none());
    assert_eq!(
        applied
            .state
            .resource("customSignals.first")
            .map(|r| r.id.as_str()),
        Some("cfg-0/skill")
    );
}

/// `r16_rename_onto_a_name_another_label_manages`. `a` is bound to `skill` and renamed to `rank`, which `b`
/// manages: the replacement would make `cfg-0/rank`, `b`'s signal. The replacement is skipped whole and
/// `a`'s old signal is kept; the skip names `b`, and offers no `state mv`, which `a`, bound, could not take.
#[tokio::test]
async fn a_rename_onto_a_name_another_label_manages_skips_the_replacement_and_keeps_the_old_signal()
{
    let roblox = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "A"), "rank": signal("rank", "B")}),
    )]);
    let state = || {
        state_with(&[
            ("customSignals.a", "cfg-0/skill"),
            ("customSignals.b", "cfg-0/rank"),
        ])
    };
    let project = json!({"customSignals": {
        "a": signal_in("cfg-0", "rank", "A"),
        "b": signal_in("cfg-0", "rank", "B"),
    }});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox.clone());
    let found = run_plan(&env, &definitions, project.clone(), &state()).await;
    let a = resource(&found, "customSignals.a");
    assert_eq!(a.action, Action::None, "{:?}", a.changes);
    assert!(a.changes.is_empty());
    assert_eq!(
        the_skips(a),
        [(
            "(create)",
            "customSignals.b holds the ID cfg-0/rank, which this label would make from its scoringConfiguration and name, and two labels cannot stand for one customSignal, so this label is not replaced and the customSignal it is bound to stays. Take one of the two labels out of rollout.yml, or change the scoringConfiguration or the name of one of them."
        )]
    );
    assert_eq!(resource(&found, "customSignals.b").action, Action::None);
    assert!(!found.has_changes());
    // Apply sends nothing: no POST of `a`'s values under `b`'s name, and no delete of `skill`.
    let applying = Env::with(roblox);
    let applied = run_apply(&applying, &definitions, project, state()).await;
    assert_eq!(applying.lines(), Vec::<String>::new());
    assert_eq!(
        applied
            .state
            .resource("customSignals.a")
            .map(|r| r.id.as_str()),
        Some("cfg-0/skill")
    );
}

/// A label that left the project still holds its ID in state, and the plan removes it: a label renamed in
/// the file without moving its binding. The new label's create is skipped, and the skip says how to rename.
#[tokio::test]
async fn a_label_the_plan_removes_still_holds_its_id_and_the_skip_says_to_move_the_binding() {
    let roblox = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "Ours")}),
    )]);
    let state = || state_with(&[("customSignals.old", "cfg-0/skill")]);
    // `old` was renamed `new` in the file.
    let project = json!({"customSignals": {"new": signal_in("cfg-0", "skill", "Ours")}});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox.clone());
    let found = run_plan(&env, &definitions, project.clone(), &state()).await;
    let new = resource(&found, "customSignals.new");
    assert_eq!(new.action, Action::None, "{:?}", new.changes);
    assert_eq!(
        the_skips(new),
        [(
            "(create)",
            "customSignals.old holds the ID cfg-0/skill, which this label would make from its scoringConfiguration and name, and customSignals.old is no longer in rollout.yml, so this plan removes it. Nothing is created for this label yet: if it is customSignals.old under a new name, move the binding first with rollout state mv customSignals.old customSignals.new; otherwise apply this plan, which removes customSignals.old, and the next plan makes it."
        )]
    );
    // The removal is still planned: the plan lists it, after everything else.
    assert_eq!(resource(&found, "customSignals.old").action, Action::Remove);
    // Moving the binding, as the skip says, makes the next plan an update and no removal.
    let moved = run_plan(
        &Env::with(roblox),
        &definitions,
        project,
        &state_with(&[("customSignals.new", "cfg-0/skill")]),
    )
    .await;
    assert_eq!(resource(&moved, "customSignals.new").action, Action::None);
    assert!(!moved.has_changes());
}

/// Two labels of the project make one ID and neither is bound: neither is created, and each skip names the
/// other.
#[tokio::test]
async fn two_labels_of_the_project_that_make_one_id_are_neither_created() {
    let roblox = listed(vec![configuration("cfg-0", json!({}))]);
    let project = json!({"customSignals": {
        "first": signal_in("cfg-0", "skill", "First"),
        "second": signal_in("cfg-0", "skill", "Second, different"),
    }});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox.clone());
    let found = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    let why = "customSignals.first and customSignals.second make the same ID, cfg-0/skill, from their scoringConfiguration and name, and two labels cannot stand for one customSignal, so nothing is created or replaced for either. Take one of the two labels out of rollout.yml, or change the scoringConfiguration or the name of one of them.";
    for address in ["customSignals.first", "customSignals.second"] {
        let signal = resource(&found, address);
        assert_eq!(
            signal.action,
            Action::None,
            "{address}: {:?}",
            signal.changes
        );
        assert_eq!(the_skips(signal), [("(create)", why)], "{address}");
    }
    assert!(!found.has_changes());
    let applying = Env::with(roblox);
    let applied = run_apply(&applying, &definitions, project, State::new()).await;
    assert_eq!(applying.lines(), Vec::<String>::new());
    assert!(applied.state.resources.is_empty());
}

/// Two labels with different names are two signals, and both are made.
#[tokio::test]
async fn two_labels_with_different_names_are_both_created() {
    let roblox = listed(vec![configuration("cfg-0", json!({}))]);
    let project = json!({"customSignals": {
        "first": signal_in("cfg-0", "skill", "First"),
        "second": signal_in("cfg-0", "rank", "Second"),
    }});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox);
    let found = run_plan(&env, &definitions, project, &State::new()).await;
    for address in ["customSignals.first", "customSignals.second"] {
        assert_eq!(
            resource(&found, address).action,
            Action::Create,
            "{address}"
        );
    }
    assert_eq!(env.list_reads(), 1, "the list is read once for the kind");
}

// ------------------------------------------------------------------ finding 2: a replacement onto a listed ID

/// A rename onto a name Roblox lists and no label holds: the replacement would be refused (`Key already
/// exists in map`) after the old item was left alone, so the plan skips it whole. The skip gives the command
/// that makes the label stand for the listed signal, which a bound label takes with `--force`.
#[tokio::test]
async fn a_rename_onto_a_listed_name_no_label_holds_is_skipped_with_the_forced_bind() {
    let roblox = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "A"), "rank": signal("rank", "Made by hand")}),
    )]);
    let state = || state_with(&[("customSignals.a", "cfg-0/skill")]);
    let project = json!({"customSignals": {"a": signal_in("cfg-0", "rank", "A")}});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox.clone());
    let found = run_plan(&env, &definitions, project.clone(), &state()).await;
    let a = resource(&found, "customSignals.a");
    assert_eq!(a.action, Action::None, "{:?}", a.changes);
    assert_eq!(
        the_skips(a),
        [(
            "(create)",
            "Roblox has the customSignal cfg-0/rank already and no label stands for it, so customSignals.a is not replaced and the customSignal it is bound to stays. To finish the replacement with it, run rollout state bind customSignals.a cfg-0/rank --force, which makes the label stand for it, and then rollout state bind customSignals.a~old=cfg-0/rank cfg-0/skill, which records cfg-0/skill, the customSignal the label is bound to now, as one no label stands for: the next apply removes it, once the list shows cfg-0/rank (to keep cfg-0/skill on Roblox unmanaged, leave the second command out). Or change what makes the ID (the scoringConfiguration and the name) to make another one."
        )]
    );
    let applying = Env::with(roblox);
    let applied = run_apply(&applying, &definitions, project, state()).await;
    assert_eq!(applying.lines(), Vec::<String>::new());
    assert_eq!(
        applied
            .state
            .resource("customSignals.a")
            .map(|r| r.id.as_str()),
        Some("cfg-0/skill")
    );
}

/// A rename onto a name nobody has is still a replacement: the plan has looked the ID up and found it free.
#[tokio::test]
async fn a_rename_onto_a_free_name_is_still_a_replacement() {
    let roblox = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "A")}),
    )]);
    let project = json!({"customSignals": {"a": signal_in("cfg-0", "rank", "A")}});
    let definitions = [definition("customSignal")];
    let env = Env::with(roblox);
    let found = run_plan(
        &env,
        &definitions,
        project,
        &state_with(&[("customSignals.a", "cfg-0/skill")]),
    )
    .await;
    assert_eq!(resource(&found, "customSignals.a").action, Action::Replace);
}

// ------------------------------------------------------------------ finding 2: a list that cannot tell

/// The list cannot be read: nothing says whether Roblox has the signal, so no create is planned, as for a
/// kind named by the project.
#[tokio::test]
async fn a_list_that_cannot_be_read_holds_the_create_with_the_reason() {
    let env = Env::new();
    env.transport
        .route_json(Method::Get, CONFIGURATIONS, 500, json!({"message": "boom"}));
    env.route(
        Method::Post,
        "scoring-configuration/cfg-0/signals",
        json!({}),
    );
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "Ours")}});
    let definitions = [definition("customSignal")];
    let found = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    let casual = resource(&found, "customSignals.casual");
    assert_eq!(casual.action, Action::None, "{:?}", casual.changes);
    assert_eq!(casual.skipped.len(), 1, "{:?}", casual.skipped);
    assert_eq!(casual.skipped[0].name, "(list)");
    let reason = &casual.skipped[0].reason;
    assert!(
        reason.starts_with("could not tell whether the customSignal cfg-0/skill exists: "),
        "{reason}"
    );
    assert!(reason.contains("500"), "{reason}");
    let applied = run_apply(&env, &definitions, project, State::new()).await;
    assert!(env.lines().is_empty(), "{:?}", env.lines());
    assert!(applied.state.resource("customSignals.casual").is_none());
}

/// A configuration listed without its map of signals: the signal may be in it. The create is held, with the
/// missing field named and the gap said once for the kind, as for a kind named by the project.
#[tokio::test]
async fn a_list_with_a_gap_holds_the_create_and_says_which_field_was_missing() {
    let mut bare = configuration("cfg-0", json!({}));
    bare.as_object_mut().unwrap().remove("customSignals");
    let env = Env::with(listed(vec![bare]));
    let project = json!({"customSignals": {
        "casual": signal_in("cfg-0", "skill", "Ours"),
        "ranked": signal_in("cfg-0", "rank", "Ours"),
    }});
    let definitions = [definition("customSignal")];
    let found = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    for (address, id) in [
        ("customSignals.casual", "cfg-0/skill"),
        ("customSignals.ranked", "cfg-0/rank"),
    ] {
        let signal = resource(&found, address);
        assert_eq!(
            signal.action,
            Action::None,
            "{address}: {:?}",
            signal.changes
        );
        assert_eq!(signal.skipped.len(), 1, "{address}: {:?}", signal.skipped);
        assert_eq!(signal.skipped[0].name, "(list)");
        let reason = &signal.skipped[0].reason;
        assert!(
            reason.starts_with(&format!(
                "could not tell whether the customSignal {id} exists: "
            )),
            "{reason}"
        );
        assert!(reason.contains("/customSignals"), "{reason}");
        assert!(reason.contains("group 1"), "{reason}");
    }
    // One warning for the kind, and one read of the list.
    let warned: Vec<String> = found
        .warnings
        .iter()
        .filter(|w| w.pointer.contains("customSignals"))
        .map(ToString::to_string)
        .collect();
    assert_eq!(warned.len(), 1, "{:?}", found.warnings);
    assert_eq!(env.list_reads(), 1);
    let applied = run_apply(&env, &definitions, project, State::new()).await;
    assert!(env.lines().is_empty(), "{:?}", env.lines());
    assert!(applied.state.resources.is_empty());
}

/// A list with a gap that still shows the signal says Roblox has it: the evidence is there, and the missing
/// part does not take it back.
#[tokio::test]
async fn a_list_with_a_gap_that_shows_the_signal_still_says_roblox_has_it() {
    let mut bare = configuration("cfg-1", json!({}));
    bare.as_object_mut().unwrap().remove("customSignals");
    let env = Env::with(listed(vec![
        bare,
        configuration("cfg-0", json!({"skill": signal("skill", "Made by hand")})),
    ]));
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "Ours")}});
    let found = run_plan(&env, &[definition("customSignal")], project, &State::new()).await;
    let casual = resource(&found, "customSignals.casual");
    assert_eq!(casual.action, Action::None);
    assert!(
        casual.skipped[0]
            .reason
            .starts_with("Roblox has the customSignal cfg-0/skill already"),
        "{:?}",
        casual.skipped
    );
}

// ------------------------------------------------------------------ finding 3: a bound item of a list with a gap

/// `r16_bound_signal_in_a_configuration_without_its_map_reads_as_gone`. A bound signal whose configuration is
/// listed without its map of signals: nothing says the signal is gone. The plan says it could not tell, as
/// for a kind named by the project, and warns once for the kind.
#[tokio::test]
async fn a_bound_signal_in_a_configuration_listed_without_its_map_says_it_could_not_tell() {
    let mut bare = configuration("cfg-0", json!({}));
    bare.as_object_mut().unwrap().remove("customSignals");
    let env = Env::with(listed(vec![bare]));
    let state = || state_with(&[("customSignals.casual", "cfg-0/skill")]);
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "Ours")}});
    let definitions = [definition("customSignal")];
    let found = run_plan(&env, &definitions, project.clone(), &state()).await;
    let casual = resource(&found, "customSignals.casual");
    assert_eq!(casual.action, Action::None, "{:?}", casual.changes);
    assert_eq!(casual.skipped.len(), 1, "{:?}", casual.skipped);
    assert_eq!(casual.skipped[0].name, "(list)");
    let reason = &casual.skipped[0].reason;
    assert!(
        reason.starts_with("could not tell whether customSignals.casual exists: "),
        "{reason}"
    );
    assert!(reason.contains("/customSignals"), "{reason}");
    assert!(reason.contains("group 1"), "{reason}");
    assert!(
        !reason.contains("no longer has it"),
        "the words for an item that is gone: {reason}"
    );
    assert_eq!(casual.id.as_deref(), Some("cfg-0/skill"));
    let warned: Vec<String> = found
        .warnings
        .iter()
        .filter(|w| w.pointer.contains("customSignals"))
        .map(ToString::to_string)
        .collect();
    assert_eq!(warned.len(), 1, "{:?}", found.warnings);
    // Apply sends nothing, and the binding stays: it is neither forgotten nor removed on that evidence.
    let applying = Env::with(listed(vec![{
        let mut bare = configuration("cfg-0", json!({}));
        bare.as_object_mut().unwrap().remove("customSignals");
        bare
    }]));
    let applied = run_apply(&applying, &definitions, project, state()).await;
    assert!(applying.lines().is_empty(), "{:?}", applying.lines());
    assert_eq!(
        applied
            .state
            .resource("customSignals.casual")
            .map(|r| r.id.as_str()),
        Some("cfg-0/skill")
    );
}

/// The same bound signal in a list that is complete and does not show it is gone, and the plan says what it
/// always said.
#[tokio::test]
async fn a_bound_signal_a_complete_list_does_not_show_is_still_said_to_be_gone() {
    let env = Env::with(listed(vec![configuration("cfg-0", json!({}))]));
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "Ours")}});
    let found = run_plan(
        &env,
        &[definition("customSignal")],
        project,
        &state_with(&[("customSignals.casual", "cfg-0/skill")]),
    )
    .await;
    let casual = resource(&found, "customSignals.casual");
    assert_eq!(casual.action, Action::None);
    assert!(!casual.skipped.is_empty());
    assert!(
        casual
            .skipped
            .iter()
            .all(|s| s.reason == "Roblox's list no longer has it"),
        "{:?}",
        casual.skipped
    );
    // No word of a gap: the list was complete.
    assert!(
        found
            .warnings
            .iter()
            .all(|w| w.expected != "the list of items"),
        "{:?}",
        found.warnings
    );
}

/// A bound signal that the list with a gap does show is read as any signal is: the gap takes nothing back.
#[tokio::test]
async fn a_bound_signal_the_list_with_a_gap_shows_is_planned_as_usual() {
    let mut bare = configuration("cfg-1", json!({}));
    bare.as_object_mut().unwrap().remove("customSignals");
    let env = Env::with(listed(vec![
        bare,
        configuration("cfg-0", json!({"skill": signal("skill", "Before")})),
    ]));
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "After")}});
    let found = run_plan(
        &env,
        &[definition("customSignal")],
        project,
        &state_with(&[("customSignals.casual", "cfg-0/skill")]),
    )
    .await;
    let casual = resource(&found, "customSignals.casual");
    assert_eq!(casual.action, Action::Update, "{:?}", casual.skipped);
    assert_eq!(casual.changes.len(), 1, "{:?}", casual.changes);
    assert_eq!(casual.changes[0].name, "description");
}

/// A kind named by the project says the same of its own item, in the same words: the two agree.
#[tokio::test]
async fn a_bound_item_and_a_named_item_say_the_same_of_a_list_with_a_gap() {
    let mut bare = configuration("cfg-0", json!({}));
    bare.as_object_mut().unwrap().remove("customSignals");
    let env = Env::with(listed(vec![bare]));
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "Ours")}});
    let bound = run_plan(
        &env,
        &[definition("customSignal")],
        project,
        &state_with(&[("customSignals.casual", "cfg-0/skill")]),
    )
    .await;
    let reason = bound.resources[0].skipped[0].reason.clone();
    // What a named kind says: `could not tell whether <address> exists: <the gap>, and a list with its items
    // missing proves nothing of an item it does not show`.
    assert!(
        reason.ends_with(
            ", and a list with its items missing proves nothing of an item it does not show"
        ),
        "{reason}"
    );
}

/// A kind that reads some properties from the list and others from a source of its own: a bound item that a
/// list with a gap does not show is not planned as gone, and what the project sets that is read from the
/// source is planned as it was. (The built-in pass, with its name read from the list.) What is read from
/// the list says why it could not be.
#[tokio::test]
async fn what_is_read_from_a_source_of_its_own_is_planned_as_it_was_beside_a_list_with_a_gap() {
    let patch = json!({"properties": {"name": {"read": "item:/name"}}});
    let definitions: Vec<Definition> = rollout_resources::builtin_with_patches(&[("pass", &patch)])
        .unwrap()
        .into_iter()
        .filter(|d| d.kind == "pass")
        .collect();
    let env = Env::new();
    // The list answers with no list of passes at all: it proves nothing of any pass.
    env.route(Method::Get, "game-passes/creator", json!({}));
    env.route(
        Method::Get,
        "game-passes/555/creator",
        json!({
            "gamePassId": 555, "name": "VIP", "description": "", "isForSale": true,
            "priceInformation": {"defaultPriceInRobux": 100}, "iconAssetId": 123
        }),
    );
    let project = json!({"passes": {"vip": {"name": "VIP", "price": 250}}});
    let found = run_plan(
        &env,
        &definitions,
        project,
        &state_with(&[("passes.vip", "555")]),
    )
    .await;
    let vip = resource(&found, "passes.vip");
    // The price is read from the pass itself, and is a change.
    assert_eq!(vip.action, Action::Update, "{:?}", vip.skipped);
    assert_eq!(vip.changes.len(), 1, "{:?}", vip.changes);
    assert_eq!(vip.changes[0].name, "price");
    // The name is read from the list, which cannot say: the reason is the gap's, not "no longer has it".
    assert_eq!(vip.skipped.len(), 1, "{:?}", vip.skipped);
    assert_eq!(vip.skipped[0].name, "name");
    assert!(
        vip.skipped[0]
            .reason
            .starts_with("could not tell whether passes.vip exists: "),
        "{}",
        vip.skipped[0].reason
    );
}

/// A replacement whose new values give the ID its own label is bound to: a patch marks the description as
/// one Roblox cannot change in place, and a changed description would make a second signal under the one
/// ID the label stands for, which Roblox refuses. It is not planned, and is not said to be an item no label
/// stands for.
#[tokio::test]
async fn a_replacement_that_would_make_the_id_its_own_label_is_bound_to_is_skipped() {
    let patch = json!({"properties": {"description": {"recreate": true}}});
    let definitions: Vec<Definition> =
        rollout_resources::builtin_with_patches(&[("customSignal", &patch)])
            .unwrap()
            .into_iter()
            .filter(|d| d.kind == "customSignal")
            .collect();
    let roblox = listed(vec![configuration(
        "cfg-0",
        json!({"skill": signal("skill", "Before")}),
    )]);
    let project = json!({"customSignals": {"casual": signal_in("cfg-0", "skill", "After")}});
    let env = Env::with(roblox);
    let found = run_plan(
        &env,
        &definitions,
        project,
        &state_with(&[("customSignals.casual", "cfg-0/skill")]),
    )
    .await;
    let casual = resource(&found, "customSignals.casual");
    assert_eq!(casual.action, Action::None, "{:?}", casual.changes);
    assert_eq!(
        the_skips(casual),
        [(
            "(create)",
            "customSignals.casual is bound to the customSignal cfg-0/skill already, which is the ID its new values would give: a replacement makes a new item, and Roblox refuses a second one under one ID, so nothing is replaced."
        )]
    );
}
