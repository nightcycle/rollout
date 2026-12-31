//! The fifteenth reading's finding 5, through the engine: a value that is taken away by a call of its
//! own (`unset`) sends only that call. A property that lists companions under `sent-with` used to
//! take them along when its value was taken away, so the target the companion writes to was called
//! too, with a value that was not being changed. A property that is being unset is a change of its
//! own call, and its companions are written only by their own changes.
//!
//! The built-in place has no companion for its scoring configuration, so a patch gives it one, as the
//! reading did. Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory
//! store: nothing here can open a connection. Every request that is not a GET is checked with its
//! method, its path and its body.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::{Definition, builtin_with_patches};
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, apply};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::testing::{RoutedClient, routed_client};

const ASSIGNMENTS: &str = "scoring-configurations/100/places";
const PLACE: &str = "universes/100/places/7001";
const UNASSIGN: &str = "scoring-configuration/place/7001";

/// The place kind where the scoring configuration lists the description under `sent-with`, and the
/// description is written to the assign call as well as to the place's own: the shape the reading used.
fn place_with_a_companion() -> Definition {
    let patch = json!({"properties": {
        "scoringConfiguration": {"sent-with": ["description"]},
        "description": {"write": ["main:/description", "assign:/note"]}
    }});
    builtin_with_patches(&[("place", &patch)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "place")
        .unwrap()
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
}

impl Env {
    /// Roblox: place 7001 uses `cfg-1` (until a call is made, then none), and its description is `Hi`.
    fn new() -> Self {
        let (client, transport) = routed_client();
        transport.route_json_times(
            Method::Get,
            ASSIGNMENTS,
            200,
            json!({"placeScoringConfigurations": {"7001": {"id": "cfg-1"}}}),
            1,
        );
        transport.route_json(
            Method::Get,
            ASSIGNMENTS,
            200,
            json!({"placeScoringConfigurations": {}}),
        );
        transport.route_json(Method::Delete, UNASSIGN, 200, json!({}));
        transport.route_json(Method::Post, "scoring-configuration/place", 200, json!({}));
        transport.route_json(Method::Patch, PLACE, 200, json!({}));
        Self { client, transport }
    }

    /// The place's own read answers like this.
    fn place_reads(&self, status: u16, body: Value) {
        self.transport.route_json(Method::Get, PLACE, status, body);
    }

    /// The place's own read answers with the place as Roblox has it.
    fn place_is_there(&self) {
        self.place_reads(
            200,
            json!({"displayName": "Start", "description": "Hi", "serverSize": 10}),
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
        self.writes()
            .iter()
            .map(|r| format!("{} {}", r.method, r.url))
            .collect()
    }
}

fn body(request: &HttpRequest) -> Option<&Value> {
    match request.body.as_ref()? {
        Body::Json(value) => Some(value),
        _ => None,
    }
}

fn project() -> Map<String, Value> {
    json!({"places": {"start": {"scoringConfiguration": null, "description": "Hi"}}})
        .as_object()
        .cloned()
        .unwrap()
}

fn state() -> State {
    let mut state = State::new();
    state.bind("places.start", "7001");
    state
}

async fn planned(env: &Env, definitions: &[Definition]) -> Plan {
    plan(
        &env.client,
        &PlanInput {
            definitions,
            sections: &project(),
            state: &state(),
            universe: "100",
            project_dir: Path::new(env!("CARGO_MANIFEST_DIR")),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

async fn applied(env: &Env, definitions: &[Definition]) -> ApplyReport {
    let store = MemoryStore::new();
    let mut state = state();
    apply(
        &env.client,
        &ApplyInput {
            definitions,
            sections: &project(),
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

/// `r7`: the place has a configuration and the project says it has none, and its description is what
/// the project says. Only the call that takes the configuration away is sent: not the place's own
/// update, not the assign call the companion writes to.
#[tokio::test]
async fn a_value_taken_away_sends_only_its_own_call_and_none_of_its_companions_targets() {
    let env = Env::new();
    env.place_is_there();
    let report = applied(&env, &[place_with_a_companion()]).await;
    assert_eq!(
        env.lines().len(),
        1,
        "only the unassign was to be sent: {:?}",
        env.lines()
    );
    let writes = env.writes();
    assert_eq!(writes[0].method, Method::Delete);
    assert!(writes[0].url.ends_with(UNASSIGN), "{}", writes[0].url);
    assert_eq!(body(&writes[0]), None);
    let start = &report.resources[0];
    assert_eq!(start.address, "places.start");
    assert_eq!(start.outcome, Outcome::Updated);
    // What was written is the one property, and the report does not count the companion as written.
    assert_eq!(start.written, ["scoringConfiguration"]);
    assert!(start.skipped.is_empty(), "{:?}", start.skipped);
    assert!(env.transport.unmatched().is_empty());
}

/// The plan says the same: the change is the one property, with nothing sent along, since the call
/// that takes it away carries nothing.
#[tokio::test]
async fn the_plan_lists_nothing_sent_with_a_value_that_is_taken_away() {
    let env = Env::new();
    env.place_is_there();
    let found = planned(&env, &[place_with_a_companion()]).await;
    let start = &found.resources[0];
    assert_eq!(start.action, Action::Update);
    assert_eq!(start.changes.len(), 1, "{:?}", start.changes);
    assert_eq!(start.changes[0].name, "scoringConfiguration");
    assert_eq!(start.changes[0].to, Value::Null);
    assert!(start.skipped.is_empty(), "{:?}", start.skipped);
    assert!(start.sent_with.is_empty(), "{:?}", start.sent_with);
    let shown = found.to_json();
    assert_eq!(shown["resources"][0]["changes"][0]["sentWith"], json!([]));
    assert!(env.writes().is_empty());
}

/// A companion that cannot be read does not hold the change back either: the call takes nothing
/// along, so nothing it could not find is missing.
#[tokio::test]
async fn a_companion_that_cannot_be_read_does_not_hold_back_the_value_that_is_taken_away() {
    let env = Env::new();
    // The place's own read is refused, so the description's live value is not known.
    env.place_reads(500, json!({"errors": [{"code": 0, "message": "down"}]}));
    // The project does not set the description: it would have to come from Roblox.
    let mut sections = project();
    sections.insert(
        "places".to_owned(),
        json!({"start": {"scoringConfiguration": null}}),
    );
    let definitions = [place_with_a_companion()];
    let found = plan(
        &env.client,
        &PlanInput {
            definitions: &definitions,
            sections: &sections,
            state: &state(),
            universe: "100",
            project_dir: Path::new(env!("CARGO_MANIFEST_DIR")),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    let start = &found.resources[0];
    assert_eq!(start.action, Action::Update, "{:?}", start.skipped);
    assert_eq!(start.changes.len(), 1);
    assert!(start.skipped.is_empty(), "{:?}", start.skipped);
}
