//! Tests for a body that is a list and for a failure a call reports inside a success ("Lists in a
//! body" and "A failure inside a success" in `docs/13`), through the engine. The kinds are
//! written inline over the real operations that manage an experience's supported languages and
//! translated names. Every client is over a `RoutedTransport` with a `FakeClock` and every store
//! is a memory store: nothing here can open a connection or sleep. Every test that applies checks
//! that each request that is not a GET is one it expected. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State, StateStore};
use serde_json::{Map, Value, json};

use crate::apply::{
    ApplyInput, ApplyOptions, ApplyReport, OrderOutcome, Outcome, ResourceResult, apply,
};
use crate::testing::{RoutedClient, routed_client_with_clock};

/// A supported language: every write is a list of changes, and each call says in its body which
/// of them it could not make.
const LANGUAGE: &str = r#"
kind: language
section: languages
parent: experience
id: label
read:
  types:
    op: GET gameinternationalization/v1/supported-languages/games/{gameId}
    params: { gameId: $experience.id }
create:
  op: PATCH gameinternationalization/v1/supported-languages/games/{gameId}
  params: { gameId: $experience.id }
  body: json
  fixed:
    /0/languageCode: $id
    /0/delete: false
  failed: /failedLanguages
  then:
    op: PATCH gameinternationalization/v1/name-description/games/{gameId}
    params: { gameId: $experience.id }
    body: json
    fixed:
      /data/0/languageCode: $id
      /data/0/updateType: Name
    failed: /failedOperations
update:
  change:
    op: PATCH gameinternationalization/v1/supported-languages/games/{gameId}
    params: { gameId: $experience.id }
    body: json
    fixed:
      /0/languageCode: $id
      /0/delete: false
    failed: /failedLanguages
    then:
      op: PATCH gameinternationalization/v1/name-description/games/{gameId}
      params: { gameId: $experience.id }
      body: json
      fixed:
        /data/0/languageCode: $id
        /data/0/updateType: Name
      failed: /failedOperations
remove:
  op: PATCH gameinternationalization/v1/supported-languages/games/{gameId}
  params: { gameId: $experience.id }
  body: json
  fixed:
    /0/languageCode: $id
    /0/delete: true
  failed: /failedLanguages
properties:
  codeType:
    type: string
    read: types:/data/0/languageCodeType
    write: [create:/0/languageCodeType, change:/0/languageCodeType]
"#;

/// Thumbnails, for the order call.
const THUMBNAILS: &str = r#"
kind: thumbnail
section: thumbnails
parent: experience
label:
  from: item:/altText
list:
  op: GET games/v2/games/{universeId}/media
  params: { universeId: $experience.id }
  items: /data
  id: /imageId
  where: { /assetType: Image }
update:
  alt:
    op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text
    params: { gameId: $experience.id, languageCode: en-us }
    body: json
    fixed: { /thumbnailId: { value: $id, type: integer } }
order:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order
  params: { gameId: $experience.id, languageCode: en-us }
  ids: /mediaAssetIds
  type: integer
  failed: /failed
properties:
  altText:
    type: string
    read: item:/altText
    write: alt:/altText
"#;

/// An uploaded asset whose update waits for an operation and reads a failure from its response.
const ASSET: &str = r#"
kind: asset
section: assets
read:
  main:
    op: GET apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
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
    failed: /response/problems
properties:
  name:
    type: string
    read: main:/displayName
    write: main:/request/displayName
"#;

const TYPES: &str = "supported-languages/games/100";
const NAMES: &str = "name-description/games/100";
const LIST: &str = "v2/games/100/media";
const ORDER: &str = "language-codes/en-us/images/order";
const ASSET_555: &str = "assets/v1/assets/555";
const OP1: &str = "operations/op-1";

fn language() -> Definition {
    Definition::from_yaml_str(LANGUAGE).unwrap()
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
        .join("../../target/w-engine-list-failed-tests")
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
        let (client, transport, _clock): (_, _, FakeClock) = routed_client_with_clock();
        Self {
            client,
            transport,
            dir: dir(name),
        }
    }

    fn route(&self, method: Method, fragment: &str, body: Value) {
        self.transport.route_json(method, fragment, 200, body);
    }

    fn route_times(&self, method: Method, fragment: &str, body: Value, times: usize) {
        self.transport
            .route_json_times(method, fragment, 200, body, times);
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    /// The writes were exactly these, in order, and no request fell outside the routes.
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

fn json_body(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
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

/// Roblox's view of the supported languages: this one is a locale.
fn live_types() -> Value {
    json!({"data": [{"name": "French", "languageCodeType": "Locale", "languageCode": "fr"}]})
}

fn bound_fr() -> State {
    let mut state = State::new();
    state.bind("languages.fr", "fr");
    state
}

fn project_fr() -> Value {
    json!({"languages": {"fr": {"codeType": "Language"}}})
}

const REPORTED: &str = "answered successfully but reported a failure";

// ------------------------------------------------------------------ a body that is a list

#[tokio::test]
async fn an_update_whose_body_is_a_list_sends_a_json_array_with_the_elements_built() {
    let env = Env::new("list-update");
    env.route(Method::Get, TYPES, live_types());
    env.route(Method::Patch, TYPES, json!({}));
    env.route(
        Method::Patch,
        NAMES,
        json!({"successOperations": [], "failedOperations": []}),
    );

    let applied = run_apply(&env, language(), project_fr(), bound_fr()).await;

    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Updated, "{:?}", fr.error);
    assert_eq!(fr.written, ["codeType"]);
    env.assert_writes(&[(Method::Patch, TYPES), (Method::Patch, NAMES)]);
    let writes = env.writes();
    assert!(json_body(&writes[0]).is_array());
    assert_eq!(
        json_body(&writes[0]),
        &json!([{"languageCode": "fr", "delete": false, "languageCodeType": "Language"}])
    );
    // The follow-up holds a list inside an object.
    assert_eq!(
        json_body(&writes[1]),
        &json!({"data": [{"languageCode": "fr", "updateType": "Name"}]})
    );
}

#[tokio::test]
async fn an_empty_list_where_failed_points_is_a_success() {
    let env = Env::new("empty-failed");
    env.route(Method::Get, TYPES, live_types());
    env.route(Method::Patch, TYPES, json!({"failedLanguages": []}));
    env.route(Method::Patch, NAMES, json!({"failedOperations": []}));

    let applied = run_apply(&env, language(), project_fr(), bound_fr()).await;

    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Updated, "{:?}", fr.error);
    assert_eq!(fr.written, ["codeType"]);
    env.assert_writes(&[(Method::Patch, TYPES), (Method::Patch, NAMES)]);
}

// ------------------------------------------------------------------ a failure inside a success

#[tokio::test]
async fn a_non_empty_list_at_failed_fails_the_write_counts_nothing_and_makes_no_follow_up() {
    let env = Env::new("update-failed");
    env.route(Method::Get, TYPES, live_types());
    env.route(
        Method::Patch,
        TYPES,
        json!({"failedLanguages": [{"languageCode": "fr", "errorCode": 22}]}),
    );

    let applied = run_apply(&env, language(), project_fr(), bound_fr()).await;

    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Failed);
    let error = fr.error.as_deref().unwrap();
    assert!(error.contains(REPORTED), "{error}");
    assert!(error.contains("PATCH"), "{error}");
    assert!(
        error.ends_with(r#"[{"languageCode":"fr","errorCode":22}]"#),
        "{error}"
    );
    assert!(fr.written.is_empty(), "{:?}", fr.written);
    assert!(!applied.report.succeeded());
    // The call was made once, and the follow-up was not made.
    env.assert_writes(&[(Method::Patch, TYPES)]);
}

#[tokio::test]
async fn a_create_that_reports_a_failure_binds_nothing() {
    let env = Env::new("create-failed");
    env.transport.route_json(Method::Get, TYPES, 404, json!({}));
    env.route(
        Method::Patch,
        TYPES,
        json!({"failedLanguages": ["22: Invalid language code"]}),
    );

    let applied = run_apply(&env, language(), project_fr(), State::new()).await;

    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Failed);
    assert!(fr.error.as_deref().unwrap().contains(REPORTED));
    assert!(
        fr.error
            .as_deref()
            .unwrap()
            .contains("22: Invalid language code")
    );
    assert!(fr.written.is_empty());
    assert!(applied.state.resource("languages.fr").is_none());
    env.assert_writes(&[(Method::Patch, TYPES)]);
}

#[tokio::test]
async fn a_follow_up_that_reports_a_failure_is_a_failure_of_the_follow_up() {
    let env = Env::new("follow-up-failed");
    env.transport.route_json(Method::Get, TYPES, 404, json!({}));
    env.route(Method::Patch, TYPES, json!({"failedLanguages": []}));
    env.route(
        Method::Patch,
        NAMES,
        json!({"successOperations": [], "failedOperations": [{"languageCode": "fr", "errorCode": 19}]}),
    );

    let applied = run_apply(&env, language(), project_fr(), State::new()).await;

    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Failed);
    let error = fr.error.as_deref().unwrap();
    assert!(error.contains("succeeded, but its follow-up"), "{error}");
    assert!(error.contains(REPORTED), "{error}");
    assert!(error.contains(r#""errorCode":19"#), "{error}");
    assert!(fr.written.is_empty());
    // The first call was made, so the resource is recorded.
    assert_eq!(applied.state.resource("languages.fr").unwrap().id, "fr");
    env.assert_writes(&[(Method::Patch, TYPES), (Method::Patch, NAMES)]);
}

#[tokio::test]
async fn a_removal_call_that_reports_a_failure_is_a_failed_removal_and_state_keeps_the_item() {
    let env = Env::new("remove-failed");
    env.route(Method::Get, TYPES, live_types());
    env.route(
        Method::Patch,
        TYPES,
        json!({"failedLanguages": [{"languageCode": "fr", "errorCode": 23}]}),
    );

    let applied = run_apply(&env, language(), json!({"languages": {}}), bound_fr()).await;

    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Failed);
    let error = fr.error.as_deref().unwrap();
    assert!(error.contains(REPORTED), "{error}");
    assert!(error.contains(r#""errorCode":23"#), "{error}");
    assert!(applied.state.resource("languages.fr").is_some());
    env.assert_writes(&[(Method::Patch, TYPES)]);
    let writes = env.writes();
    assert_eq!(
        json_body(&writes[0]),
        &json!([{"languageCode": "fr", "delete": true}])
    );
}

#[tokio::test]
async fn a_removal_call_that_reports_nothing_removes_the_item_from_state() {
    let env = Env::new("remove-clean");
    env.route(Method::Get, TYPES, live_types());
    env.route(Method::Patch, TYPES, json!({"failedLanguages": []}));

    let applied = run_apply(&env, language(), json!({"languages": {}}), bound_fr()).await;

    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Removed, "{:?}", fr.error);
    assert!(applied.state.resource("languages.fr").is_none());
    env.assert_writes(&[(Method::Patch, TYPES)]);
}

#[tokio::test]
async fn an_order_call_that_reports_a_failure_is_a_failed_order() {
    let env = Env::new("order-failed");
    let image = |id: u64, alt: &str| json!({"id": id, "assetTypeId": 1, "assetType": "Image", "imageId": id, "approved": true, "altText": alt});
    env.route(
        Method::Get,
        LIST,
        json!({"data": [image(10, "Hero"), image(20, "Second")]}),
    );
    env.route(
        Method::Post,
        ORDER,
        json!({"failed": ["order is moderated"]}),
    );
    let mut state = State::new();
    state.bind("thumbnails.hero", "10");
    state.bind("thumbnails.second", "20");
    let project = json!({"thumbnails": {
        "second": {"altText": "Second"},
        "hero": {"altText": "Hero"}
    }});

    let applied = run_apply(
        &env,
        Definition::from_yaml_str(THUMBNAILS).unwrap(),
        project,
        state,
    )
    .await;

    assert_eq!(applied.report.orders.len(), 1);
    match &applied.report.orders[0].outcome {
        OrderOutcome::Failed(reason) => {
            assert!(reason.contains(REPORTED), "{reason}");
            assert!(reason.contains("order is moderated"), "{reason}");
        }
        other => panic!("expected a failed order, found {other:?}"),
    }
    env.assert_writes(&[(Method::Post, ORDER)]);
    let writes = env.writes();
    assert_eq!(json_body(&writes[0]), &json!({"mediaAssetIds": [20, 10]}));
}

// ------------------------------------------------------------------ with a wait

#[tokio::test]
async fn with_a_wait_failed_is_read_from_the_final_progress_response() {
    let env = Env::new("wait-failed");
    env.route(
        Method::Get,
        ASSET_555,
        json!({"assetId": "555", "displayName": "Old", "revisionId": "1"}),
    );
    // The receipt already carries something at `failed`; only the final response counts.
    env.route(
        Method::Patch,
        ASSET_555,
        json!({"operationId": "op-1", "done": false, "response": {"problems": ["early"]}}),
    );
    env.route_times(
        Method::Get,
        OP1,
        json!({"operationId": "op-1", "done": true, "response": {"assetId": "555", "problems": []}}),
        1,
    );
    let mut state = State::new();
    state.bind("assets.logo", "555");
    let project = json!({"assets": {"logo": {"name": "New"}}});

    let applied = run_apply(
        &env,
        Definition::from_yaml_str(ASSET).unwrap(),
        project.clone(),
        state.clone(),
    )
    .await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Updated, "{:?}", logo.error);
    assert_eq!(logo.written, ["name"]);
    env.assert_writes(&[(Method::Patch, ASSET_555)]);

    // The final response reports a failure.
    let env = Env::new("wait-failed-final");
    env.route(
        Method::Get,
        ASSET_555,
        json!({"assetId": "555", "displayName": "Old", "revisionId": "1"}),
    );
    env.route(
        Method::Patch,
        ASSET_555,
        json!({"operationId": "op-1", "done": false}),
    );
    env.route(
        Method::Get,
        OP1,
        json!({
            "operationId": "op-1",
            "done": true,
            "response": {"assetId": "555", "problems": [{"reason": "moderated"}]}
        }),
    );
    let applied = run_apply(
        &env,
        Definition::from_yaml_str(ASSET).unwrap(),
        project,
        state,
    )
    .await;
    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    let error = logo.error.as_deref().unwrap();
    assert!(error.contains(REPORTED), "{error}");
    assert!(error.contains(r#"[{"reason":"moderated"}]"#), "{error}");
    assert!(logo.written.is_empty());
    env.assert_writes(&[(Method::Patch, ASSET_555)]);
}
