//! Tests for ordered kinds, replacing an item and filtered lists through the engine, over an
//! experience's thumbnails: a list that mixes images and videos, an image that is uploaded as a
//! new item, and one call that writes the order. Every client is over a `RoutedTransport` with a
//! `FakeClock` and every store is a memory store: nothing here can open a connection. Every test
//! that applies checks that each request that is not a GET is one it expected. Each test uses a
//! directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{
    FileBinding, LockRecord, MemoryStore, Revision, State, StateStore, StoreError, Versioned,
};
use serde_json::{Map, Value, json};

use crate::apply::{
    ApplyInput, ApplyOptions, ApplyReport, OrderOutcome, Outcome, ResourceResult, apply,
};
use crate::import::{ImportInput, ImportOptions, import};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::project::Project;
use crate::reader::{ReadContext, list_items};
use crate::testing::{RoutedClient, routed_client};
use crate::{ContextRead, file_sha256};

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
create:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/image
  params: { gameId: $experience.id, languageCode: en-us }
  body: multipart
  id: /mediaAssetId
update:
  alt:
    op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text
    params: { gameId: $experience.id, languageCode: en-us }
    body: json
    fixed: { /thumbnailId: { value: $id, type: integer } }
remove:
  op: DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}
  params: { gameId: $experience.id, languageCode: en-us, imageId: $id }
  body: none
order:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order
  params: { gameId: $experience.id, languageCode: en-us }
  ids: /mediaAssetIds
  type: integer
properties:
  image:
    type: file
    read: item:/imageId
    extension: png
    write: create:/Files
    recreate: true
  altText:
    type: string
    read: item:/altText
    write: alt:/altText
"#;

const LIST: &str = "v2/games/100/media";
const ORDER: &str = "language-codes/en-us/images/order";
const CREATE: &str = "language-codes/en-us/image";
const ALT: &str = "language-codes/en-us/alt-text";
const DELETE: &str = "language-codes/en-us/images/";

fn thumbnails() -> Definition {
    Definition::from_yaml_str(THUMBNAILS).unwrap()
}

/// The same kind with `text` where the definition has `from`.
fn thumbnails_with(from: &str, to: &str) -> Definition {
    assert!(THUMBNAILS.contains(from), "{from}");
    Definition::from_yaml_str(&THUMBNAILS.replacen(from, to, 1)).unwrap()
}

fn without_order() -> Definition {
    let start = THUMBNAILS.find("order:\n").unwrap();
    let end = THUMBNAILS.find("properties:").unwrap();
    let text = format!("{}{}", &THUMBNAILS[..start], &THUMBNAILS[end..]);
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert!(definition.order.is_none());
    definition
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
        .join("../../target/w-engine-order-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn item(id: u64, kind: &str, alt: &str) -> Value {
    json!({
        "id": id,
        "assetTypeId": 1,
        "assetType": kind,
        "imageId": id,
        "approved": true,
        "altText": alt
    })
}

fn image(id: u64, alt: &str) -> Value {
    item(id, "Image", alt)
}

fn video(id: u64) -> Value {
    item(id, "YouTubeVideo", "A video")
}

fn media(items: Vec<Value>) -> Value {
    json!({ "data": items })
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

    fn file(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.dir.join(name), bytes).unwrap();
    }

    /// An item the state already knows: bound to `id`, with the file that was uploaded for it.
    fn bind(&self, state: &mut State, label: &str, id: &str, file: &str, bytes: &[u8]) {
        self.file(file, bytes);
        let address = format!("thumbnails.{label}");
        state.bind(&address, id);
        let hash = file_sha256(&self.dir.join(file)).unwrap();
        assert!(state.bind_file(&address, "image", FileBinding::new(&hash, id, false)));
    }

    fn list(&self, items: Vec<Value>) {
        self.transport
            .route_json(Method::Get, LIST, 200, media(items));
    }

    fn list_times(&self, items: Vec<Value>, times: usize) {
        self.transport
            .route_json_times(Method::Get, LIST, 200, media(items), times);
    }

    /// The write routes, with the order route first: `.../image` is a substring of
    /// `.../images/order`.
    fn write_routes(&self) {
        self.transport
            .route_json(Method::Post, ORDER, 200, json!({}));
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

    /// The writes were exactly these, in order, and no request fell outside the routes.
    fn assert_writes(&self, expected: &[(Method, &str)]) {
        let writes = self.writes();
        assert_eq!(
            writes
                .iter()
                .map(|r| format!("{} {}", r.method, r.url))
                .collect::<Vec<_>>()
                .len(),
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

    /// `METHOD fragment` of every request, in order, for a check of the whole sequence.
    fn sequence(&self, fragments: &[&str]) -> Vec<String> {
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
}

fn gets(env: &Env, fragment: &str) -> usize {
    env.requests()
        .iter()
        .filter(|r| r.method == Method::Get && r.url.contains(fragment))
        .count()
}

fn json_body(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

async fn run_plan(env: &Env, definitions: &[Definition], project: Value, state: &State) -> Plan {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    plan(
        &env.client,
        &PlanInput {
            definitions,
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

fn labels(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_owned()).collect()
}

fn resource<'a>(plan: &'a Plan, address: &str) -> &'a crate::plan::ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

/// The state with `hero` (10) and `second` (20) bound, each with its file as uploaded.
fn two_items(env: &Env) -> State {
    let mut state = State::new();
    env.bind(&mut state, "hero", "10", "hero.png", b"hero bytes");
    env.bind(&mut state, "second", "20", "second.png", b"second bytes");
    state
}

fn hero_second() -> Value {
    json!({"thumbnails": {
        "hero": {"image": "hero.png", "altText": "Hero"},
        "second": {"image": "second.png", "altText": "Second"}
    }})
}

// ------------------------------------------------------------ listing

#[tokio::test]
async fn list_where_drops_the_items_that_do_not_match_in_the_order_roblox_returned_them() {
    let env = Env::new("list-where");
    env.list(vec![image(30, "C"), video(77), image(10, "A"), video(78)]);
    let definition = thumbnails();
    let context = ReadContext {
        experience_id: "100",
        parent_id: Some("100"),
    };
    let mut warnings = rbx_web::lenient::Warnings::new();
    let items = list_items(
        &env.client,
        &definition,
        &context,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["30", "10"]);
}

#[tokio::test]
async fn plan_lists_only_the_items_that_match_where() {
    let env = Env::new("plan-where");
    env.list(vec![video(77), image(20, "Second"), image(10, "Hero")]);
    let state = two_items(&env);
    let found = run_plan(&env, &[thumbnails()], hero_second(), &state).await;
    assert_eq!(found.orders.len(), 1);
    assert_eq!(found.orders[0].live, ["20", "10"]);
    assert_eq!(found.orders[0].from, labels(&["second", "hero"]));
}

// ------------------------------------------------------------ plan: order

#[tokio::test]
async fn the_same_order_gives_no_order_change() {
    let env = Env::new("plan-same");
    env.list(vec![image(10, "Hero"), image(20, "Second")]);
    let state = two_items(&env);
    let found = run_plan(&env, &[thumbnails()], hero_second(), &state).await;
    assert!(found.orders.is_empty(), "{:?}", found.orders);
    assert!(!found.has_changes(), "{:?}", found.resources);
    // The list is read once for the items and for the order.
    assert_eq!(gets(&env, LIST), 1);
}

#[tokio::test]
async fn a_different_order_gives_one_change_with_both_sequences() {
    let env = Env::new("plan-different");
    env.list(vec![image(20, "Second"), image(10, "Hero")]);
    let state = two_items(&env);
    let found = run_plan(&env, &[thumbnails()], hero_second(), &state).await;
    // Every resource is as it should be: only the order differs.
    assert!(found.resources.iter().all(|r| r.action == Action::None));
    assert_eq!(found.orders.len(), 1);
    let order = &found.orders[0];
    assert_eq!(order.section, "thumbnails");
    assert_eq!(order.kind, "thumbnail");
    assert_eq!(order.from, labels(&["second", "hero"]));
    assert_eq!(order.to, labels(&["hero", "second"]));
    assert_eq!(order.skipped, None);
    assert!(order.is_change());
    assert!(found.has_changes());
    let value = found.to_json();
    assert_eq!(
        value["orders"],
        json!([{
            "section": "thumbnails",
            "kind": "thumbnail",
            "from": ["second", "hero"],
            "to": ["hero", "second"],
            "skipped": null,
            "note": null
        }])
    );
    assert_no_writes(&env);
}

fn assert_no_writes(env: &Env) {
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(env.transport.unmatched().is_empty());
}

#[tokio::test]
async fn a_creation_gives_an_order_change_even_when_the_remaining_order_is_unchanged() {
    let env = Env::new("plan-create");
    env.list(vec![image(10, "Hero")]);
    let mut state = State::new();
    env.bind(&mut state, "hero", "10", "hero.png", b"hero bytes");
    env.file("second.png", b"second bytes");
    let found = run_plan(&env, &[thumbnails()], hero_second(), &state).await;
    assert_eq!(resource(&found, "thumbnails.second").action, Action::Create);
    let order = &found.orders[0];
    assert_eq!(order.from, labels(&["hero"]));
    assert_eq!(order.to, labels(&["hero", "second"]));
}

#[tokio::test]
async fn a_removal_gives_an_order_change_even_when_the_remaining_order_is_unchanged() {
    let env = Env::new("plan-remove");
    env.list(vec![image(10, "Hero"), image(30, "Old")]);
    let mut state = State::new();
    env.bind(&mut state, "hero", "10", "hero.png", b"hero bytes");
    env.bind(&mut state, "old", "30", "old.png", b"old bytes");
    let project = json!({"thumbnails": {"hero": {"image": "hero.png", "altText": "Hero"}}});
    let found = run_plan(&env, &[thumbnails()], project, &state).await;
    assert_eq!(resource(&found, "thumbnails.old").action, Action::Remove);
    let order = &found.orders[0];
    // The item being removed is not in either sequence: it has its own entry.
    assert_eq!(order.from, labels(&["hero"]));
    assert_eq!(order.to, labels(&["hero"]));
    assert!(found.has_changes());
}

#[tokio::test]
async fn a_replacement_gives_an_order_change_even_when_the_order_is_unchanged() {
    let env = Env::new("plan-replace-order");
    env.list(vec![image(10, "Hero"), image(20, "Second")]);
    let state = two_items(&env);
    env.file("hero.png", b"a new hero");
    let found = run_plan(&env, &[thumbnails()], hero_second(), &state).await;
    assert_eq!(resource(&found, "thumbnails.hero").action, Action::Replace);
    assert_eq!(found.orders[0].from, found.orders[0].to);
}

#[tokio::test]
async fn unmanaged_live_items_are_ignored_in_the_comparison() {
    let env = Env::new("plan-unmanaged");
    // Two items the project does not know, one in front and one between.
    env.list(vec![
        image(99, "Other"),
        image(10, "Hero"),
        image(98, "Another"),
        image(20, "Second"),
    ]);
    let state = two_items(&env);
    let found = run_plan(&env, &[thumbnails()], hero_second(), &state).await;
    assert!(found.orders.is_empty(), "{:?}", found.orders);
    assert!(!found.has_changes());
}

#[tokio::test]
async fn a_failed_list_gives_no_order_change_and_a_visible_skip() {
    let env = Env::new("plan-list-fails");
    env.transport.route_json(
        Method::Get,
        LIST,
        500,
        json!({"errors": [{"code": 0, "message": "boom"}]}),
    );
    let state = two_items(&env);
    let found = run_plan(&env, &[thumbnails()], hero_second(), &state).await;
    assert_eq!(found.orders.len(), 1);
    let order = &found.orders[0];
    let reason = order.skipped.as_deref().unwrap();
    assert!(reason.contains("live order"), "{reason}");
    assert!(reason.contains("500"), "{reason}");
    assert!(!order.is_change());
    assert!(order.from.is_empty());
    assert!(!found.has_changes());
    assert_eq!(
        found.to_json()["orders"][0]["skipped"],
        Value::String(reason.to_owned())
    );
}

#[tokio::test]
async fn a_kind_without_order_never_gets_an_order_change() {
    let env = Env::new("plan-no-order");
    env.list(vec![image(20, "Second"), image(10, "Hero")]);
    let state = two_items(&env);
    let found = run_plan(&env, &[without_order()], hero_second(), &state).await;
    assert!(found.orders.is_empty());
    assert!(!found.has_changes());
}

#[tokio::test]
async fn a_section_with_nothing_in_it_is_not_listed_for_its_order() {
    let env = Env::new("plan-empty");
    let found = run_plan(
        &env,
        &[thumbnails()],
        json!({"thumbnails": {}}),
        &State::new(),
    )
    .await;
    assert!(found.orders.is_empty());
    assert_eq!(gets(&env, LIST), 0);
}

#[test]
fn the_order_of_the_labels_is_the_order_of_the_keys_in_the_file() {
    let project = Project::from_yaml_str(
        "environments:\n  production:\n    universe: 100\nthumbnails:\n  zebra: { altText: Z }\n  apple: { altText: A }\n  mango: { altText: M }\n",
    )
    .unwrap();
    let keys: Vec<&str> = project.sections["thumbnails"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["zebra", "apple", "mango"]);
}

// ------------------------------------------------------------ plan: replace

#[tokio::test]
async fn a_change_to_a_recreate_property_is_a_replacement() {
    let env = Env::new("plan-replace");
    env.list(vec![image(10, "Hero"), image(20, "Second")]);
    let state = two_items(&env);
    env.file("hero.png", b"a new hero");
    let found = run_plan(&env, &[thumbnails()], hero_second(), &state).await;
    let hero = resource(&found, "thumbnails.hero");
    assert_eq!(hero.action, Action::Replace);
    assert_eq!(hero.id.as_deref(), Some("10"));
    assert_eq!(hero.changes.len(), 1);
    assert_eq!(hero.changes[0].name, "image");
    assert_eq!(hero.changes[0].to, json!("hero.png"));
    assert_eq!(resource(&found, "thumbnails.second").action, Action::None);
    assert_eq!(found.to_json()["resources"][0]["action"], "replace");
}

#[tokio::test]
async fn a_change_to_another_property_of_the_same_kind_is_an_ordinary_update() {
    let env = Env::new("plan-update");
    env.list(vec![image(10, "Hero"), image(20, "Second")]);
    let state = two_items(&env);
    let project = json!({"thumbnails": {
        "hero": {"image": "hero.png", "altText": "A new caption"},
        "second": {"image": "second.png", "altText": "Second"}
    }});
    let found = run_plan(&env, &[thumbnails()], project, &state).await;
    let hero = resource(&found, "thumbnails.hero");
    assert_eq!(hero.action, Action::Update);
    assert_eq!(hero.changes.len(), 1);
    assert_eq!(hero.changes[0].name, "altText");
    // Nothing was created or removed, and the order is as it was.
    assert!(found.orders.is_empty());
}

#[tokio::test]
async fn both_kinds_of_change_together_are_a_replacement_with_both_changes() {
    let env = Env::new("plan-both");
    env.list(vec![image(10, "Hero"), image(20, "Second")]);
    let state = two_items(&env);
    env.file("hero.png", b"a new hero");
    let project = json!({"thumbnails": {
        "hero": {"image": "hero.png", "altText": "A new caption"},
        "second": {"image": "second.png", "altText": "Second"}
    }});
    let found = run_plan(&env, &[thumbnails()], project, &state).await;
    let hero = resource(&found, "thumbnails.hero");
    assert_eq!(hero.action, Action::Replace);
    let names: Vec<&str> = hero.changes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["image", "altText"]);
}

// ------------------------------------------------------------ apply

/// A store that records, for each save, how many requests had been made and the state saved.
#[derive(Clone)]
struct SpyStore {
    inner: MemoryStore,
    transport: RoutedTransport,
    writes: Arc<Mutex<Vec<(usize, State)>>>,
}

impl SpyStore {
    fn new(transport: &RoutedTransport) -> Self {
        Self {
            inner: MemoryStore::new(),
            transport: transport.clone(),
            writes: Arc::default(),
        }
    }

    fn writes(&self) -> Vec<(usize, State)> {
        self.writes.lock().unwrap().clone()
    }
}

impl StateStore for SpyStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let result = self.inner.write(state, expected).await;
        if result.is_ok() {
            self.writes
                .lock()
                .unwrap()
                .push((self.transport.requests().len(), state.clone()));
        }
        result
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.inner.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

struct Applied {
    report: ApplyReport,
    state: State,
    store: SpyStore,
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
    let store = SpyStore::new(&env.transport);
    let mut state = state;
    let mut version = None;
    let report = apply(&env.client, &input, &mut state, &mut version, &store)
        .await
        .unwrap();
    Applied {
        report,
        state,
        store,
    }
}

fn result<'a>(applied: &'a Applied, address: &str) -> &'a ResourceResult {
    applied
        .report
        .resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

/// The replacement of `hero`: 10 is replaced by 501, then the order is written.
fn replacing_hero(env: &Env) -> State {
    let mut state = State::new();
    env.bind(&mut state, "hero", "10", "hero.png", b"the old hero");
    env.file("hero.png", b"the new hero");
    state
}

fn hero_only() -> Value {
    json!({"thumbnails": {"hero": {"image": "hero.png", "altText": "Hero"}}})
}

#[tokio::test]
async fn a_replacement_creates_binds_and_saves_then_removes_the_old_item_by_its_old_id() {
    let env = Env::new("apply-replace");
    env.write_routes();
    env.transport
        .route_json(Method::Post, CREATE, 200, json!({"mediaAssetId": "501"}));
    env.transport.route_json(Method::Post, ALT, 200, json!({}));
    env.transport
        .route_json(Method::Delete, DELETE, 200, json!({}));
    // Before: the old item. After the replacement: only the new one.
    env.list_times(vec![image(10, "Hero")], 1);
    env.list(vec![image(501, "Hero")]);
    let state = replacing_hero(&env);
    let applied = run_apply(&env, thumbnails(), hero_only(), state).await;

    assert_eq!(
        env.sequence(&[LIST, ORDER, DELETE, ALT, CREATE]),
        [
            format!("GET {LIST}"),
            format!("POST {CREATE}"),
            format!("POST {ALT}"),
            format!("DELETE {DELETE}"),
            format!("GET {LIST}"),
            format!("POST {ORDER}"),
            format!("GET {LIST}"),
        ]
    );
    env.assert_writes(&[
        (Method::Post, CREATE),
        (Method::Post, ALT),
        (Method::Delete, "images/10"),
        (Method::Post, ORDER),
    ]);

    let hero = result(&applied, "thumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Replaced, "{hero:?}");
    assert_eq!(hero.id.as_deref(), Some("501"));
    assert_eq!(hero.error, None);
    assert!(hero.written.contains(&"image".to_owned()), "{hero:?}");

    // The pending create was saved first; the new ID was saved before the old item was removed.
    let requests = env.requests();
    let delete_at = requests
        .iter()
        .position(|r| r.method == Method::Delete)
        .unwrap();
    let saves = applied.store.writes();
    assert!(saves[0].1.is_pending("thumbnails.hero"));
    assert_eq!(saves[0].1.resource("thumbnails.hero").unwrap().id, "10");
    let (before_delete, first) = &saves[1];
    assert!(*before_delete <= delete_at, "{before_delete} {delete_at}");
    assert_eq!(first.resource("thumbnails.hero").unwrap().id, "501");
    assert!(!first.is_pending("thumbnails.hero"));

    // The file binding belongs to the new ID, with the new file's hash.
    let bound = applied.state.resource("thumbnails.hero").unwrap();
    assert_eq!(bound.id, "501");
    let binding = bound.files.get("image").unwrap();
    assert_eq!(binding.remote_id, "501");
    assert_eq!(
        binding.sha256,
        file_sha256(&env.dir.join("hero.png")).unwrap()
    );

    // The new item carries the project's values: the file and the caption.
    let alt = requests.iter().find(|r| r.url.contains(ALT)).unwrap();
    assert_eq!(
        json_body(alt),
        &json!({"thumbnailId": 501, "altText": "Hero"})
    );

    // The order is then written for the new item alone: the old one is gone.
    let order = requests.iter().find(|r| r.url.contains(ORDER)).unwrap();
    assert_eq!(json_body(order), &json!({"mediaAssetIds": [501]}));
    assert_eq!(applied.report.orders.len(), 1);
    assert_eq!(applied.report.orders[0].outcome, OrderOutcome::Written);
    assert!(applied.report.succeeded());
}

#[tokio::test]
async fn a_failed_create_leaves_the_old_binding_and_makes_no_removal() {
    let env = Env::new("apply-replace-create-fails");
    env.write_routes();
    env.transport.route_json(
        Method::Post,
        CREATE,
        500,
        json!({"errors": [{"code": 0, "message": "boom"}]}),
    );
    env.list(vec![image(10, "Hero")]);
    let state = replacing_hero(&env);
    let applied = run_apply(&env, thumbnails(), hero_only(), state).await;
    env.assert_writes(&[(Method::Post, CREATE)]);
    let hero = result(&applied, "thumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed);
    assert_eq!(hero.id.as_deref(), Some("10"));
    assert_eq!(applied.state.resource("thumbnails.hero").unwrap().id, "10");
    // A 500 leaves it unknown whether the new item was made: the pending create stays, and the
    // one save that wrote it is the only save.
    assert_eq!(applied.store.writes().len(), 1);
    assert!(applied.state.is_pending("thumbnails.hero"));
    // Nothing changed on Roblox, so no order was written either.
    assert!(applied.report.orders.is_empty());
}

#[tokio::test]
async fn a_failed_removal_is_failed_with_the_old_id_in_the_message_and_the_new_id_bound() {
    let env = Env::new("apply-replace-remove-fails");
    env.write_routes();
    env.transport
        .route_json(Method::Post, CREATE, 200, json!({"mediaAssetId": "501"}));
    env.transport.route_json(Method::Post, ALT, 200, json!({}));
    env.transport.route_json(
        Method::Delete,
        DELETE,
        500,
        json!({"errors": [{"code": 0, "message": "no way"}]}),
    );
    env.list_times(vec![image(10, "Hero")], 1);
    env.list(vec![image(10, "Hero"), image(501, "Hero")]);
    let state = replacing_hero(&env);
    let applied = run_apply(&env, thumbnails(), hero_only(), state).await;
    let hero = result(&applied, "thumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed, "{hero:?}");
    assert_eq!(hero.id.as_deref(), Some("501"));
    let error = hero.error.as_deref().unwrap();
    assert!(error.contains("501"), "{error}");
    assert!(
        error.contains("old item 10 could not be removed"),
        "{error}"
    );
    assert!(error.contains("500"), "{error}");
    let bound = applied.state.resource("thumbnails.hero").unwrap();
    assert_eq!(bound.id, "501");
    assert_eq!(bound.files.get("image").unwrap().remote_id, "501");
    assert!(!applied.report.succeeded());
    // The old item is still on Roblox, so the order still lists it, after the managed one.
    let order = env
        .requests()
        .into_iter()
        .find(|r| r.url.contains(ORDER))
        .unwrap();
    assert_eq!(json_body(&order), &json!({"mediaAssetIds": [501, 10]}));
}

/// Round 12, fix 2, for the old item of a replacement: a 404 to its removal is the item gone for a
/// kind that says nothing of it, and a failed removal for one whose definition says a 404 is not
/// gone, with no advice about the binding, since the label stands for the new item.
#[tokio::test]
async fn a_replacements_old_item_answered_404_is_gone_unless_the_definition_says_it_is_not() {
    for says_so in [false, true] {
        let env = Env::new(if says_so {
            "apply-replace-remove-404-kept"
        } else {
            "apply-replace-remove-404-gone"
        });
        env.write_routes();
        env.transport
            .route_json(Method::Post, CREATE, 200, json!({"mediaAssetId": "501"}));
        env.transport.route_json(Method::Post, ALT, 200, json!({}));
        env.transport.route_json(
            Method::Delete,
            DELETE,
            404,
            json!({"errors": [{"code": 0, "message": "no such image"}]}),
        );
        env.list_times(vec![image(10, "Hero")], 1);
        env.list(vec![image(501, "Hero")]);
        let definition = if says_so {
            thumbnails_with(
                "  body: none\norder:",
                "  body: none\n  not-found-is-not-gone: \"A 404 is a caller that cannot manage it.\"\norder:",
            )
        } else {
            thumbnails()
        };
        let applied = run_apply(&env, definition, hero_only(), replacing_hero(&env)).await;
        let hero = result(&applied, "thumbnails.hero");
        // Either way the new item is made and bound.
        assert_eq!(hero.id.as_deref(), Some("501"), "{hero:?}");
        assert_eq!(applied.state.resource("thumbnails.hero").unwrap().id, "501");
        if says_so {
            assert_eq!(hero.outcome, Outcome::Failed, "{hero:?}");
            let error = hero.error.as_deref().unwrap();
            assert!(
                error.contains("old item 10 could not be removed"),
                "{error}"
            );
            assert!(error.contains("HTTP 404"), "{error}");
            assert!(
                error.contains("A 404 is a caller that cannot manage it."),
                "{error}"
            );
            // The label stands for the new item, so there is nothing to unbind for the old one.
            assert!(!error.contains("still bound"), "{error}");
            assert!(!error.contains("state unbind"), "{error}");
            assert!(!applied.report.succeeded());
        } else {
            assert_eq!(hero.outcome, Outcome::Replaced, "{hero:?}");
            assert!(
                applied
                    .report
                    .warnings
                    .iter()
                    .any(|w| w.to_string().contains("already gone")),
                "{:?}",
                applied.report.warnings
            );
            assert!(applied.report.succeeded());
        }
    }
}

#[tokio::test]
async fn a_replacement_obeys_the_purchase_guard_like_a_creation() {
    let env = Env::new("apply-replace-guard");
    env.write_routes();
    env.list(vec![image(10, "Hero")]);
    let state = replacing_hero(&env);
    let guarded = Definition::from_yaml_str(&THUMBNAILS.replacen(
        "  id: /mediaAssetId\n",
        "  id: /mediaAssetId\n  costs-robux: true\n",
        1,
    ))
    .unwrap();
    let applied = run_apply(&env, guarded, hero_only(), state).await;
    // Nothing is created, so nothing is removed and the old binding stands.
    env.assert_writes(&[]);
    let hero = result(&applied, "thumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Skipped, "{hero:?}");
    assert_eq!(hero.id.as_deref(), Some("10"));
    assert!(hero.skipped[0].reason.contains("--allow-purchases"));
    assert_eq!(applied.state.resource("thumbnails.hero").unwrap().id, "10");
}

/// Two new images, with an unmanaged item that is already on Roblox.
fn two_new(env: &Env) -> Value {
    env.file("hero.png", b"hero bytes");
    env.file("second.png", b"second bytes");
    json!({"thumbnails": {
        "hero": {"image": "hero.png"},
        "second": {"image": "second.png"}
    }})
}

fn create_routes(env: &Env, ids: &[&str]) {
    for (index, id) in ids.iter().enumerate() {
        if index + 1 == ids.len() {
            env.transport
                .route_json(Method::Post, CREATE, 200, json!({"mediaAssetId": id}));
        } else {
            env.transport.route_json_times(
                Method::Post,
                CREATE,
                200,
                json!({"mediaAssetId": id}),
                1,
            );
        }
    }
}

#[tokio::test]
async fn after_two_creations_the_order_carries_the_new_ids_as_numbers_then_the_unmanaged_ones() {
    let env = Env::new("apply-order-creates");
    env.write_routes();
    create_routes(&env, &["501", "502"]);
    // The plan, the confirm of each creation, then the confirm of the order. A video is in the
    // list throughout and is never an item of the kind.
    env.list_times(vec![image(99, "Other"), video(77)], 1);
    env.list_times(vec![image(99, "Other"), image(501, "x")], 1);
    env.list_times(
        vec![image(99, "Other"), image(501, "x"), image(502, "x")],
        1,
    );
    env.list(vec![
        video(77),
        image(501, "x"),
        image(502, "x"),
        image(99, "Other"),
    ]);
    let project = two_new(&env);
    let applied = run_apply(&env, thumbnails(), project, State::new()).await;

    // The order call comes after every other write of the kind, and the list is read after it.
    assert_eq!(
        env.sequence(&[LIST, ORDER, CREATE]),
        [
            format!("GET {LIST}"),
            format!("POST {CREATE}"),
            format!("GET {LIST}"),
            format!("POST {CREATE}"),
            format!("GET {LIST}"),
            format!("POST {ORDER}"),
            format!("GET {LIST}"),
        ]
    );
    env.assert_writes(&[
        (Method::Post, CREATE),
        (Method::Post, CREATE),
        (Method::Post, ORDER),
    ]);
    let order = env.writes().pop().unwrap();
    assert_eq!(json_body(&order), &json!({"mediaAssetIds": [501, 502, 99]}));
    assert_eq!(
        result(&applied, "thumbnails.hero").outcome,
        Outcome::Created
    );
    assert_eq!(
        result(&applied, "thumbnails.second").outcome,
        Outcome::Created
    );
    assert_eq!(applied.report.orders.len(), 1);
    let written = &applied.report.orders[0];
    assert_eq!(written.section, "thumbnails");
    assert_eq!(written.kind, "thumbnail");
    assert_eq!(written.outcome, OrderOutcome::Written);
    // An order call makes no state change: the saves are the two bindings and their files.
    let saves = applied.store.writes();
    let order_at = env
        .requests()
        .iter()
        .position(|r| r.url.contains(ORDER))
        .unwrap();
    assert!(saves.iter().all(|(count, _)| *count <= order_at));
    assert_eq!(
        json!(applied.report.to_json()["orders"]),
        json!([{
            "section": "thumbnails",
            "kind": "thumbnail",
            "outcome": "written",
            "reason": null
        }])
    );
}

#[tokio::test]
async fn without_a_type_the_order_carries_the_ids_as_text() {
    let env = Env::new("apply-order-text");
    env.write_routes();
    create_routes(&env, &["501", "502"]);
    env.list(vec![]);
    let definition = thumbnails_with("  type: integer\n", "");
    let project = two_new(&env);
    let applied = run_apply(&env, definition, project, State::new()).await;
    let order = env
        .writes()
        .into_iter()
        .find(|r| r.url.contains(ORDER))
        .unwrap();
    assert_eq!(json_body(&order), &json!({"mediaAssetIds": ["501", "502"]}));
    assert_eq!(applied.report.orders.len(), 1);
}

#[tokio::test]
async fn an_order_that_roblox_lists_differently_afterwards_is_unconfirmed() {
    let env = Env::new("apply-order-unconfirmed");
    env.write_routes();
    create_routes(&env, &["501", "502"]);
    env.list_times(vec![], 1);
    env.list_times(vec![image(501, "x")], 1);
    env.list_times(vec![image(501, "x"), image(502, "x")], 1);
    env.list(vec![image(502, "x"), image(501, "x")]);
    let project = two_new(&env);
    let applied = run_apply(&env, thumbnails(), project, State::new()).await;
    let order = &applied.report.orders[0];
    match &order.outcome {
        OrderOutcome::Unconfirmed(reason) => {
            assert!(reason.contains("second, hero"), "{reason}");
        }
        other => panic!("expected unconfirmed, found {other:?}"),
    }
    assert!(applied.report.succeeded());
}

#[tokio::test]
async fn an_order_call_that_fails_is_reported_and_fails_nothing_else() {
    let env = Env::new("apply-order-fails");
    env.transport.route_json(
        Method::Post,
        ORDER,
        500,
        json!({"errors": [{"code": 0, "message": "no order for you"}]}),
    );
    create_routes(&env, &["501", "502"]);
    env.list(vec![]);
    let project = two_new(&env);
    let applied = run_apply(&env, thumbnails(), project, State::new()).await;
    assert_eq!(
        result(&applied, "thumbnails.hero").outcome,
        Outcome::Created
    );
    assert_eq!(
        result(&applied, "thumbnails.second").outcome,
        Outcome::Created
    );
    assert_eq!(applied.report.orders.len(), 1);
    assert!(
        matches!(&applied.report.orders[0].outcome, OrderOutcome::Failed(m) if m.contains("500")),
        "{:?}",
        applied.report.orders
    );
    assert!(!applied.report.succeeded());
    // The state still holds both new items.
    assert_eq!(
        applied.state.resource("thumbnails.second").unwrap().id,
        "502"
    );
}

#[tokio::test]
async fn an_id_that_is_not_all_digits_fails_the_order_and_names_it() {
    let env = Env::new("apply-order-bad-id");
    env.write_routes();
    create_routes(&env, &["abc", "502"]);
    env.list(vec![]);
    let project = two_new(&env);
    let applied = run_apply(&env, thumbnails(), project, State::new()).await;
    let outcome = &applied.report.orders[0].outcome;
    assert!(
        matches!(outcome, OrderOutcome::Failed(m) if m.contains("`abc`")),
        "{outcome:?}"
    );
    env.assert_writes(&[(Method::Post, CREATE), (Method::Post, CREATE)]);
}

#[tokio::test]
async fn an_item_that_was_not_created_leaves_the_order_unwritten_with_the_reason() {
    let env = Env::new("apply-order-skipped");
    env.write_routes();
    env.transport
        .route_json_times(Method::Post, CREATE, 200, json!({"mediaAssetId": "501"}), 1);
    env.transport.route_json(
        Method::Post,
        CREATE,
        500,
        json!({"errors": [{"code": 0, "message": "boom"}]}),
    );
    env.list(vec![]);
    let project = two_new(&env);
    let applied = run_apply(&env, thumbnails(), project, State::new()).await;
    assert_eq!(
        result(&applied, "thumbnails.hero").outcome,
        Outcome::Created
    );
    assert_eq!(
        result(&applied, "thumbnails.second").outcome,
        Outcome::Failed
    );
    match &applied.report.orders[0].outcome {
        OrderOutcome::Skipped(reason) => {
            assert!(reason.contains("thumbnails.second"), "{reason}");
        }
        other => panic!("expected skipped, found {other:?}"),
    }
    env.assert_writes(&[(Method::Post, CREATE), (Method::Post, CREATE)]);
}

#[tokio::test]
async fn a_removal_is_left_out_of_the_order_that_follows_it() {
    let env = Env::new("apply-order-removal");
    env.write_routes();
    env.transport
        .route_json(Method::Delete, DELETE, 200, json!({}));
    env.list_times(
        vec![image(30, "Old"), image(10, "Hero"), image(99, "Other")],
        1,
    );
    env.list(vec![image(10, "Hero"), image(99, "Other")]);
    let mut state = State::new();
    env.bind(&mut state, "hero", "10", "hero.png", b"hero bytes");
    env.bind(&mut state, "old", "30", "old.png", b"old bytes");
    let applied = run_apply(&env, thumbnails(), hero_only(), state).await;
    assert_eq!(result(&applied, "thumbnails.old").outcome, Outcome::Removed);
    env.assert_writes(&[(Method::Delete, "images/30"), (Method::Post, ORDER)]);
    let order = env.writes().pop().unwrap();
    assert_eq!(json_body(&order), &json!({"mediaAssetIds": [10, 99]}));
    assert_eq!(applied.report.orders[0].outcome, OrderOutcome::Written);
}

#[tokio::test]
async fn only_the_order_is_written_when_only_the_order_differs() {
    let env = Env::new("apply-order-only");
    env.write_routes();
    env.list_times(
        vec![image(20, "Second"), image(10, "Hero"), image(99, "Other")],
        1,
    );
    env.list(vec![
        image(10, "Hero"),
        image(20, "Second"),
        image(99, "Other"),
    ]);
    let state = two_items(&env);
    let applied = run_apply(&env, thumbnails(), hero_second(), state).await;
    env.assert_writes(&[(Method::Post, ORDER)]);
    let order = env.writes().pop().unwrap();
    assert_eq!(json_body(&order), &json!({"mediaAssetIds": [10, 20, 99]}));
    assert!(
        applied
            .report
            .resources
            .iter()
            .all(|r| r.outcome == Outcome::Unchanged)
    );
    assert_eq!(applied.report.orders[0].outcome, OrderOutcome::Written);
    assert_eq!(applied.store.writes().len(), 1);
}

// ------------------------------------------------------------ import

#[tokio::test]
async fn import_writes_the_labels_of_an_ordered_kind_in_live_order() {
    let env = Env::new("import-order");
    // The list is not in label order, and it holds a video, which is not a thumbnail.
    env.list(vec![
        image(20, "Zebra"),
        video(77),
        image(10, "Apple"),
        image(30, "Mango"),
    ]);
    let definitions = [thumbnails()];
    let found = import(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &env.dir,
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
    .unwrap();
    let section = found.sections["thumbnails"].as_object().unwrap();
    let keys: Vec<&str> = section.keys().map(String::as_str).collect();
    assert_eq!(keys, ["zebra", "apple", "mango"]);
    assert_eq!(section["zebra"]["altText"], "Zebra");
    let bound: Vec<(&str, &str)> = found
        .bindings
        .iter()
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert_eq!(
        bound,
        [
            ("thumbnails.zebra", "20"),
            ("thumbnails.apple", "10"),
            ("thumbnails.mango", "30")
        ]
    );
    assert!(env.writes().is_empty());
}

// ------------------------------------------------------------ nothing to order

#[tokio::test]
async fn removing_the_only_item_plans_the_removal_and_no_order_entry() {
    for (name, project) in [
        ("plan-remove-only-empty", json!({})),
        ("plan-remove-only-section", json!({"thumbnails": {}})),
    ] {
        let env = Env::new(name);
        env.list(vec![image(30, "Old")]);
        let mut state = State::new();
        env.bind(&mut state, "old", "30", "old.png", b"old bytes");
        let found = run_plan(&env, &[thumbnails()], project, &state).await;
        assert_eq!(resource(&found, "thumbnails.old").action, Action::Remove);
        assert!(found.orders.is_empty(), "{name}: {:?}", found.orders);
        assert!(found.has_changes());
    }
}

#[tokio::test]
async fn applying_the_removal_of_the_only_item_sends_no_order_request() {
    let env = Env::new("apply-remove-only");
    env.write_routes();
    env.transport
        .route_json(Method::Delete, DELETE, 200, json!({}));
    env.list_times(vec![image(30, "Old")], 1);
    env.list(vec![]);
    let mut state = State::new();
    env.bind(&mut state, "old", "30", "old.png", b"old bytes");
    let applied = run_apply(&env, thumbnails(), json!({}), state).await;
    assert_eq!(result(&applied, "thumbnails.old").outcome, Outcome::Removed);
    env.assert_writes(&[(Method::Delete, "images/30")]);
    assert!(applied.report.orders.is_empty());
}
