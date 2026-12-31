//! Tests for the experience's thumbnails in its other languages (`localizedThumbnails`), through
//! the engine, over the built-in definitions: a list that holds each language's thumbnails in a
//! group and leaves out the source language, an upload and an alt text that name the language in
//! their path, a delete that names the language the thumbnail has, and a project that names the
//! source language, which is never sent.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Every test that applies checks that each request that is
//! not a GET is one it expected, and that no request fell outside the routes. Each test uses a
//! directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::{Definition, builtin_definition};
use rollout_state::{FileBinding, MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::file_sha256;
use crate::import::{Binding, ImportInput, ImportOptions, ImportResult, apply_to_state, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const SOURCE: &str = "source-language/games/100";
const IMAGES: &str = "game-thumbnails/games/100/images";
const UPLOAD_ES: &str = "game-thumbnails/games/100/language-codes/es/image";
const ALT_ES: &str = "game-thumbnails/games/100/language-codes/es/alt-text";
const ALT_FR: &str = "game-thumbnails/games/100/language-codes/fr/alt-text";
const DELETE_ES_557: &str = "game-thumbnails/games/100/language-codes/es/images/557";
const CDN: &str = "https://c0.rbxcdn.com/thumb";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-localized-thumbnail-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn kinds() -> [Definition; 1] {
    [definition("localizedThumbnail")]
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
            .route_json_times(Method::Get, IMAGES, 200, first, 1);
        self.route(Method::Get, IMAGES, 200, later);
    }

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

fn json_body(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(body) => body,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

fn asset(id: &str, alt: &str) -> Value {
    json!({"mediaAssetId": id, "mediaAssetAltText": alt, "state": "Approved", "mediaAssetUrl": format!("{CDN}-{id}")})
}

fn listed(groups: Vec<(&str, Vec<Value>)>) -> Value {
    json!({"data": groups.into_iter().map(|(language, assets)| json!({"languageCode": language, "mediaAssets": assets})).collect::<Vec<_>>()})
}

/// The experience's own English thumbnail, an old Spanish one and a French one.
fn before() -> Value {
    listed(vec![
        ("en", vec![asset("100", "Harbor")]),
        ("es", vec![asset("557", "Antiguo")]),
        ("fr", vec![asset("556", "Quai")]),
    ])
}

/// What the list shows once the Spanish upload is made and the French alt text changed.
fn after() -> Value {
    listed(vec![
        ("en", vec![asset("100", "Harbor")]),
        ("es", vec![asset("557", "Antiguo"), asset("555", "Puerto")]),
        ("fr", vec![asset("556", "Quai du port")]),
    ])
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    let definitions = kinds();
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions: &definitions,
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

async fn run_apply(env: &Env, project: Value, state: State) -> Applied {
    let definitions = kinds();
    let sections = sections(project);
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
    Applied { report, state }
}

async fn run_import(env: &Env, definitions: &[Definition], state: &State) -> ImportResult {
    import(
        &env.client,
        &ImportInput {
            definitions,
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

/// State as a project has it once `address` was uploaded or imported from `name`.
fn bind(state: &mut State, env: &Env, address: &str, id: &str, name: &str) {
    state.bind(address, id);
    state.bind_file(
        address,
        "image",
        FileBinding::new(&env.hash(name), id, false),
    );
}

/// The project and state of the three: a new Spanish thumbnail, a French one whose alt text
/// changes, and an old Spanish one that the project no longer names.
fn three(env: &Env) -> (Value, State) {
    env.file("assets/hero.png", b"HERO-PNG");
    env.file("assets/banner.png", b"BANNER-PNG");
    env.file("assets/old.png", b"OLD-PNG");
    let mut state = State::new();
    bind(
        &mut state,
        env,
        "localizedThumbnails.banner",
        "556",
        "assets/banner.png",
    );
    bind(
        &mut state,
        env,
        "localizedThumbnails.old",
        "557",
        "assets/old.png",
    );
    let project = json!({"localizedThumbnails": {
        "hero": {"language": "es", "image": "assets/hero.png", "altText": "Puerto"},
        "banner": {"language": "fr", "image": "assets/banner.png", "altText": "Quai du port"}
    }});
    (project, state)
}

#[tokio::test]
async fn a_plan_uploads_one_changes_one_alt_text_and_removes_one() {
    let env = Env::new("plan-three");
    env.source("en");
    env.route(Method::Get, IMAGES, 200, before());
    let (project, state) = three(&env);
    let found = run_plan(&env, project, &state).await;
    let hero = resource(&found, "localizedThumbnails.hero");
    assert_eq!(hero.action, Action::Create);
    let mut names: Vec<&str> = hero.changes.iter().map(|c| c.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["altText", "image", "language"]);
    let banner = resource(&found, "localizedThumbnails.banner");
    assert_eq!(banner.action, Action::Update);
    assert_eq!(banner.changes.len(), 1, "{:?}", banner.changes);
    assert_eq!(banner.changes[0].name, "altText");
    assert_eq!(banner.changes[0].from, Some(json!("Quai")));
    assert_eq!(banner.changes[0].to, json!("Quai du port"));
    // The alt text change is in doubt, with the reason, so the plan can say so.
    assert!(banner.skipped.is_empty(), "{:?}", banner.skipped);
    let old = resource(&found, "localizedThumbnails.old");
    assert_eq!(old.action, Action::Remove);
    assert_eq!(old.id.as_deref(), Some("557"));
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn an_apply_makes_each_call_with_the_language_in_its_path_and_its_exact_body() {
    let env = Env::new("apply-three");
    env.source("en");
    env.list_then(before(), after());
    env.route(Method::Post, UPLOAD_ES, 200, json!({"mediaAssetId": "555"}));
    env.route(Method::Post, ALT_ES, 200, json!("ok"));
    env.route(Method::Post, ALT_FR, 200, json!("ok"));
    env.route(Method::Delete, DELETE_ES_557, 200, json!({}));
    let (project, state) = three(&env);
    let applied = run_apply(&env, project, state).await;
    env.assert_writes(&[
        (Method::Post, UPLOAD_ES),
        (Method::Post, ALT_ES),
        (Method::Post, ALT_FR),
        (Method::Delete, DELETE_ES_557),
    ]);
    let writes = env.writes();
    // The upload: the file, and nothing else in the form. The language is in the path.
    let form = form_text(&writes[0]);
    assert!(
        form.contains("name=\"Files\"; filename=\"hero.png\"\r\nContent-Type: image/png"),
        "{form}"
    );
    assert!(form.contains("HERO-PNG"), "{form}");
    assert_eq!(form.matches("Content-Disposition").count(), 1, "{form}");
    // The alt texts: the thumbnail's ID as a number, which the list and the upload give as text.
    assert_eq!(
        json_body(&writes[1]),
        &json!({"thumbnailId": 555, "altText": "Puerto"})
    );
    assert_eq!(
        json_body(&writes[2]),
        &json!({"thumbnailId": 556, "altText": "Quai du port"})
    );
    // The delete has no body.
    assert!(writes[3].body.is_none());

    let hero = result(&applied, "localizedThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Created, "{hero:?}");
    assert_eq!(hero.id.as_deref(), Some("555"));
    assert_eq!(hero.written, ["language", "image", "altText"]);
    assert!(hero.unconfirmed.is_empty(), "{:?}", hero.unconfirmed);
    let banner = result(&applied, "localizedThumbnails.banner");
    assert_eq!(banner.outcome, Outcome::Updated, "{banner:?}");
    assert_eq!(banner.written, ["altText"]);
    assert!(banner.unconfirmed.is_empty(), "{:?}", banner.unconfirmed);
    let old = result(&applied, "localizedThumbnails.old");
    assert_eq!(old.outcome, Outcome::Removed, "{old:?}");
    assert_eq!(
        applied
            .state
            .resource("localizedThumbnails.hero")
            .unwrap()
            .id,
        "555"
    );
    assert_eq!(
        applied
            .state
            .resource("localizedThumbnails.hero")
            .unwrap()
            .files["image"],
        FileBinding::new(&env.hash("assets/hero.png"), "555", false)
    );
    assert!(applied.state.resource("localizedThumbnails.old").is_none());
    assert!(
        applied
            .state
            .resource("localizedThumbnails.banner")
            .is_some()
    );
}

#[tokio::test]
async fn a_project_that_sets_the_language_to_the_source_language_is_skipped_and_never_sent() {
    let env = Env::new("source-language");
    env.source("en");
    env.route(Method::Get, IMAGES, 200, before());
    env.file("assets/hero.png", b"HERO-PNG");
    let project = json!({"localizedThumbnails": {
        "hero": {"language": "en", "image": "assets/hero.png", "altText": "Harbor"}
    }});
    let found = run_plan(&env, project.clone(), &State::new()).await;
    let hero = resource(&found, "localizedThumbnails.hero");
    assert_eq!(hero.action, Action::None);
    assert!(hero.changes.is_empty());
    assert_eq!(hero.skipped.len(), 1, "{:?}", hero.skipped);
    assert_eq!(hero.skipped[0].name, "language");
    let reason = &hero.skipped[0].reason;
    assert!(reason.contains("language is en"), "{reason}");
    assert!(reason.contains("except /language"), "{reason}");
    assert!(!found.has_changes());
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[]);
    assert!(applied.state.resource("localizedThumbnails.hero").is_none());
    let hero = result(&applied, "localizedThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Unchanged);
    assert_eq!(hero.skipped[0].name, "language");
}

#[tokio::test]
async fn a_thumbnail_moved_to_the_source_language_keeps_the_one_it_has() {
    let env = Env::new("move-to-source");
    env.source("en");
    env.route(Method::Get, IMAGES, 200, before());
    env.file("assets/banner.png", b"BANNER-PNG");
    let mut state = State::new();
    bind(
        &mut state,
        &env,
        "localizedThumbnails.banner",
        "556",
        "assets/banner.png",
    );
    let project = json!({"localizedThumbnails": {
        "banner": {"language": "en", "image": "assets/banner.png"}
    }});
    let found = run_plan(&env, project.clone(), &state).await;
    let banner = resource(&found, "localizedThumbnails.banner");
    assert_eq!(banner.action, Action::None);
    assert_eq!(banner.skipped[0].name, "language");
    let applied = run_apply(&env, project, state).await;
    env.assert_writes(&[]);
    assert!(
        applied
            .state
            .resource("localizedThumbnails.banner")
            .is_some()
    );
}

#[tokio::test]
async fn import_names_every_language_but_the_source_language_and_tells_two_alike_apart() {
    let env = Env::new("import");
    env.source("en");
    env.route(
        Method::Get,
        IMAGES,
        200,
        listed(vec![
            ("en", vec![asset("100", "Hero")]),
            ("es", vec![asset("555", "Hero")]),
            (
                "fr",
                vec![asset("556", "Hero"), asset("557", "Quai du port")],
            ),
        ]),
    );
    for id in ["555", "556", "557"] {
        env.route(
            Method::Get,
            &format!("asset-delivery-api/v1/assetId/{id}"),
            200,
            json!({"location": format!("{CDN}-{id}")}),
        );
        env.transport.route_bytes(
            Method::Get,
            &format!("{CDN}-{id}"),
            200,
            vec![],
            format!("PNG-{id}").into_bytes(),
        );
    }
    let imported = run_import(&env, &kinds(), &State::new()).await;
    let path = |label: &str| format!("assets/localizedThumbnails/{label}/image.png");
    assert_eq!(
        imported.sections.get("localizedThumbnails"),
        Some(&json!({
            "hero": {"language": "es", "image": path("hero"), "altText": "Hero"},
            "hero2": {"language": "fr", "image": path("hero2"), "altText": "Hero"},
            "quaiDuPort": {"language": "fr", "image": path("quaiDuPort"), "altText": "Quai du port"}
        }))
    );
    assert_eq!(
        imported.bindings,
        [
            Binding {
                address: "localizedThumbnails.hero".to_owned(),
                id: "555".to_owned()
            },
            Binding {
                address: "localizedThumbnails.hero2".to_owned(),
                id: "556".to_owned()
            },
            Binding {
                address: "localizedThumbnails.quaiDuPort".to_owned(),
                id: "557".to_owned()
            },
        ]
    );
    // The source language's thumbnail is not imported: not its row, and not its file.
    assert!(
        !env.transport
            .requests()
            .iter()
            .any(|r| r.url.contains("assetId/100"))
    );
    assert_eq!(
        std::fs::read(env.dir.join(path("hero"))).unwrap(),
        b"PNG-555"
    );
    assert_eq!(imported.files.len(), 3);
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert!(env.writes().is_empty());
    env.assert_matched();

    // What import wrote is what a plan finds, once the state has the bindings: the moderation
    // state, which is only reported, is no change.
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let second = run_plan(&env, Value::Object(imported.sections.clone()), &state).await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
    assert_eq!(second.resources.len(), 3);
    env.assert_matched();
}

#[tokio::test]
async fn the_source_language_belongs_to_thumbnails_and_the_others_to_localized_thumbnails() {
    let env = Env::new("both-kinds");
    env.source("en");
    env.route(Method::Get, IMAGES, 200, before());
    for id in ["100", "556", "557"] {
        env.route(
            Method::Get,
            &format!("asset-delivery-api/v1/assetId/{id}"),
            200,
            json!({"location": format!("{CDN}-{id}")}),
        );
        env.transport.route_bytes(
            Method::Get,
            &format!("{CDN}-{id}"),
            200,
            vec![],
            b"PNG".to_vec(),
        );
    }
    let definitions = [
        builtin_definition("thumbnail").unwrap().unwrap(),
        definition("localizedThumbnail"),
    ];
    let imported = run_import(&env, &definitions, &State::new()).await;
    assert_eq!(
        imported
            .sections
            .get("thumbnails")
            .and_then(|s| s.as_object())
            .map(|s| s.len()),
        Some(1),
        "{:?}",
        imported.sections
    );
    let others = imported
        .sections
        .get("localizedThumbnails")
        .and_then(|s| s.as_object())
        .unwrap();
    let mut languages: Vec<&str> = others
        .values()
        .map(|item| item["language"].as_str().unwrap())
        .collect();
    languages.sort_unstable();
    assert_eq!(languages, ["es", "fr"]);
    // No thumbnail is bound twice.
    let mut ids: Vec<&str> = imported.bindings.iter().map(|b| b.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["100", "556", "557"]);
}
