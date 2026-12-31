//! Tests for waiting for an operation, a JSON document in a form field, kinds Roblox cannot list,
//! and importing a file from a URL the item already carries, through the engine. The kind is an
//! uploaded asset over real operations of the embedded spec. Every client is over a
//! `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection or sleep. Every test that applies checks that each request that is not a GET is one
//! it expected. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, Clock, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{FileBinding, MemoryStore, State, StateStore};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, apply_to_state, import};
use crate::plan::{Action, Plan, PlanInput};
use crate::testing::{RoutedClient, plan, routed_client_with_clock};

/// An uploaded asset: a form with a `request` document and a `fileContent` file, an operation to
/// wait for, and no list.
const ASSET: &str = r#"
kind: asset
section: assets
read:
  main:
    op: GET apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
create:
  op: POST apis/assets/v1/assets
  body: multipart
  fixed:
    /request/assetType: Decal
  wait:
    op: GET apis/assets/v1/operations/{operationId}
    operation: /operationId
    param: operationId
    done: /done
    failed: /error/message
  id: /response/assetId
update:
  main:
    op: PATCH apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
    body: multipart
    mask: updateMask
    wait:
      op: GET apis/assets/v1/operations/{operationId}
      operation: /operationId
      param: operationId
      done: /done
      failed: /error/message
    identity: /response/revisionId
properties:
  name:
    type: string
    read: main:/displayName
    write: [create:/request/displayName, main:/request/displayName]
  file:
    type: file
    extension: png
    read: main:/revisionId
    write: [create:/fileContent, main:/fileContent]
"#;

/// The same kind with no file, for the tests that only care about listing.
const NAMED: &str = r#"
kind: asset
section: assets
read:
  main:
    op: GET apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
create:
  op: POST apis/assets/v1/assets
  body: multipart
  wait:
    op: GET apis/assets/v1/operations/{operationId}
    operation: /operationId
    param: operationId
    done: /done
    failed: /error/message
  id: /response/assetId
update:
  main:
    op: PATCH apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
    body: multipart
    mask: updateMask
    wait:
      op: GET apis/assets/v1/operations/{operationId}
      operation: /operationId
      param: operationId
      done: /done
properties:
  name:
    type: string
    read: main:/displayName
    write: [create:/request/displayName, main:/request/displayName]
  file:
    type: file
    extension: png
    read: main:/revisionId
    write: [create:/fileContent, main:/fileContent]
"#;

const READ_555: &str = "assets/v1/assets/555";
const POST_ASSETS: &str = "assets/v1/assets";
const OP1: &str = "operations/op-1";
const OP2: &str = "operations/op-2";

fn asset() -> Definition {
    Definition::from_yaml_str(ASSET).unwrap()
}

fn named() -> Definition {
    Definition::from_yaml_str(NAMED).unwrap()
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
        .join("../../target/w-engine-asset-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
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

    fn file(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.dir.join(name), bytes).unwrap();
    }

    fn get(&self, fragment: &str, status: u16, body: Value) {
        self.transport
            .route_json(Method::Get, fragment, status, body);
    }

    fn get_times(&self, fragment: &str, status: u16, body: Value, times: usize) {
        self.transport
            .route_json_times(Method::Get, fragment, status, body, times);
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    /// `METHOD fragment` of every request, in order.
    fn sequence(&self) -> Vec<String> {
        let fragments = [OP1, OP2, READ_555, "assets/v1/assets/888", POST_ASSETS];
        self.requests()
            .iter()
            .map(|r| {
                let which = fragments
                    .iter()
                    .find(|f| r.url.contains(*f))
                    .copied()
                    .unwrap_or("?");
                format!("{} {which}", r.method)
            })
            .collect()
    }

    fn count(&self, fragment: &str) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.url.contains(fragment))
            .count()
    }

    /// Every request that is not a GET is one of these, in order, and none matched no route.
    fn assert_writes(&self, expected: &[(Method, &str)]) {
        let writes: Vec<HttpRequest> = self
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect();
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

    /// The text of a form body.
    fn form(&self, request: &HttpRequest) -> String {
        match request.body.as_ref().unwrap() {
            Body::Bytes { data, .. } => String::from_utf8_lossy(data).into_owned(),
            other => panic!("expected a form, found {other:?}"),
        }
    }

    fn slept(&self) -> Vec<u64> {
        self.clock.sleeps().iter().map(Duration::as_secs).collect()
    }
}

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply(env: &Env, definition: Definition, project: Value, state: State) -> Applied {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    let definitions = [definition];
    let input = ApplyInput {
        definitions: &definitions,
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
    // The lock is released on every path.
    assert_eq!(store.read_lock().await.unwrap(), None);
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

async fn run_plan(env: &Env, definition: Definition, project: Value, state: &State) -> Plan {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    plan(
        &env.client,
        &PlanInput {
            definitions: &[definition],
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

fn logo_project() -> Value {
    json!({"assets": {"logo": {"name": "Logo", "file": "logo.png"}}})
}

/// An operation that is not finished.
fn pending(id: &str) -> Value {
    json!({"path": format!("operations/{id}"), "operationId": id, "done": false})
}

/// An operation that finished, with the asset it made.
fn finished(id: &str, asset: &str, revision: &str) -> Value {
    json!({
        "path": format!("operations/{id}"),
        "operationId": id,
        "done": true,
        "error": null,
        "response": {"assetId": asset, "revisionId": revision, "displayName": "Logo"}
    })
}

fn asset_read(asset: &str, name: &str, revision: &str) -> Value {
    json!({"assetId": asset, "displayName": name, "revisionId": revision})
}

// ------------------------------------------------------------------ waiting: a create

#[tokio::test]
async fn a_create_that_returns_an_operation_waits_then_binds_the_id_from_the_final_response() {
    let env = Env::new("create-waits");
    env.file("logo.png", b"logo bytes");
    env.transport
        .route_json(Method::Post, POST_ASSETS, 200, pending("op-1"));
    env.get_times(OP1, 200, pending("op-1"), 1);
    env.get(OP1, 200, finished("op-1", "555", "1"));
    env.get(READ_555, 200, asset_read("555", "Logo", "1"));

    let applied = run_apply(&env, asset(), logo_project(), State::new()).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Created, "{:?}", logo.error);
    assert_eq!(logo.id.as_deref(), Some("555"));
    let bound = applied.state.resource("assets.logo").unwrap();
    assert_eq!(bound.id, "555");
    // The file's identity is the revision the asset reads back as.
    assert_eq!(bound.files.get("file").unwrap().remote_id, "1");
    assert!(logo.unconfirmed.is_empty(), "{:?}", logo.unconfirmed);
    // The write, then the progress calls, then the read-back.
    assert_eq!(
        env.sequence(),
        [
            "POST assets/v1/assets",
            "GET operations/op-1",
            "GET operations/op-1",
            "GET assets/v1/assets/555",
        ]
    );
    // The clock was advanced by the waits, and nothing really slept.
    assert_eq!(env.slept(), [1, 2]);
    assert_eq!(env.clock.now(), Duration::from_secs(3));
    env.assert_writes(&[(Method::Post, POST_ASSETS)]);

    // The form carried the `request` document as one compact JSON field, and the file.
    let post = &env.requests()[0];
    let form = env.form(post);
    assert!(
        form.contains(r#"{"assetType":"Decal","displayName":"Logo"}"#),
        "{form}"
    );
    assert!(form.contains(r#"name="request""#), "{form}");
    assert!(form.contains(r#"name="fileContent""#), "{form}");
    assert!(form.contains("logo bytes"), "{form}");
}

#[tokio::test]
async fn a_write_whose_own_response_is_already_done_makes_no_progress_call() {
    let env = Env::new("already-done");
    env.file("logo.png", b"logo bytes");
    env.transport
        .route_json(Method::Post, POST_ASSETS, 200, finished("op-1", "555", "1"));
    env.get(READ_555, 200, asset_read("555", "Logo", "1"));

    let applied = run_apply(&env, asset(), logo_project(), State::new()).await;

    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Created);
    assert_eq!(applied.state.resource("assets.logo").unwrap().id, "555");
    assert_eq!(env.count("operations/"), 0);
    assert!(env.clock.sleeps().is_empty());
    env.assert_writes(&[(Method::Post, POST_ASSETS)]);
}

#[tokio::test]
async fn a_failed_operation_fails_the_write_with_roblox_reason_and_binds_nothing() {
    let env = Env::new("operation-failed");
    env.file("logo.png", b"logo bytes");
    env.transport
        .route_json(Method::Post, POST_ASSETS, 200, pending("op-1"));
    env.get(
        OP1,
        200,
        json!({
            "operationId": "op-1",
            "done": true,
            "error": {"code": "INVALID_ARGUMENT", "message": "The image was rejected by moderation"}
        }),
    );

    let applied = run_apply(&env, asset(), logo_project(), State::new()).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    let error = logo.error.as_deref().unwrap();
    assert!(
        error.contains("The image was rejected by moderation"),
        "{error}"
    );
    assert!(error.contains("op-1"), "{error}");
    assert!(applied.state.resource("assets.logo").is_none());
    assert_eq!(logo.id, None);
    assert_eq!(env.slept(), [1]);
    env.assert_writes(&[(Method::Post, POST_ASSETS)]);
}

#[tokio::test]
async fn a_write_that_is_done_and_failed_at_once_fails_without_a_progress_call() {
    let env = Env::new("done-and-failed");
    env.file("logo.png", b"logo bytes");
    env.transport.route_json(
        Method::Post,
        POST_ASSETS,
        200,
        json!({"done": true, "error": {"message": "Quota exceeded"}}),
    );

    let applied = run_apply(&env, asset(), logo_project(), State::new()).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert!(logo.error.as_deref().unwrap().contains("Quota exceeded"));
    assert_eq!(env.count("operations/"), 0);
    assert!(applied.state.resource("assets.logo").is_none());
}

#[tokio::test]
async fn a_response_that_names_no_operation_fails_the_write_and_binds_nothing() {
    let env = Env::new("no-operation");
    env.file("logo.png", b"logo bytes");
    env.transport.route_json(
        Method::Post,
        POST_ASSETS,
        200,
        json!({"path": null, "operationId": null, "done": false}),
    );

    let applied = run_apply(&env, asset(), logo_project(), State::new()).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    let error = logo.error.as_deref().unwrap();
    assert!(error.contains("named no operation"), "{error}");
    assert!(applied.state.resource("assets.logo").is_none());
    assert_eq!(env.count("operations/"), 0);
    assert!(env.clock.sleeps().is_empty());
    env.assert_writes(&[(Method::Post, POST_ASSETS)]);
}

#[tokio::test]
async fn an_operation_that_never_finishes_fails_after_five_minutes_with_its_id() {
    let env = Env::new("never-done");
    env.file("logo.png", b"logo bytes");
    env.transport
        .route_json(Method::Post, POST_ASSETS, 200, pending("op-1"));
    env.get(OP1, 200, pending("op-1"));

    let applied = run_apply(&env, asset(), logo_project(), State::new()).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    let error = logo.error.as_deref().unwrap();
    assert!(error.contains("op-1"), "{error}");
    assert!(
        error.contains("had not finished after 5 minutes"),
        "{error}"
    );
    assert!(error.contains("rollout state bind"), "{error}");
    assert!(applied.state.resource("assets.logo").is_none());
    assert_eq!(logo.id, None);

    // 1, 2, 4 and 8 seconds, then every 15, until five minutes of waiting have passed: 23 calls.
    let slept = env.slept();
    assert_eq!(&slept[..5], [1, 2, 4, 8, 15]);
    assert!(slept[4..].iter().all(|s| *s == 15), "{slept:?}");
    assert_eq!(slept.len(), 23);
    assert_eq!(slept.iter().sum::<u64>(), 300);
    assert_eq!(env.clock.now(), Duration::from_secs(300));
    assert_eq!(env.count(OP1), 23);
    env.assert_writes(&[(Method::Post, POST_ASSETS)]);
}

#[tokio::test]
async fn a_progress_call_that_answers_500_once_is_asked_again() {
    let env = Env::new("progress-500");
    env.file("logo.png", b"logo bytes");
    env.transport
        .route_json(Method::Post, POST_ASSETS, 200, pending("op-1"));
    env.get_times(OP1, 500, json!({"message": "try later"}), 1);
    env.get(OP1, 200, finished("op-1", "555", "1"));
    env.get(READ_555, 200, asset_read("555", "Logo", "1"));

    let applied = run_apply(&env, asset(), logo_project(), State::new()).await;

    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Created);
    assert_eq!(applied.state.resource("assets.logo").unwrap().id, "555");
    assert_eq!(env.count(OP1), 2);
    assert_eq!(env.slept(), [1, 2]);
    env.assert_writes(&[(Method::Post, POST_ASSETS)]);
}

#[tokio::test]
async fn a_progress_call_that_fails_for_good_stops_the_wait_and_names_the_operation() {
    let env = Env::new("progress-404");
    env.file("logo.png", b"logo bytes");
    env.transport
        .route_json(Method::Post, POST_ASSETS, 200, pending("op-1"));
    env.get(OP1, 404, json!({"message": "no such operation"}));

    let applied = run_apply(&env, asset(), logo_project(), State::new()).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    let error = logo.error.as_deref().unwrap();
    assert!(error.contains("op-1"), "{error}");
    assert!(error.contains("404"), "{error}");
    assert_eq!(env.count(OP1), 1);
    assert_eq!(env.slept(), [1]);
    assert!(applied.state.resource("assets.logo").is_none());
}

// ------------------------------------------------------------------ waiting: an update

#[tokio::test]
async fn an_update_with_a_wait_takes_the_identity_from_the_final_response() {
    let env = Env::new("update-waits");
    env.file("logo.png", b"new logo bytes");
    let mut state = State::new();
    state.bind("assets.logo", "555");
    assert!(state.bind_file(
        "assets.logo",
        "file",
        FileBinding::new("old-hash", "3", false)
    ));
    // The plan reads the asset as it was; the read-back after the write sees what it became.
    env.get_times(READ_555, 200, asset_read("555", "Old name", "3"), 1);
    env.get(READ_555, 200, asset_read("555", "Logo", "7"));
    // The write's own response carries a revision too, which must not be the one recorded.
    env.transport.route_json(
        Method::Patch,
        READ_555,
        200,
        json!({
            "operationId": "op-2",
            "done": false,
            "response": {"revisionId": "wrong"}
        }),
    );
    env.get_times(OP2, 200, pending("op-2"), 1);
    env.get(
        OP2,
        200,
        json!({
            "operationId": "op-2",
            "done": true,
            "error": null,
            "response": {"assetId": "555", "revisionId": "7"}
        }),
    );

    let applied = run_apply(&env, asset(), logo_project(), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Updated, "{:?}", logo.error);
    let binding = applied
        .state
        .resource("assets.logo")
        .unwrap()
        .files
        .get("file")
        .unwrap()
        .clone();
    assert_eq!(binding.remote_id, "7");
    assert_ne!(binding.sha256, "old-hash");
    assert_eq!(applied.state.resource("assets.logo").unwrap().id, "555");
    assert_eq!(env.slept(), [1, 2]);
    env.assert_writes(&[(Method::Patch, READ_555)]);
    let patch = env
        .requests()
        .into_iter()
        .find(|r| r.method == Method::Patch)
        .unwrap();
    // The mask lists what was written inside the document.
    assert!(
        patch.url.contains("updateMask=displayName"),
        "{}",
        patch.url
    );
    let form = env.form(&patch);
    assert!(form.contains(r#"{"displayName":"Logo"}"#), "{form}");
    // The write, then its progress calls, in that order.
    let sequence = env.sequence();
    let write = sequence
        .iter()
        .position(|s| s.starts_with("PATCH"))
        .unwrap();
    let polls: Vec<usize> = sequence
        .iter()
        .enumerate()
        .filter(|(_, s)| s.contains("operations/op-2"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(polls.len(), 2);
    assert!(polls.iter().all(|i| *i > write), "{sequence:?}");
}

// ------------------------------------------------------------- kinds Roblox cannot list

fn named_state() -> State {
    let mut state = State::new();
    state.bind("assets.logo", "555");
    state.bind("assets.old", "999");
    state
}

#[tokio::test]
async fn a_kind_with_no_list_is_planned_from_the_project_and_state_without_listing() {
    let env = Env::new("nolist-plan");
    env.file("banner.png", b"banner");
    env.get(READ_555, 200, asset_read("555", "Old name", "1"));
    let project = json!({"assets": {
        "logo": {"name": "Logo"},
        "banner": {"name": "Banner", "file": "banner.png"}
    }});

    let planned = run_plan(&env, named(), project, &named_state()).await;

    let action = |address: &str| {
        planned
            .resources
            .iter()
            .find(|r| r.address == address)
            .map(|r| (r.action, r.id.clone()))
    };
    // Bound: read by its ID and compared.
    assert_eq!(
        action("assets.logo"),
        Some((Action::Update, Some("555".into())))
    );
    let logo = &planned
        .resources
        .iter()
        .find(|r| r.address == "assets.logo")
        .unwrap();
    assert_eq!(logo.changes[0].name, "name");
    assert_eq!(logo.changes[0].from, Some(json!("Old name")));
    // Not bound: a create. In state and not in the project: a removal.
    assert_eq!(action("assets.banner"), Some((Action::Create, None)));
    assert_eq!(
        action("assets.old"),
        Some((Action::Remove, Some("999".into())))
    );
    // Only the bound item was read, by its ID: nothing asked Roblox for a list.
    let urls: Vec<String> = env.requests().iter().map(|r| r.url.clone()).collect();
    assert_eq!(urls.len(), 1, "{urls:?}");
    assert!(urls[0].contains(READ_555), "{urls:?}");
    assert!(env.transport.unmatched().is_empty());
}

#[tokio::test]
async fn a_kind_with_no_list_applies_a_create_an_update_and_a_removal_without_listing() {
    let env = Env::new("nolist-apply");
    env.file("banner.png", b"banner");
    env.get(READ_555, 200, asset_read("555", "Old name", "1"));
    env.get(
        "assets/v1/assets/888",
        200,
        asset_read("888", "Banner", "1"),
    );
    // The update's confirmation reads the new name.
    env.transport.route_json(
        Method::Patch,
        READ_555,
        200,
        json!({"operationId": "op-2", "done": true, "response": {"assetId": "555"}}),
    );
    env.transport.route_json(
        Method::Post,
        POST_ASSETS,
        200,
        json!({"operationId": "op-3", "done": true, "response": {"assetId": "888"}}),
    );
    let project = json!({"assets": {
        "logo": {"name": "Logo"},
        "banner": {"name": "Banner", "file": "banner.png"}
    }});

    let applied = run_apply(&env, named(), project, named_state()).await;

    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Updated);
    assert_eq!(result(&applied, "assets.banner").outcome, Outcome::Created);
    assert_eq!(result(&applied, "assets.old").outcome, Outcome::Removed);
    assert_eq!(applied.state.resource("assets.banner").unwrap().id, "888");
    assert!(applied.state.resource("assets.old").is_none());
    assert_eq!(applied.state.resource("assets.logo").unwrap().id, "555");
    // Writes: the update and the create only; the removal only drops it from state.
    env.assert_writes(&[(Method::Patch, READ_555), (Method::Post, POST_ASSETS)]);
    // Every GET names an item by its ID; none is a list of assets.
    for request in env.requests() {
        if request.method == Method::Get {
            assert!(
                request.url.contains("assets/v1/assets/"),
                "{} looks like a list",
                request.url
            );
        }
    }
    assert!(env.clock.sleeps().is_empty());
}

fn import_input<'a>(
    env: &'a Env,
    definitions: &'a [Definition],
    state: &'a State,
    download_files: bool,
) -> ImportInput<'a> {
    ImportInput {
        definitions,
        universe: "100",
        project_dir: &env.dir,
        other_tables: &[],
        unknown_tables: &[],
        state,
        options: ImportOptions {
            download_files,
            overwrite_files: false,
        },
    }
}

const CANNOT_LIST: &str = "Roblox cannot list these; rollout knows only the ones in its state. Adopt one with rollout state bind.";

#[tokio::test]
async fn import_reads_the_bound_items_of_a_kind_with_no_list_and_notes_that_nothing_is_discovered()
{
    let env = Env::new("nolist-import");
    env.get(READ_555, 200, asset_read("555", "Logo", "1"));
    env.get("assets/v1/assets/999", 200, asset_read("999", "Old", "1"));
    let definitions = [named()];
    let state = named_state();

    let imported: ImportResult = import(
        &env.client,
        &import_input(&env, &definitions, &state, false),
    )
    .await
    .unwrap();

    assert_eq!(
        imported.sections.get("assets"),
        Some(&json!({"logo": {"name": "Logo"}, "old": {"name": "Old"}}))
    );
    let bound: Vec<(&str, &str)> = imported
        .bindings
        .iter()
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert_eq!(bound, [("assets.logo", "555"), ("assets.old", "999")]);
    let kind_skips: Vec<_> = imported
        .skipped
        .iter()
        .filter(|s| s.property.is_none())
        .collect();
    assert_eq!(kind_skips.len(), 1);
    assert_eq!(kind_skips[0].address, "assets");
    assert_eq!(kind_skips[0].reason, CANNOT_LIST);
    // Nothing was listed: only the two items were read, each by its ID.
    let urls: Vec<String> = env.requests().iter().map(|r| r.url.clone()).collect();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(
        urls.iter().all(|u| u.contains("assets/v1/assets/")),
        "{urls:?}"
    );
    assert!(env.transport.unmatched().is_empty());
}

#[tokio::test]
async fn import_with_nothing_bound_finds_nothing_and_says_so_once() {
    let env = Env::new("nolist-import-empty");
    let definitions = [named()];
    let state = State::new();
    let imported = import(
        &env.client,
        &import_input(&env, &definitions, &state, false),
    )
    .await
    .unwrap();
    assert!(imported.sections.get("assets").is_none());
    assert!(imported.bindings.is_empty());
    assert_eq!(imported.skipped.len(), 1);
    assert_eq!(imported.skipped[0].property, None);
    assert_eq!(imported.skipped[0].reason, CANNOT_LIST);
    assert!(env.requests().is_empty());
}

// --------------------------------------------- importing a file from a URL the item carries

const THUMBNAILS: &str = r#"
kind: thumbnail
section: thumbnails
parent: experience
label:
  from: item:/mediaAssetAltText
list:
  op: GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images
  params: { gameId: $experience.id }
  items: /data/[languageCode=en-us]/mediaAssets
  id: /mediaAssetId
properties:
  image:
    type: file
    read: item:/mediaAssetId
    extension: png
    import:
      - op: GET apis/asset-delivery-api/v1/assetId/{assetId}
        params: { assetId: $value }
        location: /location
      - url: item:/mediaAssetUrl
        lossy: true
  altText:
    type: string
    read: item:/mediaAssetAltText
"#;

const THUMB_URL: &str = "https://c0.rbxcdn.com/thumb-10";
const FULL_URL: &str = "https://c0.rbxcdn.com/full-10";

fn thumbnail_list(url: Value) -> Value {
    json!({"data": [{
        "languageCode": "en-us",
        "mediaAssets": [{
            "mediaAssetId": "10",
            "mediaAssetUrl": url,
            "mediaAssetAltText": "Hero"
        }]
    }]})
}

#[tokio::test]
async fn an_import_takes_the_file_from_the_items_url_when_the_first_entry_fails() {
    let env = Env::new("url-import");
    env.get(
        "game-thumbnails/games/100/images",
        200,
        thumbnail_list(json!(THUMB_URL)),
    );
    env.get(
        "asset-delivery-api/v1/assetId/10",
        404,
        json!({"message": "not found"}),
    );
    env.transport.route_bytes(
        Method::Get,
        "c0.rbxcdn.com/thumb-10",
        200,
        vec![("content-type".to_owned(), "image/png".to_owned())],
        b"thumbnail bytes".to_vec(),
    );
    let definitions = [Definition::from_yaml_str(THUMBNAILS).unwrap()];
    let mut state = State::new();

    let imported = import(&env.client, &import_input(&env, &definitions, &state, true))
        .await
        .unwrap();

    assert_eq!(imported.files.len(), 1, "{:?}", imported.skipped);
    let file = &imported.files[0];
    assert_eq!(file.address, "thumbnails.hero");
    assert_eq!(file.property, "image");
    assert_eq!(file.remote_id, "10");
    assert_eq!(file.bytes, 15);
    // The entry says the copy is lossy, and the binding records it.
    assert!(file.lossy);
    assert_eq!(
        std::fs::read(env.dir.join(&file.path)).unwrap(),
        b"thumbnail bytes"
    );
    apply_to_state(&mut state, &imported);
    let binding = state
        .resource("thumbnails.hero")
        .unwrap()
        .files
        .get("image")
        .unwrap();
    assert!(binding.lossy);
    assert_eq!(binding.remote_id, "10");
    // The download carried no credential.
    let download = env
        .requests()
        .into_iter()
        .find(|r| r.url.contains("c0.rbxcdn.com"))
        .unwrap();
    for (name, _) in &download.headers {
        assert!(
            !name.eq_ignore_ascii_case("x-api-key") && !name.eq_ignore_ascii_case("cookie"),
            "{name}"
        );
    }
    assert!(env.requests().iter().all(|r| r.method == Method::Get));
}

#[tokio::test]
async fn an_entry_whose_url_the_item_does_not_give_is_skipped_and_the_next_is_tried() {
    let env = Env::new("url-missing");
    env.get(
        "game-thumbnails/games/100/images",
        200,
        thumbnail_list(Value::Null),
    );
    env.get(
        "asset-delivery-api/v1/assetId/10",
        200,
        json!({"location": FULL_URL}),
    );
    env.transport.route_bytes(
        Method::Get,
        "c0.rbxcdn.com/full-10",
        200,
        Vec::new(),
        b"full bytes".to_vec(),
    );
    // The same kind with the URL entry first.
    let text = THUMBNAILS.replace(
        "      - op: GET apis/asset-delivery-api/v1/assetId/{assetId}\n        params: { assetId: $value }\n        location: /location\n      - url: item:/mediaAssetUrl\n        lossy: true\n",
        "      - url: item:/mediaAssetUrl\n        lossy: true\n      - op: GET apis/asset-delivery-api/v1/assetId/{assetId}\n        params: { assetId: $value }\n        location: /location\n",
    );
    assert_ne!(text, THUMBNAILS);
    let definitions = [Definition::from_yaml_str(&text).unwrap()];
    let state = State::new();

    let imported = import(&env.client, &import_input(&env, &definitions, &state, true))
        .await
        .unwrap();

    assert_eq!(imported.files.len(), 1, "{:?}", imported.skipped);
    // The entry that took the file was the second, which is not marked lossy.
    assert!(!imported.files[0].lossy);
    assert_eq!(
        std::fs::read(env.dir.join(&imported.files[0].path)).unwrap(),
        b"full bytes"
    );
    // Nothing was downloaded from a URL the item did not give.
    assert_eq!(env.count("thumb-10"), 0);
}

#[tokio::test]
async fn when_no_entry_gives_a_file_the_skip_names_the_url_entry() {
    let env = Env::new("url-all-fail");
    env.get(
        "game-thumbnails/games/100/images",
        200,
        thumbnail_list(Value::Null),
    );
    env.get(
        "asset-delivery-api/v1/assetId/10",
        404,
        json!({"message": "not found"}),
    );
    let definitions = [Definition::from_yaml_str(THUMBNAILS).unwrap()];
    let state = State::new();

    let imported = import(&env.client, &import_input(&env, &definitions, &state, true))
        .await
        .unwrap();

    assert!(imported.files.is_empty());
    let skip = imported
        .skipped
        .iter()
        .find(|s| s.property.as_deref() == Some("image"))
        .unwrap();
    assert!(
        skip.reason.contains("every import source failed"),
        "{}",
        skip.reason
    );
    assert!(
        skip.reason.contains("url: no URL at `item:/mediaAssetUrl`"),
        "{}",
        skip.reason
    );
}

// ------------------------------------------- a file's identity follows the item's other changes

fn builtin_asset() -> Definition {
    rollout_resources::builtin_definition("asset")
        .unwrap()
        .unwrap()
}

fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

const LOGO: &[u8] = b"logo bytes";

/// An asset bound with a file uploaded at revision 1, and the same file on disk.
fn bound_at_revision_one(env: &Env) -> State {
    env.file("logo.png", LOGO);
    let mut state = State::new();
    state.bind("assets.logo", "555");
    assert!(state.bind_file(
        "assets.logo",
        "file",
        FileBinding::new(&sha(LOGO), "1", false)
    ));
    state
}

fn renamed_project() -> Value {
    // The built-in asset writes its name and description together.
    json!({"assets": {"logo": {"name": "New name", "description": "A logo", "file": "logo.png"}}})
}

fn builtin_read(name: &str, revision: &str) -> Value {
    json!({
        "assetId": "555",
        "displayName": name,
        "description": "A logo",
        "revisionId": revision
    })
}

/// The asset is at revision 1 until the rename, and at `after` from then on.
fn route_rename(env: &Env, after: &str, revision_in_response: Value) {
    env.get_times(READ_555, 200, builtin_read("Old name", "1"), 1);
    env.get(READ_555, 200, builtin_read("New name", after));
    env.transport.route_json(
        Method::Patch,
        READ_555,
        200,
        json!({
            "operationId": "op-2",
            "done": true,
            "error": null,
            "response": {"assetId": "555", "revisionId": revision_in_response}
        }),
    );
}

fn file_binding(applied: &Applied) -> FileBinding {
    applied
        .state
        .resource("assets.logo")
        .unwrap()
        .files
        .get("file")
        .unwrap()
        .clone()
}

fn sent_form(env: &Env) -> String {
    let patch = env
        .requests()
        .into_iter()
        .find(|r| r.method == Method::Patch)
        .unwrap();
    assert!(
        patch.url.contains("updateMask=displayName"),
        "{}",
        patch.url
    );
    env.form(&patch)
}

#[tokio::test]
async fn a_rename_moves_the_revision_and_the_stored_identity_follows_it() {
    let env = Env::new("identity-follows-rename");
    let state = bound_at_revision_one(&env);
    route_rename(&env, "2", json!("2"));

    let applied = run_apply(&env, builtin_asset(), renamed_project(), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(
        logo.outcome,
        Outcome::Updated,
        "{:?} {:?}",
        logo.error,
        logo.skipped
    );
    // Each property of the form's document is its own field of the mask: the rename alone is sent.
    assert_eq!(logo.written, ["name"]);
    assert!(logo.unconfirmed.is_empty(), "{:?}", logo.unconfirmed);
    // One call, and it carries the name and no file.
    env.assert_writes(&[(Method::Patch, READ_555)]);
    let form = sent_form(&env);
    assert!(form.contains(r#""displayName":"New name""#), "{form}");
    assert!(!form.contains("description"), "{form}");
    assert!(!form.contains("fileContent"), "{form}");
    // The identity moved with the revision; the hash is still the file's.
    let binding = file_binding(&applied);
    assert_eq!(binding.remote_id, "2");
    assert_eq!(binding.sha256, sha(LOGO));

    // The next plan finds nothing to do, and so uploads nothing.
    let again = run_plan(&env, builtin_asset(), renamed_project(), &applied.state).await;
    let found = again
        .resources
        .iter()
        .find(|r| r.address == "assets.logo")
        .unwrap();
    assert_eq!(found.action, Action::None, "{:?}", found.changes);
    assert!(found.changes.is_empty());
    assert!(!again.has_changes());
    env.assert_writes(&[(Method::Patch, READ_555)]);
}

#[tokio::test]
async fn a_file_that_changed_since_its_upload_and_is_not_in_the_call_keeps_its_old_identity() {
    let env = Env::new("identity-file-changed-after-plan");
    let mut state = bound_at_revision_one(&env);
    route_rename(&env, "2", json!("2"));

    // The plan sees the file as it was uploaded, so the call carries the name alone. The file is
    // then edited before apply writes.
    let planned = run_plan(&env, builtin_asset(), renamed_project(), &state).await;
    let found = planned
        .resources
        .iter()
        .find(|r| r.address == "assets.logo")
        .unwrap();
    assert_eq!(found.changes.len(), 1, "{:?}", found.changes);
    assert_eq!(found.changes[0].name, "name");
    env.file("logo.png", b"edited after the plan");

    let sections: Map<String, Value> = renamed_project().as_object().cloned().unwrap();
    let definitions = [builtin_asset()];
    let input = ApplyInput {
        definitions: &definitions,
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
    let mut version = None;
    let report = crate::apply::apply_plan(
        &env.client,
        &input,
        &planned,
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    let applied = Applied { report, state };
    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Updated, "{:?}", logo.error);
    env.assert_writes(&[(Method::Patch, READ_555)]);
    assert!(!sent_form(&env).contains("fileContent"));
    // The binding is untouched, so the next plan still sees the file as changed.
    let binding = file_binding(&applied);
    assert_eq!(binding.remote_id, "1");
    assert_eq!(binding.sha256, sha(LOGO));

    let again = run_plan(&env, builtin_asset(), renamed_project(), &applied.state).await;
    let found = again
        .resources
        .iter()
        .find(|r| r.address == "assets.logo")
        .unwrap();
    assert_eq!(found.action, Action::Update);
    assert_eq!(found.changes.len(), 1, "{:?}", found.changes);
    assert_eq!(found.changes[0].name, "file");
    assert_eq!(
        found.changes[0].note.as_deref(),
        Some("the local file changed")
    );
}

#[tokio::test]
async fn a_response_with_no_identity_leaves_the_binding_alone_and_says_so() {
    let env = Env::new("identity-none-in-response");
    let state = bound_at_revision_one(&env);
    route_rename(&env, "2", Value::Null);

    let applied = run_apply(&env, builtin_asset(), renamed_project(), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Updated, "{:?}", logo.error);
    env.assert_writes(&[(Method::Patch, READ_555)]);
    let binding = file_binding(&applied);
    assert_eq!(binding.remote_id, "1");
    assert_eq!(binding.sha256, sha(LOGO));
    assert_eq!(logo.unconfirmed.len(), 1, "{:?}", logo.unconfirmed);
    assert_eq!(logo.unconfirmed[0].name, "file");
    assert!(
        logo.unconfirmed[0].reason.contains("no identity"),
        "{}",
        logo.unconfirmed[0].reason
    );
}

#[test]
fn only_the_assets_update_the_places_publish_and_the_thumbnails_upload_have_an_identity_and_only_a_file_is_changed()
 {
    let mut with_identity: Vec<(String, String)> = Vec::new();
    for definition in rollout_resources::builtin().unwrap() {
        let targets = definition
            .create
            .iter()
            .map(|t| ("create", t))
            .chain(definition.update.iter().map(|(n, t)| (n.as_str(), t)));
        for (name, target) in targets {
            if target.identity.is_some() {
                with_identity.push((definition.kind.clone(), name.to_owned()));
                // Every property written to such a target.
                for (property_name, property) in &definition.properties {
                    if property.write.iter().any(|r| r.target == name) {
                        let is_file =
                            matches!(property.kind, rollout_resources::PropertyKind::File { .. });
                        let expected: &[&str] = match definition.kind.as_str() {
                            // The name and the description change the revision without a file, and
                            // so may publishing it: Roblox's document does not say.
                            "asset" => &["name", "description", "published", "file"],
                            // A homepage thumbnail is made by an upload, whose one property is the image.
                            "homepageThumbnail" => &["image"],
                            // Only the file is written to the publish target, so a call to it
                            // always carries the file: nothing is refreshed that was not sent.
                            _ => &["file"],
                        };
                        assert!(
                            expected.contains(&property_name.as_str()),
                            "{property_name}"
                        );
                        assert_eq!(is_file, property_name == "file" || property_name == "image");
                    }
                }
            }
        }
    }
    with_identity.sort();
    assert_eq!(
        with_identity,
        [
            ("asset".to_owned(), "main".to_owned()),
            ("homepageThumbnail".to_owned(), "create".to_owned()),
            ("place".to_owned(), "publish".to_owned())
        ]
    );
}
