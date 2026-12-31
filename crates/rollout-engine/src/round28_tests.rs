//! Round 28: what the twenty-fourth reading found in round 27 (a record of a refused create removed while its
//! label's change is only held, a table shared through a fragment a variable chooses, and the advice of the
//! group hold).
//!
//! Every client is over a `RoutedTransport` and every store is a memory store: nothing here can open a
//! connection.

use std::collections::BTreeMap;
use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::Project;
use crate::apply::{ApplyInput, ApplyOptions, apply};
use crate::import::{AdditionalImport, ImportInput, ImportOptions, import_additional};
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
            .map(|r| format!("{} {}", r.method, r.url))
            .collect()
    }
}

fn body(request: &HttpRequest) -> Value {
    match request.body.as_ref() {
        Some(Body::Json(value)) => value.clone(),
        _ => Value::Null,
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

fn entry(key: &str, source: &str, translations: &[(&str, &str)]) -> Value {
    json!({
        "identifier": {"key": key, "context": "", "source": source, "entryFormat": "Legacy"},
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

async fn plan_with(
    env: &Env,
    definitions: &[Definition],
    universe: &str,
    project: &Map<String, Value>,
    state: &State,
    unknown_tables: &[String],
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
            unknown_tables,
        },
    )
    .await
    .unwrap_or_else(|error| panic!("plan failed: {error}"))
}

struct Applied {
    state: State,
}

async fn apply_with(
    env: &Env,
    definitions: &[Definition],
    universe: &str,
    project: &Map<String, Value>,
    state: State,
    unknown_tables: &[String],
) -> Applied {
    let store = MemoryStore::new();
    let mut state = state;
    apply(
        &env.client,
        &ApplyInput {
            definitions,
            sections: project,
            universe,
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables,
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "round28",
                written_at: "2026-12-03T22:00:00Z",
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
    .unwrap_or_else(|error| panic!("apply failed: {error}"));
    Applied { state }
}

async fn run_apply(env: &Env, project: Value, state: State) -> Applied {
    apply_with(
        env,
        &[entries_kind()],
        "100",
        &sections(project),
        state,
        &[],
    )
    .await
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    plan_with(
        env,
        &[entries_kind()],
        "100",
        &sections(project),
        state,
        &[],
    )
    .await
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
                "{} {:?} id={:?} skipped={:?}",
                r.address, r.action, r.id, r.skipped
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

fn deletes_of(env: &Env, key: &str) -> bool {
    env.writes().iter().any(|w| {
        body(w)["entries"][0]["identifier"]["key"] == json!(key)
            && body(w)["entries"][0]["delete"] == json!(true)
    })
}

// ================================================================================================
// 1. A `~refused` record is removed only when its label's entry holds what the project sets
// ================================================================================================

fn failing(key: &str) -> Value {
    json!({
        "failedEntriesAndTranslations": [{
            "error": {"errorCode": 0, "errorMessage": "LocalizationTargetNotSupported"},
            "identifier": {"key": key, "context": "", "source": "Play"},
            "translation": {"locale": "de", "translationText": "Spielen"}
        }],
        "modifiedEntriesAndTranslations": []
    })
}

fn play(key: &str, translations: Value) -> Value {
    json!({"localizationEntries": {"play": {
        "table": TABLE, "key": key, "source": "Play", "translations": translations
    }}})
}

fn original() -> Value {
    entry("Play", "Play", &[("es", "Jugar"), ("fr", "Jouer")])
}

/// Run 1: the key of `play` changes from `Play` to `Menu.Play`, the create's answer lists the refused `de`, and
/// the new entry is made with no translations. The old entry is kept and recorded as `play~refused=<new>`.
async fn run_one_of_a_refused_create() -> State {
    let mut state = State::new();
    state.bind("localizationEntries.play", &format!("{TABLE}/Play//Play"));
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![original()],
        vec![original(), entry("Menu.Play", "Play", &[])],
    );
    env.transport.route_json_times(
        Method::Patch,
        &format!("tables/{TABLE}"),
        200,
        failing("Menu.Play"),
        1,
    );
    env.accepts(TABLE);
    let first = run_apply(
        &env,
        play("Menu.Play", json!({"es": "Jugar", "de": "Spielen"})),
        state,
    )
    .await;
    assert_eq!(env.writes().len(), 1);
    assert_eq!(
        bound_with_prefix(&first.state, "localizationEntries.play~").len(),
        1
    );
    first.state
}

// The person puts the key back and drops `de`: the label's replacement back to `Play` is skipped (the old entry's
// ID is held by the record), and a skip is not "holds what the project sets".
#[tokio::test]
async fn a_refused_record_is_kept_while_its_labels_change_is_only_skipped() {
    let state = run_one_of_a_refused_create().await;
    let records = bound_with_prefix(&state, "localizationEntries.play~");
    let reverted = play("Play", json!({"es": "Jugar"}));
    let live = vec![original(), entry("Menu.Play", "Play", &[])];

    let env = Env::new();
    env.list(TABLE, live.clone());
    let planned = run_plan(&env, reverted.clone(), &state).await;
    assert_eq!(
        resource(&planned, &records[0].0).action,
        Action::None,
        "{:?}",
        summary(&planned)
    );
    // The label's own skip does not promise that the plan removes the record: the record is held.
    let label = skipped_text(resource(&planned, "localizationEntries.play"));
    assert!(!label.contains("this plan removes"), "{label}");
    assert!(label.contains(&records[0].0), "{label}");

    let env = Env::new();
    env.list(TABLE, live);
    env.accepts(TABLE);
    run_apply(&env, reverted, state).await;
    assert!(!deletes_of(&env, "Play"), "{:?}", env.lines());
}

// The revert with `de` still listed: the record's hold says to bind the label to the old entry again and to forget
// the record, and it does not advise waiting for its removal.
#[tokio::test]
async fn a_label_reverted_to_the_old_entry_is_told_to_take_it_back() {
    let state = run_one_of_a_refused_create().await;
    let records = bound_with_prefix(&state, "localizationEntries.play~");
    let reverted = play("Play", json!({"es": "Jugar", "de": "Spielen"}));
    let env = Env::new();
    env.list(TABLE, vec![original(), entry("Menu.Play", "Play", &[])]);
    let planned = run_plan(&env, reverted, &state).await;
    let held = resource(&planned, &records[0].0);
    assert_eq!(held.action, Action::None, "{:?}", summary(&planned));
    let why = skipped_text(held);
    let old = format!("{TABLE}/Play//Play");
    assert!(
        why.contains(&format!(
            "rollout state bind localizationEntries.play {old} --force"
        )),
        "{why}"
    );
    assert!(
        why.contains(&format!("rollout state unbind {}", records[0].0)),
        "{why}"
    );
    assert!(!why.contains("the next plan removes"), "{why}");
}

// The label's entry cannot be judged (its translations are in a shape the reader does not take): the record waits.
#[tokio::test]
async fn a_refused_record_is_kept_while_its_labels_entry_cannot_be_judged() {
    let state = run_one_of_a_refused_create().await;
    let records = bound_with_prefix(&state, "localizationEntries.play~");
    let mut odd = entry("Menu.Play", "Play", &[]);
    odd["translations"] = json!("unexpected");
    let env = Env::new();
    env.list(TABLE, vec![original(), odd]);
    let planned = run_plan(
        &env,
        play("Menu.Play", json!({"es": "Jugar", "de": "Spielen"})),
        &state,
    )
    .await;
    assert_eq!(
        resource(&planned, &records[0].0).action,
        Action::None,
        "{:?}",
        summary(&planned)
    );
}

// The key is changed twice and Roblox refuses `de` both times: the first record must not be removed because the
// second record (a skipped resource with the first new entry's ID) is taken for the new entry holding what the
// project sets.
#[tokio::test]
async fn two_refused_replacements_in_a_row_keep_the_original_entry() {
    let state = run_one_of_a_refused_create().await;
    let second = play("Menu.Go", json!({"es": "Jugar", "de": "Spielen"}));
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![original(), entry("Menu.Play", "Play", &[])],
        vec![
            original(),
            entry("Menu.Play", "Play", &[]),
            entry("Menu.Go", "Play", &[]),
        ],
    );
    env.transport.route_json_times(
        Method::Patch,
        &format!("tables/{TABLE}"),
        200,
        failing("Menu.Go"),
        1,
    );
    env.accepts(TABLE);
    let run2 = run_apply(&env, second.clone(), state).await;

    let live = vec![
        original(),
        entry("Menu.Play", "Play", &[]),
        entry("Menu.Go", "Play", &[]),
    ];
    let env = Env::new();
    env.list(TABLE, live.clone());
    let planned = run_plan(&env, second.clone(), &run2.state).await;
    for (address, _) in bound_with_prefix(&run2.state, "localizationEntries.play~") {
        assert_eq!(
            resource(&planned, &address).action,
            Action::None,
            "{:?}",
            summary(&planned)
        );
    }
    let env = Env::new();
    env.list(TABLE, live);
    env.transport.route_json_times(
        Method::Patch,
        &format!("tables/{TABLE}"),
        200,
        failing("Menu.Go"),
        1,
    );
    env.accepts(TABLE);
    run_apply(&env, second, run2.state).await;
    assert!(!deletes_of(&env, "Play"), "{:?}", env.lines());
}

// A later replacement of the label made another entry and removed the one the record waited for: the record is
// judged by the entry the label binds now, and goes once that entry holds what the project sets.
#[tokio::test]
async fn a_refused_record_waits_for_the_entry_its_label_binds_now() {
    let state = run_one_of_a_refused_create().await;
    let records = bound_with_prefix(&state, "localizationEntries.play~");
    let again = play("Menu.Start", json!({"es": "Jugar"}));
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![original(), entry("Menu.Play", "Play", &[])],
        vec![
            original(),
            entry("Menu.Play", "Play", &[]),
            entry("Menu.Start", "Play", &[("es", "Jugar")]),
        ],
    );
    env.accepts(TABLE);
    let run2 = run_apply(&env, again.clone(), state).await;
    assert!(
        run2.state
            .resources
            .keys()
            .any(|a| a.starts_with("localizationEntries.play~refused")),
        "{:?}",
        bound_with_prefix(&run2.state, "localizationEntries.")
    );

    // Menu.Play is gone (run 2 deleted it); Menu.Start holds what the project sets.
    let env = Env::new();
    env.list(
        TABLE,
        vec![original(), entry("Menu.Start", "Play", &[("es", "Jugar")])],
    );
    let planned = run_plan(&env, again.clone(), &run2.state).await;
    assert_eq!(
        resource(&planned, &records[0].0).action,
        Action::Remove,
        "{:?}",
        summary(&planned)
    );

    // Menu.Start lacks what the project sets: the record waits.
    let env = Env::new();
    env.list(TABLE, vec![original(), entry("Menu.Start", "Play", &[])]);
    let planned = run_plan(&env, again, &run2.state).await;
    let held = resource(&planned, &records[0].0);
    assert_eq!(held.action, Action::None, "{:?}", summary(&planned));
}

// ================================================================================================
// 2. A table shared through a fragment a variable chooses
// ================================================================================================

struct Files(BTreeMap<String, String>);

impl crate::project::ProjectFiles for Files {
    fn list(&self, folder: &str) -> Result<Vec<(String, crate::project::EntryKind)>, String> {
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut names = BTreeMap::new();
        for path in self.0.keys() {
            let Some(rest) = path.strip_prefix(&prefix) else {
                continue;
            };
            match rest.split_once('/') {
                Some((inside, _)) => {
                    names.insert(inside.to_owned(), crate::project::EntryKind::Folder);
                }
                None => {
                    names.insert(rest.to_owned(), crate::project::EntryKind::File);
                }
            }
        }
        Ok(names.into_iter().collect())
    }

    fn read(&self, path: &str) -> Result<String, String> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| "no such file".to_owned())
    }
}

const PROD_T: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const STAGE_T: &str = "bbbbbbbb-0000-4000-8000-000000000002";

fn shared_through_a_variable() -> (Vec<Definition>, crate::project::ResolvedProject) {
    let definitions = rollout_resources::builtin().unwrap_or_default();
    let files = Files(
        [(
            "l10n/main/play.localizationEntry.yml".to_owned(),
            format!("table: {PROD_T}\nkey: Play\nsource: Play\ntranslations: {{es: Jugar}}\n"),
        )]
        .into_iter()
        .collect(),
    );
    let yaml = "environments:\n  production: { universe: 100 }\n  staging: { universe: 200 }\nlocalizationEntries:\n  $include: \"l10n/${PACK:-main}/*.localizationEntry.yml\"\n";
    let project = Project::from_yaml_str(yaml).unwrap_or_else(|e| panic!("{e}"));
    let lookup = |_: &str| None::<String>;
    let resolved = project
        .resolve_includes(&definitions, &files, &lookup)
        .unwrap_or_else(|e| panic!("{e}"));
    (definitions, resolved)
}

fn live_entry(key: &str) -> Value {
    entry(key, key, &[("es", "Jugar"), ("fr", "Jouer")])
}

// Staging's import must not bind production's entry to the shared label while another environment's table cannot
// be told.
#[tokio::test]
async fn an_import_binds_no_entry_while_other_environments_tables_are_unknown() {
    let (definitions, resolved) = shared_through_a_variable();
    let staging = resolved
        .project
        .environment("staging")
        .cloned()
        .unwrap_or_else(|| panic!("no staging"));
    let others = crate::tables_of_other_environments_from(&definitions, &resolved, &staging);
    assert!(!others.unknown.is_empty());
    let kinds = [entries_kind()];
    let env = Env::new();
    env.list(PROD_T, vec![live_entry("Play")]);
    let imported = import_additional(
        &env.client,
        &ImportInput {
            definitions: &kinds,
            universe: "200",
            project_dir: project_dir(),
            other_tables: &others.tables,
            unknown_tables: &others.unknown,
            state: &State::new(),
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
        &AdditionalImport {
            environment: "staging",
            sections: &resolved.project.resolved_sections(&staging.name),
        },
    )
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    let bound: Vec<&str> = imported
        .bindings
        .iter()
        .map(|b| b.address.as_str())
        .collect();
    assert!(bound.is_empty(), "{bound:?}");
    let why = imported
        .skipped
        .iter()
        .map(|s| s.reason.clone())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(why.contains("environment variable"), "{why}");
}

// A replacement and a removal in a table another environment might name are held, and no deletion is sent; a
// create in this environment's own table goes on.
#[tokio::test]
async fn a_replacement_and_a_removal_are_held_while_other_environments_tables_are_unknown() {
    let (definitions, resolved) = shared_through_a_variable();
    let mut given = resolved.clone();
    for each in &mut given.project.environments {
        if each.name == "staging" {
            each.overrides = json!({"localizationEntries": {"play": {"table": STAGE_T}}})
                .as_object()
                .cloned();
        }
    }
    let staging = given
        .project
        .environment("staging")
        .cloned()
        .unwrap_or_else(|| panic!("no staging"));
    let _ = definitions;
    let unknown = vec!["localizationEntries.other".to_owned()];
    let kinds = [entries_kind()];
    let mut state = State::new();
    state.bind("localizationEntries.play", &format!("{PROD_T}/Play//Play"));
    state.bind("localizationEntries.gone", &format!("{PROD_T}/Gone//Gone"));
    let project = given.project.resolved_sections(&staging.name);

    let env = Env::new();
    env.list(PROD_T, vec![live_entry("Play"), live_entry("Gone")]);
    env.list(STAGE_T, vec![]);
    let planned = plan_with(&env, &kinds, "200", &project, &state, &unknown).await;
    for address in ["localizationEntries.play", "localizationEntries.gone"] {
        let held = resource(&planned, address);
        assert_eq!(held.action, Action::None, "{:?}", summary(&planned));
        assert!(
            skipped_text(held).contains("environment variable"),
            "{}",
            skipped_text(held)
        );
    }

    let env = Env::new();
    env.list(PROD_T, vec![live_entry("Play"), live_entry("Gone")]);
    env.list(STAGE_T, vec![]);
    env.accepts(STAGE_T);
    env.accepts(PROD_T);
    apply_with(&env, &kinds, "200", &project, state.clone(), &unknown).await;
    assert!(
        env.writes().iter().all(|w| !w.url.contains(PROD_T)),
        "{:?}",
        env.lines()
    );

    // With nothing unknown the same removal is planned, as it was.
    let env = Env::new();
    env.list(PROD_T, vec![live_entry("Play"), live_entry("Gone")]);
    env.list(STAGE_T, vec![]);
    let planned = plan_with(&env, &kinds, "200", &project, &state, &[]).await;
    assert_eq!(
        resource(&planned, "localizationEntries.gone").action,
        Action::Remove,
        "{:?}",
        summary(&planned)
    );

    // A create in this environment's own table goes on while others' are unknown.
    let env = Env::new();
    env.list(STAGE_T, vec![]);
    let planned = plan_with(&env, &kinds, "200", &project, &State::new(), &unknown).await;
    assert_eq!(
        resource(&planned, "localizationEntries.play").action,
        Action::Create,
        "{:?}",
        summary(&planned)
    );
}

// ================================================================================================
// 3. The group hold's advice
// ================================================================================================

const TWO_CONFIG: &str = "environments:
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
";

fn configuration(id: &str) -> Value {
    json!({
        "id": id,
        "name": id,
        "signalWeights": {"Occupancy": {"weight": 1.0, "signalType": "Occupancy"}},
        "customSignals": {},
        "createdTime": "2026-12-01T00:00:00Z",
        "updatedTime": "2026-12-01T00:00:00Z"
    })
}

async fn group_hold(project_has_label: bool, bound: bool, own_group: bool) -> String {
    let definitions = [definition("customSignal")];
    let project = Project::from_yaml_str(TWO_CONFIG).unwrap_or_else(|e| panic!("{e}"));
    let staging = project
        .environment("staging")
        .cloned()
        .unwrap_or_else(|| panic!("no staging"));
    let mut sections = project.resolved_sections(&staging.name);
    if !project_has_label {
        sections.remove("customSignals");
    } else if own_group {
        sections = project.resolved_sections(&staging.name);
        if let Some(Value::Object(items)) = sections.get_mut("customSignals")
            && let Some(Value::Object(item)) = items.get_mut("casual")
        {
            item.insert("scoringConfiguration".to_owned(), json!("cfg-stage-casual"));
        }
    }
    let mut state = State::new();
    if bound {
        state.bind("customSignals.casual", "cfg-prod-casual/skill");
    }
    let env = Env::new();
    env.lists_configurations("200", vec![configuration("cfg-stage-casual")]);
    let planned = plan_with(&env, &definitions, "200", &sections, &state, &[]).await;
    skipped_text(resource(&planned, "customSignals.casual"))
}

// A removal: the label is already out of the project, so an override cannot help. The binding is another
// environment's item: forget it.
#[tokio::test]
async fn the_hold_of_a_removal_names_state_unbind() {
    let why = group_hold(false, true, false).await;
    assert!(
        why.contains("rollout state unbind customSignals.casual"),
        "{why}"
    );
    assert!(!why.contains("give it as an override"), "{why}");
}

// An update (or a replacement) of an item bound to another environment's group: an override cannot help while the
// binding stays, so the hold says to forget the binding. (The plan reaches this only when the list shows the item,
// so the hold is tried on a resource as it is.)
#[test]
fn the_hold_of_a_bound_item_names_state_unbind() {
    let definition = definition("customSignal");
    let places = rollout_resources::group_places(&definition);
    let groups = vec![vec![(places[0].member.clone(), json!("cfg-stage-casual"))]];
    let mut held = ResourcePlan {
        address: "customSignals.casual".to_owned(),
        kind: "customSignal".to_owned(),
        id: Some("cfg-prod-casual/skill".to_owned()),
        action: Action::Update,
        changes: Vec::new(),
        skipped: Vec::new(),
        notes: Vec::new(),
        desired: vec![("scoringConfiguration".to_owned(), json!("cfg-stage-casual"))],
        live: Vec::new(),
        defaulted: Vec::new(),
        sent_with: Vec::new(),
        uploads: Vec::new(),
        unjudged: Vec::new(),
    };
    crate::groups::hold_for_unlisted_group(
        &definition,
        "customSignals",
        &mut held,
        &places,
        &groups,
    );
    assert_eq!(held.action, Action::None);
    let why = skipped_text(&held);
    assert!(
        why.contains("rollout state unbind customSignals.casual"),
        "{why}"
    );
    assert!(!why.contains("give it as an override"), "{why}");
}

// A create names the override, as before.
#[tokio::test]
async fn the_hold_of_a_create_still_names_the_override() {
    let why = group_hold(true, false, false).await;
    assert!(why.contains("give it as an override"), "{why}");
    assert!(!why.contains("rollout state unbind"), "{why}");
}
