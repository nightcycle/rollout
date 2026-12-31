//! Round 26: what the twenty-second reading found in rounds 24 and 25 (a replacement whose create listed a
//! failure keeps the old entry, no environment owns a table by file order, an additional import takes a label
//! exactly first and never guesses, two creates that differ only in case, a record of a replacement left half
//! done), and what the second live run of localization entries found (translations taken away go in a call of
//! their own).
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
const PROD_TABLE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const STAGE_TABLE: &str = "bbbbbbbb-0000-4000-8000-000000000002";
const PROD_TABLE_2: &str = "aaaaaaaa-0000-4000-8000-000000000003";
const STAGE_TABLE_2: &str = "bbbbbbbb-0000-4000-8000-000000000004";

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
                written_by: "round26",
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

async fn run_additional(
    env: &Env,
    definitions: &[Definition],
    universe: &str,
    environment: &str,
    sections: &Map<String, Value>,
    state: &State,
    other_tables: &[(String, String)],
) -> ImportResult {
    import_additional(
        &env.client,
        &ImportInput {
            definitions,
            universe,
            project_dir: project_dir(),
            other_tables,
            unknown_tables: &[],
            state,
            options: options(),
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
// 1. A replacement whose create listed a failure keeps the old entry
// ================================================================================================

fn replacement_whose_create_lists_a_failure() -> (Value, State, Vec<Value>, Vec<Value>) {
    let old = format!("{TABLE}/Play//Play");
    let mut state = State::new();
    state.bind("localizationEntries.play", &old);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Menu.Play", "source": "Play",
        "translations": {"es": "Jugar", "de": "Spielen"}
    }}});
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
    (project, state, before, after)
}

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

// The key of `play` changes, and Roblox answers the create 200 with the entry listed as failed (a translation whose
// locale is not one of the experience's languages), making the entry with no translations. The entry is bound, and
// the old one, with its Spanish and French translations, is not deleted.
#[tokio::test]
async fn a_replacement_whose_create_lists_a_failure_keeps_the_old_entry() {
    let (project, state, before, after) = replacement_whose_create_lists_a_failure();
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
    let applied = run_apply(&env, project, state).await;

    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{:?}", env.lines());
    assert_eq!(
        body(&writes[0])["entries"][0]["identifier"]["key"],
        json!("Menu.Play")
    );
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Failed);
    let error = play.error.clone().unwrap_or_default();
    assert!(error.contains("old entry"), "{error}");
    assert!(error.contains("kept"), "{error}");
    assert!(error.contains("LocalizationTargetNotSupported"), "{error}");
    assert_eq!(
        bound(&applied.state, "localizationEntries.play"),
        Some(format!("{TABLE}/Menu.Play//Play"))
    );
    // The old entry is recorded as one kept for a refusal, for the next plan to remove once the table lists the new one and it holds what the project sets.
    let records = bound_with_prefix(&applied.state, "localizationEntries.play~refused");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].1, format!("{TABLE}/Play//Play"));
}

// The same answer, and the list shows every value written (the failure the answer listed was a translation the
// project does not send here): the old entry is kept all the same, "whatever the list shows".
#[tokio::test]
async fn a_replacement_whose_create_lists_a_failure_keeps_the_old_entry_when_the_list_shows_everything()
 {
    let (project, state, before, _) = replacement_whose_create_lists_a_failure();
    let after = vec![
        entry("Play", "", "Play", &[("es", "Jugar"), ("fr", "Jouer")]),
        entry(
            "Menu.Play",
            "",
            "Play",
            &[("es", "Jugar"), ("de", "Spielen")],
        ),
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
    let applied = run_apply(&env, project, state).await;
    assert_eq!(env.writes().len(), 1, "{:?}", env.lines());
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Failed);
    assert!(
        play.error.clone().unwrap_or_default().contains("old entry"),
        "{:?}",
        play.error
    );
}

// ================================================================================================
// 2. No environment owns a table by file order
// ================================================================================================

fn staging_above_production() -> Project {
    Project::from_yaml_str(&format!(
        "environments:\n  staging: {{ universe: 200 }}\n  production: {{ universe: 100 }}\nlocalizationEntries:\n  play:\n    table: {PROD_TABLE}\n    key: Play\n    source: Play\n    translations: {{ es: Jugar }}\n"
    ))
    .unwrap()
}

// The guide's own layout lists staging above production, and the shared section names production's table. Both
// environments resolve that table, so it is held in both.
#[test]
fn a_table_two_environments_resolve_is_held_in_both_whatever_their_order() {
    let definitions = [entries_kind()];
    for project in [
        staging_above_production(),
        Project::from_yaml_str(&format!(
            "environments:\n  production: {{ universe: 100 }}\n  staging: {{ universe: 200 }}\nlocalizationEntries:\n  play:\n    table: {PROD_TABLE}\n    key: Play\n    source: Play\n"
        ))
        .unwrap(),
    ] {
        for name in ["staging", "production"] {
            let held = crate::tables_of_other_environments(
                &definitions,
                &project,
                project.environment(name).unwrap(),
            );
            assert_eq!(held.len(), 1, "{name}: {held:?}");
            assert_eq!(held[0].0, PROD_TABLE, "{name}");
            assert!(
                held[0].1.contains("staging") && held[0].1.contains("production"),
                "{name}: {held:?}"
            );
        }
    }
}

// Each environment has a table of its own: the other's is listed to be kept from it (an entry its state still binds
// in the other's table is never changed or deleted), and its own is never among them, so its own entries are not held.
#[tokio::test]
async fn an_environments_own_table_is_not_held() {
    let definitions = [entries_kind()];
    let project = Project::from_yaml_str(&format!(
        "environments:\n  staging:\n    universe: 200\n    overrides:\n      localizationEntries:\n        play: {{ table: {STAGE_TABLE} }}\n  production: {{ universe: 100 }}\nlocalizationEntries:\n  play:\n    table: {PROD_TABLE}\n    key: Play\n    source: Play\n"
    ))
    .unwrap();
    for (name, own, other) in [
        ("staging", STAGE_TABLE, PROD_TABLE),
        ("production", PROD_TABLE, STAGE_TABLE),
    ] {
        let environment = project.environment(name).unwrap();
        let held = crate::tables_of_other_environments(&definitions, &project, environment);
        let tables: Vec<&str> = held.iter().map(|(table, _)| table.as_str()).collect();
        assert_eq!(tables, [other], "{name}");
        let env = Env::new();
        env.list(own, vec![]);
        let planned = run_plan_with(
            &env,
            &definitions,
            "100",
            &project.resolved_sections(&environment.name),
            &State::new(),
            &held,
        )
        .await;
        assert_eq!(
            resource(&planned, "localizationEntries.play").action,
            Action::Create,
            "{name}: {:?}",
            summary(&planned)
        );
    }
}

// Staging, listed first, is held for the table production also resolves: its plan changes nothing, and so is
// production's; the import for staging lists none of the table and binds nothing.
#[tokio::test]
async fn with_staging_listed_first_both_environments_are_held_for_a_shared_table() {
    let definitions = [entries_kind()];
    let project = staging_above_production();
    let staging = project.environment("staging").unwrap().clone();
    let production = project.environment("production").unwrap().clone();
    let staging_other = crate::tables_of_other_environments(&definitions, &project, &staging);
    let production_other = crate::tables_of_other_environments(&definitions, &project, &production);

    // Production's plan: its entry is held, with advice to give production a table of its own.
    let mut prod_state = State::new();
    prod_state.bind(
        "localizationEntries.play",
        &format!("{PROD_TABLE}/Play//Play"),
    );
    let env = Env::new();
    env.list(
        PROD_TABLE,
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
    );
    let prod_plan = run_plan_with(
        &env,
        &definitions,
        "100",
        &sections(json!({"localizationEntries": {"play": {
            "table": PROD_TABLE, "key": "Play", "source": "Play", "translations": {"es": "Jugar ya"}
        }}})),
        &prod_state,
        &production_other,
    )
    .await;
    let held = resource(&prod_plan, "localizationEntries.play");
    assert_eq!(held.action, Action::None);
    let why = skipped_text(held);
    assert!(
        why.contains("staging") && why.contains("production"),
        "{why}"
    );
    assert!(why.contains("table of its own"), "{why}");

    // Staging's import lists nothing of the table and binds none of its entries.
    let staging_sections = project.resolved_sections(&staging.name);
    let env = Env::new();
    env.list(
        PROD_TABLE,
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
    );
    let imported = run_additional(
        &env,
        &definitions,
        "200",
        "staging",
        &staging_sections,
        &State::new(),
        &staging_other,
    )
    .await;
    assert!(bindings(&imported).is_empty(), "{:?}", bindings(&imported));
    assert!(
        env.lines().iter().all(|line| !line.contains(PROD_TABLE)),
        "{:?}",
        env.lines()
    );

    // Staging's plan holds its entry too.
    let env = Env::new();
    env.list(
        PROD_TABLE,
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
    );
    let mut staging_state = State::new();
    staging_state.bind(
        "localizationEntries.play",
        &format!("{PROD_TABLE}/Play//Play"),
    );
    let staging_plan = run_plan_with(
        &env,
        &definitions,
        "200",
        &staging_sections,
        &staging_state,
        &staging_other,
    )
    .await;
    assert_eq!(
        resource(&staging_plan, "localizationEntries.play").action,
        Action::None
    );
}

// ================================================================================================
// 3. An additional import matches a label exactly first, and never guesses
// ================================================================================================

// Production has a menu table and a shop table, each with an entry keyed `Play`, and a `Title` in the menu table.
// The person gives staging a table of its own for each label as an override, then imports staging: every entry is
// the one whose label makes its ID exactly, in project order or not.
#[tokio::test]
async fn an_additional_import_takes_the_label_that_makes_the_id_exactly_before_a_substitution() {
    let definitions = [entries_kind()];
    let project = Project::from_yaml_str(&format!(
        "environments:
  production: {{ universe: 100 }}
  staging:
    universe: 200
    overrides:
      localizationEntries:
        aMenuTitle: {{ table: {STAGE_TABLE} }}
        bShopPlay: {{ table: {STAGE_TABLE_2} }}
        cMenuPlay: {{ table: {STAGE_TABLE} }}
localizationEntries:
  aMenuTitle: {{ table: {PROD_TABLE}, key: Title, source: Title, translations: {{ es: Titulo }} }}
  bShopPlay: {{ table: {PROD_TABLE_2}, key: Play, source: Play, translations: {{ es: Comprar }} }}
  cMenuPlay: {{ table: {PROD_TABLE}, key: Play, source: Play, translations: {{ es: Jugar }} }}
"
    ))
    .unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let staging_sections = project.resolved_sections(&staging.name);
    let other = crate::tables_of_other_environments(&definitions, &project, &staging);
    let env = Env::new();
    env.list(
        STAGE_TABLE,
        vec![
            entry("Title", "", "Title", &[("es", "Titulo")]),
            entry("Play", "", "Play", &[("es", "Jugar")]),
        ],
    );
    env.list(
        STAGE_TABLE_2,
        vec![entry("Play", "", "Play", &[("es", "Comprar")])],
    );
    let imported = run_additional(
        &env,
        &definitions,
        "200",
        "staging",
        &staging_sections,
        &State::new(),
        &other,
    )
    .await;
    let found = bindings(&imported);
    assert!(
        found.contains(&(
            "localizationEntries.cMenuPlay".to_owned(),
            format!("{STAGE_TABLE}/Play//Play")
        )),
        "{found:?}"
    );
    assert!(
        found.contains(&(
            "localizationEntries.bShopPlay".to_owned(),
            format!("{STAGE_TABLE_2}/Play//Play")
        )),
        "{found:?}"
    );
    assert!(
        found.contains(&(
            "localizationEntries.aMenuTitle".to_owned(),
            format!("{STAGE_TABLE}/Title//Title")
        )),
        "{found:?}"
    );
    let update = import_overrides(&definitions, &project, &staging, &imported);
    assert_eq!(
        update.overrides["localizationEntries"]["bShopPlay"]["table"],
        json!(STAGE_TABLE_2)
    );
    assert_eq!(
        update.overrides["localizationEntries"]["cMenuPlay"]["table"],
        json!(STAGE_TABLE)
    );
}

// Staging's own table is not one the shared labels name (the first import into a second environment, before the
// person has written any override): an entry in it may take the one label that could be it, by substitution.
#[tokio::test]
async fn an_additional_import_still_substitutes_for_the_one_label_whose_table_it_does_not_list() {
    let definitions = [entries_kind()];
    let project = Project::from_yaml_str(&format!(
        "environments:
  production: {{ universe: 100 }}
  staging:
    universe: 200
    overrides:
      localizationEntries:
        seed: {{ table: {STAGE_TABLE} }}
localizationEntries:
  seed: {{ table: {PROD_TABLE}, key: Seed, source: Seed }}
  play: {{ table: {PROD_TABLE}, key: Play, source: Play, translations: {{ es: Jugar }} }}
"
    ))
    .unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let staging_sections = project.resolved_sections(&staging.name);
    let other = crate::tables_of_other_environments(&definitions, &project, &staging);
    let env = Env::new();
    env.list(
        STAGE_TABLE,
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
    );
    let imported = run_additional(
        &env,
        &definitions,
        "200",
        "staging",
        &staging_sections,
        &State::new(),
        &other,
    )
    .await;
    assert_eq!(
        bindings(&imported),
        [(
            "localizationEntries.play".to_owned(),
            format!("{STAGE_TABLE}/Play//Play")
        )]
    );
}

// Two labels that differ only in their table, neither table one staging lists: either could take the entry, so
// neither does. The entry gets a label of its own, and a note says why.
#[tokio::test]
async fn an_additional_import_gives_a_new_label_when_two_labels_could_take_the_entry() {
    let definitions = [entries_kind()];
    let project = Project::from_yaml_str(&format!(
        "environments:
  production: {{ universe: 100 }}
  staging:
    universe: 200
    overrides:
      localizationEntries:
        seed: {{ table: {STAGE_TABLE} }}
localizationEntries:
  seed: {{ table: {PROD_TABLE_2}, key: Seed, source: Seed }}
  menuPlay: {{ table: {PROD_TABLE}, key: Play, source: Play, translations: {{ es: Jugar }} }}
  shopPlay: {{ table: {PROD_TABLE_2}, key: Play, source: Play, translations: {{ es: Comprar }} }}
"
    ))
    .unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let staging_sections = project.resolved_sections(&staging.name);
    let other = crate::tables_of_other_environments(&definitions, &project, &staging);
    let env = Env::new();
    env.list(
        STAGE_TABLE,
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
    );
    env.list(STAGE_TABLE_2, vec![]);
    let imported = run_additional(
        &env,
        &definitions,
        "200",
        "staging",
        &staging_sections,
        &State::new(),
        &other,
    )
    .await;
    let found = bindings(&imported);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].1, format!("{STAGE_TABLE}/Play//Play"));
    assert!(
        found[0].0 != "localizationEntries.menuPlay"
            && found[0].0 != "localizationEntries.shopPlay",
        "{found:?}"
    );
    let said = imported
        .skipped
        .iter()
        .map(|s| s.reason.clone())
        .chain(imported.notes.iter().map(|n| n.text.clone()))
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        said.contains("menuPlay") && said.contains("shopPlay"),
        "{said}"
    );
    assert!(said.contains("more than one label"), "{said}");
}

// Two scoring configurations each with a signal `skill`. Staging's experience lists its ranked configuration
// first. Neither shared label can be told from the other by the signal's own place, so neither takes it.
#[tokio::test]
async fn a_staging_import_does_not_cross_signals_of_one_name_in_two_configurations() {
    let definitions = [definition("customSignal")];
    let project = Project::from_yaml_str(&two_config_signal_project("")).unwrap();
    let staging = project.environment("staging").unwrap().clone();
    let staging_sections = project.resolved_sections(&staging.name);
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "scoring-configurations/200",
        200,
        json!({"scoringConfigurations": [
            configuration("cfg-stage-ranked", json!({"skill": signal("skill", "Ranked skill")})),
            configuration("cfg-stage-casual", json!({"skill": signal("skill", "Casual skill")})),
        ]}),
    );
    let imported = run_additional(
        &env,
        &definitions,
        "200",
        "staging",
        &staging_sections,
        &State::new(),
        &[],
    )
    .await;
    let found = bindings(&imported);
    assert_eq!(found.len(), 2, "{found:?}");
    for (address, _) in &found {
        assert!(
            address != "customSignals.casual" && address != "customSignals.ranked",
            "{found:?}"
        );
    }
    let said = imported
        .skipped
        .iter()
        .map(|s| s.reason.clone())
        .chain(imported.notes.iter().map(|n| n.text.clone()))
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(said.contains("more than one label"), "{said}");
}

// A re-import of the first environment is an additional import too, whenever the project has a second one.
// Production's project has a label still to be made, `speed` in the casual configuration, which production lists;
// production's ranked configuration has a `speed` made by hand. The signal found is not `speed`: it gets a label.
#[tokio::test]
async fn a_reimport_of_the_first_environment_does_not_move_a_label_to_another_configuration() {
    let definitions = [definition("customSignal")];
    let project = Project::from_yaml_str(
        "environments:
  production: { universe: 100 }
  staging: { universe: 200 }
customSignals:
  speed:
    name: speed
    scoringConfiguration: cfg-casual
    type: PlayerNumerical
    description: Speed
    playerNumerical:
      playerAttribute: attr-p
      aggregation: Average
      comparison: AbsoluteDifferentToConstant
      maxRelevantDifference: 5
      constant: 1500
",
    )
    .unwrap();
    let production = project.environment("production").unwrap().clone();
    let production_sections = project.resolved_sections(&production.name);
    let env = Env::new();
    env.transport.route_json(
        Method::Get,
        "scoring-configurations/100",
        200,
        json!({"scoringConfigurations": [
            configuration("cfg-casual", json!({})),
            configuration("cfg-ranked", json!({"speed": signal("speed", "Speed")})),
        ]}),
    );
    let imported = run_additional(
        &env,
        &definitions,
        "100",
        "production",
        &production_sections,
        &State::new(),
        &[],
    )
    .await;
    let found = bindings(&imported);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].1, "cfg-ranked/speed");
    assert_ne!(found[0].0, "customSignals.speed", "{found:?}");
}

// ================================================================================================
// 4. Two creates in one plan that differ only in case
// ================================================================================================

#[tokio::test]
async fn two_new_entries_that_differ_only_in_case_are_both_held() {
    let project = json!({"localizationEntries": {
        "play": {"table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}},
        "playLower": {"table": TABLE, "key": "play", "source": "Play", "translations": {"es": "Juega ya"}}
    }});
    let env = Env::new();
    env.list(TABLE, vec![]);
    let planned = run_plan_with(
        &env,
        &[entries_kind()],
        "100",
        &sections(project.clone()),
        &State::new(),
        &[],
    )
    .await;
    for (address, other) in [
        ("localizationEntries.play", "localizationEntries.playLower"),
        ("localizationEntries.playLower", "localizationEntries.play"),
    ] {
        let held = resource(&planned, address);
        assert_eq!(held.action, Action::None, "{address}");
        let why = skipped_text(held);
        assert!(why.contains(other), "{address}: {why}");
        assert!(why.contains("only in case"), "{address}: {why}");
    }

    let env = Env::new();
    env.list(TABLE, vec![]);
    env.accepts(TABLE);
    let applied = run_apply(&env, project, State::new()).await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());
    for address in ["localizationEntries.play", "localizationEntries.playLower"] {
        assert_ne!(result(&applied, address).outcome, Outcome::Created);
    }
}

// Entries whose IDs differ by more than case are both created, as before.
#[tokio::test]
async fn two_new_entries_that_differ_by_more_than_case_are_both_created() {
    let project = json!({"localizationEntries": {
        "play": {"table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}},
        "stop": {"table": TABLE, "key": "Stop", "source": "Stop", "translations": {"es": "Parar"}}
    }});
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![],
        vec![
            entry("Play", "", "Play", &[("es", "Jugar")]),
            entry("Stop", "", "Stop", &[("es", "Parar")]),
        ],
    );
    env.accepts(TABLE);
    run_apply(&env, project, State::new()).await;
    assert_eq!(env.writes().len(), 2, "{:?}", env.lines());
}

fn two_config_signal_project(extra: &str) -> String {
    format!(
        "environments:
  production: {{ universe: 100 }}
  staging: {{ universe: 200 }}
{extra}customSignals:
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
"
    )
}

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

// ================================================================================================
// 5. A record of a replacement left half done is never removed before the new entry is listed
// ================================================================================================

#[test]
fn a_label_that_holds_a_tilde_is_refused_with_its_location() {
    let error = Project::from_yaml_str(&format!(
        "environments:\n  production: {{ universe: 100 }}\nlocalizationEntries:\n  play~old:\n    table: {TABLE}\n    key: Legacy\n"
    ))
    .err()
    .map(|e| e.to_string())
    .unwrap_or_default();
    assert!(error.contains("localizationEntries"), "{error}");
    assert!(error.contains("play~old"), "{error}");
    assert!(error.contains('~'), "{error}");
    // An override's label is a label too.
    let error = Project::from_yaml_str(&format!(
        "environments:\n  production:\n    universe: 100\n    overrides:\n      localizationEntries:\n        play~old: {{ table: {TABLE} }}\n"
    ))
    .err()
    .map(|e| e.to_string())
    .unwrap_or_default();
    assert!(error.contains("play~old"), "{error}");
}

#[tokio::test]
async fn a_plan_refuses_a_label_that_holds_a_tilde() {
    let env = Env::new();
    env.list(TABLE, vec![]);
    let outcome = plan(
        &env.client,
        &PlanInput {
            definitions: &[entries_kind()],
            sections: &sections(json!({"localizationEntries": {
                "play~old": {"table": TABLE, "key": "Legacy", "source": "Legacy"}
            }})),
            state: &State::new(),
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await;
    let error = outcome.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("play~old") && error.contains('~'), "{error}");
}

/// A replacement of `play` that is left half done: the table never lists the new entry within the apply.
async fn half_done_replacement() -> (State, String, String) {
    let old = format!("{TABLE}/Play//Play");
    let new = format!("{TABLE}/Menu.Play//Play");
    let mut state = State::new();
    state.bind("localizationEntries.play", &old);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Menu.Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry(
            "Play",
            "",
            "Play",
            &[("es", "Jugar"), ("fr", "Jouer")],
        )],
    );
    env.accepts(TABLE);
    let applied = run_apply(&env, project, state).await;
    assert_eq!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Failed
    );
    assert_eq!(
        bound(&applied.state, "localizationEntries.play"),
        Some(new.clone())
    );
    (applied.state, old, new)
}

fn renamed(state: &State, from: &str, to: &str) -> State {
    let mut state = state.clone();
    if let Some(bound) = state.resource(from).map(|r| r.id.clone()) {
        state.unbind(from);
        state.bind(to, &bound);
    }
    state
}

fn menu_project() -> Map<String, Value> {
    sections(json!({"localizationEntries": {"menu": {
        "table": TABLE, "key": "Menu.Play", "source": "Play", "translations": {"es": "Jugar"}
    }}}))
}

// `rollout state mv` of the label, and the same rename in rollout.yml: the record of the old entry no longer has a label
// to look at, and the table does not list the new entry. The old entry stays until it does.
#[tokio::test]
async fn the_record_of_a_renamed_label_waits_for_the_new_entry() {
    let (state, old, new) = half_done_replacement().await;
    let state = renamed(
        &state,
        "localizationEntries.play",
        "localizationEntries.menu",
    );
    let records = bound_with_prefix(&state, "localizationEntries.play~old");
    assert_eq!(records.len(), 1, "{records:?}");

    let live = vec![entry(
        "Play",
        "",
        "Play",
        &[("es", "Jugar"), ("fr", "Jouer")],
    )];
    let env = Env::new();
    env.list(TABLE, live);
    let planned = run_plan_with(&env, &[entries_kind()], "100", &menu_project(), &state, &[]).await;
    let record = resource(&planned, &records[0].0);
    assert_eq!(record.action, Action::None, "{:?}", summary(&planned));
    let why = skipped_text(record);
    assert!(why.contains(&old) && why.contains(&new), "{why}");
    // What to do to have it gone sooner.
    assert!(why.contains("rollout state unbind"), "{why}");
    assert!(why.contains("rollout state bind"), "{why}");

    // Once the table lists the new entry, the record is removed.
    let live = vec![
        entry("Play", "", "Play", &[("es", "Jugar"), ("fr", "Jouer")]),
        entry("Menu.Play", "", "Play", &[("es", "Jugar")]),
    ];
    let env = Env::new();
    env.list(TABLE, live);
    let planned = run_plan_with(&env, &[entries_kind()], "100", &menu_project(), &state, &[]).await;
    assert_eq!(
        resource(&planned, &records[0].0).action,
        Action::Remove,
        "{:?}",
        summary(&planned)
    );
}

// The label is taken out of the project and unbound: the record still waits for the entry the replacement made.
#[tokio::test]
async fn the_record_of_an_unbound_label_waits_for_the_new_entry() {
    let (mut state, _, _) = half_done_replacement().await;
    state.unbind("localizationEntries.play");
    let records = bound_with_prefix(&state, "localizationEntries.play~old");
    assert_eq!(records.len(), 1, "{records:?}");
    let live = vec![entry(
        "Play",
        "",
        "Play",
        &[("es", "Jugar"), ("fr", "Jouer")],
    )];
    let env = Env::new();
    env.list(TABLE, live);
    let empty = sections(json!({"localizationEntries": {"seed": {"table": TABLE}}}));
    let planned = run_plan_with(&env, &[entries_kind()], "100", &empty, &state, &[]).await;
    assert_eq!(
        resource(&planned, &records[0].0).action,
        Action::None,
        "{:?}",
        summary(&planned)
    );
}

// A record from before the new entry was recorded with it (`play~old`), whose label is renamed: nothing says
// which entry replaced it, so it is held, and the message says what to do.
#[tokio::test]
async fn an_older_record_whose_label_is_gone_is_held_with_what_to_do() {
    let old = format!("{TABLE}/Play//Play");
    let new = format!("{TABLE}/Menu.Play//Play");
    let mut state = State::new();
    state.bind("localizationEntries.menu", &new);
    state.bind("localizationEntries.play~old", &old);
    let live = vec![entry(
        "Play",
        "",
        "Play",
        &[("es", "Jugar"), ("fr", "Jouer")],
    )];
    let env = Env::new();
    env.list(TABLE, live);
    let planned = run_plan_with(&env, &[entries_kind()], "100", &menu_project(), &state, &[]).await;
    let record = resource(&planned, "localizationEntries.play~old");
    assert_eq!(record.action, Action::None, "{:?}", summary(&planned));
    let why = skipped_text(record);
    assert!(why.contains("rollout state unbind"), "{why}");
    assert!(why.contains("rollout state bind"), "{why}");
}

// A record whose label is there is judged as it was: removed once the table lists the label's new entry.
#[tokio::test]
async fn a_record_is_removed_once_the_table_lists_the_new_entry() {
    let (state, _, _) = half_done_replacement().await;
    let records = bound_with_prefix(&state, "localizationEntries.play~old");
    let project = sections(json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Menu.Play", "source": "Play", "translations": {"es": "Jugar"}
    }}}));
    let live = vec![
        entry("Play", "", "Play", &[("es", "Jugar")]),
        entry("Menu.Play", "", "Play", &[("es", "Jugar")]),
    ];
    let env = Env::new();
    env.list(TABLE, live);
    let planned = run_plan_with(&env, &[entries_kind()], "100", &project, &state, &[]).await;
    assert_eq!(
        resource(&planned, &records[0].0).action,
        Action::Remove,
        "{:?}",
        summary(&planned)
    );
}

// ================================================================================================
// 6. A translation taken away goes in a call of its own, after the call that carries the other changes
// ================================================================================================

fn hello_state() -> State {
    let mut state = State::new();
    state.bind(
        "localizationEntries.hello",
        &format!("{TABLE}/Hello/Greeting/Hello"),
    );
    state
}

fn hello_project(example: &str, translations: Value) -> Value {
    json!({"localizationEntries": {"hello": {
        "table": TABLE, "key": "Hello", "context": "Greeting", "source": "Hello",
        "example": example, "translations": translations
    }}})
}

fn greeting_identifier() -> Value {
    json!({"key": "Hello", "context": "Greeting", "source": "Hello", "entryFormat": "Legacy"})
}

// The second live run: `es: null` and an example in one update did not write the example. The example goes first,
// alone; the deletion, with the text Roblox has, goes in a call of its own after it.
#[tokio::test]
async fn an_update_that_takes_a_translation_away_sends_the_deletion_in_a_call_of_its_own() {
    let env = Env::new();
    let mut after = entry("Hello", "Greeting", "Hello", &[]);
    after["metadata"]["example"] = json!("A greeting");
    env.list_then(
        TABLE,
        1,
        vec![entry("Hello", "Greeting", "Hello", &[("es", "Hola")])],
        vec![after],
    );
    env.accepts(TABLE);
    let applied = run_apply(
        &env,
        hello_project("A greeting", json!({"es": null})),
        hello_state(),
    )
    .await;
    let writes = env.writes();
    assert_eq!(writes.len(), 2, "{:?}", env.lines());
    assert_eq!(
        body(&writes[0]),
        json!({"entries": [{
            "identifier": greeting_identifier(),
            "metadata": {"example": "A greeting"}
        }]})
    );
    assert_eq!(
        body(&writes[1]),
        json!({"entries": [{
            "identifier": greeting_identifier(),
            "translations": [{"locale": "es", "translationText": "Hola", "delete": true}]
        }]})
    );
    let hello = result(&applied, "localizationEntries.hello");
    assert_eq!(hello.outcome, Outcome::Updated, "{hello:?}");
    assert!(hello.unconfirmed.is_empty(), "{:?}", hello.unconfirmed);
}

// A translation set and one taken away: the set one goes with the other changes, the deletion after.
#[tokio::test]
async fn an_update_that_sets_and_takes_away_translations_sends_the_deletion_last() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry(
            "Hello",
            "Greeting",
            "Hello",
            &[("es", "Hola"), ("fr", "Salut")],
        )],
        vec![entry(
            "Hello",
            "Greeting",
            "Hello",
            &[("fr", "Salut"), ("de", "Hallo")],
        )],
    );
    env.accepts(TABLE);
    let applied = run_apply(
        &env,
        hello_project("", json!({"es": null, "de": "Hallo"})),
        hello_state(),
    )
    .await;
    let writes = env.writes();
    assert_eq!(writes.len(), 2, "{:?}", env.lines());
    assert_eq!(
        body(&writes[0]),
        json!({"entries": [{
            "identifier": greeting_identifier(),
            "translations": [{"locale": "de", "translationText": "Hallo"}]
        }]})
    );
    assert_eq!(
        body(&writes[1]),
        json!({"entries": [{
            "identifier": greeting_identifier(),
            "translations": [{"locale": "es", "translationText": "Hola", "delete": true}]
        }]})
    );
    let hello = result(&applied, "localizationEntries.hello");
    assert_eq!(hello.outcome, Outcome::Updated, "{hello:?}");
    assert!(hello.unconfirmed.is_empty(), "{:?}", hello.unconfirmed);
}

// Only translations are taken away: one call, as before, with the deletions in it.
#[tokio::test]
async fn an_update_that_only_takes_translations_away_is_one_call() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry(
            "Hello",
            "Greeting",
            "Hello",
            &[("es", "Hola"), ("fr", "Salut")],
        )],
        vec![entry("Hello", "Greeting", "Hello", &[])],
    );
    env.accepts(TABLE);
    run_apply(
        &env,
        hello_project("", json!({"es": null, "fr": null})),
        hello_state(),
    )
    .await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{:?}", env.lines());
    assert_eq!(
        body(&writes[0]),
        json!({"entries": [{
            "identifier": greeting_identifier(),
            "translations": [
                {"locale": "es", "translationText": "Hola", "delete": true},
                {"locale": "fr", "translationText": "Salut", "delete": true}
            ]
        }]})
    );
}

// The call that carries the other changes is refused: the deletion is not sent.
#[tokio::test]
async fn the_deletion_is_not_sent_when_the_call_before_it_failed() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry("Hello", "Greeting", "Hello", &[("es", "Hola")])],
    );
    env.transport.route_json_times(
        Method::Patch,
        &format!("tables/{TABLE}"),
        500,
        json!({"message": "An unknown error occurred"}),
        1,
    );
    env.accepts(TABLE);
    let applied = run_apply(
        &env,
        hello_project("A greeting", json!({"es": null})),
        hello_state(),
    )
    .await;
    assert_eq!(env.writes().len(), 1, "{:?}", env.lines());
    assert_eq!(
        result(&applied, "localizationEntries.hello").outcome,
        Outcome::Failed
    );
}
