//! Round 64: the fiftieth reading's findings. A file's extension is judged only when the plan sends the file (F1); a
//! refusal of a file change for a file the owner did not change names the way out (F2); a Place-type asset's file is not
//! refused, and `.rbxl` and `.rbxlx` have their types (L3); and a `$json` placed on a group of properties says so. The
//! asset is the built-in kind over the embedded spec. Every client is over a `RoutedTransport` and every store is a
//! memory store: nothing here can open a connection. Nothing here has been run against Roblox.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{FileBinding, MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, apply_to_state, import_in_project};
use crate::plan::{Action, Plan, PlanInput, parse_desired, plan};
use crate::reader::EngineError;
use crate::testing::{RoutedClient, definition, routed_client};

const READ_555: &str = "assets/v1/assets/555";
const POST_ASSETS: &str = "assets/v1/assets";
const DELIVERY_555: &str = "asset-delivery-api/v1/assetId/555/version/3";
const CDN_555: &str = "c0.rbxcdn.com/r64-asset-555";

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-b/test-scratch/round64")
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
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn get(&self, fragment: &str, body: Value) {
        self.transport.route_json(Method::Get, fragment, 200, body);
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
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

fn sections(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

async fn planned(env: &Env, project: Value, state: &State) -> Result<Plan, EngineError> {
    let definitions = asset_kind();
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
}

async fn applied(env: &Env, project: Value, state: &mut State) -> ApplyReport {
    let definitions = asset_kind();
    let sections = sections(project);
    let store = MemoryStore::new();
    let mut version = None;
    apply(
        &env.client,
        &ApplyInput {
            definitions: &definitions,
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

fn operation_done(asset: &str, revision: &str) -> Value {
    json!({
        "path": "operations/op-1",
        "operationId": "op-1",
        "done": true,
        "error": null,
        "response": {"assetId": asset, "revisionId": revision}
    })
}

fn invalid(error: EngineError) -> (String, String) {
    match error {
        EngineError::Invalid { location, message } => (location, message),
        other => panic!("expected an invalid project, found {other:?}"),
    }
}

/// A state that binds `assets.thing` to 555 and records its file as these bytes at this revision.
fn recorded(bytes: &[u8], revision: &str) -> State {
    let mut state = State::new();
    state.bind("assets.thing", "555");
    assert!(state.bind_file(
        "assets.thing",
        "file",
        FileBinding::new(&sha(bytes), revision, false)
    ));
    state
}

// ------------------------------------------------------------------------------------------ F1

/// The documented way to adopt an asset: bind it, then import it. Import names the download `file.bin`; the next plan has
/// no change, as 0.7.0's had.
#[tokio::test]
async fn an_asset_that_was_bound_then_imported_plans_no_change() {
    let env = Env::new("f1-import");
    let mut state = State::new();
    state.bind("assets.logo", "555");
    env.get(READ_555, asset_read("Decal", "3"));
    env.get(
        DELIVERY_555,
        json!({"location": format!("https://{CDN_555}")}),
    );
    env.transport.route_bytes(
        Method::Get,
        CDN_555,
        200,
        vec![],
        b"\x89PNG decal bytes".to_vec(),
    );
    let definitions = asset_kind();
    let imported: ImportResult = import_in_project(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state: &state,
            options: ImportOptions {
                download_files: true,
                overwrite_files: false,
            },
        },
        &Map::new(),
    )
    .await
    .unwrap();
    assert_eq!(
        imported.sections["assets"]["logo"]["file"],
        json!("assets/assets/logo/file.bin")
    );
    apply_to_state(&mut state, &imported);
    let project = json!({"assets": imported.sections["assets"].clone()});
    let found = planned(&env, project, &state).await.unwrap();
    assert_eq!(
        found.resources[0].action,
        Action::None,
        "{:?}",
        found.resources[0]
    );
}

/// A recorded file that is unchanged is never judged by its extension, whatever the extension.
#[tokio::test]
async fn an_unchanged_recorded_file_is_not_judged_by_its_extension() {
    for file in ["thing.gif", "thing.webp", "thing", "thing.bin"] {
        let env = Env::new("f1-unchanged");
        env.file(file, b"bytes");
        env.get(READ_555, asset_read("Decal", "1"));
        let state = recorded(b"bytes", "1");
        let found = planned(
            &env,
            json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": file}}}),
            &state,
        )
        .await
        .unwrap();
        assert_eq!(found.resources[0].action, Action::None, "{file}");
        assert!(env.writes().is_empty(), "{file}");
    }
}

/// A create that would send a `.gif` is refused, with the message it had.
#[tokio::test]
async fn a_create_with_a_gif_is_refused_with_the_message_it_had() {
    let env = Env::new("f1-create-gif");
    env.file("thing.gif", b"bytes");
    let error = planned(
        &env,
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": "thing.gif"}}}),
        &State::new(),
    )
    .await
    .unwrap_err();
    let (location, message) = invalid(error);
    assert_eq!(location, "assets.thing.file");
    assert!(
        message.starts_with(
            "the file of `file`: thing.gif has the extension .gif, and Roblox accepts only .fbx, .gltf, "
        ),
        "{message}"
    );
    assert!(message.ends_with(" and .rbxlx for this file"), "{message}");
    assert!(!message.contains("--file-is-current"), "{message}");
    assert!(env.writes().is_empty());
}

/// A Model's changed file whose new name is `.bin` is refused, and nothing is sent.
#[tokio::test]
async fn a_models_changed_file_named_bin_is_refused_and_nothing_is_sent() {
    let env = Env::new("f1-model-bin");
    env.file("thing.bin", b"new bytes");
    env.get(READ_555, asset_read("Model", "1"));
    let state = recorded(b"old bytes", "1");
    let error = planned(
        &env,
        json!({"assets": {"thing": {"type": "model", "name": "Thing", "file": "thing.bin"}}}),
        &state,
    )
    .await
    .unwrap_err();
    let (location, message) = invalid(error);
    assert_eq!(location, "assets.thing.file");
    assert!(
        message.contains("thing.bin has the extension .bin"),
        "{message}"
    );
    assert!(env.writes().is_empty());
}

// ------------------------------------------------------------------------------------------ F2

/// A decal's file change is refused with the way out, after the reason and its source, naming the real address and ID.
#[tokio::test]
async fn a_decals_file_refusal_names_the_way_out_with_the_address_and_id() {
    let env = Env::new("f2-way-out");
    env.file("thing.png", b"new bytes");
    env.get(READ_555, asset_read("Decal", "1"));
    let state = recorded(b"old bytes", "1");
    let project =
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": "thing.png"}}});
    let error = planned(&env, project, &state).await.unwrap_err();
    let (_, message) = invalid(error);
    let sentence = "If the project's file is already the content Roblox has for this item (after `rollout import`, or for an item adopted with `rollout state bind`), record it as the item's own with `rollout state bind --env <this environment> assets.thing 555 --file-is-current`: the next plan then has no change, and nothing is uploaded.";
    assert!(message.ends_with(sentence), "{message}");
    let source = message.find("documented:").unwrap();
    let reason = message
        .find("Roblox does not change the file of an asset in place unless it is a Model or a Place. If you changed the file,")
        .unwrap();
    assert!(
        reason < source && source < message.find(sentence).unwrap(),
        "{message}"
    );
    assert!(env.writes().is_empty());
}

/// With the file recorded as the item's own (`--file-is-current`), the plan has no change.
#[tokio::test]
async fn with_the_file_recorded_as_current_the_plan_shows_no_change() {
    let env = Env::new("f2-current");
    env.file("thing.png", b"bytes");
    env.get(READ_555, asset_read("Decal", "1"));
    let state = recorded(b"bytes", "1");
    let found = planned(
        &env,
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": "thing.png"}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(found.resources[0].action, Action::None);
}

/// A revision that moved on Roblox shows a file change for a file the owner did not touch: refused, with the way out.
#[tokio::test]
async fn a_moved_revision_is_refused_with_the_way_out_too() {
    let env = Env::new("f2-moved");
    env.file("thing.png", b"bytes");
    env.get(READ_555, asset_read("Decal", "2"));
    let state = recorded(b"bytes", "1");
    let error = planned(
        &env,
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": "thing.png"}}}),
        &state,
    )
    .await
    .unwrap_err();
    let (_, message) = invalid(error);
    assert!(
        message.contains(
            "rollout state bind --env <this environment> assets.thing 555 --file-is-current"
        ),
        "{message}"
    );
}

// ------------------------------------------------------------------------------------------ L3

/// A Place-type asset's changed file is not refused, and is sent with the type the `place` kind sends.
#[tokio::test]
async fn a_place_type_assets_file_change_is_not_refused() {
    for (file, expected) in [
        ("place.rbxl", "application/octet-stream"),
        ("place.rbxlx", "application/xml"),
    ] {
        let env = Env::new("l3-place");
        env.file(file, b"new bytes");
        env.transport
            .route_json_times(Method::Get, READ_555, 200, asset_read("Place", "1"), 1);
        env.get(READ_555, asset_read("Place", "2"));
        env.transport
            .route_json(Method::Patch, READ_555, 200, operation_done("555", "2"));
        let mut state = recorded(b"old bytes", "1");
        let project =
            json!({"assets": {"thing": {"type": "place", "name": "Thing", "file": file}}});
        let found = planned(&env, project.clone(), &state).await.unwrap();
        assert_eq!(found.resources[0].action, Action::Update, "{file}");
        let report = applied(&env, project, &mut state).await;
        assert_eq!(report.resources[0].outcome, Outcome::Updated, "{file}");
        let writes = env.writes();
        assert_eq!(writes.len(), 1, "{file}");
        let wanted = format!("filename=\"{file}\"\r\nContent-Type: {expected}\r\n\r\n");
        assert!(Env::form(&writes[0]).contains(&wanted), "{file}");
    }
}

/// A create of a Place-type asset sends `.rbxl` and `.rbxlx` with the same types.
#[tokio::test]
async fn a_create_sends_rbxl_and_rbxlx_with_the_types_the_place_kind_sends() {
    for (file, expected) in [
        ("place.rbxl", "application/octet-stream"),
        ("place.rbxlx", "application/xml"),
    ] {
        let env = Env::new("l3-create");
        env.file(file, b"bytes");
        env.transport
            .route_json(Method::Post, POST_ASSETS, 200, operation_done("555", "1"));
        env.get(READ_555, asset_read("Place", "1"));
        let mut state = State::new();
        let report = applied(
            &env,
            json!({"assets": {"thing": {"type": "place", "name": "Thing", "file": file}}}),
            &mut state,
        )
        .await;
        assert_eq!(report.resources[0].outcome, Outcome::Created, "{file}");
        let writes = env.writes();
        let wanted = format!("filename=\"{file}\"\r\nContent-Type: {expected}\r\n\r\n");
        assert!(Env::form(&writes[0]).contains(&wanted), "{file}");
    }
}

/// A decal's file change is still refused.
#[tokio::test]
async fn a_decals_file_change_is_still_refused() {
    let env = Env::new("l3-decal");
    env.file("thing.png", b"new bytes");
    env.get(READ_555, asset_read("Decal", "1"));
    let state = recorded(b"old bytes", "1");
    let error = planned(
        &env,
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": "thing.png"}}}),
        &state,
    )
    .await
    .unwrap_err();
    let (_, message) = invalid(error);
    assert!(message.contains("while `type` is `decal`"), "{message}");
}

// ------------------------------------------------------------------------------------------ round 63

/// `$json` on a group of properties says that the group is not a property and names the `json` properties inside it.
#[test]
fn a_json_on_a_group_of_properties_says_so() {
    let error = parse_desired(
        &definition("config"),
        "configs.X",
        &json!({"conditionalRules": {"$json": "x.json"}}),
    )
    .unwrap_err();
    let (location, message) = invalid(error);
    assert_eq!(location, "configs.X.conditionalRules.$json");
    assert_eq!(
        message,
        "`$json` takes the whole value of one `json` property, and `conditionalRules` is not a property: it holds `conditionalRules.rules` and `conditionalRules.rulesOrder`. Write `$json` under one of them."
    );
}

/// A `$json` under a name that is no group keeps the message it had.
#[test]
fn a_json_on_a_name_that_is_no_group_keeps_the_old_message() {
    let error = parse_desired(
        &definition("config"),
        "configs.X",
        &json!({"nonsense": {"$json": "x.json"}}),
    )
    .unwrap_err();
    let (_, message) = invalid(error);
    assert!(message.starts_with("unknown property;"), "{message}");
}

// ------------------------------------------------------------------------------------------ round 65

/// The way-out sentence the engine gives a refusal of a bound item's file: the command stands for the environment with
/// a phrase that the command which prints the message fills in.
fn way_out(address: &str, id: &str) -> String {
    format!(
        " If the project's file is already the content Roblox has for this item (after `rollout import`, or for an item adopted with `rollout state bind`), record it as the item's own with `rollout state bind --env <this environment> {address} {id} --file-is-current`: the next plan then has no change, and nothing is uploaded."
    )
}

/// A bound item's update whose file has an extension outside the table stops on the extension refusal, which names the
/// way out too, with the environment the command needs.
#[tokio::test]
async fn the_extension_refusal_of_a_bound_items_update_names_the_way_out() {
    let env = Env::new("r65-gif-update");
    env.file("thing.gif", b"new bytes");
    env.get(READ_555, asset_read("Decal", "1"));
    let state = recorded(b"old bytes", "1");
    let error = planned(
        &env,
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": "thing.gif"}}}),
        &state,
    )
    .await
    .unwrap_err();
    let (location, message) = invalid(error);
    assert_eq!(location, "assets.thing.file");
    assert!(
        message.starts_with(
            "the file of `file`: thing.gif has the extension .gif, and Roblox accepts only "
        ),
        "{message}"
    );
    assert!(
        message.ends_with(&way_out("assets.thing", "555")),
        "{message}"
    );
    assert!(env.writes().is_empty());
}

/// A label bound to an item whose file was never recorded (a bind without `--file-is-current`) has the same way out.
#[tokio::test]
async fn the_extension_refusal_of_a_bound_item_with_no_file_record_names_the_way_out() {
    let env = Env::new("r65-gif-unrecorded");
    env.file("thing.gif", b"bytes");
    env.get(READ_555, asset_read("Decal", "1"));
    let mut state = State::new();
    state.bind("assets.thing", "555");
    let error = planned(
        &env,
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": "thing.gif"}}}),
        &state,
    )
    .await
    .unwrap_err();
    let (_, message) = invalid(error);
    assert!(
        message.contains("thing.gif has the extension .gif"),
        "{message}"
    );
    assert!(
        message.ends_with(&way_out("assets.thing", "555")),
        "{message}"
    );
}

/// A create has no ID, so the extension refusal of a create has no way out.
#[tokio::test]
async fn the_extension_refusal_of_a_create_has_no_way_out() {
    let env = Env::new("r65-gif-create");
    env.file("thing.gif", b"bytes");
    let error = planned(
        &env,
        json!({"assets": {"thing": {"type": "decal", "name": "Thing", "file": "thing.gif"}}}),
        &State::new(),
    )
    .await
    .unwrap_err();
    let (_, message) = invalid(error);
    assert!(
        message.contains("thing.gif has the extension .gif"),
        "{message}"
    );
    assert!(!message.contains("--file-is-current"), "{message}");
    assert!(!message.contains("state bind"), "{message}");
}
