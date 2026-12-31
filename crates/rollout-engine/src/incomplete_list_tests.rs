//! The fifteenth reading's finding 4, through the engine: a list that is not complete does not prove
//! that an item is not there. A group whose items are missing, or a page with no list field, was read
//! as no items, so the item a project names (a kind named by the project: its label is its ID) was
//! planned as a create, and a null group did not fail the list although `docs/13` says a group that is
//! not an object does.
//!
//! The kinds are the built-in `language`, whose list is a page, and an inline kind whose items sit in
//! groups (each scoring configuration's map of custom signals), the shape the reading used. Every client
//! is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can
//! open a connection.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, apply};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::reader::{EngineError, ReadContext, list_read};
use crate::testing::{RoutedClient, definition, routed_client};

const CONFIGURATIONS: &str = "scoring-configurations/100";
const SIGNALS: &str = "scoring-configuration/cfg-1/signals";
const LANGUAGES: &str = "supported-languages/games/100";
const SOURCE: &str = "source-language/games/100";
const CREATE_LANGUAGE: &str = "supported-languages/games/100";

/// A kind named by the project whose items sit in groups: each scoring configuration's custom signals
/// are the members of a map inside it, and a signal is named by the project, as the custom signal was
/// before its identity was its configuration's and its name together.
const SIGNAL: &str = "kind: signal
section: signals
parent: experience
id: label
list:
  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}
  params: { universeId: $experience.id }
  groups: /scoringConfigurations
  items: /customSignals
  keep: { scoringConfiguration: /id }
  id: $key
create:
  op: POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals
  params: { scoringConfigurationId: $property.scoringConfiguration }
  body: json
  fixed: { /signalConfiguration/name: $id }
update:
  main:
    op: PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals/{signalName}
    params: { scoringConfigurationId: $property.scoringConfiguration, signalName: $id }
    body: json
    whole: true
    fixed: { /scoringConfigurationId: $property.scoringConfiguration, /signalConfiguration/name: $id }
remove:
  op: DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals/{signalName}
  params: { scoringConfigurationId: $property.scoringConfiguration, signalName: $id }
  body: none
properties:
  scoringConfiguration:
    type: string
    read: item:/scoringConfiguration
    write: create:/scoringConfigurationId
  description:
    type: string
    read: item:/description
    write: [create:/signalConfiguration/description, main:/signalConfiguration/description]
";

fn signal_kind() -> [Definition; 1] {
    [Definition::from_yaml_str(SIGNAL).unwrap()]
}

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

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn planned(env: &Env, definitions: &[Definition], project: Value, state: &State) -> Plan {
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

async fn applied(env: &Env, definitions: &[Definition], project: Value) -> ApplyReport {
    let store = MemoryStore::new();
    let mut state = State::new();
    apply(
        &env.client,
        &ApplyInput {
            definitions,
            sections: &sections(project),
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

fn resource<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap_or_else(|| panic!("no resource {address}"))
}

/// A scoring configuration as Roblox lists it, with these signals (a map by name).
fn configuration(id: &str, signals: Value) -> Value {
    json!({
        "id": id,
        "name": id,
        "signalWeights": {},
        "customSignals": signals,
        "createdTime": "2026-12-01T00:00:00Z",
        "updatedTime": "2026-12-01T00:00:00Z"
    })
}

fn skill() -> Value {
    json!({"name": "skill", "weight": 1.0, "description": "How far apart"})
}

fn listed(configurations: Vec<Value>) -> Value {
    json!({ "scoringConfigurations": configurations })
}

fn project_with_skill() -> Value {
    json!({"signals": {"skill": {"scoringConfiguration": "cfg-1", "description": "How far apart"}}})
}

/// `r5`: a configuration listed without its map of signals (the field was renamed, or Roblox left it
/// out). The signal the project names may be in it, so nothing says that it is not there: the plan
/// makes no create for it, says why, and says once which field the response lacked.
#[tokio::test]
async fn a_group_listed_without_its_items_does_not_make_a_named_item_a_create() {
    let env = Env::new();
    let mut renamed = configuration("cfg-1", json!({}));
    let map = renamed
        .as_object_mut()
        .unwrap()
        .remove("customSignals")
        .unwrap();
    renamed["signals"] = map;
    renamed["signals"]["skill"] = skill();
    env.route(Method::Get, CONFIGURATIONS, listed(vec![renamed]));
    env.route(Method::Post, SIGNALS, json!({}));
    let definitions = signal_kind();
    let found = planned(&env, &definitions, project_with_skill(), &State::new()).await;
    let skill = resource(&found, "signals.skill");
    assert_eq!(skill.action, Action::None, "{:?}", skill.changes);
    assert!(skill.changes.is_empty());
    assert_eq!(skill.skipped.len(), 1, "{:?}", skill.skipped);
    assert_eq!(skill.skipped[0].name, "(list)");
    let reason = &skill.skipped[0].reason;
    assert!(
        reason.starts_with("could not tell whether signals.skill exists: "),
        "{reason}"
    );
    assert!(reason.contains("/customSignals"), "{reason}");
    assert!(reason.contains("group 1"), "{reason}");
    // One warning, about the field.
    let warned: Vec<String> = found
        .warnings
        .iter()
        .filter(|w| w.pointer.contains("customSignals"))
        .map(ToString::to_string)
        .collect();
    assert_eq!(warned.len(), 1, "{:?}", found.warnings);
    assert!(!found.has_changes());
    // Apply makes no create either.
    let report = applied(&env, &definitions, project_with_skill()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(report.resources[0].address, "signals.skill");
}

/// `r5b`: a group that is null is not an object, and `docs/13` says a group that is not an object
/// fails the list. The list was read as one with no items, and the signal was planned as a create.
#[tokio::test]
async fn a_null_group_fails_the_list_and_makes_no_create() {
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        json!({"scoringConfigurations": [null]}),
    );
    env.route(Method::Post, SIGNALS, json!({}));
    let definitions = signal_kind();
    let found = planned(&env, &definitions, project_with_skill(), &State::new()).await;
    let skill = resource(&found, "signals.skill");
    assert_ne!(skill.action, Action::Create, "{:?}", skill.changes);
    assert!(skill.changes.is_empty());
    assert!(
        skill
            .skipped
            .iter()
            .any(|s| s.reason.contains("group 1") && s.reason.contains("not an object")),
        "{:?}",
        skill.skipped
    );
    let report = applied(&env, &definitions, project_with_skill()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(report.resources[0].address, "signals.skill");
}

/// The list itself says so: a group that is not an object (null, text, a number, a list) fails, with
/// the group's position, and a partial list is never returned.
#[tokio::test]
async fn a_group_that_is_not_an_object_fails_the_list_with_its_position() {
    for (what, group) in [
        ("null", Value::Null),
        ("text", json!("cfg-1")),
        ("a number", json!(7)),
        ("a list", json!([])),
    ] {
        let env = Env::new();
        env.route(
            Method::Get,
            CONFIGURATIONS,
            listed(vec![configuration("cfg-0", json!({})), group]),
        );
        let definitions = signal_kind();
        let read = list_read(
            &env.client,
            &definitions[0],
            &ReadContext {
                experience_id: "100",
                parent_id: Some("100"),
            },
            &Default::default(),
            &mut rbx_web::lenient::Warnings::new(),
        )
        .await;
        match read {
            Err(EngineError::List { message, .. }) => {
                assert!(
                    message.contains("group 2") && message.contains("not an object"),
                    "{what}: {message}"
                );
            }
            other => panic!("{what}: the list was not refused: {other:?}"),
        }
    }
}

/// The list is complete and does not have the item: the plan makes the create, as it did.
#[tokio::test]
async fn a_complete_list_without_the_item_is_still_a_create() {
    let env = Env::new();
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![configuration("cfg-1", json!({}))]),
    );
    let found = planned(&env, &signal_kind(), project_with_skill(), &State::new()).await;
    let skill = resource(&found, "signals.skill");
    assert_eq!(skill.action, Action::Create);
    assert!(skill.skipped.is_empty(), "{:?}", skill.skipped);
    assert!(
        found
            .warnings
            .iter()
            .all(|w| !w.pointer.contains("customSignals")),
        "{:?}",
        found.warnings
    );
}

/// A group that lacks its map does not hide an item that another group has: the item is found, and is
/// planned as any item that exists. The list is not complete, but the item is in it.
#[tokio::test]
async fn an_incomplete_list_that_has_the_item_is_read_as_before() {
    let env = Env::new();
    let mut bare = configuration("cfg-0", json!({}));
    bare.as_object_mut().unwrap().remove("customSignals");
    env.route(
        Method::Get,
        CONFIGURATIONS,
        listed(vec![
            bare,
            configuration("cfg-1", json!({"skill": skill()})),
        ]),
    );
    let found = planned(&env, &signal_kind(), project_with_skill(), &State::new()).await;
    let skill = resource(&found, "signals.skill");
    assert_eq!(skill.action, Action::None, "{:?}", skill.changes);
    assert!(skill.skipped.is_empty(), "{:?}", skill.skipped);
    assert!(skill.changes.is_empty());
}

// ------------------------------------------------------------------ the older kinds named by the project

/// A page with no list field is the same gap in a kind whose list is a page: the language the project
/// names may be on the page that was not there.
#[tokio::test]
async fn a_page_without_its_list_does_not_make_a_named_language_a_create() {
    for (what, page) in [("no field", json!({})), ("null", json!({"data": null}))] {
        let env = Env::new();
        env.route(Method::Get, SOURCE, json!({"languageCode": "en"}));
        env.route(Method::Get, LANGUAGES, page);
        env.route(Method::Patch, CREATE_LANGUAGE, json!({}));
        let definitions = [definition("language")];
        let found = planned(
            &env,
            &definitions,
            json!({"languages": {"es": {}}}),
            &State::new(),
        )
        .await;
        let es = resource(&found, "languages.es");
        assert_ne!(es.action, Action::Create, "{what}");
        assert_eq!(es.skipped.len(), 1, "{what}: {:?}", es.skipped);
        assert!(
            es.skipped[0]
                .reason
                .starts_with("could not tell whether languages.es exists: "),
            "{what}: {}",
            es.skipped[0].reason
        );
        assert!(
            es.skipped[0].reason.contains("/data"),
            "{what}: {}",
            es.skipped[0].reason
        );
        let warned = found
            .warnings
            .iter()
            .filter(|w| w.pointer == "/data")
            .count();
        assert_eq!(warned, 1, "{what}: {:?}", found.warnings);
        let report = applied(&env, &definitions, json!({"languages": {"es": {}}})).await;
        assert!(env.writes().is_empty(), "{what}: {:?}", env.writes());
        assert_eq!(report.resources[0].address, "languages.es");
    }
}

/// An empty list that is there is a complete list of no items: the language is created.
#[tokio::test]
async fn a_page_with_an_empty_list_is_complete_and_the_language_is_created() {
    let env = Env::new();
    env.route(Method::Get, SOURCE, json!({"languageCode": "en"}));
    env.route(Method::Get, LANGUAGES, json!({"data": []}));
    let found = planned(
        &env,
        &[definition("language")],
        json!({"languages": {"es": {}}}),
        &State::new(),
    )
    .await;
    assert_eq!(resource(&found, "languages.es").action, Action::Create);
}

// ------------------------------------------------------------------ what the list says of the gap

/// The list says where its response lacked the items: the field, and the group, when there is one. A
/// complete list says nothing, and an empty list that is there is complete.
#[tokio::test]
async fn the_list_says_where_its_response_lacked_the_items() {
    // The source language is a context value the list of languages leaves out; the signals' list
    // needs none.
    let ctx = crate::reader::ContextRead {
        values: vec![("language".to_owned(), Ok("en".to_owned()))],
        ..Default::default()
    };
    let read = |body: Value, definition: Definition| {
        let ctx = ctx.clone();
        async move {
            let env = Env::new();
            env.route(Method::Get, CONFIGURATIONS, body.clone());
            env.route(Method::Get, LANGUAGES, body);
            list_read(
                &env.client,
                &definition,
                &ReadContext {
                    experience_id: "100",
                    parent_id: Some("100"),
                },
                &ctx,
                &mut rbx_web::lenient::Warnings::new(),
            )
            .await
            .unwrap()
        }
    };
    let signals = || signal_kind().into_iter().next().unwrap();
    // A group with no map: its position and the field.
    let mut bare = configuration("cfg-1", json!({}));
    bare.as_object_mut().unwrap().remove("customSignals");
    let found = read(
        listed(vec![
            configuration("cfg-0", json!({"skill": skill()})),
            bare,
        ]),
        signals(),
    )
    .await;
    assert!(!found.complete);
    let gap = found.gap.unwrap();
    assert_eq!(gap.pointer, "/customSignals");
    assert_eq!(gap.group, Some(2));
    assert_eq!(
        gap.to_string(),
        "group 2 of the response has no `/customSignals`"
    );
    // The first of two such groups is the one named.
    let mut first = configuration("cfg-1", json!({}));
    first.as_object_mut().unwrap().remove("customSignals");
    let mut second = configuration("cfg-2", json!({}));
    second.as_object_mut().unwrap().remove("customSignals");
    let found = read(listed(vec![first, second]), signals()).await;
    assert_eq!(found.gap.unwrap().group, Some(1));
    // No list of groups at all.
    let found = read(json!({}), signals()).await;
    assert!(!found.complete);
    assert_eq!(
        found.gap.unwrap().to_string(),
        "the response has no `/scoringConfigurations`"
    );
    // A page with no list: no group.
    let found = read(json!({}), definition("language")).await;
    assert_eq!(
        found.gap.unwrap().to_string(),
        "the response has no `/data`"
    );
    // Complete lists have no gap, an empty one included.
    let found = read(listed(vec![configuration("cfg-0", json!({}))]), signals()).await;
    assert!(found.complete && found.gap.is_none());
    let found = read(json!({"data": []}), definition("language")).await;
    assert!(found.complete && found.gap.is_none());
}
