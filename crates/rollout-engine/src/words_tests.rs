//! Tests, through the engine, for a property listed under `sent-with` and for the properties of a
//! form's document that are not written together. Every client is over a `RoutedTransport` with a
//! `FakeClock` and every store is a memory store: nothing here can open a connection. Every test
//! that applies checks that each request that is not a GET is one it expected, with its exact
//! body. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::testing::{RoutedClient, definition, routed_client_with_clock};

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-words-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
    #[allow(dead_code)]
    clock: FakeClock,
    dir: PathBuf,
}

impl Env {
    fn new(name: &str) -> Self {
        let (client, transport, clock) = routed_client_with_clock();
        Self {
            client,
            transport,
            clock,
            dir: dir(name),
        }
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    /// Every request that is not a GET is one of these, in order, and none matched no route.
    fn assert_writes(&self, expected: &[(Method, &str)]) {
        let writes = self.writes();
        let seen: Vec<String> = writes
            .iter()
            .map(|r| format!("{} {}", r.method, r.url))
            .collect();
        assert_eq!(writes.len(), expected.len(), "unexpected writes: {seen:?}");
        for (request, (method, fragment)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request.url.contains(fragment),
                "{} does not contain {fragment}",
                request.url
            );
        }
        let unmatched: Vec<String> = self
            .transport
            .unmatched()
            .iter()
            .map(|r| format!("{} {}", r.method, r.url))
            .collect();
        assert!(unmatched.is_empty(), "matched no route: {unmatched:?}");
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
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

struct Applied {
    report: ApplyReport,
    #[allow(dead_code)]
    state: State,
}

async fn run_apply(env: &Env, definitions: &[Definition], project: Value, state: State) -> Applied {
    let input = ApplyInput {
        definitions,
        sections: &sections(project),
        universe: "100",
        project_dir: &env.dir,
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
    let store = MemoryStore::new();
    let mut state = state;
    let mut version = None;
    let report = apply(&env.client, &input, &mut state, &mut version, &store)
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
        .unwrap()
}

fn json_body(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

/// The one write, with its exact JSON body.
fn only_write_body(env: &Env) -> Value {
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    json_body(&writes[0]).clone()
}

const LEGACY_READ: &str = "develop.roblox.com/v1/universes/100/configuration";
const LEGACY_WRITE: &str = "develop.roblox.com/v2/universes/100/configuration";

/// A singleton over the legacy configuration calls, with a property that lists another.
const GIZMO: &str = r#"
kind: gizmo
singleton: true
read:
  legacy:
    op: GET develop/v1/universes/{universeId}/configuration
    params: { universeId: $id }
update:
  legacy:
    op: PATCH develop/v2/universes/{universeId}/configuration
    params: { universeId: $id }
    body: json
properties:
  forSale:
    type: boolean
    read: legacy:/isForSale
    write: legacy:/isForSale
    sent-with: [cost]
  cost:
    type: integer
    read: legacy:/price
    write: legacy:/price
  genre:
    type: string
    read: legacy:/genre
    write: legacy:/genre
"#;

fn gizmo() -> Vec<Definition> {
    vec![Definition::from_yaml_str(GIZMO).unwrap()]
}

fn live(for_sale: bool, price: Value) -> Value {
    json!({"isForSale": for_sale, "price": price, "genre": "All"})
}

#[tokio::test]
async fn the_listed_property_is_sent_with_the_value_the_project_sets() {
    let env = Env::new("sent-with-project");
    env.transport
        .route_json(Method::Get, LEGACY_READ, 200, live(false, json!(5)));
    env.transport
        .route_json(Method::Patch, LEGACY_WRITE, 200, json!({}));
    let project = json!({"gizmo": {"forSale": true, "cost": 5}});
    let applied = run_apply(&env, &gizmo(), project, State::new()).await;
    let found = result(&applied, "gizmo");
    assert_eq!(found.outcome, Outcome::Updated, "{found:?}");
    env.assert_writes(&[(Method::Patch, LEGACY_WRITE)]);
    assert_eq!(
        only_write_body(&env),
        json!({"isForSale": true, "price": 5})
    );
}

#[tokio::test]
async fn the_listed_property_is_sent_with_its_live_value_when_the_project_does_not_set_it() {
    let env = Env::new("sent-with-live");
    env.transport
        .route_json(Method::Get, LEGACY_READ, 200, live(false, json!(7)));
    env.transport
        .route_json(Method::Patch, LEGACY_WRITE, 200, json!({}));
    let project = json!({"gizmo": {"forSale": true}});
    let planned = run_plan(&env, &gizmo(), project.clone(), &State::new()).await;
    assert_eq!(planned.resources[0].live, [("cost".to_owned(), json!(7))]);
    let applied = run_apply(&env, &gizmo(), project, State::new()).await;
    assert_eq!(result(&applied, "gizmo").outcome, Outcome::Updated);
    env.assert_writes(&[(Method::Patch, LEGACY_WRITE)]);
    assert_eq!(
        only_write_body(&env),
        json!({"isForSale": true, "price": 7})
    );
}

#[tokio::test]
async fn the_change_is_skipped_naming_the_listed_property_when_it_is_in_neither_place() {
    let env = Env::new("sent-with-neither");
    env.transport
        .route_json(Method::Get, LEGACY_READ, 200, live(false, Value::Null));
    let project = json!({"gizmo": {"forSale": true}});
    // The plan says so: a change that cannot be sent is not offered on every run.
    let planned = run_plan(&env, &gizmo(), project.clone(), &State::new()).await;
    assert!(!planned.has_changes());
    assert_eq!(planned.resources[0].action, Action::None);
    let skip = &planned.resources[0].skipped[0];
    assert_eq!(skip.name, "forSale");
    assert_eq!(
        skip.reason,
        "cost must be sent with it, and its live value could not be read"
    );
    let applied = run_apply(&env, &gizmo(), project, State::new()).await;
    let found = result(&applied, "gizmo");
    assert_eq!(found.outcome, Outcome::Unchanged, "{found:?}");
    assert_eq!(found.skipped.len(), 1, "{:?}", found.skipped);
    assert_eq!(found.skipped[0].name, "forSale");
    assert!(
        found.skipped[0].reason.contains("cost"),
        "{}",
        found.skipped[0].reason
    );
    env.assert_writes(&[]);
}

#[tokio::test]
async fn the_listed_property_changing_alone_does_not_send_the_other() {
    let env = Env::new("sent-with-one-way");
    env.transport
        .route_json(Method::Get, LEGACY_READ, 200, live(true, json!(5)));
    env.transport
        .route_json(Method::Patch, LEGACY_WRITE, 200, json!({}));
    let project = json!({"gizmo": {"forSale": true, "cost": 9}});
    let applied = run_apply(&env, &gizmo(), project, State::new()).await;
    assert_eq!(result(&applied, "gizmo").outcome, Outcome::Updated);
    env.assert_writes(&[(Method::Patch, LEGACY_WRITE)]);
    assert_eq!(only_write_body(&env), json!({"price": 9}));
}

#[tokio::test]
async fn a_property_that_lists_nothing_is_sent_alone() {
    let env = Env::new("sent-with-unrelated");
    env.transport
        .route_json(Method::Get, LEGACY_READ, 200, live(true, json!(5)));
    env.transport
        .route_json(Method::Patch, LEGACY_WRITE, 200, json!({}));
    let project = json!({"gizmo": {"genre": "fps"}});
    let planned = run_plan(&env, &gizmo(), project.clone(), &State::new()).await;
    assert!(planned.resources[0].live.is_empty());
    let applied = run_apply(&env, &gizmo(), project, State::new()).await;
    assert_eq!(result(&applied, "gizmo").outcome, Outcome::Updated);
    assert_eq!(only_write_body(&env), json!({"genre": "fps"}));
}

#[tokio::test]
async fn a_create_carries_the_listed_property_the_project_sets_and_is_skipped_without_it() {
    let text = r#"
kind: pass
section: passes
parent: experience
read:
  main:
    op: GET apis/game-passes/v1/universes/{universeId}/game-passes/{gamePassId}/creator
    params: { universeId: $experience.id, gamePassId: $id }
create:
  op: POST apis/game-passes/v1/universes/{universeId}/game-passes
  params: { universeId: $experience.id }
  body: multipart
  id: /gamePassId
properties:
  name:
    type: string
    read: main:/name
    write: create:/name
    sent-with: [description]
  description:
    type: string
    read: main:/description
    write: create:/description
"#;
    let definitions = [Definition::from_yaml_str(text).unwrap()];

    let env = Env::new("sent-with-create-skip");
    let applied = run_apply(
        &env,
        &definitions,
        json!({"passes": {"vip": {"name": "VIP"}}}),
        State::new(),
    )
    .await;
    let vip = result(&applied, "passes.vip");
    assert_eq!(vip.outcome, Outcome::Skipped, "{vip:?}");
    assert!(
        vip.skipped[0].reason.contains("`description`"),
        "{:?}",
        vip.skipped
    );
    env.assert_writes(&[]);

    let env = Env::new("sent-with-create-sent");
    env.transport.route_json(
        Method::Post,
        "game-passes/v1/universes/100/game-passes",
        200,
        json!({"gamePassId": 77}),
    );
    env.transport.route_json(
        Method::Get,
        "game-passes/v1/universes/100/game-passes/77/creator",
        200,
        json!({"name": "VIP", "description": "d"}),
    );
    let applied = run_apply(
        &env,
        &definitions,
        json!({"passes": {"vip": {"name": "VIP", "description": "d"}}}),
        State::new(),
    )
    .await;
    assert_eq!(result(&applied, "passes.vip").outcome, Outcome::Created);
    env.assert_writes(&[(Method::Post, "game-passes/v1/universes/100/game-passes")]);
}

// ------------------------------------------------------------ the experience, paid access

fn paid_access_read(for_sale: bool, price: i64) -> Value {
    json!({"isForSale": for_sale, "price": price})
}

#[tokio::test]
async fn turning_paid_access_on_with_an_unchanged_price_sends_the_price_in_the_legacy_update() {
    let definitions = [definition("experience")];
    // The project sets both: the price is the same as the live one.
    for (name, project) in [
        (
            "paid-access-both",
            json!({"experience": {"paidAccess": {"enabled": true, "price": 5}}}),
        ),
        (
            "paid-access-enabled-only",
            json!({"experience": {"paidAccess": {"enabled": true}}}),
        ),
    ] {
        let env = Env::new(name);
        env.transport
            .route_json(Method::Get, LEGACY_READ, 200, paid_access_read(false, 5));
        env.transport
            .route_json(Method::Patch, LEGACY_WRITE, 200, json!({}));
        let applied = run_apply(&env, &definitions, project, State::new()).await;
        assert_eq!(
            result(&applied, "experience").outcome,
            Outcome::Updated,
            "{name}"
        );
        env.assert_writes(&[(Method::Patch, LEGACY_WRITE)]);
        assert_eq!(
            only_write_body(&env),
            json!({"isForSale": true, "price": 5}),
            "{name}"
        );
    }
}

#[tokio::test]
async fn changing_the_price_alone_does_not_send_paid_access() {
    let definitions = [definition("experience")];
    let env = Env::new("price-alone");
    env.transport
        .route_json(Method::Get, LEGACY_READ, 200, paid_access_read(true, 5));
    env.transport
        .route_json(Method::Patch, LEGACY_WRITE, 200, json!({}));
    let project = json!({"experience": {"paidAccess": {"enabled": true, "price": 9}}});
    let applied = run_apply(&env, &definitions, project, State::new()).await;
    assert_eq!(result(&applied, "experience").outcome, Outcome::Updated);
    assert_eq!(only_write_body(&env), json!({"price": 9}));
}

// ------------------------------------------------ a form's document, no companions

const ASSET_READ: &str = "assets/v1/assets/555";

fn asset_read(name: &str, description: &str) -> Value {
    json!({
        "assetType": "Decal",
        "assetId": "555",
        "displayName": name,
        "description": description,
        "revisionId": "1",
        "state": "Active"
    })
}

#[tokio::test]
async fn a_rename_alone_is_sent_without_the_description_and_is_not_skipped() {
    let definitions = [definition("asset")];
    let env = Env::new("asset-rename-alone");
    env.transport
        .route_json(Method::Get, ASSET_READ, 200, asset_read("Old", "Same"));
    env.transport.route_json(
        Method::Patch,
        ASSET_READ,
        200,
        json!({"operationId": "op-1", "done": true, "error": null, "response": {"assetId": "555", "revisionId": "2"}}),
    );
    let mut state = State::new();
    state.bind("assets.logo", "555");
    let project = json!({"assets": {"logo": {"name": "New"}}});
    let planned = run_plan(&env, &definitions, project.clone(), &state).await;
    assert_eq!(planned.resources[0].action, Action::Update);
    let applied = run_apply(&env, &definitions, project, state).await;
    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Updated, "{logo:?}");
    assert!(logo.skipped.is_empty(), "{:?}", logo.skipped);
    assert_eq!(logo.written, ["name"]);
    env.assert_writes(&[(Method::Patch, "updateMask=displayName")]);
    let patch = env.writes().remove(0);
    let Some(Body::Bytes { data, .. }) = &patch.body else {
        panic!("expected a form body, found {:?}", patch.body);
    };
    let form = String::from_utf8_lossy(data).into_owned();
    assert!(
        form.contains(r#"{"assetId":"555","displayName":"New"}"#),
        "{form}"
    );
    assert!(!form.contains("description"), "{form}");
}

// ------------------------------------------------------ a value of an enum that Roblox sets

#[tokio::test]
async fn a_project_that_sets_the_moderated_visibility_is_refused_before_any_request() {
    let env = Env::new("event-moderated");
    let definitions = [definition("event")];
    let project = json!({"events": {"launch": {"title": "Launch", "visibility": "moderated"}}});
    let sections = sections(project);
    let refused = plan(
        &env.client,
        &PlanInput {
            definitions: &definitions,
            sections: &sections,
            state: &State::new(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await;
    match refused {
        Err(crate::EngineError::Invalid { location, message }) => {
            assert_eq!(location, "events.launch.visibility");
            assert_eq!(message, "moderated is set by Roblox and cannot be written");
        }
        other => panic!("expected the project to be refused, found {other:?}"),
    }
    assert!(env.requests().is_empty(), "{:?}", env.requests());
}
