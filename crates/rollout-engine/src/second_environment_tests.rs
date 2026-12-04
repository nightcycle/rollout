//! Round 24: a second environment's import, one environment's table never changed by another, a create that
//! differs only in case, a table written in capitals, a replacement left half done, and what a removal reads.
//!
//! Every client is over a `RoutedTransport` and every store is a memory store: nothing here can open a
//! connection.

use std::path::Path;

use rollout_http::testing::RoutedTransport;
use rollout_http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{
    AdditionalImport, ImportInput, ImportOptions, ImportResult, apply_to_state, import_additional,
    import_in_project, import_overrides,
};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client};
use crate::{Project, merge_into_sections_for};

const TABLE: &str = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";
const TABLE_UPPER: &str = "3F2C0A52-5B0F-4D6A-9C1E-7A5B8E2D4F10";
const PROD_TABLE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const STAGE_TABLE: &str = "bbbbbbbb-0000-4000-8000-000000000002";

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
}

impl Env {
    fn new() -> Self {
        let (client, transport) = routed_client();
        Self { client, transport }
    }

    fn list(&self, table: &str, entries: Vec<Value>) {
        self.transport.route_json(
            Method::Get,
            &format!("tables/{table}/entries"),
            200,
            page(entries),
        );
    }

    fn list_then(&self, table: &str, times: usize, first: Vec<Value>, later: Vec<Value>) {
        self.transport.route_json_times(
            Method::Get,
            &format!("tables/{table}/entries"),
            200,
            page(first),
            times,
        );
        self.list(table, later);
    }

    fn accepts(&self, table: &str) {
        self.transport.route_json(
            Method::Patch,
            &format!("tables/{table}"),
            200,
            json!({"failedEntriesAndTranslations": [], "modifiedEntriesAndTranslations": []}),
        );
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    fn gets(&self) -> usize {
        self.transport
            .requests()
            .iter()
            .filter(|r| r.method == Method::Get)
            .count()
    }

    fn lines(&self) -> Vec<String> {
        self.transport
            .requests()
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

fn body(request: &HttpRequest) -> &Value {
    match request.body.as_ref() {
        Some(Body::Json(value)) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap_or_default()
}

fn project_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn entries_kind() -> Definition {
    definition("localizationEntry")
}

fn entry(key: &str, context: &str, source: &str, translations: &[(&str, &str)]) -> Value {
    json!({
        "identifier": {"key": key, "context": context, "source": source, "entryFormat": "Legacy"},
        "metadata": {"example": "", "gameLocations": [], "entryFormat": "Legacy"},
        "translations": translations
            .iter()
            .map(|(locale, text)| json!({
                "locale": locale,
                "translationText": text,
                "translator": {"id": 1, "agentType": "User"},
                "updatedTime": "2026-12-01T00:00:00Z",
                "feedbackCount": 0
            }))
            .collect::<Vec<_>>(),
        "createdTime": "2026-12-01T00:00:00Z"
    })
}

fn page(entries: Vec<Value>) -> Value {
    json!({"previousPageCursor": null, "nextPageCursor": null, "data": entries})
}

fn other(table: &str, environment: &str) -> Vec<(String, String)> {
    vec![(table.to_owned(), environment.to_owned())]
}

async fn run_plan_with(
    env: &Env,
    definitions: &[Definition],
    universe: &str,
    project: &Map<String, Value>,
    state: &State,
    other_tables: &[(String, String)],
) -> Plan {
    plan(
        &env.client,
        &PlanInput {
            definitions,
            sections: project,
            state,
            universe,
            project_dir: project_dir(),
            other_tables,
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    run_plan_with(
        env,
        &[entries_kind()],
        "100",
        &sections(project),
        state,
        &[],
    )
    .await
}

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply_with(
    env: &Env,
    definitions: &[Definition],
    universe: &str,
    project: &Map<String, Value>,
    state: State,
    other_tables: &[(String, String)],
) -> Applied {
    let store = MemoryStore::new();
    let mut state = state;
    let report = apply(
        &env.client,
        &ApplyInput {
            definitions,
            sections: project,
            universe,
            project_dir: project_dir(),
            other_tables,
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "round24",
                written_at: "2026-12-03T18:00:00Z",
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

async fn run_apply(env: &Env, project: Value, state: State) -> Applied {
    run_apply_with(
        env,
        &[entries_kind()],
        "100",
        &sections(project),
        state,
        &[],
    )
    .await
}

fn options() -> ImportOptions {
    ImportOptions {
        download_files: false,
        overwrite_files: false,
    }
}

async fn run_import_with(
    env: &Env,
    project: &Value,
    state: &State,
    other_tables: &[(String, String)],
) -> ImportResult {
    import_in_project(
        &env.client,
        &ImportInput {
            definitions: &[entries_kind()],
            universe: "100",
            project_dir: project_dir(),
            other_tables,
            unknown_tables: &[],
            state,
            options: options(),
        },
        &sections(project.clone()),
    )
    .await
    .unwrap()
}

async fn run_import(env: &Env, project: &Value, state: &State) -> ImportResult {
    run_import_with(env, project, state, &[]).await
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

fn bound(state: &State, address: &str) -> Option<String> {
    state.resource(address).map(|r| r.id.clone())
}

fn bindings(imported: &ImportResult) -> Vec<(String, String)> {
    imported
        .bindings
        .iter()
        .map(|b| (b.address.clone(), b.id.clone()))
        .collect()
}

fn skipped_text(resource: &ResourcePlan) -> String {
    resource
        .skipped
        .iter()
        .map(|s| format!("{}: {}", s.name, s.reason))
        .collect::<Vec<_>>()
        .join(" | ")
}

fn no_changes(plan: &Plan) -> bool {
    plan.resources.iter().all(|r| r.action == Action::None)
}

// ================================================================================================
// 1. A second environment's import of custom signals (and entries)
// ================================================================================================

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

fn two_environments(extra: &str) -> String {
    format!(
        "environments:
  production: {{ universe: 100 }}
  staging: {{ universe: 200 }}
{extra}customSignals:
  skill:
    name: skill
    scoringConfiguration: cfg-prod
    type: PlayerNumerical
    description: Skill
    playerNumerical:
      playerAttribute: attr-p
      aggregation: Average
      comparison: AbsoluteDifferentToConstant
      maxRelevantDifference: 5
      constant: 1500
"
    )
}

/// Staging's import of the signal found in staging's own configuration: the shared label `skill` stands for it,
/// with the configuration as an override, and the plan that follows has nothing to do.
#[tokio::test]
async fn a1_a_second_environment_import_binds_the_shared_signal_label_and_overrides_the_configuration()
 {
    let definitions = [definition("customSignal")];
    let project = Project::from_yaml_str(&two_environments("")).unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let staging_sections = project.resolved_sections(&staging);
    let roblox = json!({"scoringConfigurations": [
        configuration("cfg-stage", json!({"skill": signal("skill", "Skill")}))
    ]});
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "scoring-configurations/200",
        200,
        roblox.clone(),
    );
    let imported = import_additional(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "200",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
            state: &State::new(),
            options: options(),
        },
        &AdditionalImport {
            environment: "staging",
            sections: &staging_sections,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        bindings(&imported),
        [(
            "customSignals.skill".to_owned(),
            "cfg-stage/skill".to_owned()
        )]
    );
    let update = import_overrides(&definitions, &project, &staging, &imported);
    assert!(update.new_labels.is_empty(), "{:?}", update.new_labels);
    assert_eq!(
        Value::Object(update.overrides.clone()),
        json!({"customSignals": {"skill": {"scoringConfiguration": "cfg-stage"}}})
    );

    // Staging's project and state after the import, as the binary writes them: its plan has no changes.
    let mut after = project.clone();
    for environment in &mut after.environments {
        if environment.name == "staging" {
            environment.overrides = Some(update.overrides.clone());
        }
    }
    let staging_after = after.resolved_sections(after.environment("staging").unwrap());
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let env = Env::new();
    env.transport
        .route_json(Method::Get, "scoring-configurations/200", 200, roblox);
    let planned = run_plan_with(&env, &definitions, "200", &staging_after, &state, &[]).await;
    assert!(
        no_changes(&planned),
        "{:?}",
        planned
            .resources
            .iter()
            .map(|r| (r.address.clone(), r.action))
            .collect::<Vec<_>>()
    );
}

/// In one environment (a first import into a project that names the signal in one configuration) a signal found
/// in another configuration is not given the label whose values make another ID.
#[tokio::test]
async fn a1_in_one_environment_a_signal_of_another_configuration_gets_a_new_label() {
    let definitions = [definition("customSignal")];
    let project = Project::from_yaml_str(&two_environments("")).unwrap();
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "scoring-configurations/100",
        200,
        json!({"scoringConfigurations": [
            configuration("cfg-other", json!({"skill": signal("skill", "Skill")}))
        ]}),
    );
    let imported = import_in_project(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
            state: &State::new(),
            options: options(),
        },
        &project.sections,
    )
    .await
    .unwrap();
    assert_eq!(
        bindings(&imported),
        [(
            "customSignals.skill2".to_owned(),
            "cfg-other/skill".to_owned()
        )]
    );
}

/// A second environment's import of an entry whose table the person gave as an override: the shared label is
/// the entry's, and the plan that follows has nothing to do.
#[tokio::test]
async fn a1_a_second_environment_import_binds_the_entry_of_its_own_table() {
    let definitions = [entries_kind()];
    let project = Project::from_yaml_str(&format!(
        "environments:\n  production: {{ universe: 100 }}\n  staging:\n    universe: 200\n    overrides:\n      localizationEntries:\n        play:\n          table: {STAGE_TABLE}\nlocalizationEntries:\n  play:\n    table: {PROD_TABLE}\n    key: Play\n    source: Play\n    translations: {{ es: Jugar }}\n"
    ))
    .unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let staging_sections = project.resolved_sections(&staging);
    let live = vec![entry("Play", "", "Play", &[("es", "Jugar")])];
    let env = Env::new();
    env.list(STAGE_TABLE, live.clone());
    let owner = other(PROD_TABLE, "production");
    let imported = import_additional(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "200",
            project_dir: project_dir(),
            other_tables: &owner,
            unknown_tables: &[],
            state: &State::new(),
            options: options(),
        },
        &AdditionalImport {
            environment: "staging",
            sections: &staging_sections,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        bindings(&imported),
        [(
            "localizationEntries.play".to_owned(),
            format!("{STAGE_TABLE}/Play//Play")
        )]
    );
    let update = import_overrides(&definitions, &project, &staging, &imported);
    assert!(update.new_labels.is_empty(), "{:?}", update.new_labels);
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let env = Env::new();
    env.list(STAGE_TABLE, live);
    let planned = run_plan_with(&env, &definitions, "200", &staging_sections, &state, &owner).await;
    assert!(no_changes(&planned));
}

// ================================================================================================
// 2. One environment never changes another's table
// ================================================================================================

fn play_project(table: &str) -> Value {
    json!({"localizationEntries": {"play": {
        "table": table, "key": "Play", "source": "Play", "translations": {"es": "Jugar ya"}
    }}})
}

/// An entry bound to a table another environment names is neither updated, replaced nor removed from here.
#[tokio::test]
async fn f_an_entry_of_another_environments_table_is_held_for_every_action() {
    let owner = other(PROD_TABLE, "production");
    let live = vec![entry("Play", "", "Play", &[("es", "Jugar")])];
    let mut state = State::new();
    state.bind(
        "localizationEntries.play",
        &format!("{PROD_TABLE}/Play//Play"),
    );

    // An update (the translation differs).
    let env = Env::new();
    env.list(PROD_TABLE, live.clone());
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "200",
        &sections(play_project(PROD_TABLE)),
        &state,
        &owner,
    )
    .await;
    let play = resource(&planned, "localizationEntries.play");
    assert_eq!(play.action, Action::None);
    let why = skipped_text(play);
    assert!(why.contains("production"), "{why}");
    assert!(
        why.contains("needs a table of its own")
            || why.contains("Each environment needs a table of its own"),
        "{why}"
    );
    assert!(why.contains("override"), "{why}");

    // A replacement (the project gave this environment its own table).
    let env = Env::new();
    env.list(PROD_TABLE, live.clone());
    env.list(STAGE_TABLE, vec![]);
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "200",
        &sections(play_project(STAGE_TABLE)),
        &state,
        &owner,
    )
    .await;
    let play = resource(&planned, "localizationEntries.play");
    assert_eq!(play.action, Action::None, "{}", skipped_text(play));
    assert!(skipped_text(play).contains("production"));

    // A removal (the label is out of the project).
    let env = Env::new();
    env.list(PROD_TABLE, live.clone());
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "200",
        &sections(json!({})),
        &state,
        &owner,
    )
    .await;
    let play = resource(&planned, "localizationEntries.play");
    assert_eq!(play.action, Action::None);
    assert!(skipped_text(play).contains("production"));

    // The apply of each sends no write at all.
    let env = Env::new();
    env.list(PROD_TABLE, live.clone());
    env.list(STAGE_TABLE, vec![]);
    env.accepts(PROD_TABLE);
    env.accepts(STAGE_TABLE);
    let applied = run_apply_with(
        &env,
        &[entries_kind()],
        "200",
        &sections(play_project(STAGE_TABLE)),
        state,
        &owner,
    )
    .await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());
    assert_ne!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Replaced
    );
}

/// A create in a table another environment names is held, too.
#[tokio::test]
async fn f_a_create_in_another_environments_table_is_held() {
    let owner = other(PROD_TABLE, "production");
    let env = Env::new();
    env.list(PROD_TABLE, vec![]);
    env.accepts(PROD_TABLE);
    let applied = run_apply_with(
        &env,
        &[entries_kind()],
        "200",
        &sections(play_project(PROD_TABLE)),
        State::new(),
        &owner,
    )
    .await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());
    assert_ne!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Created
    );
}

/// Import lists no table another environment names and binds none of its entries.
#[tokio::test]
async fn f_import_binds_no_entry_of_another_environments_table() {
    let owner = other(PROD_TABLE, "production");
    let env = Env::new();
    env.list(
        PROD_TABLE,
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
    );
    let imported = run_import_with(&env, &play_project(PROD_TABLE), &State::new(), &owner).await;
    assert!(bindings(&imported).is_empty(), "{:?}", bindings(&imported));
    assert_eq!(env.gets(), 0, "{:?}", env.lines());
    let why = imported
        .skipped
        .iter()
        .map(|s| s.reason.clone())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(why.contains("production"), "{why}");
    assert!(why.contains("table of its own"), "{why}");
}

/// The tables the other environments name, each with the environments that name it: none owns a table by its
/// place in the file, so the first environment is held for a table a later one names as the later one is held for
/// the first's.
#[test]
fn f_the_tables_of_the_other_environments_are_the_ones_held() {
    let definitions = [entries_kind()];
    let project = Project::from_yaml_str(&format!(
        "environments:\n  production: {{ universe: 100 }}\n  staging: {{ universe: 200 }}\n  dev:\n    universe: 300\n    overrides:\n      localizationEntries:\n        play:\n          table: {STAGE_TABLE}\nlocalizationEntries:\n  play:\n    table: {PROD_TABLE}\n    key: Play\n"
    ))
    .unwrap();
    let held = |name: &str| {
        crate::tables_of_other_environments(
            &definitions,
            &project,
            project.environment(name).unwrap(),
        )
    };
    let both = "the environments production and staging";
    // Production and staging resolve one table: it is held in both. Dev has a table of its own, which it alone
    // names, so it is listed for the other two (an entry their state still binds there is never changed), and
    // theirs for dev.
    assert_eq!(
        held("production"),
        [
            (PROD_TABLE.to_owned(), both.to_owned()),
            (STAGE_TABLE.to_owned(), "the environment dev".to_owned())
        ]
    );
    assert_eq!(
        held("staging"),
        [
            (PROD_TABLE.to_owned(), both.to_owned()),
            (STAGE_TABLE.to_owned(), "the environment dev".to_owned())
        ]
    );
    assert_eq!(held("dev"), other(PROD_TABLE, both));
}

// ================================================================================================
// 3. A create whose key differs only in case from a listed entry
// ================================================================================================

#[tokio::test]
async fn d_a_create_whose_key_differs_only_in_case_from_a_listed_entry_is_held() {
    let mut state = State::new();
    state.bind("localizationEntries.play", &format!("{TABLE}/Play//Play"));
    let project = json!({"localizationEntries": {
        "play": {"table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}},
        "playLower": {"table": TABLE, "key": "play", "source": "Play", "translations": {"es": "Juega ya"}}
    }});
    let live = vec![entry("Play", "", "Play", &[("es", "Jugar")])];
    let env = Env::new();
    env.list(TABLE, live.clone());
    let planned = run_plan(&env, project.clone(), &state).await;
    let lower = resource(&planned, "localizationEntries.playLower");
    assert_eq!(lower.action, Action::None);
    let why = skipped_text(lower);
    assert!(why.contains(&format!("{TABLE}/Play//Play")), "{why}");
    assert!(why.contains("how Roblox compares keys"), "{why}");

    let env = Env::new();
    env.list(TABLE, live);
    env.accepts(TABLE);
    let applied = run_apply(&env, project, state).await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());
    assert_ne!(
        result(&applied, "localizationEntries.playLower").outcome,
        Outcome::Created
    );
}

#[tokio::test]
async fn d_a_replacement_whose_new_key_differs_only_in_case_is_held_at_plan_time() {
    let mut state = State::new();
    state.bind("localizationEntries.play", &format!("{TABLE}/Play//Play"));
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
    env.accepts(TABLE);
    let applied = run_apply(&env, project, state).await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());
    assert_ne!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Replaced
    );
}

// ================================================================================================
// 4. The project's table in capitals
// ================================================================================================

#[tokio::test]
async fn b1_import_with_the_projects_table_in_capitals_binds_the_projects_label() {
    let live = vec![entry("Play", "", "Play", &[("es", "Jugar")])];
    let env = Env::new();
    // Roblox is taken to accept the table's ID in either case.
    env.list(TABLE_UPPER, live.clone());
    env.list(TABLE, live.clone());
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE_UPPER, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let imported = run_import(&env, &project, &State::new()).await;
    assert_eq!(
        bindings(&imported),
        [(
            "localizationEntries.play".to_owned(),
            format!("{TABLE}/Play//Play")
        )]
    );
    let mut merged = sections(project);
    merge_into_sections_for(&[entries_kind()], &mut merged, &imported.sections);
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let env = Env::new();
    env.list(TABLE, live);
    let planned = run_plan(&env, Value::Object(merged), &state).await;
    assert!(no_changes(&planned));
}

#[tokio::test]
async fn b2_import_lists_the_table_once_and_binds_an_entry_to_one_label() {
    let live = vec![
        entry("Play", "", "Play", &[("es", "Jugar")]),
        entry("Quit", "", "Quit", &[("es", "Salir")]),
    ];
    let mut state = State::new();
    state.bind("localizationEntries.play", &format!("{TABLE}/Play//Play"));
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE_UPPER, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let env = Env::new();
    env.list(TABLE_UPPER, live.clone());
    env.list(TABLE, live);
    let imported = run_import(&env, &project, &state).await;
    assert_eq!(env.gets(), 1, "{:?}", env.lines());
    let found: Vec<String> = bindings(&imported).into_iter().map(|(_, id)| id).collect();
    assert_eq!(
        found
            .iter()
            .filter(|id| id.ends_with("/Play//Play"))
            .count(),
        1,
        "{found:?}"
    );
    assert!(
        found.iter().all(|id| !id.starts_with(TABLE_UPPER)),
        "{found:?}"
    );
}

// ================================================================================================
// 5. A replacement left half done
// ================================================================================================

const LEFTOVER: &str = "localizationEntries.play~old";

fn menu_project() -> Value {
    json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Menu.Play", "source": "Play", "translations": {"es": "Jugar"}
    }}})
}

/// A key changed; the create is accepted but the list read after it lags: the label is bound to the new entry
/// and the old one is recorded as what is left, so that the next plan finishes the replacement.
#[tokio::test]
async fn c_a_half_done_replacement_records_the_old_entry_and_the_next_plan_removes_it() {
    let old = format!("{TABLE}/Play//Play");
    let new = format!("{TABLE}/Menu.Play//Play");
    let leftover = format!("{LEFTOVER}={TABLE}/Menu.Play//Play");
    let mut state = State::new();
    state.bind("localizationEntries.play", &old);
    let before = vec![entry("Play", "", "Play", &[("es", "Jugar")])];
    let both = vec![
        entry("Play", "", "Play", &[("es", "Jugar")]),
        entry("Menu.Play", "", "Play", &[("es", "Jugar")]),
    ];
    let env = Env::new();
    env.list_then(TABLE, 2, before.clone(), both.clone());
    env.accepts(TABLE);
    let applied = run_apply(&env, menu_project(), state).await;
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Failed);
    let error = play.error.clone().unwrap_or_default();
    assert!(error.contains(&leftover), "{error}");
    assert!(!error.contains("--force"), "{error}");
    assert_eq!(
        bound(&applied.state, "localizationEntries.play"),
        Some(new.clone())
    );
    assert_eq!(bound(&applied.state, &leftover), Some(old.clone()));

    // The list shows both: the next plan has the old entry to remove, and nothing else.
    let env = Env::new();
    env.list(TABLE, both.clone());
    let next = run_plan(&env, menu_project(), &applied.state).await;
    assert_eq!(
        resource(&next, "localizationEntries.play").action,
        Action::None
    );
    let left = resource(&next, &leftover);
    assert_eq!(left.action, Action::Remove);
    assert_eq!(left.id.as_deref(), Some(old.as_str()));

    // Carried out, it deletes the old entry and forgets the record.
    let env = Env::new();
    env.list(TABLE, both);
    env.accepts(TABLE);
    let finished = run_apply(&env, menu_project(), applied.state.clone()).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{:?}", env.lines());
    assert_eq!(
        body(&writes[0])["entries"][0]["identifier"]["key"],
        json!("Play")
    );
    assert_eq!(body(&writes[0])["entries"][0]["delete"], json!(true));
    assert_eq!(result(&finished, &leftover).outcome, Outcome::Removed);
    assert_eq!(bound(&finished.state, &leftover), None);
    assert_eq!(
        bound(&finished.state, "localizationEntries.play"),
        Some(new)
    );
}

/// Until the table lists the new entry, the plan says which entry is left and why, and removes nothing.
#[tokio::test]
async fn c_the_leftover_is_not_removed_until_the_table_lists_the_new_entry() {
    let old = format!("{TABLE}/Play//Play");
    let new = format!("{TABLE}/Menu.Play//Play");
    let mut state = State::new();
    state.bind("localizationEntries.play", &new);
    state.bind(LEFTOVER, &old);
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
    let planned = run_plan(&env, menu_project(), &state).await;
    let left = resource(&planned, LEFTOVER);
    assert_eq!(left.action, Action::None);
    let why = skipped_text(left);
    assert!(why.contains(&old) && why.contains(&new), "{why}");
    assert!(why.contains("does not list"), "{why}");
}

/// The advice of the plan that finds the new entry on Roblox already leads to the old one's removal.
#[tokio::test]
async fn c_the_advice_for_a_replacement_whose_new_entry_exists_finishes_the_replacement() {
    let old = format!("{TABLE}/Play//Play");
    let mut state = State::new();
    state.bind("localizationEntries.play", &old);
    let env = Env::new();
    env.list(
        TABLE,
        vec![
            entry("Play", "", "Play", &[("es", "Jugar")]),
            entry("Menu.Play", "", "Play", &[("es", "Jugar")]),
        ],
    );
    let planned = run_plan(&env, menu_project(), &state).await;
    let why = skipped_text(resource(&planned, "localizationEntries.play"));
    assert!(
        why.contains(&format!(
            "rollout state bind {LEFTOVER}={TABLE}/Menu.Play//Play {old}"
        )),
        "{why}"
    );
}

// ================================================================================================
// 6. What a removal's read costs
// ================================================================================================

fn three_bound() -> State {
    let mut state = State::new();
    for key in ["A", "B", "C"] {
        state.bind(
            &format!("localizationEntries.{}", key.to_lowercase()),
            &format!("{TABLE}/{key}//{key}"),
        );
    }
    state
}

fn two_pages(env: &Env) {
    let first = json!({"previousPageCursor": null, "nextPageCursor": "p2", "data": [
        entry("A", "", "A", &[]), entry("B", "", "B", &[])
    ]});
    let second = json!({"previousPageCursor": "p1", "nextPageCursor": null, "data": [
        entry("C", "", "C", &[]), entry("D", "", "D", &[])
    ]});
    env.transport.route_json(
        Method::Get,
        &format!("tables/{TABLE}/entries?cursor=p2"),
        200,
        second,
    );
    env.transport
        .route_json(Method::Get, &format!("tables/{TABLE}/entries"), 200, first);
}

/// The listing a removal made of a table is the one the next removal in the same apply uses: the plan's two
/// pages and one more listing (two pages), not one for each removal.
#[tokio::test]
async fn e_removals_of_one_table_share_one_listing() {
    let env = Env::new();
    two_pages(&env);
    env.accepts(TABLE);
    let applied = run_apply(&env, json!({}), three_bound()).await;
    for address in [
        "localizationEntries.a",
        "localizationEntries.b",
        "localizationEntries.c",
    ] {
        assert_eq!(
            result(&applied, address).outcome,
            Outcome::Removed,
            "{address}"
        );
    }
    assert_eq!(env.writes().len(), 3);
    assert_eq!(env.gets(), 2 + 2, "{:?}", env.lines());
}

/// A removal that failed leaves the table as it is not known to be: the next removal reads it again.
#[tokio::test]
async fn e_a_failed_removal_makes_the_next_one_read_the_table_again() {
    let env = Env::new();
    two_pages(&env);
    env.transport.route_json_times(
        Method::Patch,
        &format!("tables/{TABLE}"),
        200,
        json!({"failedEntriesAndTranslations": [{"error": {"code": 9, "message": "no"}}], "modifiedEntriesAndTranslations": []}),
        1,
    );
    env.accepts(TABLE);
    let applied = run_apply(&env, json!({}), three_bound()).await;
    let outcomes: Vec<Outcome> = ["a", "b", "c"]
        .iter()
        .map(|k| result(&applied, &format!("localizationEntries.{k}")).outcome)
        .collect();
    assert!(outcomes.contains(&Outcome::Failed), "{outcomes:?}");
    assert_eq!(env.gets(), 2 + 2 + 2, "{:?}", env.lines());
}

// ================================================================================================
// What is recorded of a half-done replacement
// ================================================================================================

/// Import gives the old entry of a half-done replacement no label of the project and binds nothing for it.
#[tokio::test]
async fn c_import_leaves_the_recorded_old_entry_out_of_the_project() {
    let old = format!("{TABLE}/Play//Play");
    let new = format!("{TABLE}/Menu.Play//Play");
    let mut state = State::new();
    state.bind("localizationEntries.play", &new);
    state.bind(LEFTOVER, &old);
    let env = Env::new();
    env.list(
        TABLE,
        vec![
            entry("Play", "", "Play", &[("es", "Jugar")]),
            entry("Menu.Play", "", "Play", &[("es", "Jugar")]),
        ],
    );
    let imported = run_import(&env, &menu_project(), &state).await;
    assert_eq!(
        bindings(&imported),
        [("localizationEntries.play".to_owned(), new)]
    );
    assert!(
        imported
            .skipped
            .iter()
            .any(|s| s.address == LEFTOVER && s.reason.contains("half done")),
        "{:?}",
        imported.skipped
    );
}

#[test]
fn the_record_of_a_leftover_is_found_again_and_a_second_one_does_not_take_the_first_ones_place() {
    use crate::leftover::{Leftover, leftover_address, leftover_of};
    let base = |address| Leftover {
        base: address,
        new: None,
        refused: false,
    };
    let mut state = State::new();
    assert_eq!(
        leftover_address(&state, "s.play", "t/New//New", false),
        "s.play~old=t/New//New"
    );
    state.bind("s.play~old=t/New//New", "x");
    assert_eq!(
        leftover_address(&state, "s.play", "t/New//New", false),
        "s.play~old2=t/New//New"
    );
    state.bind("s.play~old2=t/New//New", "y");
    assert_eq!(
        leftover_address(&state, "s.play", "t/New//New", false),
        "s.play~old3=t/New//New"
    );
    // The new entry is in the address, and what was recorded before that is still read by its label.
    assert_eq!(
        leftover_of("s.play~old2=t/New//New"),
        Some(Leftover {
            base: "s.play",
            new: Some("t/New//New"),
            refused: false
        })
    );
    assert_eq!(leftover_of("s.play~old"), Some(base("s.play")));
    assert_eq!(leftover_of("s.play~old2"), Some(base("s.play")));
    assert_eq!(leftover_of("s.play"), None);
    assert_eq!(leftover_of("s.~old"), None);
    assert_eq!(leftover_of("s.play~older"), None);
}

/// In a second environment's import only the pieces that say where the item is may differ: a signal of
/// another name is a new label, not the shared label of a signal named otherwise.
#[tokio::test]
async fn a1_a_second_environment_import_gives_a_signal_of_another_name_a_new_label() {
    let definitions = [definition("customSignal")];
    let project = Project::from_yaml_str(&two_environments("")).unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let staging_sections = project.resolved_sections(&staging);
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "scoring-configurations/200",
        200,
        json!({"scoringConfigurations": [
            configuration("cfg-stage", json!({"speed": signal("speed", "Speed")}))
        ]}),
    );
    let imported = import_additional(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "200",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
            state: &State::new(),
            options: options(),
        },
        &AdditionalImport {
            environment: "staging",
            sections: &staging_sections,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        bindings(&imported),
        [(
            "customSignals.speed".to_owned(),
            "cfg-stage/speed".to_owned()
        )]
    );
}
