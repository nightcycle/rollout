//! Tests for the fields Roblox's document marks as required, through the engine: a create that
//! lacks one is skipped at plan, a call that lacks one is not sent at apply, and a masked update is
//! left alone. The kinds are built-in definitions, and inline ones over real operations of the
//! embedded spec. Every client is over a `RoutedTransport` with a `FakeClock` and every store is a
//! memory store: nothing here can open a connection. Every test that applies checks that each
//! request that is not a GET is one it expected. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{HttpRequest, Method};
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
        .join("../../target/w-engine-required-tests")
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

// ----------------------------------------------------------------- a create at plan

#[tokio::test]
async fn a_pass_with_no_name_is_a_skip_naming_the_property_and_sends_nothing() {
    let env = Env::new("pass-no-name");
    let definitions = [definition("pass")];
    let project = json!({"passes": {"vip": {"price": 599}}});

    let planned = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    let vip = &planned.resources[0];
    assert_eq!(vip.action, Action::None);
    assert!(vip.changes.is_empty());
    assert_eq!(vip.skipped.len(), 1, "{:?}", vip.skipped);
    assert_eq!(vip.skipped[0].name, "name");
    assert_eq!(
        vip.skipped[0].reason,
        "Roblox requires name: set passes.vip.name"
    );
    // Not a change: nothing to apply.
    assert!(!planned.has_changes());
    assert!(env.writes().is_empty());

    let applied = run_apply(&env, &definitions, project, State::new()).await;
    let vip = result(&applied, "passes.vip");
    assert_eq!(vip.outcome, Outcome::Unchanged, "{vip:?}");
    assert_eq!(vip.skipped.len(), 1);
    assert!(applied.state.resource("passes.vip").is_none());
    env.assert_writes(&[]);
}

#[tokio::test]
async fn a_pass_with_a_name_is_created_as_before() {
    let env = Env::new("pass-name");
    let definitions = [definition("pass")];
    let project = json!({"passes": {"vip": {"name": "VIP", "price": 599}}});

    let planned = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    assert_eq!(planned.resources[0].action, Action::Create);
    assert!(planned.resources[0].skipped.is_empty());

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
        json!({"name": "VIP", "priceInformation": {"defaultPriceInRobux": 599}}),
    );
    let applied = run_apply(&env, &definitions, project, State::new()).await;
    let vip = result(&applied, "passes.vip");
    assert_eq!(vip.outcome, Outcome::Created, "{vip:?}");
    assert_eq!(applied.state.resource("passes.vip").unwrap().id, "77");
    env.assert_writes(&[(Method::Post, "game-passes/v1/universes/100/game-passes")]);
}

#[tokio::test]
async fn an_alert_with_nothing_set_lists_every_missing_field() {
    let env = Env::new("alert-empty");
    let definitions = [definition("analyticsAlert")];
    let project = json!({"analyticsAlerts": {"quiet": {}}});

    let planned = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    let quiet = &planned.resources[0];
    assert_eq!(quiet.action, Action::None);
    let reasons: Vec<&str> = quiet.skipped.iter().map(|s| s.reason.as_str()).collect();
    assert_eq!(
        reasons,
        [
            "Roblox requires condition, which the project does not set",
            "Roblox requires consecutiveOccurrences: set analyticsAlerts.quiet.consecutiveOccurrences",
            "Roblox requires interval: set analyticsAlerts.quiet.interval",
            "Roblox requires metric: set analyticsAlerts.quiet.metric",
            "Roblox requires name: set analyticsAlerts.quiet.name",
            "Roblox requires severity: set analyticsAlerts.quiet.severity",
        ]
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_missing_field_no_property_supplies_is_said_without_one() {
    // A kind whose create writes only a description: nothing the project can set is `name`.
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
  description:
    type: string
    read: main:/description
    write: create:/description
"#;
    let env = Env::new("pass-unwritable");
    let definitions = [Definition::from_yaml_str(text).unwrap()];
    let planned = run_plan(
        &env,
        &definitions,
        json!({"passes": {"vip": {"description": "d"}}}),
        &State::new(),
    )
    .await;
    let skipped = &planned.resources[0].skipped;
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(skipped[0].name, "(create)");
    assert_eq!(
        skipped[0].reason,
        "Roblox requires name, which the project does not set"
    );
    assert_eq!(planned.resources[0].action, Action::None);
}

// ------------------------------------------------------------------- a call at apply

fn complete_alert(extra: Value) -> Value {
    let mut alert = json!({
        "name": "n",
        "metric": "m",
        "severity": "SEV_0",
        "interval": "OneHour",
        "consecutiveOccurrences": 1,
        "condition": {"operator": "Gt", "threshold": 1.5, "evaluationMode": "Absolute"}
    });
    if let (Some(base), Some(more)) = (alert.as_object_mut(), extra.as_object()) {
        base.extend(more.clone());
    }
    alert
}

#[tokio::test]
async fn a_json_property_with_an_incomplete_element_is_not_sent_and_the_others_go_ahead() {
    let env = Env::new("alert-filter");
    let definitions = [definition("analyticsAlert")];
    let good =
        complete_alert(json!({"filter": [{"dimension": "PlatformType", "values": ["Phone"]}]}));
    let bad = complete_alert(json!({
        "name": "bad",
        "filter": [
            {"dimension": "PlatformType", "values": ["Phone"]},
            {"dimension": "CountryCode"}
        ]
    }));
    let project = json!({"analyticsAlerts": {"good": good, "bad": bad}});

    // The plan cannot see inside a json value: it plans both as creates.
    let planned = run_plan(&env, &definitions, project.clone(), &State::new()).await;
    assert!(
        planned.resources.iter().all(|r| r.action == Action::Create),
        "{:?}",
        planned.resources
    );

    env.transport.route_json(
        Method::Post,
        "analytics-alert-control-plane/v1/resource/Universe/id/100/alerts",
        200,
        json!({"alertId": "a-1"}),
    );
    // Listing the alerts, to confirm the one that was created.
    env.transport.route_json(
        Method::Get,
        "analytics-alert-control-plane/v1/resource/Universe/id/100/alerts",
        200,
        json!([{
            "alertId": "a-1",
            "name": "n",
            "metric": "m",
            "severity": "SEV_0",
            "interval": "OneHour",
            "consecutiveOccurrences": 1,
            "condition": {"operator": "Gt", "threshold": 1.5, "evaluationMode": "Absolute"},
            "filter": [{"dimension": "PlatformType", "values": ["Phone"]}]
        }]),
    );
    let applied = run_apply(&env, &definitions, project, State::new()).await;

    let good = result(&applied, "analyticsAlerts.good");
    assert_eq!(good.outcome, Outcome::Created, "{good:?}");
    let bad = result(&applied, "analyticsAlerts.bad");
    assert_eq!(bad.outcome, Outcome::Failed, "{bad:?}");
    assert_eq!(
        bad.error.as_deref(),
        Some("not sent: Roblox requires filter/1/values")
    );
    // The failed create binds nothing, and the other resource is bound.
    assert!(applied.state.resource("analyticsAlerts.bad").is_none());
    assert_eq!(
        applied.state.resource("analyticsAlerts.good").unwrap().id,
        "a-1"
    );
    // One create went out, the good one's.
    env.assert_writes(&[(
        Method::Post,
        "analytics-alert-control-plane/v1/resource/Universe/id/100/alerts",
    )]);
    assert!(!applied.report.succeeded());
}

/// An alert whose update is the create operation itself, which requires fields a one-property
/// change does not carry, and has no mask to exempt them.
const STRICT_ALERT: &str = r#"
kind: alert
section: alerts
parent: experience
label:
  from: item:/name
list:
  op: GET apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts
  params: { resourceType: Universe, resourceId: $experience.id }
  items: ""
  id: /alertId
update:
  main:
    op: POST apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts
    params: { resourceType: Universe, resourceId: $experience.id }
    body: json
properties:
  name:
    type: string
    read: item:/name
    write: main:/name
"#;

#[tokio::test]
async fn an_update_whose_body_lacks_a_required_field_is_not_sent() {
    let env = Env::new("update-lacks");
    env.transport.route_json(
        Method::Get,
        "analytics-alert-control-plane/v1/resource/Universe/id/100/alerts",
        200,
        json!([{"alertId": "a-1", "name": "Old"}]),
    );
    let definitions = [Definition::from_yaml_str(STRICT_ALERT).unwrap()];
    let mut state = State::new();
    state.bind("alerts.main", "a-1");
    let project = json!({"alerts": {"main": {"name": "New"}}});

    let planned = run_plan(&env, &definitions, project.clone(), &state).await;
    assert_eq!(planned.resources[0].action, Action::Update);

    let applied = run_apply(&env, &definitions, project, state).await;
    let main = result(&applied, "alerts.main");
    assert_eq!(main.outcome, Outcome::Failed, "{main:?}");
    let error = main.error.as_deref().unwrap_or_default();
    assert!(
        error.starts_with("not sent: Roblox requires condition, "),
        "{error}"
    );
    // Nothing counts as written.
    assert!(main.written.is_empty());
    env.assert_writes(&[]);
}

#[tokio::test]
async fn a_masked_update_is_unaffected_by_what_the_document_marks_required() {
    let env = Env::new("experience-masked");
    let definitions = [definition("experience")];
    env.transport.route_json_times(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"voiceChatEnabled": false}),
        1,
    );
    env.transport.route_json(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"voiceChatEnabled": true}),
    );
    env.transport
        .route_json(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    let project = json!({"experience": {"voiceChat": true}});

    let applied = run_apply(&env, &definitions, project, State::new()).await;
    let experience = result(&applied, "experience");
    assert_eq!(experience.outcome, Outcome::Updated, "{experience:?}");
    env.assert_writes(&[(Method::Patch, "cloud/v2/universes/100")]);
    let patch = &env.writes()[0];
    assert!(
        patch.url.contains("updateMask=voiceChatEnabled"),
        "{}",
        patch.url
    );
    let body = match patch.body.as_ref().unwrap() {
        rbx_web::http::Body::Json(value) => value.clone(),
        other => panic!("expected json, found {other:?}"),
    };
    // `templateRootPlace` is marked required in the document; the masked call does not carry it.
    assert_eq!(body, json!({"voiceChatEnabled": true}));
}
