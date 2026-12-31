//! Round 27: what the twenty-third reading found in round 26 (a call into a place this environment does not
//! list, a record of a refused create that waits for what was refused, the advice of a hold that names the label
//! state binds, a `~` in a label that says how to rename it, and the tables of other environments under
//! variables).
//!
//! Every client is over a `RoutedTransport` and every store is a memory store: nothing here can open a
//! connection.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::Project;
use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{
    AdditionalImport, ImportInput, ImportOptions, ImportResult, import_additional, import_overrides,
};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const TABLE: &str = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";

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

    fn lists_configurations(&self, universe: &str, configurations: Vec<Value>) {
        self.transport.route_json(
            Method::Get,
            &format!("scoring-configurations/{universe}"),
            200,
            json!({ "scoringConfigurations": configurations }),
        );
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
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

fn body(request: &HttpRequest) -> Value {
    match request.body.as_ref() {
        Some(Body::Json(value)) => value.clone(),
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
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

async fn run_plan_with(
    env: &Env,
    definitions: &[Definition],
    universe: &str,
    project: &Map<String, Value>,
    state: &State,
) -> Plan {
    plan(
        &env.client,
        &PlanInput {
            definitions,
            sections: project,
            state,
            universe,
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

async fn run_apply_with(
    env: &Env,
    definitions: &[Definition],
    universe: &str,
    project: &Map<String, Value>,
    state: State,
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
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "round27",
                written_at: "2026-12-03T20:00:00Z",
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
    run_apply_with(env, &[entries_kind()], "100", &sections(project), state).await
}

async fn run_additional(
    env: &Env,
    definitions: &[Definition],
    universe: &str,
    environment: &str,
    sections: &Map<String, Value>,
) -> ImportResult {
    import_additional(
        &env.client,
        &ImportInput {
            definitions,
            universe,
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
            state: &State::new(),
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
        &AdditionalImport {
            environment,
            sections,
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
        .unwrap_or_else(|| panic!("no result for {address}"))
}

fn resource<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap_or_else(|| panic!("no resource {address}"))
}

fn summary(plan: &Plan) -> Vec<String> {
    plan.resources
        .iter()
        .map(|r| {
            format!(
                "{} {:?} id={:?} changes={:?} skipped={:?}",
                r.address,
                r.action,
                r.id,
                r.changes.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
                r.skipped
                    .iter()
                    .map(|s| format!("{}: {}", s.name, s.reason))
                    .collect::<Vec<_>>()
            )
        })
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

fn bound_with_prefix(state: &State, prefix: &str) -> Vec<(String, String)> {
    state
        .resources
        .iter()
        .filter(|(address, _)| address.starts_with(prefix))
        .map(|(address, bound)| (address.clone(), bound.id.clone()))
        .collect()
}

// ================================================================================================
// 1. No call into a place this environment does not list
// ================================================================================================

const TWO_CONFIG_PROJECT: &str = "environments:
  production: { universe: 100 }
  staging: { universe: 200 }
customSignals:
  casual:
    name: skill
    scoringConfiguration: cfg-prod-casual
    type: PlayerNumerical
    description: Casual skill
    playerNumerical:
      playerAttribute: attr-p
      aggregation: Average
      comparison: AbsoluteDifferentToConstant
      maxRelevantDifference: 5
      constant: 1500
  ranked:
    name: skill
    scoringConfiguration: cfg-prod-ranked
    type: PlayerNumerical
    description: Ranked skill
    playerNumerical:
      playerAttribute: attr-p
      aggregation: Average
      comparison: AbsoluteDifferentToConstant
      maxRelevantDifference: 5
      constant: 1500
";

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

fn staging_configurations() -> Vec<Value> {
    vec![
        configuration(
            "cfg-stage-ranked",
            json!({"skill": signal("skill", "Ranked skill")}),
        ),
        configuration(
            "cfg-stage-casual",
            json!({"skill": signal("skill", "Casual skill")}),
        ),
    ]
}

/// What staging's import of `TWO_CONFIG_PROJECT` leaves: the project with the overrides it writes, and the state it
/// binds. The import cannot tell which of the two shared labels each item is, so it binds neither.
async fn imported_staging() -> (Project, State, ImportResult) {
    let definitions = [definition("customSignal")];
    let project = Project::from_yaml_str(TWO_CONFIG_PROJECT).unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let env = Env::new();
    env.lists_configurations("200", staging_configurations());
    let imported = run_additional(
        &env,
        &definitions,
        "200",
        "staging",
        &project.resolved_sections(&staging.name),
    )
    .await;
    let update = import_overrides(&definitions, &project, &staging, &imported);
    let mut after = project.clone();
    for each in &mut after.environments {
        if each.name == "staging" {
            each.overrides = Some(update.overrides.clone());
        }
    }
    let mut state = State::new();
    crate::import::apply_to_state(&mut state, &imported);
    (after, state, imported)
}

// Staging's experience has two configurations, each with a `skill`, and the shared labels `casual` and `ranked` name
// production's two. The import binds neither label, so staging's plan has a create for each, whose configuration is
// production's: the apply sent both into production's configurations from staging's run.
#[tokio::test]
async fn a_create_into_a_configuration_this_environment_does_not_list_is_held() {
    let definitions = [definition("customSignal")];
    let (project, state, _) = imported_staging().await;
    let staging = project.environment("staging").unwrap().clone();
    let sections = project.resolved_sections(&staging.name);

    let env = Env::new();
    env.lists_configurations("200", staging_configurations());
    let planned = run_plan_with(&env, &definitions, "200", &sections, &state).await;
    for address in ["customSignals.casual", "customSignals.ranked"] {
        let held = resource(&planned, address);
        assert_eq!(held.action, Action::None, "{:?}", summary(&planned));
        let why = skipped_text(held);
        assert!(why.contains("scoringConfiguration"), "{why}");
        assert!(why.contains("not one of this experience's"), "{why}");
        assert!(why.contains("override"), "{why}");
    }

    let env = Env::new();
    env.lists_configurations("200", staging_configurations());
    let applied = run_apply_with(&env, &definitions, "200", &sections, state).await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());
    assert_ne!(
        result(&applied, "customSignals.casual").outcome,
        Outcome::Created
    );
}

// A shared label that has no override, in an environment whose configurations do not include the label's.
#[tokio::test]
async fn a_shared_label_with_no_override_is_not_created_in_another_environments_configuration() {
    let definitions = [definition("customSignal")];
    let project = Project::from_yaml_str(TWO_CONFIG_PROJECT).unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let sections = project.resolved_sections(&staging.name);
    let env = Env::new();
    env.lists_configurations("200", staging_configurations());
    let applied = run_apply_with(&env, &definitions, "200", &sections, State::new()).await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());
    assert!(
        applied
            .report
            .resources
            .iter()
            .all(|r| r.outcome != Outcome::Created)
    );
}

// A configuration this environment lists is a place a create may go to, even one with no signal in it.
#[tokio::test]
async fn a_create_into_a_configuration_this_environment_lists_is_made() {
    let definitions = [definition("customSignal")];
    let project =
        Project::from_yaml_str(&TWO_CONFIG_PROJECT.replace("cfg-prod-casual", "cfg-stage-empty"))
            .unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let sections = project.resolved_sections(&staging.name);
    let env = Env::new();
    env.lists_configurations(
        "200",
        vec![
            configuration("cfg-stage-empty", json!({})),
            configuration("cfg-prod-ranked", json!({})),
        ],
    );
    env.transport.route_json(
        Method::Post,
        "scoring-configuration/",
        200,
        configuration(
            "cfg-stage-empty",
            json!({"skill": signal("skill", "Casual skill")}),
        ),
    );
    let planned = run_plan_with(&env, &definitions, "200", &sections, &State::new()).await;
    assert_eq!(
        resource(&planned, "customSignals.casual").action,
        Action::Create,
        "{:?}",
        summary(&planned)
    );
}

// A removal and an update name the configuration in their paths too.
#[tokio::test]
async fn a_removal_and_an_update_in_a_configuration_this_environment_does_not_list_are_held() {
    let definitions = [definition("customSignal")];
    let project = Project::from_yaml_str(TWO_CONFIG_PROJECT).unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let mut sections = project.resolved_sections(&staging.name);
    sections.remove("customSignals");
    let mut state = State::new();
    state.bind("customSignals.gone", "cfg-prod-casual/skill");
    let env = Env::new();
    env.lists_configurations("200", staging_configurations());
    let planned = run_plan_with(&env, &definitions, "200", &sections, &state).await;
    let held = resource(&planned, "customSignals.gone");
    assert_eq!(held.action, Action::None, "{:?}", summary(&planned));
    assert!(
        skipped_text(held).contains("not one of this experience's"),
        "{}",
        skipped_text(held)
    );
    let env = Env::new();
    env.lists_configurations("200", staging_configurations());
    run_apply_with(&env, &definitions, "200", &sections, state).await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());

    // A bound label whose configuration the list does not have: nothing is sent for it.
    let mut state = State::new();
    state.bind("customSignals.casual", "cfg-prod-casual/skill");
    let sections = project.resolved_sections(&staging.name);
    let env = Env::new();
    env.lists_configurations("200", staging_configurations());
    run_apply_with(&env, &definitions, "200", &sections, state).await;
    assert!(
        env.writes()
            .iter()
            .all(|w| !w.url.contains("cfg-prod-casual")),
        "{:?}",
        env.lines()
    );
}

// The note of an import that cannot decide says what the next plan does with the labels it left unbound.
#[tokio::test]
async fn the_import_note_for_an_undecided_item_says_what_the_next_plan_does() {
    let (_, _, imported) = imported_staging().await;
    let notes: Vec<String> = imported
        .notes
        .iter()
        .filter(|n| n.property == "(label)")
        .map(|n| n.text.clone())
        .collect();
    assert!(!notes.is_empty());
    for text in &notes {
        assert!(text.contains("the next plan"), "{text}");
        assert!(text.contains("holds"), "{text}");
    }
}

// ================================================================================================
// 2. A record born from a refused create waits for what was refused
// ================================================================================================

fn answer_listing_a_failure() -> Value {
    json!({
        "failedEntriesAndTranslations": [{
            "error": {"errorCode": 0, "errorMessage": "LocalizationTargetNotSupported"},
            "identifier": {"key": "Menu.Play", "context": "", "source": "Play"},
            "translation": {"locale": "de", "translationText": "Spielen"}
        }],
        "modifiedEntriesAndTranslations": []
    })
}

fn refused_project() -> Value {
    json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Menu.Play", "source": "Play",
        "translations": {"es": "Jugar", "de": "Spielen"}
    }}})
}

/// Run 1: the key of `play` changes, the create's answer lists the translation Roblox refused, and the new entry is
/// made with none. Returns the state after it.
async fn run_one_of_a_refused_create() -> State {
    let old = format!("{TABLE}/Play//Play");
    let mut state = State::new();
    state.bind("localizationEntries.play", &old);
    let before = vec![entry(
        "Play",
        "",
        "Play",
        &[("es", "Jugar"), ("fr", "Jouer")],
    )];
    let after = vec![
        entry("Play", "", "Play", &[("es", "Jugar"), ("fr", "Jouer")]),
        entry("Menu.Play", "", "Play", &[]),
    ];
    let env = Env::new();
    env.list_then(TABLE, 1, before, after);
    env.transport.route_json_times(
        Method::Patch,
        &format!("tables/{TABLE}"),
        200,
        answer_listing_a_failure(),
        1,
    );
    env.accepts(TABLE);
    let first = run_apply(&env, refused_project(), state).await;
    assert_eq!(env.writes().len(), 1);
    assert_eq!(
        bound_with_prefix(&first.state, "localizationEntries.play~").len(),
        1
    );
    first.state
}

fn new_entry_without_its_translations() -> Vec<Value> {
    vec![
        entry("Play", "", "Play", &[("es", "Jugar"), ("fr", "Jouer")]),
        entry("Menu.Play", "", "Play", &[]),
    ]
}

// Run 2 is the next deploy with nothing changed: the table lists the new entry, which still lacks the translation
// Roblox refused, and the update of the label is refused again. The old entry, with its Spanish and French
// translations, is not deleted in the same apply.
#[tokio::test]
async fn the_next_run_keeps_the_old_entry_while_the_new_one_still_lacks_what_was_refused() {
    let state = run_one_of_a_refused_create().await;
    let records = bound_with_prefix(&state, "localizationEntries.play~");

    let env = Env::new();
    env.list(TABLE, new_entry_without_its_translations());
    env.transport.route_json_times(
        Method::Patch,
        &format!("tables/{TABLE}"),
        200,
        answer_listing_a_failure(),
        1,
    );
    env.accepts(TABLE);
    let applied = run_apply(&env, refused_project(), state.clone()).await;
    assert_eq!(env.writes().len(), 1, "{:?}", env.lines());
    assert_eq!(
        body(&env.writes()[0])["entries"][0]["identifier"]["key"],
        json!("Menu.Play")
    );
    assert_ne!(result(&applied, &records[0].0).outcome, Outcome::Removed);
    assert_eq!(
        bound_with_prefix(&applied.state, "localizationEntries.play~"),
        records
    );
}

// The plan holds the record and says what it waits for.
#[tokio::test]
async fn the_hold_of_a_refused_record_says_it_waits_for_what_the_project_sets() {
    let state = run_one_of_a_refused_create().await;
    let records = bound_with_prefix(&state, "localizationEntries.play~");
    let env = Env::new();
    env.list(TABLE, new_entry_without_its_translations());
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "100",
        &sections(refused_project()),
        &state,
    )
    .await;
    let record = resource(&planned, &records[0].0);
    assert_eq!(record.action, Action::None, "{:?}", summary(&planned));
    let why = skipped_text(record);
    assert!(why.contains("refused"), "{why}");
    assert!(why.contains("holds what the project sets"), "{why}");
    assert!(why.contains("rollout state unbind"), "{why}");
}

// Once the entry holds what the project sets, the record is removed, and so is the old entry with it.
#[tokio::test]
async fn a_refused_record_is_removed_once_the_new_entry_holds_what_the_project_sets() {
    let state = run_one_of_a_refused_create().await;
    let records = bound_with_prefix(&state, "localizationEntries.play~");
    let env = Env::new();
    env.list(
        TABLE,
        vec![
            entry("Play", "", "Play", &[("es", "Jugar"), ("fr", "Jouer")]),
            entry(
                "Menu.Play",
                "",
                "Play",
                &[("es", "Jugar"), ("de", "Spielen")],
            ),
        ],
    );
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "100",
        &sections(refused_project()),
        &state,
    )
    .await;
    assert_eq!(
        resource(&planned, &records[0].0).action,
        Action::Remove,
        "{:?}",
        summary(&planned)
    );
}

// A person who forgets the record has the old entry left on Roblox, as the message says.
#[tokio::test]
async fn forgetting_a_refused_record_leaves_the_old_entry_alone() {
    let mut state = run_one_of_a_refused_create().await;
    let records = bound_with_prefix(&state, "localizationEntries.play~");
    state.unbind(&records[0].0);
    let env = Env::new();
    env.list(TABLE, new_entry_without_its_translations());
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "100",
        &sections(refused_project()),
        &state,
    )
    .await;
    assert!(
        planned.resources.iter().all(|r| r.action != Action::Remove),
        "{:?}",
        summary(&planned)
    );
}

// ================================================================================================
// 3. The hold's advice names the right label
// ================================================================================================

/// The record of a replacement of `play` left half done, whose label was then moved to `menu`.
fn renamed_half_done() -> (State, String, String, String) {
    let old = format!("{TABLE}/Play//Play");
    let new = format!("{TABLE}/Menu.Play//Play");
    let record = format!("localizationEntries.play~old={new}");
    let mut state = State::new();
    state.bind("localizationEntries.menu", &new);
    state.bind(&record, &old);
    (state, old, new, record)
}

fn menu_project() -> Value {
    json!({"localizationEntries": {"menu": {
        "table": TABLE, "key": "Menu.Play", "source": "Play", "translations": {"es": "Jugar"}
    }}})
}

fn only_the_old_entry() -> Vec<Value> {
    vec![entry(
        "Play",
        "",
        "Play",
        &[("es", "Jugar"), ("fr", "Jouer")],
    )]
}

// After `state mv play menu`, the first way out binds the label state binds to the new entry, not `play`.
#[tokio::test]
async fn the_first_way_out_of_a_renamed_records_hold_names_the_label_state_binds() {
    let (state, old, _, record) = renamed_half_done();
    let env = Env::new();
    env.list(TABLE, only_the_old_entry());
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "100",
        &sections(menu_project()),
        &state,
    )
    .await;
    let held = resource(&planned, &record);
    assert_eq!(held.action, Action::None);
    let why = skipped_text(held);
    let advice = format!("rollout state bind localizationEntries.menu {old} --force");
    assert!(why.contains(&advice), "{why}");
    assert!(
        !why.contains(&format!(
            "rollout state bind localizationEntries.play {old}"
        )),
        "{why}"
    );

    // Followed, the old entry is not removed: the label is bound to it and the project says what it should be.
    let mut followed = state.clone();
    followed.bind("localizationEntries.menu", &old);
    followed.unbind(&record);
    let env = Env::new();
    env.list(TABLE, only_the_old_entry());
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "100",
        &sections(menu_project()),
        &followed,
    )
    .await;
    assert!(
        planned.resources.iter().all(|r| r.action != Action::Remove),
        "{:?}",
        summary(&planned)
    );
}

// With no label bound to the new entry, there is nothing to bind to the old one: the label is put back first.
#[tokio::test]
async fn the_first_way_out_of_a_record_with_no_label_says_to_put_the_label_back() {
    let (mut state, old, _, record) = renamed_half_done();
    state.unbind("localizationEntries.menu");
    let env = Env::new();
    env.list(TABLE, only_the_old_entry());
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "100",
        &sections(menu_project()),
        &state,
    )
    .await;
    let why = skipped_text(resource(&planned, &record));
    assert!(why.contains("put the label back"), "{why}");
    assert!(
        why.contains("write localizationEntries.play in rollout.yml"),
        "{why}"
    );

    // Followed (the label written back, bound to the old entry, the record forgotten), nothing is removed.
    let back = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let mut followed = state.clone();
    followed.bind("localizationEntries.play", &old);
    followed.unbind(&record);
    let env = Env::new();
    env.list(TABLE, only_the_old_entry());
    let planned = run_plan_with(&env, &[entries_kind()], "100", &sections(back), &followed).await;
    assert!(
        planned.resources.iter().all(|r| r.action != Action::Remove),
        "{:?}",
        summary(&planned)
    );
}

// The record of a label that is still the project's is told as it was: the label is the one to bind.
#[tokio::test]
async fn the_first_way_out_of_an_unrenamed_records_hold_names_its_own_label() {
    let old = format!("{TABLE}/Play//Play");
    let new = format!("{TABLE}/Menu.Play//Play");
    let record = format!("localizationEntries.play~old={new}");
    let mut state = State::new();
    state.bind("localizationEntries.play", &new);
    state.bind(&record, &old);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Menu.Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let env = Env::new();
    env.list(TABLE, only_the_old_entry());
    let planned = run_plan_with(&env, &[entries_kind()], "100", &sections(project), &state).await;
    let why = skipped_text(resource(&planned, &record));
    assert!(
        why.contains(&format!(
            "rollout state bind localizationEntries.play {old} --force"
        )),
        "{why}"
    );
}

// ================================================================================================
// 4. The `~` refusal says how to rename
// ================================================================================================

#[test]
fn a_label_that_holds_a_tilde_is_told_how_to_rename_it() {
    let error = Project::from_yaml_str(
        "environments:\n  production: { universe: 100 }\npasses:\n  vip~gold: { name: VIP, price: 100 }\n",
    )
    .err()
    .map(|e| e.to_string())
    .unwrap_or_default();
    assert!(error.contains("passes"), "{error}");
    assert!(
        error.contains("rollout state mv passes.vip~gold passes.vip-gold --env <name>"),
        "{error}"
    );
    assert!(error.contains("next plan"), "{error}");
}

#[tokio::test]
async fn a_plan_tells_a_label_that_holds_a_tilde_how_to_rename_it() {
    let env = Env::new();
    let outcome = plan(
        &env.client,
        &PlanInput {
            definitions: &[definition("pass")],
            sections: &sections(json!({"passes": {"vip~gold": {"name": "VIP", "price": 100}}})),
            state: &State::new(),
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await;
    let error = outcome.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(
        error.contains("rollout state mv passes.vip~gold passes.vip-gold --env <name>"),
        "{error}"
    );
}
