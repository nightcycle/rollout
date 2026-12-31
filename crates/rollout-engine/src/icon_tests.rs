//! Tests for the experience's icon in its other languages (`icons`), through the engine, over the
//! built-in definitions: a list that leaves out the source language, a file that is uploaded
//! with an empty response, an ID that is the language's code, and a row with no image.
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
use rollout_state::{FileBinding, MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::file_sha256;
use crate::import::{Binding, ImportInput, ImportOptions, ImportResult, apply_to_state, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const SOURCE: &str = "source-language/games/100";
const ICONS: &str = "game-icon/games/100";
const ES: &str = "game-icon/games/100/language-codes/es";
const FR: &str = "game-icon/games/100/language-codes/fr";
const CDN: &str = "https://c0.rbxcdn.com/icon-es";
const THUMB: &str = "https://t0.rbxcdn.com/icon-es";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-icon-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn kinds() -> [Definition; 2] {
    [definition("experience"), definition("icon")]
}

fn icon_only() -> [Definition; 1] {
    [definition("icon")]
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

    /// The source language is `code`.
    fn source(&self, code: &str) {
        self.route(Method::Get, SOURCE, 200, json!({"languageCode": code}));
    }

    /// The first list is `first`, every later one is `later`.
    fn list_then(&self, first: Value, later: Value) {
        self.transport
            .route_json_times(Method::Get, ICONS, 200, first, 1);
        self.route(Method::Get, ICONS, 200, later);
    }

    /// A file of the project.
    fn file(&self, name: &str, bytes: &[u8]) {
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn hash(&self, name: &str) -> String {
        file_sha256(&self.dir.join(name)).unwrap()
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    /// The GETs whose path, without its query, ends with `suffix`.
    fn gets_at(&self, suffix: &str) -> usize {
        self.transport
            .requests()
            .iter()
            .filter(|r| {
                r.method == Method::Get && r.url.split('?').next().unwrap_or("").ends_with(suffix)
            })
            .count()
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
        for (request, (method, suffix)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request
                    .url
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .ends_with(suffix),
                "{} does not end with {suffix}",
                request.url
            );
        }
        self.assert_matched();
    }
}

fn form_text(request: &HttpRequest) -> String {
    match request.body.as_ref().unwrap() {
        Body::Bytes { content_type, data } => {
            assert!(
                content_type.starts_with("multipart/form-data"),
                "{content_type}"
            );
            String::from_utf8_lossy(data).into_owned()
        }
        other => panic!("expected a multipart body, found {other:?}"),
    }
}

fn icon_row(code: &str, id: &str, url: &str) -> Value {
    json!({"languageCode": code, "imageId": id, "imageUrl": url})
}

fn rows(rows: Vec<Value>) -> Value {
    json!({"data": rows})
}

/// The experience's own icon and the Spanish one.
fn english_and_spanish() -> Value {
    rows(vec![
        icon_row("en", "100", "https://t0.rbxcdn.com/icon-en"),
        icon_row("es", "555", THUMB),
    ])
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_import(env: &Env, state: &State) -> ImportResult {
    let definitions = icon_only();
    import(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state,
            options: ImportOptions {
                download_files: true,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap()
}

async fn run_plan_with(
    env: &Env,
    definitions: &[Definition],
    project: Value,
    state: &State,
) -> Plan {
    let sections = sections(project);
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

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    run_plan_with(env, &icon_only(), project, state).await
}

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply_with(
    env: &Env,
    definitions: &[Definition],
    project: Value,
    state: State,
) -> Applied {
    let sections = sections(project);
    let input = ApplyInput {
        definitions,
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

async fn run_apply(env: &Env, project: Value, state: State) -> Applied {
    run_apply_with(env, &icon_only(), project, state).await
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

/// State as a project has it once `icons.es` was uploaded or imported with `name`.
fn bound_with_file(env: &Env, name: &str, remote: &str) -> State {
    let mut state = State::new();
    state.bind("icons.es", "es");
    state.bind_file(
        "icons.es",
        "image",
        FileBinding::new(&env.hash(name), remote, false),
    );
    state
}

/// The routes of an import whose first source, the asset delivery call, works.
fn route_download(env: &Env, bytes: &[u8]) {
    env.route(
        Method::Get,
        "asset-delivery-api/v1/assetId/555",
        200,
        json!({"location": CDN}),
    );
    env.transport
        .route_bytes(Method::Get, CDN, 200, vec![], bytes.to_vec());
}

// ---------------------------------------------------------------- import

#[tokio::test]
async fn import_names_the_other_language_downloads_its_file_and_leaves_the_source_alone() {
    let env = Env::new("import");
    env.source("en");
    env.route(Method::Get, ICONS, 200, english_and_spanish());
    route_download(&env, b"ES-PNG");
    let imported = run_import(&env, &State::new()).await;

    let path = "assets/icons/es/image.png";
    assert_eq!(
        imported.sections.get("icons"),
        Some(&json!({"es": {"image": path}}))
    );
    assert_eq!(
        imported.bindings,
        [Binding {
            address: "icons.es".to_owned(),
            id: "es".to_owned()
        }]
    );
    assert_eq!(std::fs::read(env.dir.join(path)).unwrap(), b"ES-PNG");
    assert_eq!(imported.files.len(), 1);
    let file = &imported.files[0];
    assert_eq!(file.address, "icons.es");
    assert_eq!(file.property, "image");
    assert_eq!(file.remote_id, "555");
    // The first import entry, the asset delivery call, supplied the file: it is not lossy.
    assert!(!file.lossy);
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    // Nothing was written for the source language, and no file was fetched for it.
    assert!(
        imported
            .sections
            .get("icons")
            .and_then(|i| i.get("en"))
            .is_none()
    );
    assert_eq!(env.gets_at("assetId/100"), 0);
    assert!(env.writes().is_empty());
    env.assert_matched();
    let cdn_request = env
        .transport
        .requests()
        .into_iter()
        .find(|r| r.url == CDN)
        .unwrap();
    assert!(cdn_request.headers.is_empty(), "the CDN got credentials");

    // What import wrote is what a plan finds, once the state has the bindings.
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let second = run_plan(&env, Value::Object(imported.sections.clone()), &state).await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
    assert_eq!(second.resources.len(), 1);
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn import_falls_back_to_the_rows_image_url_and_marks_the_binding_lossy() {
    let env = Env::new("import-fallback");
    env.source("en");
    env.route(Method::Get, ICONS, 200, english_and_spanish());
    env.route(
        Method::Get,
        "asset-delivery-api/v1/assetId/555",
        403,
        json!({"message": "no"}),
    );
    env.transport
        .route_bytes(Method::Get, THUMB, 200, vec![], b"THUMB".to_vec());
    let imported = run_import(&env, &State::new()).await;
    let path = "assets/icons/es/image.png";
    assert_eq!(
        imported.sections.get("icons"),
        Some(&json!({"es": {"image": path}}))
    );
    assert_eq!(std::fs::read(env.dir.join(path)).unwrap(), b"THUMB");
    assert_eq!(imported.files.len(), 1);
    assert!(imported.files[0].lossy);
    assert_eq!(imported.files[0].remote_id, "555");
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    // The row's own `imageUrl` was fetched, not another call of the list.
    assert_eq!(env.gets_at(ICONS), 1);

    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    assert!(state.resource("icons.es").unwrap().files["image"].lossy);
    let second = run_plan(&env, Value::Object(imported.sections.clone()), &state).await;
    assert!(!second.has_changes(), "{:?}", second.resources);
}

#[tokio::test]
async fn a_row_with_no_image_is_not_an_icon_for_import_or_plan() {
    let env = Env::new("null-image");
    env.source("en");
    // Seen live for a language with no icon of its own: the row is there, its image is null.
    env.route(
        Method::Get,
        ICONS,
        200,
        rows(vec![
            icon_row("en", "100", "https://t0.rbxcdn.com/icon-en"),
            json!({"languageCode": "es", "imageId": null, "imageUrl": null}),
        ]),
    );
    let imported = run_import(&env, &State::new()).await;
    // The row exists, so the language is imported and bound, but with no image: nothing is
    // downloaded and no `image` is written to the project.
    assert_eq!(imported.sections.get("icons"), Some(&json!({"es": {}})));
    assert!(imported.files.is_empty());
    assert!(!env.dir.join("assets").exists());
    assert_eq!(env.gets_at("assetId/100"), 0);
    assert!(env.writes().is_empty());
    env.assert_matched();

    // A plan with an icon for that language: the row exists, but holds no image, so the file is an
    // update of an item that is there, not a create, and not a match for anything on Roblox.
    env.file("assets/es.png", b"ES");
    let found = run_plan(
        &env,
        json!({"icons": {"es": {"image": "assets/es.png"}}}),
        &State::new(),
    )
    .await;
    let es = resource(&found, "icons.es");
    assert_eq!(es.action, Action::Update);
    assert_eq!(es.changes.len(), 1);
    assert_eq!(es.changes[0].name, "image");
    assert_eq!(es.changes[0].from, None);
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn import_with_only_the_source_language_has_no_section() {
    let env = Env::new("import-none");
    env.source("en");
    env.route(
        Method::Get,
        ICONS,
        200,
        rows(vec![icon_row("en", "100", "https://t0.rbxcdn.com/icon-en")]),
    );
    let imported = run_import(&env, &State::new()).await;
    assert!(imported.sections.is_empty(), "{:?}", imported.sections);
    assert!(imported.bindings.is_empty());
    assert!(imported.files.is_empty());
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert!(env.writes().is_empty());
}

// ------------------------------------------------------------------ plan

#[tokio::test]
async fn naming_the_source_language_plans_a_create_every_run() {
    let env = Env::new("plan-source");
    env.source("en");
    env.route(Method::Get, ICONS, 200, english_and_spanish());
    env.file("assets/icon-en.png", b"EN");
    let project = json!({"icons": {"en": {"image": "assets/icon-en.png"}}});
    let found = run_plan(&env, project.clone(), &State::new()).await;
    // The list leaves the source language out, so it never exists: the plan says create, with the
    // file, and no skip or warning says the source language is not an icon of this kind.
    let en = resource(&found, "icons.en");
    assert_eq!(en.action, Action::Create);
    assert_eq!(en.changes.len(), 1);
    assert_eq!(en.changes[0].name, "image");
    assert!(en.skipped.is_empty(), "{:?}", en.skipped);
    // It does so again with the state of a create that was carried out.
    let mut state = State::new();
    state.bind("icons.en", "en");
    let again = run_plan(&env, project, &state).await;
    assert_eq!(resource(&again, "icons.en").action, Action::Create);
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_source_language_that_cannot_be_read_leaves_the_kind_unread_with_a_reason() {
    let env = Env::new("plan-403");
    env.route(
        Method::Get,
        SOURCE,
        403,
        json!({"errors": [{"code": 0, "message": "no scope"}]}),
    );
    env.route(Method::Get, ICONS, 200, english_and_spanish());
    env.file("assets/es.png", b"ES");
    env.file("assets/fr.png", b"FR");
    let project = json!({"icons": {
        "es": {"image": "assets/es.png"},
        "fr": {"image": "assets/fr.png"}
    }});
    let found = run_plan(&env, project, &State::new()).await;
    assert!(!found.has_changes(), "{:?}", found.resources);
    for address in ["icons.es", "icons.fr"] {
        let one = resource(&found, address);
        assert_eq!(one.action, Action::None, "{address}");
        assert_eq!(one.skipped.len(), 1, "{address}: {:?}", one.skipped);
        // The file has no upload on record, so its change is settled by the project alone; it is
        // still held back, with the reason, because nothing says the language is there.
        assert_eq!(one.skipped[0].name, "image", "{address}");
        assert!(one.changes.is_empty(), "{address}");
        let reason = &one.skipped[0].reason;
        assert!(reason.contains("`language`"), "{address}: {reason}");
        assert!(reason.contains("403"), "{address}: {reason}");
    }
    // The list was not asked for, and nothing was written.
    assert_eq!(env.gets_at(ICONS), 0);
    assert!(env.writes().is_empty());

    // Apply sends nothing either.
    let applied = run_apply(
        &env,
        json!({"icons": {"fr": {"image": "assets/fr.png"}}}),
        State::new(),
    )
    .await;
    assert!(env.writes().is_empty());
    assert_eq!(result(&applied, "icons.fr").outcome, Outcome::Unchanged);
    assert!(applied.state.resource("icons.fr").is_none());
    env.assert_matched();
}

#[tokio::test]
async fn import_with_a_source_language_that_cannot_be_read_says_why() {
    let env = Env::new("import-403");
    env.route(
        Method::Get,
        SOURCE,
        403,
        json!({"errors": [{"code": 0, "message": "no scope"}]}),
    );
    env.route(Method::Get, ICONS, 200, english_and_spanish());
    let imported = run_import(&env, &State::new()).await;
    assert!(imported.sections.is_empty(), "{:?}", imported.sections);
    assert!(imported.bindings.is_empty());
    assert!(imported.files.is_empty());
    assert_eq!(imported.skipped.len(), 1);
    assert_eq!(imported.skipped[0].address, "icons");
    assert!(imported.skipped[0].reason.contains("403"));
    assert_eq!(env.gets_at(ICONS), 0);
    assert!(env.writes().is_empty());
}

// ----------------------------------------------------------------- apply

#[tokio::test]
async fn an_icon_for_a_language_with_no_row_is_one_multipart_post_and_is_bound_by_its_label() {
    let env = Env::new("create");
    env.source("en");
    env.file("assets/icon-fr.png", b"FR-PNG");
    // The list before the upload has no row for French; the one after it has.
    env.list_then(
        english_and_spanish(),
        rows(vec![
            icon_row("en", "100", "https://t0.rbxcdn.com/icon-en"),
            icon_row("es", "555", THUMB),
            icon_row("fr", "777", "https://t0.rbxcdn.com/icon-fr"),
        ]),
    );
    env.route(Method::Post, FR, 200, json!({}));
    let applied = run_apply(
        &env,
        json!({"icons": {"fr": {"image": "assets/icon-fr.png"}}}),
        State::new(),
    )
    .await;
    env.assert_writes(&[(Method::Post, FR)]);
    let write = &env.writes()[0];
    assert!(write.url.contains("/games/100/language-codes/fr"));
    let form = form_text(write);
    assert!(
        form.contains("name=\"Files\"; filename=\"icon-fr.png\"\r\nContent-Type: image/png"),
        "{form}"
    );
    assert!(form.contains("FR-PNG"), "{form}");

    let fr = result(&applied, "icons.fr");
    assert_eq!(fr.outcome, Outcome::Created, "{fr:?}");
    assert_eq!(fr.id.as_deref(), Some("fr"));
    assert_eq!(fr.written, ["image"]);
    assert!(fr.error.is_none());
    assert!(fr.unconfirmed.is_empty(), "{:?}", fr.unconfirmed);
    // The label is the ID, and the confirming read is the list a second time: the plan listed once
    // and the read-back listed once more, and the row's `imageId` is the file's identity.
    assert_eq!(applied.state.resource("icons.fr").unwrap().id, "fr");
    assert_eq!(env.gets_at(ICONS), 2);
    assert_eq!(
        applied.state.resource("icons.fr").unwrap().files["image"],
        FileBinding::new(&env.hash("assets/icon-fr.png"), "777", false)
    );
}

#[tokio::test]
async fn an_icon_the_list_still_has_no_row_for_is_created_bound_and_unconfirmed() {
    let env = Env::new("create-not-listed");
    env.source("en");
    env.file("assets/icon-fr.png", b"FR-PNG");
    env.route(Method::Get, ICONS, 200, english_and_spanish());
    env.route(Method::Post, FR, 200, json!({}));
    let applied = run_apply(
        &env,
        json!({"icons": {"fr": {"image": "assets/icon-fr.png"}}}),
        State::new(),
    )
    .await;
    env.assert_writes(&[(Method::Post, FR)]);
    let fr = result(&applied, "icons.fr");
    assert_eq!(fr.outcome, Outcome::Created, "{fr:?}");
    assert!(fr.error.is_none());
    // The label is still the ID, so the item is bound; the file's identity could not be read, so no
    // file binding is recorded and the file says why it is unconfirmed.
    assert_eq!(applied.state.resource("icons.fr").unwrap().id, "fr");
    assert!(applied.state.resource("icons.fr").unwrap().files.is_empty());
    assert_eq!(fr.unconfirmed.len(), 1, "{:?}", fr.unconfirmed);
    assert_eq!(fr.unconfirmed[0].name, "image");
    assert_eq!(env.gets_at(ICONS), 2);
}

#[tokio::test]
async fn a_changed_file_for_a_language_with_an_icon_is_the_same_post_as_an_update() {
    let env = Env::new("update");
    env.source("en");
    env.file("assets/old.png", b"OLD");
    let state = bound_with_file(&env, "assets/old.png", "555");
    env.file("assets/old.png", b"NEW");
    env.list_then(
        english_and_spanish(),
        rows(vec![
            icon_row("en", "100", "https://t0.rbxcdn.com/icon-en"),
            icon_row("es", "556", THUMB),
        ]),
    );
    env.route(Method::Post, ES, 200, json!({}));
    let applied = run_apply(
        &env,
        json!({"icons": {"es": {"image": "assets/old.png"}}}),
        state,
    )
    .await;
    env.assert_writes(&[(Method::Post, ES)]);
    let form = form_text(&env.writes()[0]);
    assert!(form.contains("name=\"Files\""), "{form}");
    assert!(form.contains("NEW"), "{form}");
    let es = result(&applied, "icons.es");
    assert_eq!(es.outcome, Outcome::Updated, "{es:?}");
    assert!(es.unconfirmed.is_empty(), "{:?}", es.unconfirmed);
    assert_eq!(
        applied.state.resource("icons.es").unwrap().files["image"],
        FileBinding::new(&env.hash("assets/old.png"), "556", false)
    );
}

#[tokio::test]
async fn an_unchanged_file_sends_nothing() {
    let env = Env::new("unchanged");
    env.source("en");
    env.file("assets/es.png", b"ES");
    let state = bound_with_file(&env, "assets/es.png", "555");
    env.route(Method::Get, ICONS, 200, english_and_spanish());
    let applied = run_apply(
        &env,
        json!({"icons": {"es": {"image": "assets/es.png"}}}),
        state,
    )
    .await;
    assert!(env.writes().is_empty());
    assert_eq!(result(&applied, "icons.es").outcome, Outcome::Unchanged);
    env.assert_matched();
}

#[tokio::test]
async fn a_file_replaced_on_roblox_since_the_upload_is_an_update() {
    let env = Env::new("replaced-live");
    env.source("en");
    env.file("assets/es.png", b"ES");
    // The state remembers 555; Roblox now shows 999.
    let state = bound_with_file(&env, "assets/es.png", "555");
    env.route(
        Method::Get,
        ICONS,
        200,
        rows(vec![icon_row("es", "999", THUMB)]),
    );
    let found = run_plan(
        &env,
        json!({"icons": {"es": {"image": "assets/es.png"}}}),
        &state,
    )
    .await;
    let es = resource(&found, "icons.es");
    assert_eq!(es.action, Action::Update);
    assert_eq!(es.changes[0].name, "image");
}

#[tokio::test]
async fn an_icon_taken_out_of_the_project_is_deleted_for_that_language_and_forgotten() {
    let env = Env::new("remove");
    env.source("en");
    env.file("assets/es.png", b"ES");
    let state = bound_with_file(&env, "assets/es.png", "555");
    env.route(Method::Get, ICONS, 200, english_and_spanish());
    env.route(Method::Delete, ES, 200, json!({}));
    let applied = run_apply(&env, json!({}), state).await;
    env.assert_writes(&[(Method::Delete, ES)]);
    assert!(env.writes()[0].body.is_none());
    let es = result(&applied, "icons.es");
    assert_eq!(es.outcome, Outcome::Removed, "{es:?}");
    assert!(applied.state.resource("icons.es").is_none());
}

// ---------------------------------------------------- with experience.icon

fn experience_routes(env: &Env) {
    // The experience's icon is read from the same list. Its other sources are not needed for it.
    env.source("en");
}

#[tokio::test]
async fn the_experiences_icon_and_a_languages_icon_each_read_their_own_row_of_the_one_list() {
    let env = Env::new("both");
    experience_routes(&env);
    env.file("assets/icon.png", b"EN");
    env.file("assets/icon-es.png", b"ES");
    let mut state = State::new();
    state.bind("experience", "100");
    state.bind_file(
        "experience",
        "icon",
        FileBinding::new(&env.hash("assets/icon.png"), "100", false),
    );
    state.bind("icons.es", "es");
    state.bind_file(
        "icons.es",
        "image",
        FileBinding::new(&env.hash("assets/icon-es.png"), "555", false),
    );
    env.route(Method::Get, ICONS, 200, english_and_spanish());
    let project = json!({
        "experience": {"icon": "assets/icon.png"},
        "icons": {"es": {"image": "assets/icon-es.png"}}
    });
    let found = run_plan_with(&env, &kinds(), project.clone(), &state).await;
    assert!(!found.has_changes(), "{:?}", found.resources);
    assert!(
        found.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        found.resources
    );

    // Each is read from its own row: with the English row replaced, only the experience plans.
    let env = Env::new("both-en-changed");
    experience_routes(&env);
    env.file("assets/icon.png", b"EN");
    env.file("assets/icon-es.png", b"ES");
    env.route(
        Method::Get,
        ICONS,
        200,
        rows(vec![
            icon_row("en", "101", "https://t0.rbxcdn.com/icon-en"),
            icon_row("es", "555", THUMB),
        ]),
    );
    let found = run_plan_with(&env, &kinds(), project.clone(), &state).await;
    assert_eq!(resource(&found, "experience").action, Action::Update);
    assert_eq!(resource(&found, "icons.es").action, Action::None);

    // And with the Spanish row replaced, only the Spanish icon plans.
    let env = Env::new("both-es-changed");
    experience_routes(&env);
    env.file("assets/icon.png", b"EN");
    env.file("assets/icon-es.png", b"ES");
    env.route(
        Method::Get,
        ICONS,
        200,
        rows(vec![
            icon_row("en", "100", "https://t0.rbxcdn.com/icon-en"),
            icon_row("es", "556", THUMB),
        ]),
    );
    let found = run_plan_with(&env, &kinds(), project, &state).await;
    assert_eq!(resource(&found, "experience").action, Action::None);
    assert_eq!(resource(&found, "icons.es").action, Action::Update);
    assert!(env.writes().is_empty());
}
