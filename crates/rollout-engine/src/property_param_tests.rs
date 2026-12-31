//! Tests for "A property's value in a parameter" and "A create the list would not show" in
//! `docs/13`, through the engine: the language of a thumbnail is a property the project sets, the
//! create puts it in its path, every call on an existing item reads it from the item, and a
//! language the kind's list leaves out is never created. The definition is written inline over the
//! pinned spec's per-language thumbnail calls; no built-in kind is used.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{FileBinding, MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::file_sha256;
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, routed_client};

const SOURCE: &str = "source-language/games/100";
const IMAGES: &str = "game-thumbnails/games/100/images";
const UPLOAD_ES: &str = "game-thumbnails/games/100/language-codes/es/image";
const UPLOAD_FR: &str = "game-thumbnails/games/100/language-codes/fr/image";
const ALT_ES: &str = "game-thumbnails/games/100/language-codes/es/alt-text";
const ALT_FR: &str = "game-thumbnails/games/100/language-codes/fr/alt-text";
const DELETE_ES: &str = "game-thumbnails/games/100/language-codes/es/images/555";

/// Thumbnails of the experience's other languages, as the built-in kind has them.
const MEDIA: &str = "kind: media
section: medias
parent: experience
label:
  from: item:/mediaAssetAltText
list:
  op: GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images
  params: { gameId: $experience.id }
  groups: /data
  items: /mediaAssets
  keep: { language: /languageCode }
  id: /mediaAssetId
  except: { /language: $context.language }
read:
  language:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $experience.id }
context:
  language: language:/languageCode
create:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/image
  params: { gameId: $experience.id, languageCode: $property.language }
  body: multipart
  id: /mediaAssetId
update:
  alt:
    op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text
    params: { gameId: $experience.id, languageCode: $property.language }
    body: json
    fixed: { /thumbnailId: { value: $id, type: integer } }
remove:
  op: DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}
  params: { gameId: $experience.id, languageCode: $property.language, imageId: $id }
  body: none
properties:
  language:
    type: string
    read: item:/language
    recreate: true
  image:
    type: file
    read: item:/mediaAssetId
    extension: png
    write: create:/Files
    recreate: true
  altText:
    type: string
    read: item:/mediaAssetAltText
    write: alt:/altText
    default: \"\"
";

fn media() -> [Definition; 1] {
    [Definition::from_yaml_str(MEDIA).unwrap()]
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
        .join("../../target/w-engine-property-param-tests")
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
    json!({"mediaAssetId": id, "mediaAssetAltText": alt, "state": "Approved", "mediaAssetUrl": format!("https://t0.rbxcdn.com/{id}")})
}

fn listed(groups: Vec<(&str, Vec<Value>)>) -> Value {
    json!({"data": groups.into_iter().map(|(language, assets)| json!({"languageCode": language, "mediaAssets": assets})).collect::<Vec<_>>()})
}

/// English, which is the experience's own, and Spanish, which has one thumbnail.
fn english_and_spanish() -> Value {
    listed(vec![
        ("en", vec![asset("100", "Harbor")]),
        ("es", vec![asset("555", "Puerto")]),
    ])
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    let definitions = media();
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
    run_apply_of(env, &media(), project, state).await
}

async fn run_apply_of(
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

/// State as a project has it once `medias.hero` was uploaded from `name`.
fn bound(env: &Env, name: &str) -> State {
    let mut state = State::new();
    state.bind("medias.hero", "555");
    state.bind_file(
        "medias.hero",
        "image",
        FileBinding::new(&env.hash(name), "555", false),
    );
    state
}

// ---------------------------------------------------------------- the plan

#[tokio::test]
async fn a_new_item_with_a_language_is_a_create_and_nothing_is_listed() {
    let env = Env::new("plan-create");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let found = run_plan(
        &env,
        json!({"medias": {"hero": {"language": "es", "image": "assets/hero.png", "altText": "Puerto"}}}),
        &State::new(),
    )
    .await;
    let hero = resource(&found, "medias.hero");
    assert_eq!(hero.action, Action::Create);
    assert!(hero.skipped.is_empty(), "{:?}", hero.skipped);
    let mut names: Vec<&str> = hero.changes.iter().map(|c| c.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["altText", "image", "language"]);
    assert!(env.writes().is_empty());
    // The only read is the source language, which the list's `except` needs to say the language
    // is one the kind lists. Nothing is listed: the label is new.
    assert_eq!(env.gets_at(SOURCE), 1);
    assert_eq!(env.gets_at(IMAGES), 0);
}

#[tokio::test]
async fn a_new_item_with_no_language_is_a_skip_that_says_what_to_set() {
    let env = Env::new("plan-no-language");
    env.file("assets/hero.png", b"PNG");
    let found = run_plan(
        &env,
        json!({"medias": {"hero": {"image": "assets/hero.png"}}}),
        &State::new(),
    )
    .await;
    let hero = resource(&found, "medias.hero");
    assert_eq!(hero.action, Action::None);
    assert!(hero.changes.is_empty());
    assert_eq!(hero.skipped.len(), 1, "{:?}", hero.skipped);
    assert_eq!(hero.skipped[0].name, "language");
    assert!(
        hero.skipped[0]
            .reason
            .contains("cannot be created without it"),
        "{}",
        hero.skipped[0].reason
    );
    assert!(
        hero.skipped[0].reason.contains("medias.hero.language"),
        "{}",
        hero.skipped[0].reason
    );
    assert!(env.transport.requests().is_empty());

    // Apply sends nothing for it either.
    let applied = run_apply(
        &env,
        json!({"medias": {"hero": {"image": "assets/hero.png"}}}),
        State::new(),
    )
    .await;
    assert!(env.writes().is_empty());
    assert!(applied.state.resource("medias.hero").is_none());
    assert_eq!(result(&applied, "medias.hero").outcome, Outcome::Unchanged);
}

// ------------------------------------------------- the source language

#[tokio::test]
async fn a_new_item_for_the_source_language_is_skipped_with_a_reason_and_never_sent() {
    let env = Env::new("source-language");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let project = json!({"medias": {"hero": {"language": "en", "image": "assets/hero.png", "altText": "Harbor"}}});
    let found = run_plan(&env, project.clone(), &State::new()).await;
    let hero = resource(&found, "medias.hero");
    assert_eq!(hero.action, Action::None);
    assert!(hero.changes.is_empty());
    assert_eq!(hero.skipped.len(), 1, "{:?}", hero.skipped);
    assert_eq!(hero.skipped[0].name, "language");
    let reason = &hero.skipped[0].reason;
    assert!(reason.contains("language is en"), "{reason}");
    assert!(reason.contains("except /language"), "{reason}");
    assert!(reason.contains("medias.hero.language"), "{reason}");
    assert!(!found.has_changes());

    // Applying sends nothing, and binds nothing: not an upload, not an alt text.
    let applied = run_apply(&env, project, State::new()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(applied.state.resource("medias.hero").is_none());
    assert_eq!(result(&applied, "medias.hero").outcome, Outcome::Unchanged);
    assert!(applied.state.pending.is_empty());
    env.assert_writes(&[]);
}

#[tokio::test]
async fn a_source_language_that_cannot_be_read_holds_the_create_with_the_reason() {
    let env = Env::new("source-language-403");
    env.route(
        Method::Get,
        SOURCE,
        403,
        json!({"errors": [{"code": 0, "message": "no scope"}]}),
    );
    env.file("assets/hero.png", b"PNG");
    let project = json!({"medias": {"hero": {"language": "es", "image": "assets/hero.png"}}});
    let found = run_plan(&env, project.clone(), &State::new()).await;
    let hero = resource(&found, "medias.hero");
    assert_eq!(hero.action, Action::None);
    assert_eq!(hero.skipped.len(), 1, "{:?}", hero.skipped);
    assert!(
        hero.skipped[0].reason.contains("403"),
        "{}",
        hero.skipped[0].reason
    );
    assert!(
        hero.skipped[0].reason.contains("could not tell"),
        "{}",
        hero.skipped[0].reason
    );
    let applied = run_apply(&env, project, State::new()).await;
    assert!(env.writes().is_empty());
    assert_eq!(result(&applied, "medias.hero").outcome, Outcome::Unchanged);
}

#[tokio::test]
async fn changing_the_language_of_an_item_to_the_source_language_replaces_nothing() {
    let env = Env::new("replace-to-source");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let state = bound(&env, "assets/hero.png");
    env.route(Method::Get, IMAGES, 200, english_and_spanish());
    let project = json!({"medias": {"hero": {"language": "en", "image": "assets/hero.png"}}});
    let found = run_plan(&env, project.clone(), &state).await;
    let hero = resource(&found, "medias.hero");
    // The item is in Spanish and the project says English: that would replace it, with a thumbnail
    // the list would never show. The old one stays.
    assert_eq!(hero.action, Action::None);
    assert_eq!(hero.skipped.len(), 1, "{:?}", hero.skipped);
    assert_eq!(hero.skipped[0].name, "language");
    let applied = run_apply(&env, project, state).await;
    assert!(env.writes().is_empty());
    assert!(applied.state.resource("medias.hero").is_some());
}

// ----------------------------------------------------------------- apply

#[tokio::test]
async fn an_apply_creates_in_the_language_the_project_sets_and_writes_the_alt_text_to_it() {
    let env = Env::new("apply-create");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    env.route(Method::Post, UPLOAD_ES, 200, json!({"mediaAssetId": "555"}));
    env.route(Method::Post, ALT_ES, 200, json!("ok"));
    env.route(Method::Get, IMAGES, 200, english_and_spanish());
    let applied = run_apply(
        &env,
        json!({"medias": {"hero": {"language": "es", "image": "assets/hero.png", "altText": "Puerto"}}}),
        State::new(),
    )
    .await;
    env.assert_writes(&[(Method::Post, UPLOAD_ES), (Method::Post, ALT_ES)]);
    let writes = env.writes();
    let form = form_text(&writes[0]);
    assert!(
        form.contains("name=\"Files\"; filename=\"hero.png\"\r\nContent-Type: image/png"),
        "{form}"
    );
    assert!(form.contains("PNG"), "{form}");
    // The language is in the path and nowhere in the form.
    assert!(!form.contains("language"), "{form}");
    // The thumbnail's ID, which the upload answered as text, goes to the alt text as a number.
    assert_eq!(
        json_body(&writes[1]),
        &json!({"thumbnailId": 555, "altText": "Puerto"})
    );
    let hero = result(&applied, "medias.hero");
    assert_eq!(hero.outcome, Outcome::Created, "{hero:?}");
    assert_eq!(hero.id.as_deref(), Some("555"));
    assert_eq!(hero.written, ["language", "image", "altText"]);
    assert!(hero.unconfirmed.is_empty(), "{:?}", hero.unconfirmed);
    assert!(hero.error.is_none());
    assert_eq!(applied.state.resource("medias.hero").unwrap().id, "555");
    assert_eq!(
        applied.state.resource("medias.hero").unwrap().files["image"],
        FileBinding::new(&env.hash("assets/hero.png"), "555", false)
    );
}

#[tokio::test]
async fn an_apply_changes_the_alt_text_in_the_language_the_item_has() {
    let env = Env::new("apply-alt");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let state = bound(&env, "assets/hero.png");
    env.list_then(
        english_and_spanish(),
        listed(vec![
            ("en", vec![asset("100", "Harbor")]),
            ("es", vec![asset("555", "Puerto 2")]),
        ]),
    );
    env.route(Method::Post, ALT_ES, 200, json!("ok"));
    // The project does not say the language: it is the item's own, read from Roblox's list.
    let applied = run_apply(
        &env,
        json!({"medias": {"hero": {"altText": "Puerto 2"}}}),
        state,
    )
    .await;
    env.assert_writes(&[(Method::Post, ALT_ES)]);
    assert_eq!(
        json_body(&env.writes()[0]),
        &json!({"thumbnailId": 555, "altText": "Puerto 2"})
    );
    let hero = result(&applied, "medias.hero");
    assert_eq!(hero.outcome, Outcome::Updated, "{hero:?}");
    assert_eq!(hero.written, ["altText"]);
    assert!(hero.unconfirmed.is_empty(), "{:?}", hero.unconfirmed);
}

#[tokio::test]
async fn an_update_reads_the_item_for_a_property_only_its_body_names() {
    // "In the `fixed` of an update target" in `docs/13`: the call is addressed by a constant, and the
    // item's language is a field of its body. The project does not set the language, so the value is
    // the item's own, which only a read of Roblox's list can give.
    let text = MEDIA.replace(
        "    params: { gameId: $experience.id, languageCode: $property.language }\n    body: json\n    fixed: { /thumbnailId: { value: $id, type: integer } }",
        "    params: { gameId: $experience.id, languageCode: es }\n    body: json\n    fixed: { /thumbnailId: { value: $id, type: integer }, /note: $property.language }",
    );
    assert_ne!(text, MEDIA);
    let definitions = [Definition::from_yaml_str(&text).unwrap()];
    let env = Env::new("apply-alt-body");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let state = bound(&env, "assets/hero.png");
    env.list_then(
        english_and_spanish(),
        listed(vec![
            ("en", vec![asset("100", "Harbor")]),
            ("es", vec![asset("555", "Puerto 2")]),
        ]),
    );
    env.route(Method::Post, ALT_ES, 200, json!("ok"));
    let applied = run_apply_of(
        &env,
        &definitions,
        json!({"medias": {"hero": {"altText": "Puerto 2"}}}),
        state,
    )
    .await;
    env.assert_writes(&[(Method::Post, ALT_ES)]);
    assert_eq!(
        json_body(&env.writes()[0]),
        &json!({"thumbnailId": 555, "altText": "Puerto 2", "note": "es"})
    );
    let hero = result(&applied, "medias.hero");
    assert_eq!(hero.outcome, Outcome::Updated, "{hero:?}");
    assert_eq!(hero.written, ["altText"]);
    assert!(hero.unconfirmed.is_empty(), "{:?}", hero.unconfirmed);
}

#[tokio::test]
async fn an_apply_removes_an_item_taken_out_of_the_project_from_the_language_it_has() {
    let env = Env::new("apply-remove");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let state = bound(&env, "assets/hero.png");
    env.route(Method::Get, IMAGES, 200, english_and_spanish());
    env.route(Method::Delete, DELETE_ES, 200, json!({}));
    let applied = run_apply(&env, json!({}), state).await;
    env.assert_writes(&[(Method::Delete, DELETE_ES)]);
    assert!(env.writes()[0].body.is_none());
    let hero = result(&applied, "medias.hero");
    assert_eq!(hero.outcome, Outcome::Removed, "{hero:?}");
    assert!(applied.state.resource("medias.hero").is_none());
    // The language was read for the call, from the list, once the plan had said what to remove.
    assert!(env.gets_at(IMAGES) >= 1);
}

#[tokio::test]
async fn an_item_roblox_no_longer_lists_is_forgotten_and_nothing_is_deleted() {
    let env = Env::new("apply-remove-gone");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let state = bound(&env, "assets/hero.png");
    env.route(
        Method::Get,
        IMAGES,
        200,
        listed(vec![("en", vec![asset("100", "Harbor")]), ("es", vec![])]),
    );
    let applied = run_apply(&env, json!({}), state).await;
    // The call names the language, and an item that is not listed has none: it is gone.
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let hero = result(&applied, "medias.hero");
    assert_eq!(hero.outcome, Outcome::Removed, "{hero:?}");
    assert!(applied.state.resource("medias.hero").is_none());
    assert!(
        applied
            .report
            .warnings
            .iter()
            .any(|w| w.found.contains("already gone")),
        "{:?}",
        applied.report.warnings
    );
}

#[tokio::test]
async fn an_item_whose_language_cannot_be_read_is_not_removed_and_stays_bound() {
    let env = Env::new("apply-remove-unreadable");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let state = bound(&env, "assets/hero.png");
    env.route(
        Method::Get,
        IMAGES,
        500,
        json!({"errors": [{"code": 0, "message": "unknown"}]}),
    );
    let applied = run_apply(&env, json!({}), state).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let hero = result(&applied, "medias.hero");
    assert_eq!(hero.outcome, Outcome::Failed, "{hero:?}");
    let error = hero.error.as_deref().unwrap_or_default();
    assert!(error.contains("`$property.language`"), "{error}");
    assert!(error.contains("500"), "{error}");
    assert!(applied.state.resource("medias.hero").is_some());
}

#[tokio::test]
async fn a_replacement_uploads_to_the_new_language_and_removes_from_the_old_one() {
    let env = Env::new("apply-replace");
    env.source("en");
    env.file("assets/hero.png", b"OLD");
    let state = bound(&env, "assets/hero.png");
    env.file("assets/hero.png", b"NEW");
    env.list_then(
        english_and_spanish(),
        listed(vec![
            ("en", vec![asset("100", "Harbor")]),
            ("es", vec![asset("555", "Puerto")]),
            ("fr", vec![asset("777", "Port")]),
        ]),
    );
    env.route(Method::Post, UPLOAD_FR, 200, json!({"mediaAssetId": "777"}));
    env.route(Method::Post, ALT_FR, 200, json!("ok"));
    env.route(Method::Delete, DELETE_ES, 200, json!({}));
    let project = json!({"medias": {"hero": {"language": "fr", "image": "assets/hero.png", "altText": "Port"}}});
    let found = run_plan(&env, project.clone(), &state).await;
    assert_eq!(resource(&found, "medias.hero").action, Action::Replace);

    let applied = run_apply(&env, project, state).await;
    // The new item takes the project's language, and the old one is removed from its own.
    env.assert_writes(&[
        (Method::Post, UPLOAD_FR),
        (Method::Post, ALT_FR),
        (Method::Delete, DELETE_ES),
    ]);
    assert_eq!(
        json_body(&env.writes()[1]),
        &json!({"thumbnailId": 777, "altText": "Port"})
    );
    let hero = result(&applied, "medias.hero");
    assert_eq!(hero.outcome, Outcome::Replaced, "{hero:?}");
    assert_eq!(hero.id.as_deref(), Some("777"));
    assert_eq!(applied.state.resource("medias.hero").unwrap().id, "777");
}

#[tokio::test]
async fn a_changed_file_replaces_the_thumbnail_in_the_same_language() {
    let env = Env::new("apply-replace-file");
    env.source("en");
    env.file("assets/hero.png", b"OLD");
    let state = bound(&env, "assets/hero.png");
    env.file("assets/hero.png", b"NEW");
    env.list_then(
        english_and_spanish(),
        listed(vec![
            ("en", vec![asset("100", "Harbor")]),
            ("es", vec![asset("555", "Puerto"), asset("777", "Puerto")]),
        ]),
    );
    env.route(Method::Post, UPLOAD_ES, 200, json!({"mediaAssetId": "777"}));
    env.route(Method::Delete, DELETE_ES, 200, json!({}));
    let applied = run_apply(
        &env,
        json!({"medias": {"hero": {"language": "es", "image": "assets/hero.png"}}}),
        state,
    )
    .await;
    env.assert_writes(&[(Method::Post, UPLOAD_ES), (Method::Delete, DELETE_ES)]);
    assert_eq!(result(&applied, "medias.hero").outcome, Outcome::Replaced);
    assert_eq!(applied.state.resource("medias.hero").unwrap().id, "777");
}

#[tokio::test]
async fn an_unchanged_item_sends_nothing() {
    let env = Env::new("apply-unchanged");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let state = bound(&env, "assets/hero.png");
    env.route(Method::Get, IMAGES, 200, english_and_spanish());
    let applied = run_apply(
        &env,
        json!({"medias": {"hero": {"language": "es", "image": "assets/hero.png", "altText": "Puerto"}}}),
        state,
    )
    .await;
    assert!(env.writes().is_empty());
    assert_eq!(result(&applied, "medias.hero").outcome, Outcome::Unchanged);
}

#[tokio::test]
async fn an_item_the_list_may_still_hold_is_not_taken_for_gone() {
    // The thumbnail is under the source language now, which the kind leaves out of its list: the
    // item is on Roblox, and not in a language the call can name.
    let env = Env::new("apply-remove-moved");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let state = bound(&env, "assets/hero.png");
    env.route(
        Method::Get,
        IMAGES,
        200,
        listed(vec![(
            "en",
            vec![asset("100", "Harbor"), asset("555", "Puerto")],
        )]),
    );
    let applied = run_apply(&env, json!({}), state).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    let hero = result(&applied, "medias.hero");
    assert_eq!(hero.outcome, Outcome::Failed, "{hero:?}");
    assert!(applied.state.resource("medias.hero").is_some());

    // A group whose list is missing may be where it is: a list not read in full says nothing.
    let env = Env::new("apply-remove-partial");
    env.source("en");
    env.file("assets/hero.png", b"PNG");
    let state = bound(&env, "assets/hero.png");
    env.route(
        Method::Get,
        IMAGES,
        200,
        json!({"data": [
            {"languageCode": "en", "mediaAssets": [asset("100", "Harbor")]},
            {"languageCode": "es"}
        ]}),
    );
    let applied = run_apply(&env, json!({}), state).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(result(&applied, "medias.hero").outcome, Outcome::Failed);
    assert!(applied.state.resource("medias.hero").is_some());
}

#[tokio::test]
async fn a_replacement_that_cannot_name_the_language_is_skipped_and_keeps_the_old_item() {
    let env = Env::new("replace-no-language");
    env.source("en");
    env.file("assets/hero.png", b"OLD");
    let state = bound(&env, "assets/hero.png");
    env.file("assets/hero.png", b"NEW");
    env.route(Method::Get, IMAGES, 200, english_and_spanish());
    // The file changed, which replaces the thumbnail, and the project does not say the language the
    // new one is uploaded to.
    let project = json!({"medias": {"hero": {"image": "assets/hero.png"}}});
    let found = run_plan(&env, project.clone(), &state).await;
    let hero = resource(&found, "medias.hero");
    assert_eq!(hero.action, Action::None);
    assert!(hero.changes.is_empty());
    assert_eq!(hero.skipped.len(), 1, "{:?}", hero.skipped);
    assert_eq!(hero.skipped[0].name, "language");
    assert!(
        hero.skipped[0].reason.contains("medias.hero.language"),
        "{}",
        hero.skipped[0].reason
    );
    let applied = run_apply(&env, project, state).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(applied.state.resource("medias.hero").unwrap().id, "555");
}
