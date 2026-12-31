//! A `json` property's value written in a `$json` file is the same value as one written inline, to
//! everything after the project is loaded: the plan and the calls apply makes are the same, for every
//! built-in kind that has a `json` property.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection.

use std::collections::BTreeMap;
use std::path::PathBuf;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{HttpRequest, Method};
use rollout_resources::{Definition, PropertyDef, PropertyKind};
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use super::{EntryKind, Project, ProjectFiles, ResolvedProject, set_path};
use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, apply};
use crate::plan::{Plan, PlanInput, plan};
use crate::testing::{RoutedClient, routed_client};

/// Files in memory.
struct Files(BTreeMap<String, String>);

impl ProjectFiles for Files {
    fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String> {
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut names: BTreeMap<String, EntryKind> = BTreeMap::new();
        for path in self.0.keys() {
            let Some(rest) = path.strip_prefix(&prefix) else {
                continue;
            };
            match rest.split_once('/') {
                Some((inside, _)) => {
                    names.insert(inside.to_owned(), EntryKind::Folder);
                }
                None => {
                    names.insert(rest.to_owned(), EntryKind::File);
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

const ENVIRONMENTS: &str = "environments:\n  production:\n    universe: 100\n";

fn load(sections: &Value, files: &Files) -> ResolvedProject {
    let text = format!(
        "{ENVIRONMENTS}{}",
        serde_yaml_ng::to_string(sections).unwrap()
    );
    let project = Project::from_yaml_str(&text).unwrap();
    let lookup = |_: &str| None::<String>;
    project
        .resolve_includes(&rollout_resources::builtin().unwrap(), files, &lookup)
        .unwrap()
}

fn sections_of(found: &ResolvedProject) -> Map<String, Value> {
    let production = found.project.environment("production").unwrap();
    found.project.resolved_sections(&production.name)
}

/// A directory for the project: nothing here reads from it.
fn dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-json-file-tests")
        .join(format!("plan-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Run {
    client: RoutedClient,
    transport: RoutedTransport,
}

impl Run {
    fn new() -> Self {
        let (client, transport) = routed_client();
        Self { client, transport }
    }

    fn route(&self, method: Method, fragment: &str, body: Value) {
        self.transport.route_json(method, fragment, 200, body);
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }
}

async fn plan_of(run: &Run, definition: &Definition, sections: &Map<String, Value>) -> Plan {
    plan(
        &run.client,
        &PlanInput {
            definitions: std::slice::from_ref(definition),
            sections,
            state: &State::new(),
            universe: "100",
            project_dir: &dir("p"),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

async fn apply_of(
    run: &Run,
    definition: &Definition,
    sections: &Map<String, Value>,
    state: State,
) -> ApplyReport {
    let input = ApplyInput {
        definitions: std::slice::from_ref(definition),
        sections,
        universe: "100",
        project_dir: &dir("a"),
        other_tables: &[],
        unknown_tables: &[],
        options: ApplyOptions {
            allow_purchases: false,
            allow_spending: false,
            publish: false,
            written_by: "test",
            written_at: "2026-12-01T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let mut state = state;
    let mut version = None;
    apply(
        &run.client,
        &input,
        &mut state,
        &mut version,
        &MemoryStore::new(),
    )
    .await
    .unwrap()
}

/// Both projects, loaded: the one with the values inline, and the one with each in a file, and what
/// each makes of the sections.
fn both(
    inline: &Value,
    from_files: &Value,
    files: &[(&str, Value)],
) -> (Map<String, Value>, Map<String, Value>) {
    let files = Files(
        files
            .iter()
            .map(|(path, value)| {
                (
                    (*path).to_owned(),
                    serde_json::to_string_pretty(value).unwrap(),
                )
            })
            .collect(),
    );
    let inline = sections_of(&load(inline, &Files(BTreeMap::new())));
    let from_files = sections_of(&load(from_files, &files));
    assert_eq!(inline, from_files);
    (inline, from_files)
}

// ------------------------------------------------------------------------------------- config

const PUBLISHED: &str = "universes/100/repositories/Main";
const OVERWRITE: &str = "universes/100/repositories/Main/draft:overwrite";
const PUBLISH: &str = "universes/100/repositories/Main/publish";

fn config_routes(run: &Run) {
    run.route(
        Method::Get,
        PUBLISHED,
        json!({
            "entries": {"a": {"value": 1}},
            "conditionalRules": {"rules": [], "rulesOrder": []},
            "metadata": {"configVersion": 3},
        }),
    );
    run.route(Method::Put, OVERWRITE, json!({"draftHash": "h"}));
    run.route(Method::Post, PUBLISH, json!({"configVersion": 4}));
}

fn config() -> Definition {
    rollout_resources::builtin_definition("config")
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn a_config_with_its_entries_and_rules_in_files_is_planned_and_applied_as_one_with_them_inline()
 {
    let entries = json!({"a": {"value": 2}, "b": {"value": "text", "description": "d"}});
    let rules = json!([]);
    let order = json!([]);
    let (inline, from_files) = both(
        &json!({"configs": {"Main": {
            "entries": entries,
            "conditionalRules": {"rules": rules, "rulesOrder": order},
        }}}),
        &json!({"configs": {"Main": {
            "entries": {"$json": "configs/main-entries.json"},
            "conditionalRules": {
                "rules": {"$json": "configs/main-rules.json"},
                "rulesOrder": {"$json": "configs/main-order.json"},
            },
        }}}),
        &[
            ("configs/main-entries.json", entries.clone()),
            ("configs/main-rules.json", rules.clone()),
            ("configs/main-order.json", order.clone()),
        ],
    );

    let (first, second) = (Run::new(), Run::new());
    config_routes(&first);
    config_routes(&second);
    let planned_inline = plan_of(&first, &config(), &inline).await;
    let planned_files = plan_of(&second, &config(), &from_files).await;
    assert_eq!(planned_inline, planned_files);
    assert!(planned_inline.has_changes(), "{planned_inline:?}");
    assert_eq!(first.requests(), second.requests());

    let (first, second) = (Run::new(), Run::new());
    config_routes(&first);
    config_routes(&second);
    let mut state = State::new();
    state.bind("configs.Main", "Main");
    let applied_inline = apply_of(&first, &config(), &inline, state.clone()).await;
    let applied_files = apply_of(&second, &config(), &from_files, state).await;
    assert_eq!(applied_inline, applied_files);
    assert_eq!(first.requests(), second.requests());
    let sent = first
        .requests()
        .into_iter()
        .filter(|request| request.method != Method::Get)
        .count();
    assert_eq!(sent, 2, "{:?}", first.requests());
}

// ----------------------------------------------------------------------------------- dashboard

const ROOT: &str = "analytics-custom-dashboards/v1/universes/100/custom-dashboards";

fn dashboard_routes(run: &Run) {
    run.route(
        Method::Post,
        ROOT,
        json!({"dashboard": {"metadata": {"dashboardId": "d9"}}}),
    );
    run.route(
        Method::Get,
        "/custom-dashboards/d9",
        json!({"dashboard": {
            "metadata": {
                "dashboardId": "d9",
                "name": "Main",
                "description": "",
                "isPinned": false,
                "headEtag": "e1",
                "latestPublishedVersion": "v1"
            },
            "document": {"schemaVersion": 1}
        }}),
    );
}

#[tokio::test]
async fn a_dashboard_with_its_document_in_a_file_is_planned_and_applied_as_one_with_it_inline() {
    let document = json!({
        "schemaVersion": 1,
        "config": {"title": "main", "widgets": [{"id": 1, "kind": "chart"}, null, true, 2.5]},
    });
    let (inline, from_files) = both(
        &json!({"dashboards": {"main": {"name": "Main", "document": document}}}),
        &json!({"dashboards": {"main": {
            "name": "Main",
            "document": {"$json": "dashboards/main.json"},
        }}}),
        &[("dashboards/main.json", document.clone())],
    );
    let definition = crate::testing::definition("dashboard");

    let (first, second) = (Run::new(), Run::new());
    let planned_inline = plan_of(&first, &definition, &inline).await;
    let planned_files = plan_of(&second, &definition, &from_files).await;
    assert_eq!(planned_inline, planned_files);
    assert!(planned_inline.has_changes(), "{planned_inline:?}");
    assert_eq!(first.requests(), second.requests());

    let (first, second) = (Run::new(), Run::new());
    dashboard_routes(&first);
    dashboard_routes(&second);
    let applied_inline = apply_of(&first, &definition, &inline, State::new()).await;
    let applied_files = apply_of(&second, &definition, &from_files, State::new()).await;
    assert_eq!(applied_inline, applied_files);
    assert_eq!(first.requests(), second.requests());
    let posted = first
        .requests()
        .into_iter()
        .find(|request| request.method == Method::Post)
        .unwrap();
    let rbx_web::http::Body::Json(body) = posted.body.unwrap() else {
        panic!("not a JSON body");
    };
    assert_eq!(body["document"], document);
}

// ------------------------------------------------------------------------- every built-in kind

/// A value for a `json` property that its kind takes: a list of text where the property is a list
/// of text or a list that is only added to, and a map of text otherwise.
fn sample(property: &PropertyDef, name: &str) -> Value {
    if property.text_elements || property.add_only {
        json!([format!("{name}-one"), format!("{name}-two")])
    } else {
        json!({"key": format!("{name}-value"), "nested": {"list": [1, 2.5, null, true]}})
    }
}

#[tokio::test]
async fn every_built_in_kind_with_a_json_property_is_planned_the_same_from_a_file_as_inline() {
    let mut kinds_checked = Vec::new();
    for definition in rollout_resources::builtin().unwrap() {
        let json_properties: Vec<(&String, &PropertyDef)> = definition
            .properties
            .iter()
            .filter(|(_, property)| {
                matches!(property.kind, PropertyKind::Json) && !property.read_only
            })
            .map(|(name, property)| (name, property))
            .collect();
        if json_properties.is_empty() {
            continue;
        }
        let mut inline = Value::Object(Map::new());
        let mut from_files = Value::Object(Map::new());
        let mut files: Vec<(String, Value)> = Vec::new();
        for (name, property) in &json_properties {
            let value = sample(property, name);
            let path = format!("files/{}-{name}.json", definition.kind);
            assert!(set_path(&mut inline, name, value.clone()));
            assert!(set_path(&mut from_files, name, json!({"$json": path})));
            files.push((path, value));
        }
        let key = if definition.singleton {
            definition.kind.clone()
        } else {
            definition
                .section
                .clone()
                .unwrap_or_else(|| definition.kind.clone())
        };
        let wrap = |resource: Value| {
            if definition.singleton {
                json!({ key.clone(): resource })
            } else {
                json!({ key.clone(): { "x": resource } })
            }
        };
        let file_refs: Vec<(&str, Value)> = files
            .iter()
            .map(|(path, value)| (path.as_str(), value.clone()))
            .collect();
        let (inline, from_files) = both(&wrap(inline), &wrap(from_files), &file_refs);

        let (first, second) = (Run::new(), Run::new());
        let planned_inline = plan(
            &first.client,
            &PlanInput {
                definitions: std::slice::from_ref(&definition),
                sections: &inline,
                state: &State::new(),
                universe: "100",
                project_dir: &dir("k"),
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await;
        let planned_files = plan(
            &second.client,
            &PlanInput {
                definitions: std::slice::from_ref(&definition),
                sections: &from_files,
                state: &State::new(),
                universe: "100",
                project_dir: &dir("k"),
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await;
        assert_eq!(
            format!("{planned_inline:?}"),
            format!("{planned_files:?}"),
            "{}",
            definition.kind
        );
        assert_eq!(first.requests(), second.requests(), "{}", definition.kind);
        kinds_checked.push(definition.kind.clone());
    }
    // The kinds that have a `json` property that a project writes today.
    for kind in ["config", "dashboard", "experiment", "localizationEntry"] {
        assert!(
            kinds_checked.iter().any(|checked| checked == kind),
            "{kind} was not checked: {kinds_checked:?}"
        );
    }
}
