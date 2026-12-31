//! Tests for a `json` property whose value is a map ("Whole values" in `docs/13`): the project
//! reader must not split it into dotted property names, in plan, import, the merge into a
//! project and the doctor. Every client is over a `RoutedTransport`: nothing here can open a
//! connection.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::Method;
use rollout_resources::Definition;
use rollout_state::State;
use serde_json::{Map, Value, json};

use crate::doctor::properties_set;
use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::project::{leaves, leaves_for};
use crate::testing::{RoutedClient, routed_client};
use crate::{EngineError, merge_into_sections, merge_into_sections_for};

const EXPERIENCE: &str = r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  main:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
properties:
  filters:
    type: json
    read: cloud:/filters
    write: main:/filters
  limits.max:
    type: integer
    read: cloud:/limits/max
    write: main:/limits/max
"#;

fn experience() -> Definition {
    Definition::from_yaml_str(EXPERIENCE).unwrap()
}

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-json-map-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn live(client: &RoutedClient, transport: &rbx_web::http::testing::RoutedTransport, body: Value) {
    let _ = client;
    transport.route_json(Method::Get, "cloud/v2/universes/100", 200, body);
}

async fn run_plan(client: &RoutedClient, project: Value) -> Result<Plan, EngineError> {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    plan(
        client,
        &PlanInput {
            definitions: &[experience()],
            sections: &sections,
            state: &State::new(),
            universe: "100",
            project_dir: &dir("plan"),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
}

fn same_live() -> Value {
    json!({"filters": {"enabled": false}, "limits": {"max": 5}})
}

#[test]
fn leaves_for_stops_at_a_json_property_and_still_splits_the_rest() {
    let definition = experience();
    let value = json!({
        "filters": {"enabled": true, "nested": {"x": 1}},
        "limits": {"max": 5},
    });
    assert_eq!(
        leaves_for(&definition, &value),
        [
            (
                "filters".to_owned(),
                json!({"enabled": true, "nested": {"x": 1}})
            ),
            ("limits.max".to_owned(), json!(5)),
        ]
    );
    // Without a definition the map is split, as it always was.
    assert_eq!(leaves(&value).len(), 3);
    // An empty map is a leaf either way.
    assert_eq!(
        leaves_for(&definition, &json!({"filters": {}})),
        [("filters".to_owned(), json!({}))]
    );
}

#[tokio::test]
async fn a_json_property_with_a_map_value_plans_as_one_property() {
    let (client, transport) = routed_client();
    live(&client, &transport, same_live());
    let wanted = json!({"enabled": true, "tags": ["a", "b"], "nested": {"x": {"y": 1}}});
    let found = run_plan(
        &client,
        json!({"experience": {"filters": wanted, "limits": {"max": 5}}}),
    )
    .await
    .unwrap();
    let resource = &found.resources[0];
    assert_eq!(resource.action, Action::Update);
    assert_eq!(resource.changes.len(), 1, "{:?}", resource.changes);
    let change = &resource.changes[0];
    assert_eq!(change.name, "filters");
    assert_eq!(change.from, Some(json!({"enabled": false})));
    assert_eq!(change.to, wanted);
    assert!(resource.skipped.is_empty());
    assert!(found.warnings.is_empty());
}

#[tokio::test]
async fn a_map_that_holds_the_same_things_in_another_key_order_is_unchanged() {
    let (client, transport) = routed_client();
    live(
        &client,
        &transport,
        json!({"filters": {"b": [1, 2], "a": {"y": 2, "x": 1}}, "limits": {"max": 5}}),
    );
    let found = run_plan(
        &client,
        json!({"experience": {"filters": {"a": {"x": 1, "y": 2}, "b": [1, 2]}}}),
    )
    .await
    .unwrap();
    assert!(!found.has_changes(), "{:?}", found.resources);
}

#[tokio::test]
async fn an_empty_map_is_a_value() {
    let (client, transport) = routed_client();
    live(
        &client,
        &transport,
        json!({"filters": {}, "limits": {"max": 5}}),
    );
    let same = run_plan(&client, json!({"experience": {"filters": {}}}))
        .await
        .unwrap();
    assert!(!same.has_changes());

    let (client, transport) = routed_client();
    live(&client, &transport, same_live());
    let found = run_plan(&client, json!({"experience": {"filters": {}}}))
        .await
        .unwrap();
    let change = &found.resources[0].changes[0];
    assert_eq!(change.name, "filters");
    assert_eq!(change.to, json!({}));
}

#[tokio::test]
async fn a_list_and_a_nested_map_in_a_list_plan_as_one_property() {
    let (client, transport) = routed_client();
    live(&client, &transport, same_live());
    let wanted = json!([{"category": "a", "rank": {"n": 1}}, [1, 2]]);
    let found = run_plan(&client, json!({"experience": {"filters": wanted}}))
        .await
        .unwrap();
    let change = &found.resources[0].changes[0];
    assert_eq!(change.name, "filters");
    assert_eq!(change.to, wanted);
}

#[tokio::test]
async fn a_dotted_property_beside_a_map_still_works() {
    let (client, transport) = routed_client();
    live(&client, &transport, same_live());
    let found = run_plan(
        &client,
        json!({"experience": {"filters": {"enabled": false}, "limits": {"max": 9}}}),
    )
    .await
    .unwrap();
    let changes = &found.resources[0].changes;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].name, "limits.max");
    assert_eq!(changes[0].from, Some(json!(5)));
    assert_eq!(changes[0].to, json!(9));
}

#[tokio::test]
async fn a_key_inside_a_non_json_property_is_still_an_unknown_property() {
    let (client, _transport) = routed_client();
    let error = run_plan(&client, json!({"experience": {"limits": {"nope": 1}}}))
        .await
        .unwrap_err();
    assert!(
        matches!(&error, EngineError::Invalid { location, .. } if location == "experience.limits.nope"),
        "{error:?}"
    );
}

async fn run_import(client: &RoutedClient, name: &str) -> ImportResult {
    import(
        client,
        &ImportInput {
            definitions: &[experience()],
            universe: "100",
            project_dir: &dir(name),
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
    .unwrap()
}

#[tokio::test]
async fn import_writes_a_map_valued_json_property_back_as_a_map_and_a_second_plan_is_clean() {
    let (client, transport) = routed_client();
    let body = json!({
        "filters": {"enabled": true, "tags": ["a"], "nested": {"x": 1}},
        "limits": {"max": 5}
    });
    live(&client, &transport, body.clone());
    let imported = run_import(&client, "import").await;
    assert_eq!(
        imported.sections["experience"],
        json!({
            "filters": {"enabled": true, "tags": ["a"], "nested": {"x": 1}},
            "limits": {"max": 5}
        })
    );

    // Merged into an empty project, the map is one added value and the dotted one another.
    let mut sections = Map::new();
    let added = merge_into_sections_for(&[experience()], &mut sections, &imported.sections);
    assert_eq!(added, ["experience.filters", "experience.limits.max"]);

    // A plan of what was imported finds nothing to do.
    let found = run_plan(&client, Value::Object(sections)).await.unwrap();
    assert!(!found.has_changes(), "{:?}", found.resources);
    assert!(found.warnings.is_empty());
}

#[test]
fn the_merge_leaves_a_map_the_project_already_sets_whole() {
    let imported = json!({"experience": {"filters": {"other": 2}, "limits": {"max": 5}}});
    let mut sections = json!({"experience": {"filters": {"mine": 1}}})
        .as_object()
        .cloned()
        .unwrap();
    let added = merge_into_sections_for(
        &[experience()],
        &mut sections,
        imported.as_object().unwrap(),
    );
    assert_eq!(added, ["experience.limits.max"]);
    assert_eq!(sections["experience"]["filters"], json!({"mine": 1}));

    // Without the definitions, the merge treats the map as properties, as before.
    let mut sections = json!({"experience": {"filters": {"mine": 1}}})
        .as_object()
        .cloned()
        .unwrap();
    let added = merge_into_sections(&mut sections, imported.as_object().unwrap());
    assert_eq!(added, ["experience.filters.other", "experience.limits.max"]);
}

#[test]
fn the_merge_counts_a_whole_map_in_a_new_label_once() {
    let definition = Definition::from_yaml_str(
        r#"
kind: event
section: events
label:
  from: main:/title
list:
  op: GET apis/virtual-events/v3/universes/{universeId}/game-events
  params: { universeId: $experience.id }
  items: /gameEvents
  id: /id
read:
  main:
    op: GET apis/virtual-events/v3/game-events/{eventId}
    params: { eventId: $id }
properties:
  rules:
    type: json
    read: main:/rules
  title:
    type: string
    read: main:/title
"#,
    )
    .unwrap();
    let imported = json!({"events": {"launch": {"title": "Launch", "rules": {"a": {"b": 1}}}}});
    let mut sections = Map::new();
    let added =
        merge_into_sections_for(&[definition], &mut sections, imported.as_object().unwrap());
    assert_eq!(added, ["events.launch.title", "events.launch.rules"]);
    assert_eq!(
        sections["events"]["launch"]["rules"],
        json!({"a": {"b": 1}})
    );
}

#[test]
fn the_doctor_counts_a_map_valued_json_property_as_one_property_set() {
    let sections = json!({"experience": {"filters": {"enabled": true}, "limits": {"max": 5}}});
    assert_eq!(
        properties_set(&[experience()], sections.as_object().unwrap()),
        [
            ("experience".to_owned(), "filters".to_owned()),
            ("experience".to_owned(), "limits.max".to_owned()),
        ]
    );
}
