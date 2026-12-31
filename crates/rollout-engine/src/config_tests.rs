//! Tests for the three additions a config repository needs, through the engine: items named by the
//! project (`id: label`), a follow-up call (`then`) and a fresh value in a write (`$read`).
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Every test that applies checks that each request that is
//! not a GET is one it expected, and that no request fell outside the routes. Each test uses a
//! directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{ImportInput, ImportOptions, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, routed_client};

const PREFIX: &str =
    "apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}";
/// What the requests to a repository named `Main` of universe 100 contain.
const MAIN: &str = "universes/100/repositories/Main";
const OVERWRITE: &str = "universes/100/repositories/Main/draft:overwrite";
const PUBLISH: &str = "universes/100/repositories/Main/publish";
const DRAFT: &str = "universes/100/repositories/Main/draft";
const PUBLISHED: &str = "universes/100/repositories/Main";

/// A config repository as a kind. It reads its entries from the draft, so what the plan saw is the
/// draft as it was then; it is created by writing its draft, and published after every write.
fn config_yaml(create: bool, label: bool) -> String {
    // A kind that is not named by the project has no ID before it is created.
    let repository = if label { "$id" } else { "fresh-repo" };
    let create_block = if create {
        format!(
            r#"
create:
  op: PUT {PREFIX}/draft:overwrite
  params: {{ universeId: $experience.id, repository: {repository} }}
  body: json
  {create_id}
  then:
    op: POST {PREFIX}/publish
    params: {{ universeId: $experience.id, repository: {repository} }}
    body: json
    fixed:
      /draftHash: $response:/draftHash
      /deploymentStrategy: Immediate
"#,
            create_id = if label { "" } else { "id: /draftHash" }
        )
    } else {
        String::new()
    };
    let write = if create {
        "[create:/entries, main:/entries]"
    } else {
        "main:/entries"
    };
    format!(
        r#"
kind: config
section: configs
parent: experience
{id}
read:
  published:
    op: GET {PREFIX}
    params: {{ universeId: $experience.id, repository: $id }}
  draft:
    op: GET {PREFIX}/draft
    params: {{ universeId: $experience.id, repository: $id }}
    optional: true
{create_block}
update:
  main:
    op: PUT {PREFIX}/draft:overwrite
    params: {{ universeId: $experience.id, repository: $id }}
    body: json
    fixed:
      /draftHash: $read.draft:/draftHash
    then:
      op: POST {PREFIX}/publish
      params: {{ universeId: $experience.id, repository: $id }}
      body: json
      fixed:
        /draftHash: $response:/draftHash
        /deploymentStrategy: Immediate
properties:
  entries:
    type: json
    read: draft:/entries
    write: {write}
"#,
        id = if label { "id: label" } else { "" },
    )
}

fn config() -> Definition {
    Definition::from_yaml_str(&config_yaml(true, true)).unwrap()
}

fn config_without_create() -> Definition {
    Definition::from_yaml_str(&config_yaml(false, true)).unwrap()
}

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-config-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
    dir: PathBuf,
}

impl Env {
    fn new(name: &str) -> Self {
        let (client, transport) = routed_client();
        Self {
            client,
            transport,
            dir: dir(name),
        }
    }

    fn route(&self, method: Method, fragment: &str, status: u16, body: Value) {
        self.transport.route_json(method, fragment, status, body);
    }

    fn route_times(&self, method: Method, fragment: &str, status: u16, body: Value, times: usize) {
        self.transport
            .route_json_times(method, fragment, status, body, times);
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

    /// The requests, as `METHOD tail-of-the-path`, in order.
    fn sequence(&self) -> Vec<String> {
        self.requests()
            .iter()
            .map(|r| {
                let tail = r.url.split("/repositories/").nth(1).unwrap_or(&r.url);
                format!("{} {tail}", r.method)
            })
            .collect()
    }

    /// The writes were exactly these, in order, and no request fell outside the routes.
    fn assert_writes(&self, expected: &[(Method, &str)]) {
        let writes = self.writes();
        assert_eq!(
            writes.len(),
            expected.len(),
            "unexpected writes: {:?}",
            writes
                .iter()
                .map(|r| format!("{} {}", r.method, r.url))
                .collect::<Vec<_>>()
        );
        for (request, (method, fragment)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request.url.contains(fragment),
                "{} does not contain {fragment}",
                request.url
            );
        }
        self.assert_matched();
    }

    fn assert_matched(&self) {
        assert!(
            self.transport.unmatched().is_empty(),
            "requests matched no route: {:?}",
            self.transport
                .unmatched()
                .iter()
                .map(|r| format!("{} {}", r.method, r.url))
                .collect::<Vec<_>>()
        );
    }
}

fn body_of(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

fn project(label: &str, entries: Value) -> Value {
    json!({"configs": {label: {"entries": entries}}})
}

async fn run_plan(env: &Env, definition: &Definition, project: Value, state: &State) -> Plan {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    plan(
        &env.client,
        &PlanInput {
            definitions: std::slice::from_ref(definition),
            sections: &sections,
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

async fn run_apply(env: &Env, definition: &Definition, project: Value, state: State) -> Applied {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    let input = ApplyInput {
        definitions: std::slice::from_ref(definition),
        sections: &sections,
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

fn resource<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

fn bound(label: &str, id: &str) -> State {
    let mut state = State::new();
    state.bind(&format!("configs.{label}"), id);
    state
}

/// A draft as Roblox reports it.
fn draft(hash: &str, entries: Value) -> Value {
    json!({"draftHash": hash, "entries": entries})
}

// ------------------------------------------------------------------ the three together

/// The draft route answers three times: for the plan, for the fresh read just before the write,
/// and for the read-back after it.
fn draft_three_times(env: &Env) {
    env.route_times(Method::Get, DRAFT, 200, draft("h-plan", json!({"a": 1})), 1);
    env.route_times(
        Method::Get,
        DRAFT,
        200,
        draft("h-fresh", json!({"a": 1})),
        1,
    );
    env.route(Method::Get, DRAFT, 200, draft("h-after", json!({"a": 2})));
}

#[tokio::test]
async fn an_update_overwrites_the_draft_quoting_a_fresh_hash_then_publishes_quoting_the_returned_hash()
 {
    let env = Env::new("all-three");
    draft_three_times(&env);
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));
    env.route(
        Method::Put,
        OVERWRITE,
        200,
        json!({"draftHash": "h-written"}),
    );
    env.route(Method::Post, PUBLISH, 200, json!({"configVersion": 4}));

    let applied = run_apply(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        bound("Main", "Main"),
    )
    .await;

    // The identifying read first, then the first call, then the second, in that order, with the draft read again just before the
    // write and read back after the follow-up.
    assert_eq!(
        env.sequence(),
        [
            "GET Main",
            "GET Main/draft",
            "GET Main/draft",
            "PUT Main/draft:overwrite",
            "POST Main/publish",
            "GET Main/draft",
        ]
    );
    env.assert_writes(&[(Method::Put, OVERWRITE), (Method::Post, PUBLISH)]);
    let writes = env.writes();
    // The write quotes the hash read just before it, not the one the plan saw.
    assert_eq!(
        body_of(&writes[0]),
        &json!({"draftHash": "h-fresh", "entries": {"a": 2}})
    );
    // The publish quotes the hash the overwrite returned.
    assert_eq!(
        body_of(&writes[1]),
        &json!({"draftHash": "h-written", "deploymentStrategy": "Immediate"})
    );

    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Updated, "{main:?}");
    assert_eq!(main.written, ["entries"]);
    assert!(main.unconfirmed.is_empty(), "{main:?}");
    assert!(main.error.is_none());
    assert!(applied.report.succeeded());
}

#[tokio::test]
async fn a_follow_up_after_a_wait_reads_the_value_from_the_final_progress_response() {
    let env = Env::new("after-wait");
    let text = config_yaml(true, true).replace(
        "    body: json\n    fixed:\n      /draftHash: $read.draft:/draftHash\n",
        "    body: json\n    wait:\n      op: GET apis/assets/v1/operations/{operationId}\n      operation: /draftHash\n      param: operationId\n      done: /done\n    fixed:\n      /draftHash: $read.draft:/draftHash\n",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    draft_three_times(&env);
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));
    // The overwrite answers with a receipt; the operation is finished at its second look.
    env.route(Method::Put, OVERWRITE, 200, json!({"draftHash": "op-1"}));
    env.route_times(
        Method::Get,
        "operations/op-1",
        200,
        json!({"done": false}),
        1,
    );
    env.route(
        Method::Get,
        "operations/op-1",
        200,
        json!({"done": true, "draftHash": "h-final"}),
    );
    env.route(Method::Post, PUBLISH, 200, json!({"configVersion": 4}));

    let applied = run_apply(
        &env,
        &definition,
        project("Main", json!({"a": 2})),
        bound("Main", "Main"),
    )
    .await;

    env.assert_writes(&[(Method::Put, OVERWRITE), (Method::Post, PUBLISH)]);
    let writes = env.writes();
    assert_eq!(
        body_of(&writes[1]),
        &json!({"draftHash": "h-final", "deploymentStrategy": "Immediate"})
    );
    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Updated, "{main:?}");
    assert_eq!(main.written, ["entries"]);
}

// ------------------------------------------------------------------ a follow-up that does not complete

fn half_done(message: &str) {
    assert!(
        message.contains("succeeded, but its follow-up")
            && message.contains("did not")
            && message.ends_with("The change may be half done."),
        "{message}"
    );
}

#[tokio::test]
async fn a_follow_up_that_fails_fails_the_resource_and_counts_nothing_as_written() {
    let env = Env::new("follow-up-fails");
    draft_three_times(&env);
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));
    env.route(
        Method::Put,
        OVERWRITE,
        200,
        json!({"draftHash": "h-written"}),
    );
    env.route(
        Method::Post,
        PUBLISH,
        409,
        json!({"errors": [{"code": 409, "message": "the draft hash does not match"}]}),
    );

    let applied = run_apply(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        bound("Main", "Main"),
    )
    .await;

    env.assert_writes(&[(Method::Put, OVERWRITE), (Method::Post, PUBLISH)]);
    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Failed, "{main:?}");
    assert!(main.written.is_empty(), "{main:?}");
    let message = main.error.as_deref().unwrap();
    half_done(message);
    assert!(
        message.starts_with("PUT apis/creator-configs-public-api/")
            && message.contains("/draft:overwrite succeeded"),
        "{message}"
    );
    assert!(message.contains("/publish did not"), "{message}");
    assert!(message.contains("409"), "{message}");
    assert!(!applied.report.succeeded());
}

#[tokio::test]
async fn a_missing_response_value_fails_the_resource_without_making_the_follow_up() {
    let env = Env::new("response-missing");
    draft_three_times(&env);
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));
    env.route(Method::Put, OVERWRITE, 200, json!({"somethingElse": 1}));
    env.route(Method::Post, PUBLISH, 200, json!({"configVersion": 4}));

    let applied = run_apply(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        bound("Main", "Main"),
    )
    .await;

    // Only the first call was made.
    env.assert_writes(&[(Method::Put, OVERWRITE)]);
    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Failed, "{main:?}");
    assert!(main.written.is_empty(), "{main:?}");
    let message = main.error.as_deref().unwrap();
    half_done(message);
    assert!(message.contains("$response:/draftHash"), "{message}");
}

// ------------------------------------------------------------------ a fresh value

#[tokio::test]
async fn a_fresh_read_that_fails_makes_no_write_and_fails_the_resource() {
    let env = Env::new("fresh-fails");
    env.route_times(Method::Get, DRAFT, 200, draft("h-plan", json!({"a": 1})), 1);
    env.route(
        Method::Get,
        DRAFT,
        500,
        json!({"errors": [{"code": 0, "message": "down"}]}),
    );
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));

    let applied = run_apply(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        bound("Main", "Main"),
    )
    .await;

    env.assert_writes(&[]);
    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Failed, "{main:?}");
    assert!(main.written.is_empty());
    let message = main.error.as_deref().unwrap();
    assert!(message.contains("$read.draft:/draftHash"), "{message}");
    assert!(message.contains("500"), "{message}");
}

#[tokio::test]
async fn a_fresh_value_that_is_missing_or_null_makes_no_write() {
    for (name, body) in [
        ("missing", json!({"entries": {"a": 1}})),
        ("null", json!({"draftHash": null, "entries": {"a": 1}})),
    ] {
        let env = Env::new(&format!("fresh-{name}"));
        env.route_times(Method::Get, DRAFT, 200, draft("h-plan", json!({"a": 1})), 1);
        env.route(Method::Get, DRAFT, 200, body);
        env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));

        let applied = run_apply(
            &env,
            &config(),
            project("Main", json!({"a": 2})),
            bound("Main", "Main"),
        )
        .await;

        env.assert_writes(&[]);
        let main = result(&applied, "configs.Main");
        assert_eq!(main.outcome, Outcome::Failed, "{name}: {main:?}");
        let message = main.error.as_deref().unwrap();
        assert!(
            message.contains("$read.draft:/draftHash"),
            "{name}: {message}"
        );
    }
}

// ------------------------------------------------------------------ items named by the project

#[tokio::test]
async fn an_unbound_label_that_reads_is_planned_as_an_update_and_bound_when_applied() {
    let env = Env::new("unbound-reads");
    draft_three_times(&env);
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));
    env.route(
        Method::Put,
        OVERWRITE,
        200,
        json!({"draftHash": "h-written"}),
    );
    env.route(Method::Post, PUBLISH, 200, json!({"configVersion": 4}));

    // The plan: an update of an item whose ID is its label.
    let planned = run_plan(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        &State::new(),
    )
    .await;
    let main = resource(&planned, "configs.Main");
    assert_eq!(main.action, Action::Update, "{main:?}");
    assert_eq!(main.id.as_deref(), Some("Main"));
    assert_eq!(main.changes.len(), 1);
    assert!(env.writes().is_empty());

    // Applied, from a fresh transport state: bound in state at the first write.
    let env = Env::new("unbound-reads-apply");
    draft_three_times(&env);
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));
    env.route(
        Method::Put,
        OVERWRITE,
        200,
        json!({"draftHash": "h-written"}),
    );
    env.route(Method::Post, PUBLISH, 200, json!({"configVersion": 4}));
    let applied = run_apply(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        State::new(),
    )
    .await;
    env.assert_writes(&[(Method::Put, OVERWRITE), (Method::Post, PUBLISH)]);
    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Updated, "{main:?}");
    assert_eq!(applied.state.resource("configs.Main").unwrap().id, "Main");
}

#[tokio::test]
async fn an_unbound_label_that_matches_is_not_bound_because_nothing_was_written() {
    let env = Env::new("unbound-same");
    env.route(Method::Get, DRAFT, 200, draft("h", json!({"a": 1})));
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));

    let applied = run_apply(
        &env,
        &config(),
        project("Main", json!({"a": 1})),
        State::new(),
    )
    .await;

    env.assert_writes(&[]);
    assert_eq!(result(&applied, "configs.Main").outcome, Outcome::Unchanged);
    assert!(applied.state.resource("configs.Main").is_none());
}

#[tokio::test]
async fn an_unbound_label_that_answers_404_is_created_and_bound_with_no_id_from_the_response() {
    let env = Env::new("unbound-404-create");
    env.route(Method::Get, DRAFT, 404, json!({"errors": []}));
    env.route(Method::Get, PUBLISHED, 404, json!({"errors": []}));
    // The response of the create has no ID in it, and none is looked for.
    env.route(Method::Put, OVERWRITE, 200, json!({"draftHash": "h-new"}));
    env.route(Method::Post, PUBLISH, 200, json!({"configVersion": 1}));

    let planned = run_plan(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        &State::new(),
    )
    .await;
    let main = resource(&planned, "configs.Main");
    assert_eq!(main.action, Action::Create, "{main:?}");
    assert_eq!(main.id.as_deref(), Some("Main"));
    assert!(env.writes().is_empty());
    // Nothing went wrong, so the 404s leave no warning behind.
    assert!(planned.warnings.is_empty(), "{:?}", planned.warnings);

    let env = Env::new("unbound-404-create-apply");
    // The plan finds the repository missing; once it is written, the read-back finds the draft.
    env.route_times(Method::Get, DRAFT, 404, json!({"errors": []}), 1);
    env.route(Method::Get, DRAFT, 200, draft("h-new", json!({"a": 2})));
    env.route(Method::Get, PUBLISHED, 404, json!({"errors": []}));
    env.route(Method::Put, OVERWRITE, 200, json!({"draftHash": "h-new"}));
    env.route(Method::Post, PUBLISH, 200, json!({"configVersion": 1}));
    let applied = run_apply(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        State::new(),
    )
    .await;

    env.assert_writes(&[(Method::Put, OVERWRITE), (Method::Post, PUBLISH)]);
    let writes = env.writes();
    // The create names the repository by its label, and the publish quotes what it returned.
    assert!(writes[0].url.contains(MAIN), "{}", writes[0].url);
    assert_eq!(body_of(&writes[0]), &json!({"entries": {"a": 2}}));
    assert_eq!(
        body_of(&writes[1]),
        &json!({"draftHash": "h-new", "deploymentStrategy": "Immediate"})
    );
    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Created, "{main:?}");
    assert_eq!(main.id.as_deref(), Some("Main"));
    assert_eq!(main.written, ["entries"]);
    assert_eq!(applied.state.resource("configs.Main").unwrap().id, "Main");
}

#[tokio::test]
async fn a_create_whose_follow_up_fails_is_still_recorded() {
    let env = Env::new("create-follow-up-recorded");
    env.route(Method::Get, DRAFT, 404, json!({"errors": []}));
    env.route(Method::Get, PUBLISHED, 404, json!({"errors": []}));
    env.route(Method::Put, OVERWRITE, 200, json!({"draftHash": "h-new"}));
    env.route(Method::Post, PUBLISH, 500, json!({"errors": []}));

    let applied = run_apply(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        State::new(),
    )
    .await;

    env.assert_writes(&[(Method::Put, OVERWRITE), (Method::Post, PUBLISH)]);
    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Failed, "{main:?}");
    assert!(main.written.is_empty(), "{main:?}");
    half_done(main.error.as_deref().unwrap());
    // The ID is the first call's, so the item is bound all the same.
    assert_eq!(main.id.as_deref(), Some("Main"));
    assert_eq!(applied.state.resource("configs.Main").unwrap().id, "Main");
}

#[tokio::test]
async fn an_unbound_label_that_answers_404_without_a_create_is_skipped_with_the_reason() {
    let env = Env::new("unbound-404-no-create");
    env.route(Method::Get, DRAFT, 404, json!({"errors": []}));
    env.route(Method::Get, PUBLISHED, 404, json!({"errors": []}));

    let planned = run_plan(
        &env,
        &config_without_create(),
        project("Main", json!({"a": 2})),
        &State::new(),
    )
    .await;
    let main = resource(&planned, "configs.Main");
    assert_eq!(main.action, Action::None, "{main:?}");
    assert!(main.changes.is_empty());
    assert_eq!(main.skipped.len(), 1, "{main:?}");
    assert_eq!(
        main.skipped[0].reason,
        "Main does not exist on Roblox, and rollout cannot create a config"
    );
    assert!(!planned.has_changes());
    assert!(planned.warnings.is_empty(), "{:?}", planned.warnings);

    // Applying it writes nothing and binds nothing.
    let env = Env::new("unbound-404-no-create-apply");
    env.route(Method::Get, DRAFT, 404, json!({"errors": []}));
    env.route(Method::Get, PUBLISHED, 404, json!({"errors": []}));
    let applied = run_apply(
        &env,
        &config_without_create(),
        project("Main", json!({"a": 2})),
        State::new(),
    )
    .await;
    env.assert_writes(&[]);
    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Unchanged);
    assert_eq!(main.skipped.len(), 1);
    assert!(applied.state.resource("configs.Main").is_none());
}

#[tokio::test]
async fn an_optional_source_failing_does_not_make_the_item_not_exist() {
    let env = Env::new("optional-fails");
    // The identifying source answers; the optional one does not.
    env.route(Method::Get, DRAFT, 404, json!({"errors": []}));
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));

    let planned = run_plan(
        &env,
        &config(),
        project("Main", json!({"a": 2})),
        &State::new(),
    )
    .await;
    let main = resource(&planned, "configs.Main");
    assert_ne!(main.action, Action::Create, "{main:?}");
    assert_eq!(main.action, Action::None);
    assert_eq!(main.id.as_deref(), Some("Main"));
    // Its property could not be compared, and says why.
    assert_eq!(main.skipped.len(), 1, "{main:?}");
    assert_eq!(main.skipped[0].name, "entries");
    assert!(main.skipped[0].reason.contains("404"), "{main:?}");
}

#[tokio::test]
async fn a_failure_that_is_not_a_404_does_not_make_the_item_not_exist() {
    for status in [403, 500] {
        let env = Env::new(&format!("identifying-{status}"));
        env.route(Method::Get, DRAFT, status, json!({"errors": []}));
        env.route(Method::Get, PUBLISHED, status, json!({"errors": []}));

        let planned = run_plan(
            &env,
            &config(),
            project("Main", json!({"a": 2})),
            &State::new(),
        )
        .await;
        let main = resource(&planned, "configs.Main");
        assert_eq!(main.action, Action::None, "{status}: {main:?}");
        assert_eq!(main.id.as_deref(), Some("Main"));
        assert!(
            planned.resources.iter().all(|r| r.action != Action::Create),
            "{status}"
        );
        // The read failed for another reason, so its warnings stay.
        assert!(!planned.warnings.is_empty(), "{status}");
    }
}

#[tokio::test]
async fn a_label_with_a_capital_and_one_with_a_hyphen_are_used_verbatim_in_the_url() {
    let env = Env::new("verbatim");
    env.route(
        Method::Get,
        "repositories/Main/draft",
        200,
        draft("h", json!({})),
    );
    env.route(
        Method::Get,
        "repositories/en-us/draft",
        200,
        draft("h", json!({})),
    );
    env.route(
        Method::Get,
        "repositories/Main",
        200,
        json!({"entries": {}}),
    );
    env.route(
        Method::Get,
        "repositories/en-us",
        200,
        json!({"entries": {}}),
    );

    let sections = json!({"configs": {"Main": {"entries": {}}, "en-us": {"entries": {}}}});
    let planned = run_plan(&env, &config(), sections, &State::new()).await;
    assert!(!planned.has_changes());
    env.assert_matched();
    let urls: Vec<String> = env.requests().into_iter().map(|r| r.url).collect();
    for expected in [
        "universes/100/repositories/Main",
        "universes/100/repositories/en-us",
    ] {
        assert!(
            urls.iter().any(|u| u.contains(expected)),
            "{expected} not in {urls:?}"
        );
    }
    assert_eq!(
        resource(&planned, "configs.en-us").id.as_deref(),
        Some("en-us")
    );
}

#[tokio::test]
async fn the_removal_of_a_bound_address_is_planned_as_before() {
    let env = Env::new("removal");
    env.route(Method::Get, DRAFT, 200, draft("h", json!({"a": 1})));
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));
    let mut state = bound("Main", "Main");
    state.bind("configs.Old", "Old");

    let planned = run_plan(&env, &config(), project("Main", json!({"a": 1})), &state).await;
    let old = resource(&planned, "configs.Old");
    assert_eq!(old.action, Action::Remove);
    assert_eq!(old.id.as_deref(), Some("Old"));
    assert_eq!(resource(&planned, "configs.Main").action, Action::None);
}

// ------------------------------------------------------------------ a kind named by the project that is listed

/// Badges are listed by Roblox; here a kind takes its items' IDs as their names.
const LISTED: &str = r#"
kind: listed
section: listed
parent: experience
id: label
list:
  op: GET badges/v1/universes/{universeId}/badges
  params: { universeId: $experience.id }
  anonymous: true
  items: /data
  id: /id
update:
  main:
    op: PATCH badges/v1/badges/{badgeId}
    params: { badgeId: $id }
    body: json
properties:
  name:
    type: string
    read: item:/name
    write: main:/name
"#;

fn listed(with_create: bool) -> Definition {
    let text = if with_create {
        LISTED.replace(
            "update:\n",
            "create:\n  op: POST badges/v1/universes/{universeId}/badges\n  params: { universeId: $experience.id }\n  body: json\nupdate:\n",
        )
    } else {
        LISTED.to_owned()
    };
    Definition::from_yaml_str(&text).unwrap()
}

fn badges() -> Value {
    json!({"data": [
        {"id": "Alpha", "name": "Old name"},
        {"id": "en-us", "name": "Same"},
    ]})
}

#[tokio::test]
async fn with_only_a_list_the_label_is_looked_for_in_it() {
    let env = Env::new("listed");
    env.route(Method::Get, "universes/100/badges", 200, badges());
    let sections = json!({"listed": {
        "Alpha": {"name": "New name"},
        "en-us": {"name": "Same"},
        "Gone": {"name": "x"},
    }});
    let planned = run_plan(&env, &listed(false), sections.clone(), &State::new()).await;
    // Found: an update. Found and the same: nothing. Not there, and no create: skipped.
    let alpha = resource(&planned, "listed.Alpha");
    assert_eq!(alpha.action, Action::Update, "{alpha:?}");
    assert_eq!(alpha.id.as_deref(), Some("Alpha"));
    assert_eq!(resource(&planned, "listed.en-us").action, Action::None);
    let gone = resource(&planned, "listed.Gone");
    assert_eq!(gone.action, Action::None);
    assert_eq!(
        gone.skipped[0].reason,
        "Gone does not exist on Roblox, and rollout cannot create a listed"
    );
    // The list was read once.
    assert_eq!(env.requests().len(), 1);

    // With a create, the one that is not there is created.
    let env = Env::new("listed-create");
    env.route(Method::Get, "universes/100/badges", 200, badges());
    let planned = run_plan(&env, &listed(true), sections, &State::new()).await;
    let gone = resource(&planned, "listed.Gone");
    assert_eq!(gone.action, Action::Create);
    assert_eq!(gone.id.as_deref(), Some("Gone"));
}

#[tokio::test]
async fn import_with_a_list_uses_each_id_as_the_label_verbatim() {
    let env = Env::new("import-listed");
    env.route(Method::Get, "universes/100/badges", 200, badges());
    let state = State::new();
    let definitions = [listed(false)];
    let imported = import(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state: &state,
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(
        imported.sections["listed"],
        json!({
            "Alpha": {"name": "Old name"},
            "en-us": {"name": "Same"},
        })
    );
    let addresses: Vec<(&str, &str)> = imported
        .bindings
        .iter()
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert_eq!(
        addresses,
        [("listed.Alpha", "Alpha"), ("listed.en-us", "en-us")]
    );
}

#[tokio::test]
async fn import_without_a_list_reads_the_items_state_already_binds() {
    let env = Env::new("import-bound");
    env.route(Method::Get, DRAFT, 200, draft("h", json!({"a": 1})));
    env.route(Method::Get, PUBLISHED, 200, json!({"entries": {"a": 1}}));
    let state = bound("Main", "Main");
    let definitions = [config()];
    let imported = import(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state: &state,
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(
        imported.sections["configs"],
        json!({"Main": {"entries": {"a": 1}}})
    );
    assert_eq!(imported.bindings.len(), 1);
    assert_eq!(imported.bindings[0].id, "Main");
    assert!(
        imported
            .skipped
            .iter()
            .any(|s| s.address == "configs" && s.property.is_none()),
        "{:?}",
        imported.skipped
    );
}

// ------------------------------------------------------------------ the first call's ID

#[tokio::test]
async fn the_id_of_a_create_still_comes_from_its_first_response() {
    // A kind that is not named by the project: the ID is in the response of the first call.
    let definition = Definition::from_yaml_str(&config_yaml(true, false)).unwrap();
    let env = Env::new("create-id");
    env.route(
        Method::Put,
        "draft:overwrite",
        200,
        json!({"draftHash": "H-1"}),
    );
    env.route(Method::Post, "/publish", 200, json!({"configVersion": 1}));
    // The read-back is of the item the first response named.
    env.route(
        Method::Get,
        "repositories/H-1/draft",
        200,
        draft("H-2", json!({"a": 2})),
    );

    let applied = run_apply(
        &env,
        &definition,
        project("anything", json!({"a": 2})),
        State::new(),
    )
    .await;

    env.assert_writes(&[(Method::Put, "draft:overwrite"), (Method::Post, "/publish")]);
    let writes = env.writes();
    assert_eq!(
        body_of(&writes[1]),
        &json!({"draftHash": "H-1", "deploymentStrategy": "Immediate"})
    );
    let made = result(&applied, "configs.anything");
    assert_eq!(made.outcome, Outcome::Created, "{made:?}");
    assert_eq!(made.id.as_deref(), Some("H-1"));
    assert_eq!(
        applied.state.resource("configs.anything").unwrap().id,
        "H-1"
    );
}

// ------------------------------------------------------------------ the built-in config, named by the project

fn builtin_config() -> Definition {
    rollout_resources::builtin_definition("config")
        .unwrap()
        .unwrap()
}

fn published_body() -> Value {
    json!({
        "entries": {"a": 1},
        "conditionalRules": {"rules": [], "rulesOrder": []},
        "metadata": {"configVersion": 3},
    })
}

/// No request used anything but the label.
fn assert_only_label_used(env: &Env, wrong: &str) {
    for request in env.requests() {
        assert!(
            !request.url.contains(wrong),
            "{} used the ID state holds",
            request.url
        );
    }
}

#[tokio::test]
async fn a_bound_config_is_planned_and_applied_by_its_label_whatever_state_holds() {
    let env = Env::new("label-wins-plan");
    env.route(Method::Get, PUBLISHED, 200, published_body());
    let mut state = bound("Main", "wrong-id");
    state.bind("configs.Old", "also-wrong");
    // The project sets both of the two properties that are written together.
    let planned = run_plan(
        &env,
        &builtin_config(),
        json!({"configs": {"Main": {
            "entries": {"a": 2},
            "conditionalRules": {"rules": [], "rulesOrder": []}
        }}}),
        &state,
    )
    .await;
    let main = resource(&planned, "configs.Main");
    assert_eq!(main.action, Action::Update, "{main:?}");
    assert_eq!(main.id.as_deref(), Some("Main"));
    // State still says rollout manages the old one, so taking it out of the project is a removal,
    // and the removal is of the item its label names.
    let old = resource(&planned, "configs.Old");
    assert_eq!(old.action, Action::Remove);
    assert_eq!(old.id.as_deref(), Some("Old"));
    assert_only_label_used(&env, "wrong-id");

    let env = Env::new("label-wins-apply");
    env.route(Method::Get, PUBLISHED, 200, published_body());
    env.route(Method::Put, OVERWRITE, 200, json!({"draftHash": "h"}));
    env.route(Method::Post, PUBLISH, 200, json!({"configVersion": 4}));
    let applied = run_apply(
        &env,
        &builtin_config(),
        json!({"configs": {"Main": {
            "entries": {"a": 2},
            "conditionalRules": {"rules": [], "rulesOrder": []}
        }}}),
        bound("Main", "wrong-id"),
    )
    .await;
    env.assert_writes(&[(Method::Put, OVERWRITE), (Method::Post, PUBLISH)]);
    assert_only_label_used(&env, "wrong-id");
    let main = result(&applied, "configs.Main");
    assert_eq!(main.outcome, Outcome::Updated, "{main:?}");
    assert_eq!(main.id.as_deref(), Some("Main"));
}

#[tokio::test]
async fn import_reads_a_bound_config_by_its_label_whatever_state_holds() {
    let env = Env::new("label-wins-import");
    env.route(Method::Get, PUBLISHED, 200, published_body());
    let state = bound("Main", "wrong-id");
    let definitions = [builtin_config()];
    let imported = import(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state: &state,
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap();
    assert_only_label_used(&env, "wrong-id");
    assert_eq!(imported.bindings.len(), 1);
    assert_eq!(imported.bindings[0].address, "configs.Main");
    assert_eq!(imported.bindings[0].id, "Main");
    assert_eq!(
        imported.sections["configs"]["Main"]["entries"],
        json!({"a": 1})
    );
}

// ------------------------------------------------------------------ a bound item Roblox no longer has

#[tokio::test]
async fn a_config_that_answers_404_is_a_create_only_when_its_revision_list_agrees() {
    // Round 53 (replacing round 52's rule for a bound config): a config cannot be unpublished, so a 404 for one that has a
    // published revision is not believed, whether or not the state binds it. Nothing is offered, and the plan says so as a
    // held write, with no warning. A 404 whose revision list answers 404 or lists none is a create, bound or not.
    let revision = json!({"revisions": [{"repository": "Main", "revisionId": "5", "version": 1}]});
    for (name, state) in [("bound", bound("Main", "Main")), ("unbound", State::new())] {
        let env = Env::new("404-contradicted");
        env.route(Method::Get, "/revisions", 200, revision.clone());
        env.route(Method::Get, PUBLISHED, 404, json!({"errors": []}));
        let planned = run_plan(
            &env,
            &builtin_config(),
            project("Main", json!({"a": 2})),
            &state,
        )
        .await;
        let main = resource(&planned, "configs.Main");
        assert_eq!(main.action, Action::None, "{name}: {main:?}");
        assert!(main.changes.is_empty(), "{name}: {main:?}");
        let sentence = "Roblox answered 404 for configs.Main, but its revision list shows a published revision; run again";
        assert!(
            main.skipped.iter().any(|s| s.reason == sentence),
            "{name}: {main:?}"
        );
        assert!(
            main.notes
                .iter()
                .any(|n| n.name == crate::plan::HELD_WRITE_NOTE && n.text.starts_with(sentence)),
            "{name}: {main:?}"
        );
        assert!(
            planned.warnings.is_empty(),
            "{name}: {:?}",
            planned.warnings
        );
        assert!(env.writes().is_empty());
    }
    // A revision list that agrees (404, or a 200 with no revision): a create, bound or not, and no warning.
    for (name, state, answer) in [
        (
            "bound, 404",
            bound("Main", "Main"),
            (404, json!({"errors": []})),
        ),
        ("unbound, 404", State::new(), (404, json!({"errors": []}))),
        (
            "bound, none",
            bound("Main", "Main"),
            (200, json!({"revisions": []})),
        ),
        ("unbound, none", State::new(), (200, json!({}))),
    ] {
        let env = Env::new("404-agreed");
        env.route(Method::Get, "/revisions", answer.0, answer.1);
        env.route(Method::Get, PUBLISHED, 404, json!({"errors": []}));
        let planned = run_plan(
            &env,
            &builtin_config(),
            project("Main", json!({"a": 2})),
            &state,
        )
        .await;
        assert_eq!(
            resource(&planned, "configs.Main").action,
            Action::Create,
            "{name}"
        );
        assert!(planned.warnings.is_empty(), "{name}");
    }
}

#[tokio::test]
async fn a_bound_config_that_answers_500_is_unreadable_as_before() {
    let env = Env::new("bound-500");
    env.route(Method::Get, PUBLISHED, 500, json!({"errors": []}));
    let planned = run_plan(
        &env,
        &builtin_config(),
        project("Main", json!({"a": 2})),
        &bound("Main", "Main"),
    )
    .await;
    let main = resource(&planned, "configs.Main");
    assert_eq!(main.action, Action::None, "{main:?}");
    assert_eq!(main.skipped.len(), 1, "{main:?}");
    assert!(!planned.warnings.is_empty());
    assert!(planned.resources.iter().all(|r| r.action != Action::Create));
}

// ------------------------------------------------------------------ import reads what the project names

async fn import_in(
    env: &Env,
    definitions: &[Definition],
    state: &State,
    sections: Value,
) -> crate::ImportResult {
    let sections: Map<String, Value> = sections.as_object().cloned().unwrap();
    crate::import_in_project(
        &env.client,
        &ImportInput {
            definitions,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state,
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
        &sections,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn import_reads_a_repository_the_project_names_and_state_does_not_bind() {
    let env = Env::new("import-named");
    env.route(Method::Get, PUBLISHED, 200, published_body());
    let named = json!({"configs": {"Main": {}}});
    let imported = import_in(&env, &[builtin_config()], &State::new(), named).await;
    assert_eq!(
        imported.sections["configs"]["Main"]["entries"],
        json!({"a": 1})
    );
    assert_eq!(imported.bindings.len(), 1);
    assert_eq!(imported.bindings[0].address, "configs.Main");
    assert_eq!(imported.bindings[0].id, "Main");
    let kind_skip = imported
        .skipped
        .iter()
        .find(|s| s.address == "configs" && s.property.is_none())
        .unwrap();
    assert_eq!(
        kind_skip.reason,
        "Roblox cannot list these. Name one in rollout.yml, and rollout import reads it."
    );
}

#[tokio::test]
async fn import_leaves_a_named_repository_that_answers_404_alone() {
    let env = Env::new("import-named-404");
    env.route(Method::Get, PUBLISHED, 404, json!({"errors": []}));
    let named = json!({"configs": {"Main": {}}});
    let imported = import_in(&env, &[builtin_config()], &State::new(), named).await;
    assert!(imported.bindings.is_empty(), "{:?}", imported.bindings);
    assert!(!imported.sections.contains_key("configs"));
    assert!(
        imported.skipped.iter().any(|s| s.address == "configs.Main"
            && s.property.is_none()
            && s.reason.contains("not on Roblox yet")),
        "{:?}",
        imported.skipped
    );
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
}

#[tokio::test]
async fn import_does_not_read_an_asset_the_project_names_and_state_does_not_bind() {
    let asset = rollout_resources::builtin_definition("asset")
        .unwrap()
        .unwrap();
    let env = Env::new("import-asset-named");
    let named = json!({"assets": {"logo": {}}});
    let imported = import_in(&env, &[asset], &State::new(), named).await;
    // Nothing was requested, and nothing came of the asset.
    assert!(env.requests().is_empty(), "{:?}", env.requests());
    assert!(imported.bindings.is_empty());
    let reasons: Vec<&str> = imported.skipped.iter().map(|s| s.reason.as_str()).collect();
    assert_eq!(
        reasons,
        [
            "Roblox cannot list these; rollout knows only the ones in its state. Adopt one with rollout state bind."
        ]
    );
}

#[tokio::test]
async fn a_project_that_sets_only_the_entries_sends_the_live_rules_with_them() {
    let env = Env::new("whole-config-entries-only");
    env.route(
        Method::Get,
        PUBLISHED,
        200,
        json!({
            "entries": {"a": 1},
            "conditionalRules": {"rules": {"r": {"x": 1}}, "rulesOrder": ["r"]},
            "metadata": {"configVersion": 3},
        }),
    );
    env.route(Method::Put, OVERWRITE, 200, json!({"draftHash": "h"}));
    env.route(Method::Post, PUBLISH, 200, json!({"configVersion": 4}));
    let project = json!({"configs": {"Main": {"entries": {"a": 2}}}});
    let planned = run_plan(
        &env,
        &builtin_config(),
        project.clone(),
        &bound("Main", "Main"),
    )
    .await;
    let main = resource(&planned, "configs.Main");
    assert_eq!(main.action, Action::Update, "{main:?}");
    assert!(main.skipped.is_empty(), "{:?}", main.skipped);
    let _ = run_apply(&env, &builtin_config(), project, bound("Main", "Main")).await;
    let put = env
        .writes()
        .into_iter()
        .find(|r| r.method == Method::Put)
        .unwrap();
    assert_eq!(
        body_of(&put),
        &json!({
            "entries": {"a": 2},
            "conditionalRules": {"rules": {"r": {"x": 1}}, "rulesOrder": ["r"]}
        })
    );
}
