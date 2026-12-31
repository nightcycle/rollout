//! Round 62: the content types an asset's file goes as (`content-types`), the writes Roblox refuses for some values of
//! another property (`refused-when`), and a plan that does not take a bound item to be gone when a list has a row of
//! unknown membership with no ID. The asset is the built-in kind over the embedded spec; the lists are the built-in
//! `language` and `translatorGroup` and `videoThumbnail`. Every client is over a `RoutedTransport` with a `FakeClock`
//! and every store is a memory store: nothing here can open a connection or sleep. Nothing here has been run against
//! Roblox.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{FileBinding, MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, import_in_project};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::reader::{EngineError, ReadContext, list_items_noted, read_context_full};
use crate::testing::{RoutedClient, definition, routed_client};

const READ_555: &str = "assets/v1/assets/555";
const POST_ASSETS: &str = "assets/v1/assets";

/// A directory of its own for each test: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-b/test-scratch/round62")
        .join(unique);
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

    fn file(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.dir.join(name), bytes).unwrap();
    }

    fn get(&self, fragment: &str, body: Value) {
        self.transport.route_json(Method::Get, fragment, 200, body);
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

    fn form(request: &HttpRequest) -> String {
        match request.body.as_ref().unwrap() {
            Body::Bytes { data, .. } => String::from_utf8_lossy(data).into_owned(),
            other => panic!("expected a form, found {other:?}"),
        }
    }
}

fn asset_kind() -> Vec<Definition> {
    vec![
        rollout_resources::builtin_definition("asset")
            .unwrap()
            .unwrap(),
    ]
}

fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn planned(
    env: &Env,
    definitions: &[Definition],
    project: Value,
    state: &State,
) -> Result<Plan, EngineError> {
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
}

async fn applied(
    env: &Env,
    definitions: &[Definition],
    project: Value,
    state: &mut State,
) -> ApplyReport {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    let store = MemoryStore::new();
    let mut version = None;
    apply(
        &env.client,
        &ApplyInput {
            definitions,
            sections: &sections,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: true,
                allow_spending: false,
                publish: false,
                written_by: "test",
                written_at: "2026-12-05T00:00:00Z",
                lock_owner: "me",
                now: 1_000,
                lock_seconds: 600,
            },
        },
        state,
        &mut version,
        &store,
    )
    .await
    .unwrap()
}

fn operation_done(asset: &str, revision: &str) -> Value {
    json!({
        "path": "operations/op-1",
        "operationId": "op-1",
        "done": true,
        "error": null,
        "response": {"assetId": asset, "revisionId": revision}
    })
}

fn asset_read(kind: &str, revision: &str) -> Value {
    json!({
        "assetId": "555",
        "displayName": "Thing",
        "description": "",
        "assetType": kind,
        "state": "Active",
        "revisionId": revision
    })
}

fn invalid(error: EngineError) -> (String, String) {
    match error {
        EngineError::Invalid { location, message } => (location, message),
        other => panic!("expected an invalid project, found {other:?}"),
    }
}

// ------------------------------------------------------------------------------ content types

/// What a create sends for the file of each extension of the asset's map.
#[tokio::test]
async fn a_create_sends_the_content_type_the_asset_map_gives_each_extension() {
    let cases = [
        ("rbxmx", "model", "model/x-rbxm"),
        ("rbxm", "model", "model/x-rbxm"),
        ("fbx", "model", "model/fbx"),
        ("glb", "model", "model/gltf-binary"),
        ("gltf", "model", "model/gltf+json"),
        ("png", "decal", "image/png"),
        ("jpg", "decal", "image/jpeg"),
        ("jpeg", "image", "image/jpeg"),
        ("bmp", "image", "image/bmp"),
        ("tga", "decal", "image/tga"),
        ("mp3", "audio", "audio/mpeg"),
        ("ogg", "audio", "audio/ogg"),
        ("wav", "audio", "audio/wav"),
        ("flac", "audio", "audio/flac"),
        ("mp4", "video", "video/mp4"),
        ("mov", "video", "video/mov"),
        // The case of the extension is ignored.
        ("RBXMX", "model", "model/x-rbxm"),
    ];
    for (extension, kind, expected) in cases {
        let env = Env::new("content-types");
        let name = format!("thing.{extension}");
        env.file(&name, b"file bytes");
        env.transport
            .route_json(Method::Post, POST_ASSETS, 200, operation_done("555", "1"));
        env.get(READ_555, asset_read("Model", "1"));
        let mut state = State::new();
        let report = applied(
            &env,
            &asset_kind(),
            json!({"assets": {"thing": {"type": kind, "name": "Thing", "file": name}}}),
            &mut state,
        )
        .await;
        let result = &report.resources[0];
        assert_eq!(result.outcome, Outcome::Created, "{extension}: {result:?}");
        let writes = env.writes();
        assert_eq!(writes.len(), 1, "{extension}");
        let form = Env::form(&writes[0]);
        let wanted = format!("filename=\"{name}\"\r\nContent-Type: {expected}\r\n\r\n");
        assert!(form.contains(&wanted), "{extension}: {form}");
        assert!(form.contains("name=\"fileContent\""), "{extension}");
    }
}

/// An update of a Model's file sends the same type, and `application/xml` is gone from the assets API.
#[tokio::test]
async fn a_models_changed_file_is_sent_as_model_x_rbxm_and_is_not_refused() {
    let env = Env::new("model-update");
    env.file("thing.rbxmx", b"new bytes");
    let mut state = State::new();
    state.bind("assets.thing", "555");
    assert!(state.bind_file(
        "assets.thing",
        "file",
        FileBinding::new(&sha(b"old bytes"), "1", false)
    ));
    env.transport
        .route_json_times(Method::Get, READ_555, 200, asset_read("Model", "1"), 1);
    env.get(READ_555, asset_read("Model", "2"));
    env.transport
        .route_json(Method::Patch, READ_555, 200, operation_done("555", "2"));
    let project =
        json!({"assets": {"thing": {"type": "model", "name": "Thing", "file": "thing.rbxmx"}}});
    let found = planned(&env, &asset_kind(), project.clone(), &state)
        .await
        .unwrap();
    assert_eq!(found.resources[0].action, Action::Update);
    let report = applied(&env, &asset_kind(), project, &mut state).await;
    assert_eq!(
        report.resources[0].outcome,
        Outcome::Updated,
        "{:?}",
        report.resources[0]
    );
    let writes = env.writes();
    assert_eq!(writes.len(), 1);
    let form = Env::form(&writes[0]);
    assert!(
        form.contains("filename=\"thing.rbxmx\"\r\nContent-Type: model/x-rbxm\r\n\r\n"),
        "{form}"
    );
    assert!(!form.contains("application/xml"), "{form}");
}

/// An extension the asset's map lacks is refused at plan, naming the property, the file and what is accepted, and
/// nothing is sent or read.
#[tokio::test]
async fn a_file_with_an_extension_the_map_lacks_is_refused_before_any_request() {
    for file in ["thing.gif", "thing", "thing.webp"] {
        let env = Env::new("unknown-extension");
        env.file(file, b"bytes");
        let error = planned(
            &env,
            &asset_kind(),
            json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": file}}}),
            &State::new(),
        )
        .await
        .unwrap_err();
        let (location, message) = invalid(error);
        assert_eq!(location, "assets.thing.file", "{file}");
        assert!(message.contains("`file`"), "{message}");
        assert!(message.contains(file), "{message}");
        assert!(message.contains(".rbxmx"), "{message}");
        assert!(message.contains(".png"), "{message}");
        assert!(message.contains(".mov"), "{message}");
        assert!(env.requests().is_empty(), "{file}: {:?}", env.requests());
    }
}

/// A kind whose property says nothing keeps what it sent: a place's `.rbxl` is `application/octet-stream`.
#[tokio::test]
async fn a_places_rbxl_is_still_sent_as_an_octet_stream() {
    let env = Env::new("place-rbxl");
    env.file("place.rbxl", b"binary place");
    env.transport.route_json(
        Method::Post,
        "universes/v1/100/places/7/versions",
        200,
        json!({"versionNumber": 12}),
    );
    env.transport.route_json(
        Method::Get,
        "cloud/v2/universes/100/places/7",
        200,
        json!({"path": "universes/100/places/7", "displayName": "Start"}),
    );
    let mut state = State::new();
    state.bind("places.start", "7");
    let sections: Map<String, Value> = json!({"places": {"start": {"file": "place.rbxl"}}})
        .as_object()
        .cloned()
        .unwrap();
    let definitions = [definition("place")];
    let store = MemoryStore::new();
    let mut version = None;
    let report = apply(
        &env.client,
        &ApplyInput {
            definitions: &definitions,
            sections: &sections,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: true,
                written_by: "test",
                written_at: "2026-12-05T00:00:00Z",
                lock_owner: "me",
                now: 1_000,
                lock_seconds: 600,
            },
        },
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(
        report.resources[0].outcome,
        Outcome::Updated,
        "{:?}",
        report.resources[0]
    );
    let writes = env.writes();
    let sent = writes
        .iter()
        .find(|r| r.url.contains("/versions"))
        .expect("the publish");
    match sent.body.as_ref().unwrap() {
        Body::Bytes { content_type, .. } => assert_eq!(content_type, "application/octet-stream"),
        other => panic!("{other:?}"),
    }
}

// ------------------------------------------------------------------------------ refusals

/// A Model with `state: archived` is refused, whether it is made now or exists, with the reason and its source, and
/// no write is sent.
#[tokio::test]
async fn a_model_with_state_archived_is_refused_created_or_existing() {
    // Created.
    let env = Env::new("model-archived-new");
    env.file("thing.rbxmx", b"bytes");
    let error = planned(
        &env,
        &asset_kind(),
        json!({"assets": {"thing": {"type": "model", "name": "Thing", "state": "archived", "file": "thing.rbxmx"}}}),
        &State::new(),
    )
    .await
    .unwrap_err();
    let (location, message) = invalid(error);
    assert_eq!(location, "assets.thing.state");
    assert!(message.contains("does not archive Models"), "{message}");
    assert!(message.contains("`type` is `model`"), "{message}");
    assert!(message.contains("seen live on 2026-12-05"), "{message}");
    assert!(env.writes().is_empty());

    // Existing.
    let env = Env::new("model-archived-existing");
    env.get(READ_555, asset_read("Model", "1"));
    let mut state = State::new();
    state.bind("assets.thing", "555");
    let error = planned(
        &env,
        &asset_kind(),
        json!({"assets": {"thing": {"type": "model", "name": "Thing", "state": "archived"}}}),
        &state,
    )
    .await
    .unwrap_err();
    let (location, message) = invalid(error);
    assert_eq!(location, "assets.thing.state");
    assert!(message.contains("does not archive Models"), "{message}");
    assert!(env.writes().is_empty());
}

/// A Decal can still be archived, and a Model that stays active is not refused.
#[tokio::test]
async fn a_decal_with_state_archived_is_not_refused() {
    let env = Env::new("decal-archived");
    env.get(READ_555, asset_read("Decal", "1"));
    let mut state = State::new();
    state.bind("assets.thing", "555");
    let found = planned(
        &env,
        &asset_kind(),
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "state": "archived"}}}),
        &state,
    )
    .await
    .unwrap();
    let thing = &found.resources[0];
    assert_eq!(thing.action, Action::Update);
    assert!(thing.changes.iter().any(|c| c.name == "state"));

    let env = Env::new("model-active");
    env.get(READ_555, asset_read("Model", "1"));
    let found = planned(
        &env,
        &asset_kind(),
        json!({"assets": {"thing": {"type": "model", "name": "Thing", "state": "active"}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(found.resources[0].action, Action::None);
}

/// A changed file for an asset that exists is refused unless it is a Model's, with the way out.
#[tokio::test]
async fn a_decal_an_image_and_an_audio_asset_whose_file_changed_are_refused_with_the_way_out() {
    for (kind, file) in [
        ("decal", "thing.png"),
        ("image", "thing.jpg"),
        ("audio", "thing.mp3"),
    ] {
        let env = Env::new("file-update-refused");
        env.file(file, b"new bytes");
        env.get(READ_555, asset_read("Decal", "1"));
        let mut state = State::new();
        state.bind("assets.thing", "555");
        assert!(state.bind_file(
            "assets.thing",
            "file",
            FileBinding::new(&sha(b"old bytes"), "1", false)
        ));
        let error = planned(
            &env,
            &asset_kind(),
            json!({"assets": {"thing": {"type": kind, "name": "Thing", "file": file}}}),
            &state,
        )
        .await
        .unwrap_err();
        let (location, message) = invalid(error);
        assert_eq!(location, "assets.thing.file", "{kind}");
        assert!(
            message.contains(&format!("while `type` is `{kind}`")),
            "{message}"
        );
        assert!(message.contains("new label"), "{message}");
        assert!(message.contains("`state: archived`"), "{message}");
        assert!(message.contains("documented:"), "{message}");
        assert!(message.contains("Not available for updating"), "{message}");
        assert!(env.writes().is_empty());
    }
}

/// The file is still the one that was uploaded: nothing changes, so nothing is refused.
#[tokio::test]
async fn an_unchanged_file_of_a_decal_is_not_refused() {
    let env = Env::new("file-unchanged");
    env.file("thing.png", b"bytes");
    env.get(READ_555, asset_read("Decal", "1"));
    let mut state = State::new();
    state.bind("assets.thing", "555");
    assert!(state.bind_file(
        "assets.thing",
        "file",
        FileBinding::new(&sha(b"bytes"), "1", false)
    ));
    let found = planned(
        &env,
        &asset_kind(),
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": "thing.png"}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(found.resources[0].action, Action::None);
}

/// A create with a file is allowed for every type.
#[tokio::test]
async fn a_decal_created_with_a_file_is_not_refused() {
    for (kind, file) in [
        ("decal", "thing.png"),
        ("audio", "thing.ogg"),
        ("video", "thing.mp4"),
    ] {
        let env = Env::new("create-with-file");
        env.file(file, b"bytes");
        let found = planned(
            &env,
            &asset_kind(),
            json!({"assets": {"thing": {"type": kind, "name": "Thing", "file": file}}}),
            &State::new(),
        )
        .await
        .unwrap();
        assert_eq!(found.resources[0].action, Action::Create, "{kind}");
    }
}

/// The plan of an asset the project only renames is what it was: one change, no refusal.
#[tokio::test]
async fn a_rename_of_a_bound_decal_plans_as_it_did() {
    let env = Env::new("rename");
    env.file("thing.png", b"bytes");
    env.get(READ_555, asset_read("Decal", "1"));
    let mut state = State::new();
    state.bind("assets.thing", "555");
    assert!(state.bind_file(
        "assets.thing",
        "file",
        FileBinding::new(&sha(b"bytes"), "1", false)
    ));
    let found = planned(
        &env,
        &asset_kind(),
        json!({"assets": {"thing": {"type": "decal", "name": "Renamed", "file": "thing.png"}}}),
        &state,
    )
    .await
    .unwrap();
    let thing = &found.resources[0];
    assert_eq!(thing.action, Action::Update);
    let names: Vec<&str> = thing.changes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["name"]);
}

// ------------------------------------------------------------------ a row of unknown membership with no ID

fn source_language(env: &Env) {
    env.get("source-language/games/100", json!({"languageCode": "en"}));
}

fn bound(label: &str, id: &str) -> State {
    let mut state = State::new();
    state.bind(label, id);
    state
}

/// A bound language with a list whose rows lack both the type and the code is not taken to be gone: the plan says it
/// could not tell, why, and offers no create.
#[tokio::test]
async fn a_bound_language_and_a_garbled_language_list_says_it_could_not_tell() {
    let env = Env::new("garbled-language");
    source_language(&env);
    env.get(
        "supported-languages/games/100",
        json!({"data": [{"name": "Spanish"}, {"isEnabled": true}]}),
    );
    let definitions = [definition("language")];
    let found = planned(
        &env,
        &definitions,
        json!({"languages": {"es": {}}}),
        &bound("languages.es", "es"),
    )
    .await
    .unwrap();
    let es = &found.resources[0];
    assert_eq!(es.address, "languages.es");
    assert_ne!(es.action, Action::Create, "{es:?}");
    assert_ne!(es.action, Action::Replace, "{es:?}");
    assert_eq!(es.skipped.len(), 1, "{:?}", es.skipped);
    let reason = &es.skipped[0].reason;
    assert!(
        reason.starts_with("could not tell whether languages.es exists: "),
        "{reason}"
    );
    assert!(reason.contains("no usable ID"), "{reason}");
    assert!(found.resources.iter().all(|r| r.action != Action::Create));
}

/// The same for a translator group, whose rows lack both the type and the ID.
#[tokio::test]
async fn a_bound_translator_group_and_a_garbled_list_says_it_could_not_tell() {
    let env = Env::new("garbled-translator-group");
    env.get(
        "game-localization-roles/games/100/roles/translator/assignees",
        json!({"data": [{"name": "A group"}, {"name": "Another"}]}),
    );
    let definitions = [definition("translatorGroup")];
    let found = planned(
        &env,
        &definitions,
        json!({"translatorGroups": {"156": {}}}),
        &bound("translatorGroups.156", "156"),
    )
    .await
    .unwrap();
    let group = &found.resources[0];
    assert_ne!(group.action, Action::Create, "{group:?}");
    assert_ne!(group.action, Action::Replace, "{group:?}");
    let reason = group
        .skipped
        .iter()
        .map(|s| s.reason.as_str())
        .find(|r| r.contains("could not tell whether"))
        .unwrap_or_else(|| panic!("no could-not-tell: {group:?}"));
    assert!(reason.contains("no usable ID"), "{reason}");
}

/// A whole language list that lacks a bound language still plans the create, as before.
#[tokio::test]
async fn a_whole_language_list_that_lacks_a_bound_language_still_plans_the_create() {
    let env = Env::new("whole-language");
    source_language(&env);
    env.get(
        "supported-languages/games/100",
        json!({"data": [{"languageCode": "fr", "languageCodeType": "Language"}]}),
    );
    let definitions = [definition("language")];
    let found = planned(
        &env,
        &definitions,
        json!({"languages": {"es": {}}}),
        &bound("languages.es", "es"),
    )
    .await
    .unwrap();
    let es = &found.resources[0];
    assert_eq!(es.action, Action::Create, "{es:?}");
    assert!(es.skipped.is_empty(), "{:?}", es.skipped);
}

/// A row a filter positively leaves out (the images of the media list) is no shortfall: the list is whole.
#[tokio::test]
async fn the_media_list_with_images_and_videos_is_still_whole() {
    let env = Env::new("media-whole");
    env.get(
        "/v2/games/100/media",
        json!({"data": [
            {"assetType": "Image", "imageId": 1},
            {"assetType": "YouTubeVideo", "videoId": "v1"},
        ]}),
    );
    let definition = definition("videoThumbnail");
    let context = ReadContext {
        experience_id: "100",
        parent_id: None,
    };
    let mut warnings = rbx_web::lenient::Warnings::new();
    let ctx = read_context_full(&env.client, &definition, None, &context, &mut warnings).await;
    let listing = list_items_noted(&env.client, &definition, &context, &ctx, &mut warnings)
        .await
        .unwrap();
    assert_eq!(listing.items.len(), 1);
    assert_eq!(listing.partial, None);
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// A garbled list reports the shortfall as `partial`, with its description.
#[tokio::test]
async fn a_row_with_no_id_is_reported_as_partial_with_its_description() {
    let env = Env::new("garbled-partial");
    source_language(&env);
    env.get(
        "supported-languages/games/100",
        json!({"data": [{"name": "Spanish"}]}),
    );
    let definition = definition("language");
    let context = ReadContext {
        experience_id: "100",
        parent_id: None,
    };
    let mut warnings = rbx_web::lenient::Warnings::new();
    let ctx = read_context_full(&env.client, &definition, None, &context, &mut warnings).await;
    let listing = list_items_noted(&env.client, &definition, &context, &ctx, &mut warnings)
        .await
        .unwrap();
    assert!(listing.items.is_empty());
    assert_eq!(
        listing.partial.as_deref(),
        Some("a row of the list had no usable ID, so it is not counted")
    );
}

/// An import of a garbled list finds nothing for the kind, and binds, writes and unbinds nothing.
#[tokio::test]
async fn an_import_with_a_garbled_list_changes_nothing_in_state_for_that_kind() {
    let env = Env::new("garbled-import");
    source_language(&env);
    env.get(
        "supported-languages/games/100",
        json!({"data": [{"name": "Spanish"}, {"isEnabled": true}]}),
    );
    let definitions = [definition("language")];
    let state = bound("languages.es", "es");
    let sections = Map::new();
    let result: ImportResult = import_in_project(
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
        &sections,
    )
    .await
    .unwrap();
    assert!(result.bindings.is_empty(), "{:?}", result.bindings);
    assert!(result.unbound.is_empty(), "{:?}", result.unbound);
    assert!(result.files.is_empty());
    assert!(
        result
            .sections
            .get("languages")
            .is_none_or(|section| section.as_object().is_none_or(Map::is_empty)),
        "{:?}",
        result.sections
    );
    assert!(env.writes().is_empty());
}
