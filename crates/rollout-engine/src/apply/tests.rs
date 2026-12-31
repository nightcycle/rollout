//! Tests for `apply`. Every client here is built over a `RoutedTransport` with a `FakeClock`, and
//! every store is a `MemoryStore`: nothing in this file can open a connection.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_state::{
    LockRecord, MemoryStore, Revision, StoreError, Versioned, acquire_lock, release_lock,
};
use serde_json::json;

use super::*;
use crate::file_sha256;
use crate::testing::{
    COOKIE, KEY, RoutedClient, routed_client_with_clock, routed_client_without_cookie,
};

const NOW: u64 = 1_000;

fn experience() -> Definition {
    Definition::from_yaml_str(
        r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  cloud:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
  legacy:
    op: PATCH develop/v2/universes/{universeId}/configuration
    params: { universeId: $id }
    body: json
properties:
  visibility:
    type: string
    read: cloud:/visibility
    write: cloud:/visibility
  desktop:
    type: boolean
    read: cloud:/desktopEnabled
    write: cloud:/desktopEnabled
  chat:
    type: boolean
    read: cloud:/voiceChatEnabled
    write: legacy:/voiceChatEnabled
"#,
    )
    .unwrap()
}

/// A game pass kind. `create` is the whole `create:` block, or empty for a kind rollout cannot
/// create; `remove` is the whole `remove:` block, or empty.
fn pass(create: &str, remove: &str) -> Definition {
    let text = format!(
        r#"
kind: pass
section: passes
parent: experience
label:
  from: main:/name
list:
  op: GET apis/game-passes/v1/universes/{{universeId}}/game-passes/creator
  params: {{ universeId: $experience.id }}
  items: /gamePasses
  id: /gamePassId
read:
  main:
    op: GET apis/game-passes/v1/universes/{{universeId}}/game-passes/{{gamePassId}}/creator
    params: {{ universeId: $experience.id, gamePassId: $id }}
{create}
update:
  main:
    op: PATCH apis/game-passes/v1/universes/{{universeId}}/game-passes/{{gamePassId}}
    params: {{ universeId: $experience.id, gamePassId: $id }}
    body: multipart
{remove}
properties:
  name:
    type: string
    read: main:/name
    write: [create:/name, main:/name]
  description:
    type: string
    read: main:/description
    default: ""
    write: [create:/description, main:/description]
  forSale:
    type: boolean
    read: main:/isForSale
    write: [create:/isForSale, main:/isForSale]
  price:
    type: integer
    read: main:/priceInformation/defaultPriceInRobux
    write: main:/price
  icon:
    type: file
    read: main:/iconAssetId
    extension: png
    write: [create:/files, main:/file]
"#
    );
    Definition::from_yaml_str(&text).unwrap()
}

const CREATE: &str = r#"create:
  op: POST apis/game-passes/v1/universes/{universeId}/game-passes
  params: { universeId: $experience.id }
  body: multipart
  id: /gamePassId"#;

const CREATE_COSTS: &str = r#"create:
  op: POST apis/game-passes/v1/universes/{universeId}/game-passes
  params: { universeId: $experience.id }
  body: multipart
  id: /gamePassId
  costs-robux: true"#;

/// A place-like kind published as raw bytes.
fn build() -> Definition {
    Definition::from_yaml_str(
        r#"
kind: build
section: builds
parent: experience
label:
  from: main:/name
list:
  op: GET develop/v1/universes/{universeId}/places
  params: { universeId: $experience.id }
  items: /data
  id: /id
read:
  main:
    op: GET apis/cloud/v2/universes/{universeId}/places/{placeId}
    params: { universeId: $experience.id, placeId: $id }
update:
  publish:
    op: POST apis/universes/v1/{universeId}/places/{placeId}/versions
    params: { universeId: $experience.id, placeId: $id, versionType: Published }
    body: raw
    identity: /versionNumber
properties:
  file:
    type: file
    read: main:/versionNumber
    write: publish:/
"#,
    )
    .unwrap()
}

type Hook = Box<dyn Fn() + Send>;

/// A `StateStore` over a `MemoryStore` that records what apply does to it.
#[derive(Clone)]
struct SpyStore {
    inner: MemoryStore,
    transport: RoutedTransport,
    log: Arc<Mutex<Vec<String>>>,
    /// The number of requests seen, and the state, at each write.
    writes: Arc<Mutex<Vec<(usize, State)>>>,
    on_create_lock: Arc<Mutex<Option<Hook>>>,
    /// The lock as stored at each write.
    locks_at_write: Arc<Mutex<Vec<Option<LockRecord>>>>,
    /// A lock to put in place of the run's after its next write, as if another run took it.
    steal_after_write: Arc<Mutex<Option<LockRecord>>>,
    /// How many writes pass before `steal_after_write` takes effect.
    writes_before_steal: Arc<Mutex<usize>>,
    /// The clock the client runs on, and the seconds a state write takes on it: a run that lasts
    /// is made by a store that is slow.
    clock: FakeClock,
    write_takes: Arc<AtomicU64>,
}

impl SpyStore {
    fn new(transport: &RoutedTransport, clock: FakeClock) -> Self {
        Self {
            clock,
            write_takes: Arc::default(),
            inner: MemoryStore::new(),
            transport: transport.clone(),
            log: Arc::default(),
            writes: Arc::default(),
            on_create_lock: Arc::default(),
            locks_at_write: Arc::default(),
            steal_after_write: Arc::default(),
            writes_before_steal: Arc::default(),
        }
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn writes(&self) -> Vec<(usize, State)> {
        self.writes.lock().unwrap().clone()
    }

    fn note(&self, what: &str) {
        self.log.lock().unwrap().push(what.to_owned());
    }
}

impl StateStore for SpyStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        self.note("write");
        self.clock.advance(Duration::from_secs(
            self.write_takes.load(AtomicOrdering::SeqCst),
        ));
        let result = self.inner.write(state, expected).await;
        if result.is_ok() {
            self.writes
                .lock()
                .unwrap()
                .push((self.transport.requests().len(), state.clone()));
            let lock = self.inner.read_lock().await?;
            self.locks_at_write.lock().unwrap().push(lock);
            // The writes to let through first: the first save of an apply with creates only writes
            // down what it is about to create.
            let stolen = {
                let mut wait = self.writes_before_steal.lock().unwrap();
                if *wait > 0 {
                    *wait -= 1;
                    None
                } else {
                    self.steal_after_write.lock().unwrap().take()
                }
            };
            if let Some(other) = stolen {
                self.inner.delete_lock().await?;
                self.inner.create_lock(&other).await?;
            }
        }
        result
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.note("create_lock");
        if let Some(hook) = self.on_create_lock.lock().unwrap().as_ref() {
            hook();
        }
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.note("replace_lock");
        self.inner.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.note("remove_lock");
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.note("delete_lock");
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

struct Harness {
    client: RoutedClient,
    transport: RoutedTransport,
    clock: FakeClock,
    store: SpyStore,
    dir: PathBuf,
    state: State,
    version: Option<String>,
}

impl Harness {
    /// `name` picks a directory of its own for the test's files.
    fn new(name: &str) -> Self {
        let (client, transport, clock) = routed_client_with_clock();
        let store = SpyStore::new(&transport, clock.clone());
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-engine-apply-tests")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self {
            client,
            transport,
            clock,
            store,
            dir,
            state: State::new(),
            version: None,
        }
    }

    /// The same harness with a client that has no cookie it may use: none at all, or one the
    /// project's `auth: key-only` forbids.
    fn without_cookie(mut self, forbidden_by_project: bool) -> Self {
        let (client, transport) = routed_client_without_cookie(forbidden_by_project);
        self.store = SpyStore::new(&transport, self.clock.clone());
        self.client = client;
        self.transport = transport;
        self
    }

    fn file(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.dir.join(name), bytes).unwrap();
    }

    fn bind(&mut self, label: &str, id: &str) {
        self.state.bind(label, id);
    }

    async fn run(
        &mut self,
        definitions: &[Definition],
        project: Value,
        allow_purchases: bool,
        publish: bool,
    ) -> Result<ApplyReport, EngineError> {
        let sections = project.as_object().cloned().unwrap();
        let input = ApplyInput {
            definitions,
            sections: &sections,
            universe: "100",
            project_dir: &self.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases,
                allow_spending: false,
                publish,
                written_by: "test",
                written_at: "2026-12-01T00:00:00Z",
                lock_owner: "me",
                now: NOW,
                lock_seconds: 600,
            },
        };
        apply(
            &self.client,
            &input,
            &mut self.state,
            &mut self.version,
            &self.store,
        )
        .await
    }

    /// As `run`, with every state write taking `seconds` on the client's clock, which the lease is
    /// measured on.
    async fn run_stepping(
        &mut self,
        definitions: &[Definition],
        project: Value,
        seconds: u64,
    ) -> Result<ApplyReport, EngineError> {
        self.store
            .write_takes
            .store(seconds, AtomicOrdering::SeqCst);
        let sections = project.as_object().cloned().unwrap();
        let input = ApplyInput {
            definitions,
            sections: &sections,
            universe: "100",
            project_dir: &self.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "test",
                written_at: "2026-12-01T00:00:00Z",
                lock_owner: "me",
                now: NOW,
                lock_seconds: 600,
            },
        };
        apply(
            &self.client,
            &input,
            &mut self.state,
            &mut self.version,
            &self.store,
        )
        .await
    }

    /// Every request that is not a GET, in order.
    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    /// The writes were exactly these, in order, and every request matched a route the test set up.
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

    async fn assert_unlocked(&self) {
        assert_eq!(self.store.read_lock().await.unwrap(), None);
    }
}

fn assert_no_secrets(text: &str) {
    assert!(!text.contains(KEY), "an API key leaked: {text}");
    assert!(!text.contains(COOKIE), "a cookie leaked: {text}");
    assert!(!text.contains("cookievalue987"), "a cookie leaked: {text}");
}

/// No credential in any error, reason or warning text.
fn assert_clean(report: &ApplyReport) {
    assert_no_secrets(&report.to_json().to_string());
    for resource in &report.resources {
        assert_no_secrets(&format!("{resource:?}"));
    }
}

fn find<'a>(report: &'a ApplyReport, address: &str) -> &'a ResourceResult {
    report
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

fn bytes_body(request: &HttpRequest) -> (&str, &[u8]) {
    match request.body.as_ref().unwrap() {
        Body::Bytes { content_type, data } => (content_type, data),
        other => panic!("expected a bytes body, found {other:?}"),
    }
}

fn form_text(request: &HttpRequest) -> String {
    let (content_type, data) = bytes_body(request);
    assert!(
        content_type.starts_with("multipart/form-data"),
        "{content_type}"
    );
    String::from_utf8_lossy(data).into_owned()
}

const EXP: &str = "cloud/v2/universes/100";
const PASS_ROOT: &str = "game-passes/v1/universes/100/game-passes";

fn pass_url(id: &str) -> String {
    format!("{PASS_ROOT}/{id}")
}

fn pass_read_url(id: &str) -> String {
    format!("{PASS_ROOT}/{id}/creator")
}

fn pass_body(name: &str, price: i64, icon: i64) -> Value {
    json!({
        "gamePassId": 555,
        "name": name,
        "description": "",
        "isForSale": true,
        "priceInformation": {"defaultPriceInRobux": price},
        "iconAssetId": icon,
    })
}

#[tokio::test]
async fn no_changes_takes_no_lock_saves_nothing_and_writes_nothing() {
    let mut h = Harness::new("no_changes");
    h.transport.route_json(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PRIVATE", "desktopEnabled": true}),
    );
    let report = h
        .run(
            &[experience()],
            json!({"experience": {"visibility": "PRIVATE", "desktop": true}}),
            false,
            false,
        )
        .await
        .unwrap();
    assert_eq!(report.resources.len(), 1);
    assert_eq!(report.resources[0].outcome, Outcome::Unchanged);
    assert_eq!(report.state_saves, 0);
    assert!(report.succeeded());
    assert!(
        h.store.log().is_empty(),
        "the store was used: {:?}",
        h.store.log()
    );
    assert_eq!(h.version, None);
    h.assert_writes(&[]);
    assert_clean(&report);
}

#[tokio::test]
async fn update_of_two_json_properties_is_one_patch_with_a_mask() {
    let mut h = Harness::new("update_two");
    let old = json!({"visibility": "PRIVATE", "desktopEnabled": true});
    let new = json!({"visibility": "PUBLIC", "desktopEnabled": false});
    h.transport.route_json_times(Method::Get, EXP, 200, old, 1);
    h.transport.route_json(Method::Get, EXP, 200, new);
    h.transport.route_json(Method::Patch, EXP, 200, json!({}));
    let report = h
        .run(
            &[experience()],
            json!({"experience": {"visibility": "PUBLIC", "desktop": false}}),
            false,
            false,
        )
        .await
        .unwrap();

    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["visibility", "desktop"]);
    assert!(r.unconfirmed.is_empty() && r.skipped.is_empty() && r.error.is_none());
    assert_eq!(r.id.as_deref(), Some("100"));
    // Nothing in state changed, but the one save before the first write moves its version.
    assert_eq!(report.state_saves, 1);
    assert_eq!(h.store.log(), ["create_lock", "write", "remove_lock"]);
    assert!(report.succeeded());

    h.assert_writes(&[(Method::Patch, EXP)]);
    let patch = &h.writes()[0];
    assert_eq!(
        json_body(patch),
        &json!({"visibility": "PUBLIC", "desktopEnabled": false})
    );
    assert!(patch.url.contains("updateMask=visibility"), "{}", patch.url);
    assert!(patch.url.contains("desktopEnabled"), "{}", patch.url);
    // Two reads of the universe: the plan's and the confirm.
    let gets = h
        .transport
        .requests()
        .iter()
        .filter(|r| r.method == Method::Get)
        .count();
    assert_eq!(gets, 2);

    h.assert_unlocked().await;
    assert_eq!(h.version.as_deref(), Some("1"));
    assert_eq!(h.state.serial, 1);

    let json = report.to_json();
    assert_eq!(json["succeeded"], json!(true));
    assert_eq!(json["stateSaves"], json!(1));
    assert_eq!(json["resources"][0]["outcome"], json!("updated"));
    assert_eq!(
        json["resources"][0]["written"],
        json!(["visibility", "desktop"])
    );
    assert_clean(&report);
}

#[tokio::test]
async fn read_back_that_still_shows_the_old_value_is_unconfirmed() {
    let mut h = Harness::new("unconfirmed");
    h.transport.route_json(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PRIVATE", "desktopEnabled": true}),
    );
    h.transport.route_json(Method::Patch, EXP, 200, json!({}));
    let report = h
        .run(
            &[experience()],
            json!({"experience": {"desktop": false}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Updated);
    assert_eq!(r.written, ["desktop"]);
    assert_eq!(
        r.unconfirmed,
        [Skipped {
            name: "desktop".to_owned(),
            reason: "written, but the live value did not change".to_owned()
        }]
    );
    assert!(report.succeeded());
    h.assert_writes(&[(Method::Patch, EXP)]);
    assert_clean(&report);
}

#[tokio::test]
async fn create_sends_a_form_binds_before_any_other_call_and_records_the_file() {
    let mut h = Harness::new("create_full");
    h.file("icon.png", b"\x89PNGfake-icon-bytes");
    h.transport
        .route_json(Method::Post, PASS_ROOT, 200, json!({"gamePassId": 555}));
    h.transport
        .route_json(Method::Patch, &pass_url("555"), 200, json!({}));
    h.transport.route_json(
        Method::Get,
        &pass_read_url("555"),
        200,
        pass_body("VIP", 100, 9001),
    );
    let report = h
        .run(
            &[pass(CREATE, "")],
            json!({"passes": {"vip": {
                "name": "VIP", "forSale": true, "price": 100, "icon": "icon.png"
            }}}),
            false,
            false,
        )
        .await
        .unwrap();

    let r = find(&report, "passes.vip");
    assert_eq!(r.outcome, Outcome::Created, "{r:?}");
    assert_eq!(r.id.as_deref(), Some("555"));
    assert!(r.error.is_none() && r.unconfirmed.is_empty(), "{r:?}");
    assert_eq!(r.written, ["name", "forSale", "icon", "price"]);

    h.assert_writes(&[(Method::Post, PASS_ROOT), (Method::Patch, &pass_url("555"))]);
    let writes = h.writes();
    let form = form_text(&writes[0]);
    assert!(form.contains("name=\"name\"\r\n\r\nVIP"), "{form}");
    assert!(form.contains("name=\"isForSale\"\r\n\r\ntrue"), "{form}");
    assert!(
        form.contains("name=\"files\"; filename=\"icon.png\"\r\nContent-Type: image/png"),
        "{form}"
    );
    assert!(form.contains("fake-icon-bytes"), "{form}");
    assert!(
        !form.contains("price"),
        "price belongs to the update: {form}"
    );
    let update = form_text(&writes[1]);
    assert!(update.contains("name=\"price\"\r\n\r\n100"), "{update}");

    // The pending create was saved before the POST, the ID after the POST and before the PATCH.
    let saved = h.store.writes();
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[0].0, 0, "the first save came before any request");
    assert!(saved[0].1.is_pending("passes.vip"));
    assert!(saved[0].1.resource("passes.vip").is_none());
    assert_eq!(saved[1].0, 1, "the second save came after exactly the POST");
    assert_eq!(saved[1].1.resource("passes.vip").unwrap().id, "555");
    assert!(!saved[1].1.is_pending("passes.vip"));
    assert!(saved[1].1.resource("passes.vip").unwrap().files.is_empty());
    assert_eq!(report.state_saves, 3);

    let hash = file_sha256(&h.dir.join("icon.png")).unwrap();
    let binding = &h.state.resource("passes.vip").unwrap().files["icon"];
    assert_eq!(binding, &FileBinding::new(&hash, "9001", false));
    assert_eq!(
        saved[2].1.resource("passes.vip").unwrap().files["icon"],
        *binding
    );
    h.assert_unlocked().await;
    assert_clean(&report);
}

#[tokio::test]
async fn create_without_an_id_in_the_response_fails_and_binds_nothing() {
    let mut h = Harness::new("create_no_id");
    h.transport
        .route_json(Method::Post, PASS_ROOT, 200, json!({"other": 1}));
    let report = h
        .run(
            &[pass(CREATE, "")],
            json!({"passes": {"vip": {"name": "VIP", "price": 5}}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Failed);
    assert!(
        r.error.as_deref().unwrap().contains("no usable ID"),
        "{r:?}"
    );
    assert!(r.written.is_empty());
    assert!(!report.succeeded());
    // The create was made and its ID is unknown: nothing is bound, and the address stays pending
    // for a person to adopt the item.
    assert!(h.state.resources.is_empty());
    assert!(h.state.is_pending("passes.vip"));
    assert_eq!(report.state_saves, 1);
    assert_eq!(h.store.writes().len(), 1);
    h.assert_writes(&[(Method::Post, PASS_ROOT)]);
    h.assert_unlocked().await;
    assert_clean(&report);
}

#[tokio::test]
async fn create_then_update_with_the_new_id_for_a_property_only_an_update_carries() {
    let mut h = Harness::new("create_then_update");
    h.transport
        .route_json(Method::Post, PASS_ROOT, 200, json!({"gamePassId": 777}));
    h.transport
        .route_json(Method::Patch, &pass_url("777"), 200, json!({}));
    h.transport.route_json(
        Method::Get,
        &pass_read_url("777"),
        200,
        pass_body("VIP", 250, 0),
    );
    let report = h
        .run(
            &[pass(CREATE, "")],
            json!({"passes": {"vip": {"name": "VIP", "price": 250}}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Created, "{r:?}");
    assert_eq!(r.id.as_deref(), Some("777"));
    assert_eq!(r.written, ["name", "price"]);
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    h.assert_writes(&[(Method::Post, PASS_ROOT), (Method::Patch, &pass_url("777"))]);
    let writes = h.writes();
    assert!(!form_text(&writes[0]).contains("price"));
    assert!(form_text(&writes[1]).contains("name=\"price\"\r\n\r\n250"));
    assert_eq!(h.state.resource("passes.vip").unwrap().id, "777");
    assert_clean(&report);
}

#[tokio::test]
async fn a_kind_with_no_create_is_a_skip_in_the_plan_and_apply_sends_nothing() {
    let mut h = Harness::new("no_create");
    let report = h
        .run(
            &[pass("", "")],
            json!({"passes": {"vip": {"name": "VIP"}}}),
            true,
            true,
        )
        .await
        .unwrap();
    // The plan holds no create, so apply has no change to carry out. The skip is the plan's own,
    // carried through.
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Unchanged);
    assert_eq!(
        r.skipped[0].reason,
        "rollout cannot create a pass: create it on Roblox, then run rollout import"
    );
    assert!(r.error.is_none());
    assert!(report.succeeded());
    assert!(h.transport.requests().is_empty());
    assert!(h.state.resources.is_empty());
    assert_eq!(report.state_saves, 0);
    assert_clean(&report);
}

#[tokio::test]
async fn apply_still_skips_a_create_of_a_kind_that_has_none_when_the_plan_asks_for_one() {
    // The net under the plan: a plan made by hand, or by an older rollout, that asks for the
    // create. The two texts match the plan's.
    for (definition, address, reason) in [
        (
            pass("", ""),
            "passes.vip",
            "rollout cannot create a pass: create it on Roblox, then run rollout import",
        ),
        (
            {
                let mut no_list = pass("", "");
                no_list.list = None;
                no_list
            },
            "passes.vip",
            "rollout cannot create a pass: adopt an existing one with rollout state bind passes.vip <id>",
        ),
    ] {
        let mut h = Harness::new("no_create_net");
        let definitions = [definition];
        let sections = json!({"passes": {"vip": {"name": "VIP"}}})
            .as_object()
            .cloned()
            .unwrap();
        let planned = Plan {
            universe: "100".to_owned(),
            resources: vec![ResourcePlan {
                address: address.to_owned(),
                kind: "pass".to_owned(),
                id: None,
                action: Action::Create,
                changes: vec![crate::plan::PropertyChange {
                    name: "name".to_owned(),
                    from: None,
                    to: json!("VIP"),
                    note: None,
                }],
                skipped: Vec::new(),
                notes: Vec::new(),
                desired: vec![("name".to_owned(), json!("VIP"))],
                live: Vec::new(),
                defaulted: Vec::new(),
                sent_with: Vec::new(),
                uploads: Vec::new(),
                unjudged: Vec::new(),
            }],
            orders: Vec::new(),
            warnings: Warnings::new(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: Some(crate::plan::LockSeen::Free),
            unsettled: Vec::new(),
            observed: Vec::new(),
        };
        let input = ApplyInput {
            definitions: &definitions,
            sections: &sections,
            universe: "100",
            project_dir: &h.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: true,
                allow_spending: false,
                publish: true,
                written_by: "test",
                written_at: "2026-12-01T00:00:00Z",
                lock_owner: "me",
                now: NOW,
                lock_seconds: 600,
            },
        };
        let report = apply_plan(
            &h.client,
            &input,
            &planned,
            &mut h.state,
            &mut h.version,
            &h.store,
        )
        .await
        .unwrap();
        let r = &report.resources[0];
        assert_eq!(r.outcome, Outcome::Skipped);
        assert_eq!(r.skipped[0].name, "(create)");
        assert_eq!(r.skipped[0].reason, reason);
        assert!(r.error.is_none());
        assert!(h.transport.requests().is_empty());
        assert!(h.state.resources.is_empty());
        h.assert_unlocked().await;
        assert_clean(&report);
    }
}

#[tokio::test]
async fn a_create_that_costs_robux_needs_allow_purchases() {
    let mut h = Harness::new("costs_robux_no");
    let report = h
        .run(
            &[pass(CREATE_COSTS, "")],
            json!({"passes": {"vip": {"name": "VIP"}}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Skipped);
    assert_eq!(
        r.skipped[0].reason,
        "creating this can cost Robux; pass --allow-purchases"
    );
    assert!(h.transport.requests().is_empty());
    assert!(h.state.resources.is_empty());
    h.assert_unlocked().await;
    assert_clean(&report);

    let mut h = Harness::new("costs_robux_yes");
    h.transport
        .route_json(Method::Post, PASS_ROOT, 200, json!({"gamePassId": 555}));
    h.transport.route_json(
        Method::Get,
        &pass_read_url("555"),
        200,
        pass_body("VIP", 0, 0),
    );
    let report = h
        .run(
            &[pass(CREATE_COSTS, "")],
            json!({"passes": {"vip": {"name": "VIP"}}}),
            true,
            false,
        )
        .await
        .unwrap();
    assert_eq!(report.resources[0].outcome, Outcome::Created);
    h.assert_writes(&[(Method::Post, PASS_ROOT)]);
    assert_eq!(h.state.resource("passes.vip").unwrap().id, "555");
    assert_clean(&report);
}

#[tokio::test]
async fn an_update_that_costs_robux_is_skipped_without_allow_purchases() {
    let costly_update = format!("{}\n    costs-robux: true", "");
    let mut text = pass(CREATE, "");
    // Rebuild the kind with a costly update call.
    let _ = costly_update;
    text.update[0].1.costs_robux = true;
    let mut h = Harness::new("costs_robux_update");
    h.bind("passes.vip", "555");
    h.transport.route_json(
        Method::Get,
        &pass_read_url("555"),
        200,
        pass_body("Old", 1, 0),
    );
    let report = h
        .run(
            std::slice::from_ref(&text),
            json!({"passes": {"vip": {"name": "New"}}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Skipped);
    assert_eq!(r.skipped[0].name, "name");
    assert_eq!(
        r.skipped[0].reason,
        "creating this can cost Robux; pass --allow-purchases"
    );
    h.assert_writes(&[]);
    assert_eq!(report.state_saves, 0);
    assert_clean(&report);
}

#[tokio::test]
async fn a_failed_update_is_reported_and_the_next_resource_is_still_applied() {
    let mut h = Harness::new("failed_update");
    h.bind("passes.a", "555");
    h.bind("passes.b", "556");
    for id in ["555", "556"] {
        h.transport.route_json_times(
            Method::Get,
            &pass_read_url(id),
            200,
            pass_body("Old", 1, 0),
            1,
        );
    }
    h.transport.route_json(
        Method::Get,
        &pass_read_url("556"),
        200,
        pass_body("New", 1, 0),
    );
    h.transport.route_json(
        Method::Patch,
        &pass_url("555"),
        500,
        json!({"message": "boom"}),
    );
    h.transport
        .route_json(Method::Patch, &pass_url("556"), 200, json!({}));
    let report = h
        .run(
            &[pass(CREATE, "")],
            json!({"passes": {"a": {"name": "New"}, "b": {"name": "New"}}}),
            false,
            false,
        )
        .await
        .unwrap();

    let a = find(&report, "passes.a");
    assert_eq!(a.outcome, Outcome::Failed);
    let message = a.error.as_deref().unwrap();
    assert!(
        message.contains("HTTP 500") && message.contains("boom"),
        "{message}"
    );
    assert!(a.written.is_empty());
    let b = find(&report, "passes.b");
    assert_eq!(b.outcome, Outcome::Updated, "{b:?}");
    assert_eq!(b.written, ["name"]);
    assert!(!report.succeeded());
    assert_eq!(report.state_saves, 1);
    h.assert_writes(&[
        (Method::Patch, &pass_url("555")),
        (Method::Patch, &pass_url("556")),
    ]);
    h.assert_unlocked().await;
    assert_clean(&report);
}

#[tokio::test]
async fn when_the_second_call_fails_the_first_calls_properties_stay_written() {
    let mut h = Harness::new("second_call_fails");
    h.transport.route_json_times(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PRIVATE", "voiceChatEnabled": false}),
        1,
    );
    h.transport.route_json(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PUBLIC", "voiceChatEnabled": false}),
    );
    h.transport.route_json(Method::Patch, EXP, 200, json!({}));
    h.transport.route_json(
        Method::Patch,
        "v2/universes/100/configuration",
        500,
        json!({"message": "nope"}),
    );
    let report = h
        .run(
            &[experience()],
            json!({"experience": {"visibility": "PUBLIC", "chat": true}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Failed);
    assert_eq!(r.written, ["visibility"]);
    assert!(r.error.as_deref().unwrap().contains("HTTP 500"), "{r:?}");
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    h.assert_writes(&[
        (Method::Patch, EXP),
        (Method::Patch, "v2/universes/100/configuration"),
    ]);
    assert_eq!(report.state_saves, 1);
    h.assert_unlocked().await;
    assert_clean(&report);
}

#[tokio::test]
async fn a_raw_upload_is_skipped_without_publish() {
    let mut h = Harness::new("raw_no_publish");
    h.file("place.rbxl", b"binary-place");
    h.bind("builds.main", "7");
    let report = h
        .run(
            &[build()],
            json!({"builds": {"main": {"file": "place.rbxl"}}}),
            true,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Skipped);
    assert_eq!(
        r.skipped,
        [Skipped {
            name: "file".to_owned(),
            reason: "needs --publish".to_owned()
        }]
    );
    assert!(h.transport.requests().is_empty());
    assert!(h.state.resource("builds.main").unwrap().files.is_empty());
    assert_eq!(report.state_saves, 0);
    assert_clean(&report);
}

#[tokio::test]
async fn a_raw_upload_sends_the_files_bytes_and_binds_the_identity_from_the_response() {
    let mut h = Harness::new("raw_publish");
    let bytes = b"<roblox>place</roblox>";
    h.file("place.rbxlx", bytes);
    h.bind("builds.main", "7");
    h.transport.route_json(
        Method::Post,
        "universes/v1/100/places/7/versions",
        200,
        json!({"versionNumber": 12}),
    );
    let report = h
        .run(
            &[build()],
            json!({"builds": {"main": {"file": "place.rbxlx"}}}),
            false,
            true,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["file"]);
    assert!(r.unconfirmed.is_empty());
    h.assert_writes(&[(Method::Post, "universes/v1/100/places/7/versions")]);
    let request = &h.writes()[0];
    assert!(
        request.url.contains("versionType=Published"),
        "{}",
        request.url
    );
    let (content_type, data) = bytes_body(request);
    assert_eq!(content_type, "application/xml");
    assert_eq!(data, bytes);
    let hash = file_sha256(&h.dir.join("place.rbxlx")).unwrap();
    assert_eq!(
        h.state.resource("builds.main").unwrap().files["file"],
        FileBinding::new(&hash, "12", false)
    );
    // The identity came with the response, so nothing was read back.
    assert_eq!(h.transport.requests().len(), 1);
    assert_eq!(report.state_saves, 2);
    assert_clean(&report);
}

#[tokio::test]
async fn an_identity_that_cannot_be_found_is_unconfirmed_and_no_binding_is_recorded() {
    let mut h = Harness::new("no_identity");
    h.file("place.rbxl", b"x");
    h.bind("builds.main", "7");
    h.transport.route_json(
        Method::Post,
        "universes/v1/100/places/7/versions",
        200,
        json!({}),
    );
    h.transport.route_json(
        Method::Get,
        "cloud/v2/universes/100/places/7",
        200,
        json!({"path": "somewhere"}),
    );
    let report = h
        .run(
            &[build()],
            json!({"builds": {"main": {"file": "place.rbxl"}}}),
            false,
            true,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(
        r.unconfirmed,
        [Skipped {
            name: "file".to_owned(),
            reason: "uploaded, but its new identity could not be read".to_owned()
        }]
    );
    assert!(h.state.resource("builds.main").unwrap().files.is_empty());
    assert!(report.succeeded());
    h.assert_writes(&[(Method::Post, "universes/v1/100/places/7/versions")]);
    assert_clean(&report);
}

#[tokio::test]
async fn removing_with_set_writes_the_values_then_unbinds() {
    let mut h = Harness::new("remove_set");
    h.bind("passes.old", "555");
    h.transport
        .route_json(Method::Patch, &pass_url("555"), 200, json!({}));
    h.transport.route_json(
        Method::Get,
        &pass_read_url("555"),
        200,
        json!({"gamePassId": 555, "isForSale": false}),
    );
    let report = h
        .run(
            &[pass(CREATE, "remove:\n  set: { forSale: false }")],
            json!({}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Removed, "{r:?}");
    assert_eq!(r.written, ["forSale"]);
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    h.assert_writes(&[(Method::Patch, &pass_url("555"))]);
    assert!(form_text(&h.writes()[0]).contains("name=\"isForSale\"\r\n\r\nfalse"));
    assert!(h.state.resource("passes.old").is_none());
    assert_eq!(report.state_saves, 2);
    let saved = h.store.writes();
    assert!(saved[0].1.resource("passes.old").is_some());
    assert!(saved[1].1.resource("passes.old").is_none());
    h.assert_unlocked().await;
    assert_clean(&report);
}

#[tokio::test]
async fn a_failed_removal_write_keeps_the_resource_bound() {
    let mut h = Harness::new("remove_set_fails");
    h.bind("passes.old", "555");
    h.transport.route_json(
        Method::Patch,
        &pass_url("555"),
        500,
        json!({"message": "no"}),
    );
    let report = h
        .run(
            &[pass(CREATE, "remove:\n  set: { forSale: false }")],
            json!({}),
            false,
            false,
        )
        .await
        .unwrap();
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
    assert!(h.state.resource("passes.old").is_some());
    assert_eq!(report.state_saves, 1);
    h.assert_writes(&[(Method::Patch, &pass_url("555"))]);
    assert_clean(&report);
}

#[tokio::test]
async fn removing_with_none_makes_no_call_and_unbinds() {
    let mut h = Harness::new("remove_none");
    h.bind("passes.old", "555");
    let report = h
        .run(&[pass(CREATE, "")], json!({}), false, false)
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Removed);
    assert!(r.written.is_empty());
    assert!(h.transport.requests().is_empty());
    assert!(h.state.resource("passes.old").is_none());
    assert_eq!(report.state_saves, 1);
    assert_eq!(h.store.log(), ["create_lock", "write", "remove_lock"]);
    // The save is stamped, and the store's version is carried forward.
    assert_eq!(h.version.as_deref(), Some("1"));
    assert_eq!(h.state.serial, 1);
    assert_eq!(h.state.written_by, "test");
    assert_eq!(h.state.written_at, "2026-12-01T00:00:00Z");
    assert_eq!(report.to_json()["stateSaves"], json!(1));
    assert_clean(&report);
}

#[tokio::test]
async fn a_file_missing_at_write_time_fails_that_resource_only() {
    let mut h = Harness::new("missing_file");
    h.file("a.png", b"a");
    // The file exists when the plan hashes it and is gone when the lock is taken.
    let path = h.dir.join("a.png");
    *h.store.on_create_lock.lock().unwrap() = Some(Box::new(move || {
        let _ = std::fs::remove_file(&path);
    }));
    h.transport
        .route_json(Method::Post, PASS_ROOT, 200, json!({"gamePassId": 555}));
    h.transport.route_json(
        Method::Get,
        &pass_read_url("555"),
        200,
        pass_body("B", 0, 0),
    );
    let report = h
        .run(
            &[pass(CREATE, "")],
            json!({"passes": {
                "a": {"name": "A", "icon": "a.png"},
                "b": {"name": "B"}
            }}),
            false,
            false,
        )
        .await
        .unwrap();
    let a = find(&report, "passes.a");
    assert_eq!(a.outcome, Outcome::Failed);
    assert!(a.error.as_deref().unwrap().contains("a.png"), "{a:?}");
    assert!(h.state.resource("passes.a").is_none());
    let b = find(&report, "passes.b");
    assert_eq!(b.outcome, Outcome::Created, "{b:?}");
    // Only b reached the network.
    h.assert_writes(&[(Method::Post, PASS_ROOT)]);
    assert!(form_text(&h.writes()[0]).contains("\r\n\r\nB"));
    assert!(!report.succeeded());
    assert_clean(&report);
}

#[tokio::test]
async fn a_lock_held_by_someone_else_stops_apply_before_any_write() {
    let mut h = Harness::new("locked");
    h.transport
        .route_json(Method::Get, EXP, 200, json!({"visibility": "PRIVATE"}));
    acquire_lock(&h.store, "someone-else", NOW, 600, None)
        .await
        .unwrap();
    let error = h
        .run(
            &[experience()],
            json!({"experience": {"visibility": "PUBLIC"}}),
            false,
            false,
        )
        .await
        .unwrap_err();
    assert_eq!(
        error,
        EngineError::Locked {
            holder: "someone-else".to_owned(),
            expires_at: NOW + 600
        }
    );
    h.assert_writes(&[]);
    assert!(h.store.writes().is_empty());
    // The other run's lock is left alone.
    assert_eq!(
        h.store.read_lock().await.unwrap().map(|l| l.owner),
        Some("someone-else".to_owned())
    );
    assert_no_secrets(&error.to_string());
    let _ = release_lock(&h.store, "someone-else").await;
}

#[tokio::test]
async fn a_conflicting_save_is_a_state_error_and_the_lock_is_still_released() {
    let mut h = Harness::new("conflict");
    // Removing a pass changes state, so apply has to save.
    h.bind("passes.old", "555");
    // Someone else saved state first; apply thinks there was none.
    h.store.inner.write(&State::new(), None).await.unwrap();
    let error = h
        .run(&[pass(CREATE, "")], json!({}), false, false)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, EngineError::State { message } if message.contains("someone else")),
        "{error:?}"
    );
    h.assert_unlocked().await;
    assert_eq!(
        h.store.log().last().map(String::as_str),
        Some("remove_lock")
    );
    assert_no_secrets(&error.to_string());
}

#[tokio::test]
async fn a_plan_error_is_returned_before_any_lock_or_write() {
    let mut h = Harness::new("plan_error");
    let error = h
        .run(
            &[experience()],
            json!({"experience": {"nonsense": 1}}),
            false,
            false,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&error, EngineError::Invalid { location, .. } if location == "experience.nonsense"),
        "{error:?}"
    );
    assert!(h.transport.requests().is_empty());
    assert!(h.store.log().is_empty());
}

#[tokio::test]
async fn a_property_with_no_write_is_skipped_as_unwritable() {
    let definition = Definition::from_yaml_str(
        r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  cloud:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
properties:
  visibility:
    type: string
    read: cloud:/visibility
    write: cloud:/visibility
  desktop:
    type: boolean
    read: cloud:/desktopEnabled
"#,
    )
    .unwrap();
    let mut h = Harness::new("unwritable");
    h.transport.route_json_times(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PRIVATE", "desktopEnabled": true}),
        1,
    );
    h.transport.route_json(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PUBLIC", "desktopEnabled": true}),
    );
    h.transport.route_json(Method::Patch, EXP, 200, json!({}));
    let report = h
        .run(
            &[definition],
            json!({"experience": {"visibility": "PUBLIC", "desktop": false}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Updated);
    assert_eq!(r.written, ["visibility"]);
    assert_eq!(
        r.skipped,
        [Skipped {
            name: "desktop".to_owned(),
            // The plan says so, and apply passes it on: nothing can write this property.
            reason: "rollout cannot write desktop".to_owned()
        }]
    );
    h.assert_writes(&[(Method::Patch, EXP)]);
    assert_eq!(json_body(&h.writes()[0]), &json!({"visibility": "PUBLIC"}));
    assert_clean(&report);
}

// ------------------------------------------------------------ written together

/// Two properties that write into one masked field, as a social link's title and address do.
fn linked() -> Definition {
    Definition::from_yaml_str(
        r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  cloud:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
properties:
  visibility:
    type: string
    read: cloud:/visibility
    write: cloud:/visibility
  title:
    type: string
    read: cloud:/twitchSocialLink/title
    write: cloud:/twitchSocialLink/title
  uri:
    type: string
    read: cloud:/twitchSocialLink/uri
    write: cloud:/twitchSocialLink/uri
"#,
    )
    .unwrap()
}

#[tokio::test]
async fn a_change_carries_the_unchanged_property_it_shares_a_field_with() {
    let mut h = Harness::new("companion_sent");
    let link = |title: &str| json!({"twitchSocialLink": {"title": title, "uri": "https://t.tv/x"}});
    h.transport
        .route_json_times(Method::Get, EXP, 200, link("Old"), 1);
    h.transport.route_json(Method::Get, EXP, 200, link("New"));
    h.transport.route_json(Method::Patch, EXP, 200, json!({}));
    let report = h
        .run(
            &[linked()],
            json!({"experience": {"title": "New", "uri": "https://t.tv/x"}}),
            false,
            false,
        )
        .await
        .unwrap();

    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert!(r.skipped.is_empty() && r.unconfirmed.is_empty(), "{r:?}");
    h.assert_writes(&[(Method::Patch, EXP)]);
    let patch = &h.writes()[0];
    // The address did not change, and is sent anyway: the mask replaces the link as a whole.
    assert_eq!(
        json_body(patch),
        &json!({"twitchSocialLink": {"title": "New", "uri": "https://t.tv/x"}})
    );
    assert!(
        patch.url.contains("updateMask=twitchSocialLink"),
        "{}",
        patch.url
    );
    assert_clean(&report);
}

#[tokio::test]
async fn a_change_is_skipped_when_the_project_does_not_set_its_companion() {
    let mut h = Harness::new("companion_missing");
    h.transport.route_json(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PRIVATE", "twitchSocialLink": {"title": "Old", "uri": "https://t.tv/x"}}),
    );
    h.transport.route_json(Method::Patch, EXP, 200, json!({}));
    let report = h
        .run(
            &[linked()],
            json!({"experience": {"title": "New", "visibility": "PUBLIC"}}),
            false,
            false,
        )
        .await
        .unwrap();

    let r = &report.resources[0];
    // The other change still goes through; the title is not sent alone.
    assert_eq!(r.written, ["visibility"], "{r:?}");
    assert_eq!(r.skipped.len(), 1, "{r:?}");
    assert_eq!(r.skipped[0].name, "title");
    assert!(
        r.skipped[0].reason.contains("set `uri` in the project too"),
        "{r:?}"
    );
    h.assert_writes(&[(Method::Patch, EXP)]);
    let patch = &h.writes()[0];
    assert_eq!(json_body(patch), &json!({"visibility": "PUBLIC"}));
    assert!(patch.url.contains("updateMask=visibility"), "{}", patch.url);
    assert!(!patch.url.contains("twitchSocialLink"), "{}", patch.url);
    assert_clean(&report);
}

#[tokio::test]
async fn a_change_whose_only_property_is_skipped_makes_no_request() {
    let mut h = Harness::new("companion_only");
    h.transport.route_json(
        Method::Get,
        EXP,
        200,
        json!({"twitchSocialLink": {"title": "Old", "uri": "https://t.tv/x"}}),
    );
    let report = h
        .run(
            &[linked()],
            json!({"experience": {"title": "New"}}),
            false,
            false,
        )
        .await
        .unwrap();
    // The plan has no change to offer: it says why in its skip, and apply has nothing to send or
    // to skip ("A property the project does not set..." in `review_tests`).
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Unchanged, "{r:?}");
    assert!(r.written.is_empty());
    assert_eq!(r.skipped[0].name, "title");
    assert!(r.skipped[0].reason.contains("`uri`"), "{r:?}");
    h.assert_writes(&[]);
    assert_eq!(report.state_saves, 0);
    h.assert_unlocked().await;
    assert_clean(&report);
}

#[tokio::test]
async fn a_change_is_skipped_when_its_companion_could_not_be_read() {
    let mut h = Harness::new("companion_unread");
    // The address comes back as a number, so the plan cannot compare it and skips it.
    h.transport.route_json(
        Method::Get,
        EXP,
        200,
        json!({"twitchSocialLink": {"title": "Old", "uri": {"nested": true}}}),
    );
    let report = h
        .run(
            &[linked()],
            json!({"experience": {"title": "New", "uri": "https://t.tv/x"}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert!(r.written.is_empty(), "{r:?}");
    let title = r.skipped.iter().find(|s| s.name == "title").unwrap();
    assert!(title.reason.contains("could not be read"), "{r:?}");
    h.assert_writes(&[]);
    assert_clean(&report);
}

// ------------------------------------------------------------ apply_plan

#[tokio::test]
async fn apply_plan_carries_out_the_plan_it_is_given_without_reading_again() {
    let mut h = Harness::new("apply_plan");
    h.transport
        .route_json_times(Method::Get, EXP, 200, json!({"visibility": "PRIVATE"}), 1);
    h.transport
        .route_json(Method::Get, EXP, 200, json!({"visibility": "PUBLIC"}));
    h.transport.route_json(Method::Patch, EXP, 200, json!({}));
    let definitions = [experience()];
    let sections = json!({"experience": {"visibility": "PUBLIC"}})
        .as_object()
        .cloned()
        .unwrap();
    let planned = crate::testing::plan(
        &h.client,
        &crate::PlanInput {
            definitions: &definitions,
            sections: &sections,
            state: &h.state,
            universe: "100",
            project_dir: &h.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    assert!(planned.has_changes());
    assert_eq!(h.transport.requests().len(), 1);
    h.assert_writes(&[]);

    let input = ApplyInput {
        definitions: &definitions,
        sections: &sections,
        universe: "100",
        project_dir: &h.dir,
        other_tables: &[],
        unknown_tables: &[],
        options: ApplyOptions {
            allow_purchases: false,
            allow_spending: false,
            publish: false,
            written_by: "test",
            written_at: "2026-12-01T00:00:00Z",
            lock_owner: "me",
            now: NOW,
            lock_seconds: 600,
        },
    };
    let report = apply_plan(
        &h.client,
        &input,
        &planned,
        &mut h.state,
        &mut h.version,
        &h.store,
    )
    .await
    .unwrap();
    assert_eq!(report.resources[0].outcome, Outcome::Updated);
    // One read for the plan, the write, and one read to confirm: the plan was not made twice.
    let methods: Vec<Method> = h.transport.requests().iter().map(|r| r.method).collect();
    assert_eq!(methods, [Method::Get, Method::Patch, Method::Get]);
    h.assert_unlocked().await;
    assert_clean(&report);
}

// ------------------------------------------------------------ a file on a singleton

/// A singleton with an uploaded file, as the experience's icon will be.
fn singleton_with_file() -> Definition {
    Definition::from_yaml_str(
        r#"
kind: world
singleton: true
read:
  main:
    op: GET apis/cloud/v2/universes/{universeId}/places/{placeId}
    params: { universeId: $id, placeId: $id }
update:
  publish:
    op: POST apis/universes/v1/{universeId}/places/{placeId}/versions
    params: { universeId: $id, placeId: $id, versionType: Published }
    body: raw
    identity: /versionNumber
properties:
  file:
    type: file
    read: main:/versionNumber
    write: publish:/
"#,
    )
    .unwrap()
}

#[tokio::test]
async fn an_upload_on_a_singleton_is_recorded_so_the_next_plan_has_no_changes() {
    let mut h = Harness::new("singleton_file");
    h.file("world.rbxl", b"<roblox!world");
    let read = "cloud/v2/universes/100/places/100";
    let upload = "universes/v1/100/places/100/versions";
    h.transport
        .route_json(Method::Get, read, 200, json!({"versionNumber": 7}));
    h.transport
        .route_json(Method::Post, upload, 200, json!({"versionNumber": 7}));
    let project = json!({"world": {"file": "world.rbxl"}});

    let first = h
        .run(&[singleton_with_file()], project.clone(), false, true)
        .await
        .unwrap();
    let r = &first.resources[0];
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    assert_eq!(first.state_saves, 2);
    let bound = h.state.resource("world").unwrap();
    assert_eq!(bound.id, "100");
    let file = bound.files.get("file").unwrap();
    assert_eq!(file.remote_id, "7");
    assert_eq!(file.sha256, file_sha256(&h.dir.join("world.rbxl")).unwrap());
    h.assert_writes(&[(Method::Post, upload)]);

    // The same file again: the hash matches state and the live version matches the binding.
    let second = h
        .run(&[singleton_with_file()], project, false, true)
        .await
        .unwrap();
    assert_eq!(second.resources[0].outcome, Outcome::Unchanged);
    assert_eq!(second.state_saves, 0);
    h.assert_writes(&[(Method::Post, upload)]);
    assert_clean(&second);
}

// ------------------------------------------------------------ list-only kinds and removal by a call

/// A kind Roblox can list but not read one at a time, removed by a delete call.
fn secret() -> Definition {
    Definition::from_yaml_str(
        r#"
kind: secret
section: secrets
parent: experience
label:
  from: item:/id
list:
  op: GET apis/cloud/v2/universes/{universeId}/secrets
  params: { universeId: $experience.id }
  items: /secrets
  id: /id
update:
  main:
    op: PATCH apis/cloud/v2/universes/{universeId}/secrets/{secretId}
    params: { universeId: $experience.id, secretId: $id }
    body: json
remove:
  op: DELETE apis/cloud/v2/universes/{universeId}/secrets/{secretId}
  params: { universeId: $experience.id, secretId: $id }
  body: none
properties:
  domain:
    type: string
    read: item:/domain
    write: main:/domain
"#,
    )
    .unwrap()
}

const SECRETS: &str = "cloud/v2/universes/100/secrets";
const ONE_SECRET: &str = "cloud/v2/universes/100/secrets/stripeKey";

fn secret_list(domain: &str) -> Value {
    json!({"secrets": [
        {"id": "other", "domain": "other.example.com"},
        {"id": "stripeKey", "domain": domain},
    ]})
}

#[tokio::test]
async fn a_list_only_kind_is_read_from_its_list_before_and_after_the_write() {
    let mut h = Harness::new("item_update");
    h.bind("secrets.stripe", "stripeKey");
    h.transport
        .route_json_times(Method::Get, SECRETS, 200, secret_list("old.example.com"), 1);
    h.transport
        .route_json(Method::Get, SECRETS, 200, secret_list("new.example.com"));
    h.transport
        .route_json(Method::Patch, ONE_SECRET, 200, json!({}));
    let report = h
        .run(
            &[secret()],
            json!({"secrets": {"stripe": {"domain": "new.example.com"}}}),
            false,
            false,
        )
        .await
        .unwrap();

    let r = find(&report, "secrets.stripe");
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert_eq!(r.written, ["domain"]);
    assert!(r.unconfirmed.is_empty() && r.skipped.is_empty(), "{r:?}");
    h.assert_writes(&[(Method::Patch, ONE_SECRET)]);
    assert_eq!(
        json_body(&h.writes()[0]),
        &json!({"domain": "new.example.com"})
    );
    // One list for the plan, the write, and one list to confirm.
    let methods: Vec<Method> = h.transport.requests().iter().map(|r| r.method).collect();
    assert_eq!(methods, [Method::Get, Method::Patch, Method::Get]);
    assert_clean(&report);
}

#[tokio::test]
async fn two_resources_of_a_list_only_kind_share_one_list_call() {
    let mut h = Harness::new("item_shared");
    h.bind("secrets.stripe", "stripeKey");
    h.bind("secrets.other", "other");
    h.transport
        .route_json(Method::Get, SECRETS, 200, secret_list("a.example.com"));
    let report = h
        .run(
            &[secret()],
            json!({"secrets": {
                "stripe": {"domain": "a.example.com"},
                "other": {"domain": "other.example.com"},
            }}),
            false,
            false,
        )
        .await
        .unwrap();
    assert!(
        report
            .resources
            .iter()
            .all(|r| r.outcome == Outcome::Unchanged && r.skipped.is_empty()),
        "{report:?}"
    );
    assert_eq!(h.transport.requests().len(), 1);
    h.assert_writes(&[]);
}

#[tokio::test]
async fn a_failed_list_skips_the_properties_read_from_it_and_writes_nothing() {
    let mut h = Harness::new("item_list_fails");
    h.bind("secrets.stripe", "stripeKey");
    h.transport.route_json(
        Method::Get,
        SECRETS,
        500,
        json!({"errors": [{"message": "boom"}]}),
    );
    let report = h
        .run(
            &[secret()],
            json!({"secrets": {"stripe": {"domain": "new.example.com"}}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = find(&report, "secrets.stripe");
    assert_eq!(r.outcome, Outcome::Unchanged, "{r:?}");
    assert_eq!(r.skipped.len(), 1, "{r:?}");
    assert_eq!(r.skipped[0].name, "domain");
    assert!(r.skipped[0].reason.contains("500"), "{r:?}");
    h.assert_writes(&[]);
    assert_clean(&report);
}

#[tokio::test]
async fn a_resource_missing_from_the_list_is_skipped_with_that_reason() {
    let mut h = Harness::new("item_gone");
    h.bind("secrets.stripe", "noLongerThere");
    h.transport
        .route_json(Method::Get, SECRETS, 200, secret_list("a.example.com"));
    let report = h
        .run(
            &[secret()],
            json!({"secrets": {"stripe": {"domain": "new.example.com"}}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = find(&report, "secrets.stripe");
    assert_eq!(r.skipped.len(), 1, "{r:?}");
    assert!(r.skipped[0].reason.contains("no longer has it"), "{r:?}");
    h.assert_writes(&[]);
}

#[tokio::test]
async fn removing_by_a_call_makes_the_call_then_unbinds() {
    let mut h = Harness::new("remove_call");
    h.bind("secrets.stripe", "stripeKey");
    h.transport
        .route_json(Method::Delete, ONE_SECRET, 200, json!({}));
    let report = h.run(&[secret()], json!({}), false, false).await.unwrap();
    let r = find(&report, "secrets.stripe");
    assert_eq!(r.outcome, Outcome::Removed, "{r:?}");
    assert!(r.error.is_none() && r.skipped.is_empty());
    h.assert_writes(&[(Method::Delete, ONE_SECRET)]);
    assert!(h.writes()[0].body.is_none());
    assert!(h.state.resource("secrets.stripe").is_none());
    assert_eq!(report.state_saves, 2);
    // The first save, before the call, still has the resource; the one that forgets it comes
    // after the call.
    assert_eq!(h.store.writes()[0].0, 0);
    assert_eq!(h.store.writes()[1].0, 1);
    h.assert_unlocked().await;
    assert_clean(&report);
}

#[tokio::test]
async fn a_failed_removal_call_keeps_the_resource_bound() {
    let mut h = Harness::new("remove_call_fails");
    h.bind("secrets.stripe", "stripeKey");
    h.transport.route_json(
        Method::Delete,
        ONE_SECRET,
        500,
        json!({"errors": [{"message": "boom"}]}),
    );
    let report = h.run(&[secret()], json!({}), false, false).await.unwrap();
    let r = find(&report, "secrets.stripe");
    assert_eq!(r.outcome, Outcome::Failed, "{r:?}");
    assert!(r.error.as_deref().unwrap().contains("HTTP 500"), "{r:?}");
    assert!(h.state.resource("secrets.stripe").is_some());
    assert_eq!(report.state_saves, 1);
    assert!(!report.succeeded());
    h.assert_unlocked().await;
    assert_clean(&report);
}

#[tokio::test]
async fn removing_something_already_gone_unbinds_it_and_warns() {
    let mut h = Harness::new("remove_call_gone");
    h.bind("secrets.stripe", "stripeKey");
    h.transport.route_json(
        Method::Delete,
        ONE_SECRET,
        404,
        json!({"errors": [{"message": "not found"}]}),
    );
    let report = h.run(&[secret()], json!({}), false, false).await.unwrap();
    let r = find(&report, "secrets.stripe");
    assert_eq!(r.outcome, Outcome::Removed, "{r:?}");
    assert!(h.state.resource("secrets.stripe").is_none());
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.to_string().contains("already gone")),
        "{:?}",
        report.warnings
    );
    assert!(report.succeeded());
    assert_clean(&report);
}

/// The experience of the credential tests: `visibility` goes through the key's operation and
/// `chat` through the cookie-only one.
async fn run_credential_case(mut h: Harness) -> (Harness, ApplyReport) {
    h.transport.route_json_times(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PRIVATE", "voiceChatEnabled": false}),
        1,
    );
    h.transport.route_json(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PUBLIC", "voiceChatEnabled": false}),
    );
    h.transport.route_json(Method::Patch, EXP, 200, json!({}));
    let report = h
        .run(
            &[experience()],
            json!({"experience": {"visibility": "PUBLIC", "chat": true}}),
            false,
            false,
        )
        .await
        .unwrap();
    (h, report)
}

fn assert_cookie_write_skipped(h: &Harness, report: &ApplyReport) {
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert!(report.succeeded());
    assert_eq!(r.error, None);
    assert_eq!(r.written, ["visibility"]);
    assert_eq!(r.skipped.len(), 1, "{r:?}");
    assert_eq!(r.skipped[0].name, "chat");
    assert!(r.skipped[0].reason.contains("cookie"), "{r:?}");
    assert!(r.unconfirmed.is_empty(), "{r:?}");
    // Exactly the key call was made; the cookie-only call was never attempted.
    h.assert_writes(&[(Method::Patch, EXP)]);
    assert_clean(report);
}

#[tokio::test]
async fn a_write_that_needs_a_cookie_is_skipped_when_there_is_none() {
    let (h, report) =
        run_credential_case(Harness::new("cred_no_cookie").without_cookie(false)).await;
    assert_cookie_write_skipped(&h, &report);
    h.assert_unlocked().await;
}

#[tokio::test]
async fn a_write_that_needs_a_cookie_is_skipped_when_the_project_is_key_only() {
    let (h, report) = run_credential_case(Harness::new("cred_key_only").without_cookie(true)).await;
    assert_cookie_write_skipped(&h, &report);
    assert!(
        report.resources[0].skipped[0].reason.contains("key-only"),
        "{:?}",
        report.resources[0]
    );
    h.assert_unlocked().await;
}

#[tokio::test]
async fn with_a_cookie_both_the_key_call_and_the_cookie_call_are_made() {
    let mut h = Harness::new("cred_with_cookie");
    h.transport.route_json_times(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PRIVATE", "voiceChatEnabled": false}),
        1,
    );
    h.transport.route_json(
        Method::Get,
        EXP,
        200,
        json!({"visibility": "PUBLIC", "voiceChatEnabled": true}),
    );
    h.transport.route_json(Method::Patch, EXP, 200, json!({}));
    h.transport.route_json(
        Method::Patch,
        "v2/universes/100/configuration",
        200,
        json!({}),
    );
    let report = h
        .run(
            &[experience()],
            json!({"experience": {"visibility": "PUBLIC", "chat": true}}),
            false,
            false,
        )
        .await
        .unwrap();
    let r = &report.resources[0];
    assert_eq!(r.outcome, Outcome::Updated, "{r:?}");
    assert!(report.succeeded());
    assert!(r.skipped.is_empty(), "{r:?}");
    assert_eq!(r.written, ["visibility", "chat"]);
    h.assert_writes(&[
        (Method::Patch, EXP),
        (Method::Patch, "v2/universes/100/configuration"),
    ]);
    assert_clean(&report);
}

/// Routes for creating the passes `ids` (named "A", "B", ...) one after another.
fn route_pass_creates(h: &Harness, ids: &[&str]) {
    for id in ids {
        h.transport.route_json_times(
            Method::Post,
            PASS_ROOT,
            200,
            json!({"gamePassId": id.parse::<i64>().unwrap()}),
            1,
        );
        h.transport
            .route_json(Method::Get, &pass_read_url(id), 200, pass_body("X", 1, 0));
    }
}

const THREE_PASSES: &str =
    r#"{"passes": {"a": {"name": "X"}, "b": {"name": "X"}, "c": {"name": "X"}}}"#;

#[tokio::test]
async fn a_long_apply_renews_its_lock_and_finishes() {
    let mut h = Harness::new("lock_renewed");
    route_pass_creates(&h, &["555", "556", "557"]);
    let project: Value = serde_json::from_str(THREE_PASSES).unwrap();
    let report = h
        .run_stepping(&[pass(CREATE, "")], project, 250)
        .await
        .unwrap();
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(report.resources.len(), 3);
    assert!(
        report
            .resources
            .iter()
            .all(|r| r.outcome == Outcome::Created)
    );
    let locks = h.store.locks_at_write.lock().unwrap().clone();
    // One save for the pending creates, then one for each of the three.
    assert_eq!(locks.len(), 4);
    let expiries: Vec<u64> = locks
        .iter()
        .map(|l| l.clone().unwrap().expires_at)
        .collect();
    // Each state write takes 250 seconds on the clock the lease is measured on. The first two
    // saves are made with the first lease, which has 99 seconds left when the third resource's
    // turn comes: it renews, and the last two saves are made under the renewed lock.
    assert_eq!(expiries[0], NOW + 600, "{expiries:?}");
    assert_eq!(expiries[1], NOW + 600, "{expiries:?}");
    assert!(expiries[2] > expiries[1], "{expiries:?}");
    assert!(expiries[3] >= expiries[2], "{expiries:?}");
    let log = h.store.log();
    let renewals = log.iter().filter(|l| *l == "replace_lock").count();
    assert!(renewals > 0, "no renewal was made: {log:?}");
    // A renewal replaces the lock in one step: the only create is the first, and the only removal
    // is the release at the end, which names the lock it read.
    assert_eq!(
        log.iter().filter(|l| *l == "create_lock").count(),
        1,
        "{log:?}"
    );
    assert_eq!(
        log.iter().filter(|l| *l == "remove_lock").count(),
        1,
        "{log:?}"
    );
    h.assert_unlocked().await;
}

#[tokio::test]
async fn a_short_apply_makes_no_renewal() {
    let mut h = Harness::new("lock_not_renewed");
    route_pass_creates(&h, &["555", "556", "557"]);
    let project: Value = serde_json::from_str(THREE_PASSES).unwrap();
    let report = h
        .run_stepping(&[pass(CREATE, "")], project, 1)
        .await
        .unwrap();
    assert!(report.succeeded(), "{report:?}");
    let creates = h.store.log().iter().filter(|l| *l == "create_lock").count();
    assert_eq!(creates, 1, "{:?}", h.store.log());
    let locks = h.store.locks_at_write.lock().unwrap().clone();
    assert!(
        locks
            .iter()
            .all(|l| l.as_ref().unwrap().expires_at == NOW + 600)
    );
    h.assert_unlocked().await;
}

#[tokio::test]
async fn a_lock_taken_away_mid_run_stops_before_the_next_write() {
    let mut h = Harness::new("lock_lost");
    route_pass_creates(&h, &["555"]);
    // The first save writes down the creates to come; the lock is taken after the second, which
    // records the first pass.
    *h.store.writes_before_steal.lock().unwrap() = 1;
    *h.store.steal_after_write.lock().unwrap() = Some(LockRecord {
        owner: "other".to_owned(),
        acquired_at: NOW,
        expires_at: NOW + 100_000,
        note: None,
    });
    let project: Value = serde_json::from_str(THREE_PASSES).unwrap();
    let report = h
        .run_stepping(&[pass(CREATE, "")], project, 250)
        .await
        .unwrap();
    assert!(!report.succeeded());
    let a = find(&report, "passes.a");
    assert_eq!(a.outcome, Outcome::Created, "{a:?}");
    let b = find(&report, "passes.b");
    assert_eq!(b.outcome, Outcome::Failed, "{b:?}");
    let message = b.error.as_deref().unwrap();
    assert!(
        message.contains("lock was lost") && message.contains("another run may be writing"),
        "{message}"
    );
    assert_eq!(find(&report, "passes.c").outcome, Outcome::Skipped);
    // Only the first pass was created, and it was saved.
    h.assert_writes(&[(Method::Post, PASS_ROOT)]);
    assert_eq!(report.state_saves, 2);
    assert_eq!(h.state.resource("passes.a").unwrap().id, "555");
    assert!(h.state.resource("passes.b").is_none());
    // The other run's lock was left alone.
    let held = h.store.read_lock().await.unwrap().unwrap();
    assert_eq!(held.owner, "other");
    assert_clean(&report);
}
