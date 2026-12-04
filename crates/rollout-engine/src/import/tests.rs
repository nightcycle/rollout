use std::path::PathBuf;

use rollout_resources::Definition;
use serde_json::json;

use super::*;
use crate::plan::{Action, PlanInput, plan};
use crate::testing::{client, definition, routed_client};
use rollout_client::Client;
use rollout_http::testing::{FakeClock, RoutedTransport};
use rollout_http::{Method, Transport};

const OPTIONS: ImportOptions = ImportOptions {
    download_files: true,
    overwrite_files: false,
};

fn dir(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-import-tests")
        .join(name);
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

async fn run<T: Transport>(
    client: &Client<T, FakeClock>,
    kinds: &[&str],
    state: &State,
    options: ImportOptions,
    project_dir: &Path,
) -> Result<ImportResult, EngineError> {
    let definitions: Vec<Definition> = kinds.iter().map(|k| definition(k)).collect();
    import(
        client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir,
            other_tables: &[],
            unknown_tables: &[],
            state,
            options,
        },
    )
    .await
}

fn sha(bytes: &[u8]) -> String {
    hex_sha256(bytes)
}

fn cloud_body() -> Value {
    json!({
        "path": "universes/100",
        "displayName": "My Game",
        "description": "About",
        "visibility": "PRIVATE",
        "desktopEnabled": true,
        "mobileEnabled": true,
        "tabletEnabled": false,
        "consoleEnabled": false,
        "vrEnabled": false,
        "voiceChatEnabled": false,
        "discordSocialLink": {"title": "Join us", "uri": "https://discord.gg/x"}
    })
}

/// Route the experience's cloud and public sources. Any other source of the definition is left unrouted (404).
///
/// The public URL is a prefix of the places list URL and the cloud URL a prefix of every place URL, so
/// route the places before calling this.
fn route_experience(transport: &RoutedTransport) {
    transport.route_json(Method::Get, "cloud/v2/universes/100", 200, cloud_body());
    // The cookie-only sources live under the public URL, which is a prefix of theirs. Answer 404 for
    // them before the public route can answer with its own body.
    for tail in ["configuration", "teamcreate"] {
        transport.route_json(
            Method::Get,
            &format!("develop.roblox.com/v1/universes/100/{tail}"),
            404,
            json!({"message": "no route"}),
        );
    }
    transport.route_json(
        Method::Get,
        "develop.roblox.com/v1/universes/100",
        200,
        json!({"isActive": true}),
    );
}

/// The skipped properties of `address` whose definition reads from any of `sources`.
fn skipped_from<'a>(
    result: &'a ImportResult,
    definition: &Definition,
    address: &str,
    sources: &[&str],
) -> Vec<&'a SkippedImport> {
    let bound: Vec<&str> = definition
        .properties
        .iter()
        .filter(|(_, p)| p.read.iter().any(|r| sources.contains(&r.source.as_str())))
        .map(|(name, _)| name.as_str())
        .collect();
    result
        .skipped
        .iter()
        .filter(|s| s.address == address)
        .filter(|s| s.property.as_deref().is_some_and(|p| bound.contains(&p)))
        .collect()
}

fn pass_list(ids: &[u64]) -> Value {
    let passes: Vec<Value> = ids.iter().map(|id| json!({"gamePassId": id})).collect();
    json!({"gamePasses": passes})
}

fn pass_body(name: &str, price: i64, icon: bool) -> Value {
    let mut body = json!({
        "gamePassId": 1,
        "name": name,
        "description": "",
        "isForSale": true,
        "priceInformation": {"defaultPriceInRobux": price},
        "isManagedPricingEnabled": null,
        "isTrialEnabled": null,
        "iconAssetId": null,
    });
    if icon {
        body["iconAssetId"] = json!(123);
    }
    body
}

const CDN: &str = "https://c0.rbxcdn.com/asset-one";
const THUMB: &str = "https://t0.rbxcdn.com/thumb-one";

fn script_download(transport: &rollout_http::testing::FakeTransport, bytes: &[u8]) {
    transport.push_json(200, json!({"location": CDN}));
    transport.push_response(200, vec![], bytes.to_vec());
}

fn section<'a>(result: &'a ImportResult, key: &str) -> &'a Value {
    result.sections.get(key).unwrap()
}

fn requested(transport: &rollout_http::testing::FakeTransport) -> Vec<String> {
    transport.requests().iter().map(|r| r.url.clone()).collect()
}

// ---------------------------------------------------------------- the experience

#[tokio::test]
async fn experience_values_at_nested_paths() {
    let (client, transport) = routed_client();
    route_experience(&transport);
    let result = run(
        &client,
        &["experience"],
        &State::new(),
        OPTIONS,
        &dir("experience"),
    )
    .await
    .unwrap();
    // Known values are written; `name` and `description` are read-only; absent ones are left out.
    assert_eq!(
        section(&result, "experience"),
        &json!({
            "visibility": "private",
            "active": true,
            "devices": ["desktop", "mobile"],
            "voiceChat": false,
            "socialLinks": {"discord": {"title": "Join us", "uri": "https://discord.gg/x"}}
        })
    );
    assert_eq!(
        result.bindings,
        vec![Binding {
            address: "experience".to_owned(),
            id: "100".to_owned()
        }]
    );
    // Nothing bound to a source this test routed was skipped. Sources it left unrouted are not its concern.
    let skipped = skipped_from(
        &result,
        &definition("experience"),
        "experience",
        &["cloud", "public"],
    );
    assert!(skipped.is_empty(), "{skipped:?}");
    assert!(result.files.is_empty());
    // Each routed source was read exactly once.
    let urls: Vec<String> = transport.requests().iter().map(|r| r.url.clone()).collect();
    assert_eq!(
        urls.iter()
            .filter(|u| u.contains("cloud/v2/universes/100"))
            .count(),
        1
    );
    assert_eq!(
        urls.iter()
            .filter(|u| u.ends_with("develop.roblox.com/v1/universes/100"))
            .count(),
        1,
        "{urls:?}"
    );
}

#[tokio::test]
async fn experience_unknown_value_is_skipped_and_the_rest_written() {
    let (client, transport) = routed_client();
    transport.route_json(Method::Get, "cloud/v2/universes/100", 200, cloud_body());
    transport.route_json(
        Method::Get,
        "develop.roblox.com/v1/universes/100",
        403,
        json!({"message": "no"}),
    );
    let result = run(
        &client,
        &["experience"],
        &State::new(),
        OPTIONS,
        &dir("experience-unknown"),
    )
    .await
    .unwrap();
    let written = section(&result, "experience");
    assert_eq!(written["visibility"], json!("private"));
    assert!(written.get("active").is_none());
    // Of the properties bound to the cloud and public sources, only `active` (public) was skipped.
    let definition = definition("experience");
    assert!(skipped_from(&result, &definition, "experience", &["cloud"]).is_empty());
    let from_public = skipped_from(&result, &definition, "experience", &["public"]);
    assert_eq!(from_public.len(), 1, "{from_public:?}");
    let skipped = from_public[0];
    assert_eq!(skipped.address, "experience");
    assert_eq!(skipped.property.as_deref(), Some("active"));
    assert!(skipped.reason.contains("403"), "{}", skipped.reason);
}

// ---------------------------------------------------------------- collections and labels

#[tokio::test]
async fn two_passes_with_labels_from_their_names() {
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1, 2]));
    transport.push_json(200, pass_body("VIP Pass", 100, false));
    let mut second = pass_body("Double Coins", 50, false);
    second["description"] = json!("More coins");
    transport.push_json(200, second);
    let result = run(
        &client,
        &["pass"],
        &State::new(),
        OPTIONS,
        &dir("passes-two"),
    )
    .await
    .unwrap();
    assert_eq!(
        section(&result, "passes"),
        &json!({
            // `description` equals its default (""), so it is left out; no icon: absent.
            "vipPass": {"name": "VIP Pass", "forSale": true, "price": 100},
            "doubleCoins": {
                "name": "Double Coins", "description": "More coins", "forSale": true, "price": 50
            }
        })
    );
    assert_eq!(
        result.bindings,
        vec![
            Binding {
                address: "passes.vipPass".to_owned(),
                id: "1".to_owned()
            },
            Binding {
                address: "passes.doubleCoins".to_owned(),
                id: "2".to_owned()
            },
        ]
    );
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
    assert!(result.files.is_empty());
}

#[tokio::test]
async fn same_name_gets_a_number() {
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1, 2]));
    transport.push_json(200, pass_body("VIP", 1, false));
    transport.push_json(200, pass_body("VIP", 2, false));
    let result = run(
        &client,
        &["pass"],
        &State::new(),
        OPTIONS,
        &dir("labels-same"),
    )
    .await
    .unwrap();
    let addresses: Vec<&str> = result.bindings.iter().map(|b| b.address.as_str()).collect();
    assert_eq!(addresses, ["passes.vip", "passes.vip2"]);
    assert_eq!(section(&result, "passes")["vip2"]["price"], json!(2));
}

#[tokio::test]
async fn state_binding_keeps_its_label_after_a_rename() {
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1, 2]));
    transport.push_json(200, pass_body("Renamed", 1, false));
    transport.push_json(200, pass_body("Gold", 2, false));
    let mut state = State::new();
    state.bind("passes.gold", "1");
    let result = run(&client, &["pass"], &state, OPTIONS, &dir("labels-state"))
        .await
        .unwrap();
    let addresses: Vec<(&str, &str)> = result
        .bindings
        .iter()
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    // Item 1 keeps `gold`; item 2 would be `gold` by name, so it is numbered.
    assert_eq!(addresses, [("passes.gold", "1"), ("passes.gold2", "2")]);
}

fn place_list(ids: &[u64]) -> Value {
    let places: Vec<Value> = ids.iter().map(|id| json!({"id": id})).collect();
    json!({"data": places})
}

#[tokio::test]
async fn root_place_is_start() {
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        "develop.roblox.com/v1/universes/100/places",
        200,
        place_list(&[10, 11]),
    );
    for (id, name, root) in [(10, "Lobby", true), (11, "Arena", false)] {
        transport.route_json(
            Method::Get,
            &format!("cloud/v2/universes/100/places/{id}"),
            200,
            json!({"displayName": name, "description": null, "root": root, "serverSize": 20}),
        );
        transport.route_json(
            Method::Get,
            &format!("place-version-history-api/v1/{id}/history"),
            200,
            json!({"placeVersions": [{"version": 3}]}),
        );
    }
    let options = ImportOptions {
        download_files: false,
        overwrite_files: false,
    };
    let result = run(&client, &["place"], &State::new(), options, &dir("places"))
        .await
        .unwrap();
    let addresses: Vec<&str> = result.bindings.iter().map(|b| b.address.as_str()).collect();
    assert_eq!(addresses, ["places.start", "places.arena"]);
    assert_eq!(
        section(&result, "places")["start"],
        json!({"name": "Lobby", "maxPlayers": 20})
    );
    // Downloads are off: the `file` of each place is skipped, once per place, for that reason.
    let files: Vec<&SkippedImport> = result
        .skipped
        .iter()
        .filter(|s| s.property.as_deref() == Some("file"))
        .collect();
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files.iter().all(|s| s.reason == "downloads are off"));
    // Nothing bound to the routed sources was skipped.
    for address in ["places.start", "places.arena"] {
        let skipped = skipped_from(&result, &definition("place"), address, &["main", "history"])
            .into_iter()
            .filter(|s| s.property.as_deref() != Some("file"))
            .collect::<Vec<_>>();
        assert!(skipped.is_empty(), "{skipped:?}");
    }
}

#[tokio::test]
async fn a_failing_source_skips_its_properties_and_import_continues() {
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1, 2]));
    // The key is refused, and so is the cookie it is tried with next.
    transport.push_json(403, json!({"message": "forbidden"}));
    transport.push_json(403, json!({"message": "forbidden"}));
    transport.push_json(200, pass_body("VIP", 5, false));
    let result = run(
        &client,
        &["pass"],
        &State::new(),
        OPTIONS,
        &dir("source-403"),
    )
    .await
    .unwrap();
    // The first item has no readable name, so it gets the kind's name.
    assert_eq!(
        section(&result, "passes"),
        &json!({"pass": {}, "vip": {"name": "VIP", "forSale": true, "price": 5}})
    );
    assert_eq!(result.bindings.len(), 2);
    let names: Vec<&str> = result
        .skipped
        .iter()
        .filter(|s| s.address == "passes.pass")
        .filter_map(|s| s.property.as_deref())
        .collect();
    assert_eq!(
        names,
        [
            "name",
            "description",
            "forSale",
            "price",
            "regionalPricing",
            "trial",
            "icon"
        ]
    );
    assert!(result.skipped.iter().all(|s| s.reason.contains("403")));
    assert!(result.skipped.iter().all(|s| s.address == "passes.pass"));
}

#[tokio::test]
async fn a_kind_that_cannot_be_listed_is_skipped_with_the_reason() {
    let (client, transport) = client();
    transport.push_json(403, json!({"message": "Scope not authorized."}));
    let result = run(
        &client,
        &["pass"],
        &State::new(),
        OPTIONS,
        &dir("list-fail"),
    )
    .await
    .unwrap();
    assert!(result.sections.get("passes").is_none());
    assert!(result.bindings.is_empty());
    assert_eq!(result.skipped.len(), 1, "{:?}", result.skipped);
    let skipped = &result.skipped[0];
    assert_eq!(skipped.address, "passes");
    assert_eq!(skipped.property, None);
    assert!(
        skipped.reason.contains("could not be listed") && skipped.reason.contains("403"),
        "{}",
        skipped.reason
    );
}

#[tokio::test]
async fn a_kind_that_cannot_be_listed_does_not_stop_the_others() {
    let (client, transport) = routed_client();
    // Passes are forbidden; badges are not routed at all and answer 404.
    transport.route_json(
        Method::Get,
        "game-passes/v1/universes/100/game-passes/creator",
        403,
        json!({"message": "Scope not authorized."}),
    );
    route_experience(&transport);
    let result = run(
        &client,
        &["experience", "pass", "badge"],
        &State::new(),
        OPTIONS,
        &dir("list-fail-others"),
    )
    .await
    .unwrap();
    assert!(result.sections.contains_key("experience"));
    let whole: Vec<&str> = result
        .skipped
        .iter()
        .filter(|s| s.property.is_none())
        .map(|s| s.address.as_str())
        .collect();
    assert_eq!(whole, ["passes", "badges"]);
}

// ---------------------------------------------------------------- files

fn script_one_pass(transport: &rollout_http::testing::FakeTransport) {
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, pass_body("VIP", 5, true));
}

#[tokio::test]
async fn first_source_downloads_the_file() {
    let (client, transport) = client();
    script_one_pass(&transport);
    script_download(&transport, b"PNG-ONE");
    let directory = dir("file-first");
    let result = run(&client, &["pass"], &State::new(), OPTIONS, &directory)
        .await
        .unwrap();
    let path = "assets/passes/vip/icon.png";
    assert_eq!(std::fs::read(directory.join(path)).unwrap(), b"PNG-ONE");
    assert_eq!(
        result.files,
        vec![ImportedFile {
            address: "passes.vip".to_owned(),
            property: "icon".to_owned(),
            path: path.to_owned(),
            sha256: sha(b"PNG-ONE"),
            remote_id: "123".to_owned(),
            lossy: false,
            bytes: 7,
            staged: false,
        }]
    );
    assert_eq!(section(&result, "passes")["vip"]["icon"], json!(path));
    // The CDN request carried no credentials.
    let requests = transport.requests();
    let cdn = requests.iter().find(|r| r.url == CDN).unwrap();
    assert!(cdn.headers.is_empty());
    assert!(result.skipped.is_empty());
}

#[tokio::test]
async fn second_source_is_lossy() {
    let (client, transport) = client();
    script_one_pass(&transport);
    transport.push_json(403, json!({"message": "no"}));
    transport.push_json(200, json!({"data": [{"imageUrl": THUMB}]}));
    transport.push_response(200, vec![], b"THUMB".to_vec());
    let directory = dir("file-second");
    let result = run(&client, &["pass"], &State::new(), OPTIONS, &directory)
        .await
        .unwrap();
    assert_eq!(result.files.len(), 1);
    assert!(result.files[0].lossy);
    assert_eq!(result.files[0].sha256, sha(b"THUMB"));
    assert_eq!(
        std::fs::read(directory.join("assets/passes/vip/icon.png")).unwrap(),
        b"THUMB"
    );
    assert!(requested(&transport).contains(&THUMB.to_owned()));
}

#[tokio::test]
async fn all_sources_failing_skips_the_property() {
    let (client, transport) = client();
    script_one_pass(&transport);
    transport.push_json(403, json!({"message": "no"}));
    transport.push_json(500, json!({"message": "down"}));
    let directory = dir("file-all-fail");
    let result = run(&client, &["pass"], &State::new(), OPTIONS, &directory)
        .await
        .unwrap();
    assert!(result.files.is_empty());
    assert!(!directory.join("assets").exists());
    assert!(section(&result, "passes")["vip"].get("icon").is_none());
    assert_eq!(result.skipped.len(), 1);
    let skipped = &result.skipped[0];
    assert_eq!(skipped.property.as_deref(), Some("icon"));
    assert!(
        skipped.reason.contains("asset-delivery"),
        "{}",
        skipped.reason
    );
    assert!(skipped.reason.contains("403"), "{}", skipped.reason);
    assert!(skipped.reason.contains("thumbnails"), "{}", skipped.reason);
    assert!(skipped.reason.contains("500"), "{}", skipped.reason);
}

#[tokio::test]
async fn downloads_off_skips_with_a_reason_and_makes_no_download_call() {
    let (client, transport) = client();
    script_one_pass(&transport);
    let options = ImportOptions {
        download_files: false,
        overwrite_files: false,
    };
    let directory = dir("file-off");
    let result = run(&client, &["pass"], &State::new(), options, &directory)
        .await
        .unwrap();
    assert_eq!(transport.requests().len(), 2);
    assert_eq!(result.skipped.len(), 1);
    assert_eq!(result.skipped[0].reason, "downloads are off");
    assert!(result.files.is_empty());
    assert!(section(&result, "passes")["vip"].get("icon").is_none());
}

#[tokio::test]
async fn existing_file_with_other_bytes_than_roblox_serves_is_left_alone_and_nothing_is_recorded() {
    let (client, transport) = client();
    script_one_pass(&transport);
    script_download(&transport, b"THEIRS");
    let directory = dir("file-exists");
    let target = directory.join("assets/passes/vip/icon.png");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"MINE").unwrap();
    let result = run(&client, &["pass"], &State::new(), OPTIONS, &directory)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"MINE");
    let reason = &result.skipped[0].reason;
    assert!(
        reason.starts_with("a file already exists at assets/passes/vip/icon.png"),
        "{reason}"
    );
    assert!(reason.contains("differ"), "{reason}");
    assert!(result.files.is_empty());
}

#[tokio::test]
async fn existing_file_with_the_bytes_roblox_serves_is_recorded_as_one_import_wrote() {
    let (client, transport) = client();
    script_one_pass(&transport);
    script_download(&transport, b"SAME");
    let directory = dir("file-exists-same");
    let target = directory.join("assets/passes/vip/icon.png");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"SAME").unwrap();
    let result = run(&client, &["pass"], &State::new(), OPTIONS, &directory)
        .await
        .unwrap();
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
    assert_eq!(result.files.len(), 1);
    let file = &result.files[0];
    assert_eq!(file.path, "assets/passes/vip/icon.png");
    assert_eq!(file.sha256, hex_sha256(b"SAME"));
    assert!(!file.staged);
    assert_eq!(
        section(&result, "passes")["vip"]["icon"],
        json!("assets/passes/vip/icon.png")
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"SAME");
}

#[tokio::test]
async fn existing_file_state_already_records_is_left_alone_without_a_download() {
    let (client, transport) = client();
    script_one_pass(&transport);
    let directory = dir("file-exists-recorded");
    let target = directory.join("assets/passes/vip/icon.png");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"MINE").unwrap();
    let mut state = State::new();
    state.bind("passes.vip", "1");
    state.bind_file("passes.vip", "icon", FileBinding::new("old", "1", false));
    let result = run(&client, &["pass"], &state, OPTIONS, &directory)
        .await
        .unwrap();
    assert_eq!(transport.requests().len(), 2);
    assert_eq!(
        result.skipped[0].reason,
        "a file already exists at assets/passes/vip/icon.png"
    );
    assert!(result.files.is_empty());
}

#[tokio::test]
async fn existing_file_is_replaced_with_overwrite() {
    let (client, transport) = client();
    script_one_pass(&transport);
    script_download(&transport, b"NEW");
    let directory = dir("file-overwrite");
    let target = directory.join("assets/passes/vip/icon.png");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"MINE").unwrap();
    let options = ImportOptions {
        download_files: true,
        overwrite_files: true,
    };
    let result = run(&client, &["pass"], &State::new(), options, &directory)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"NEW");
    assert_eq!(result.files.len(), 1);
    assert!(result.skipped.is_empty());
}

#[tokio::test]
async fn absent_identity_is_left_out_silently() {
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, pass_body("VIP", 5, false));
    let result = run(
        &client,
        &["pass"],
        &State::new(),
        OPTIONS,
        &dir("file-absent"),
    )
    .await
    .unwrap();
    assert!(result.skipped.is_empty());
    assert!(result.files.is_empty());
    assert_eq!(transport.requests().len(), 2);
}

#[tokio::test]
async fn empty_download_counts_as_a_failure() {
    let (client, transport) = client();
    script_one_pass(&transport);
    // First source: an empty file. Second source: a real one.
    transport.push_json(200, json!({"location": CDN}));
    transport.push_response(200, vec![], Vec::new());
    transport.push_json(200, json!({"data": [{"imageUrl": THUMB}]}));
    transport.push_response(200, vec![], b"THUMB".to_vec());
    let result = run(
        &client,
        &["pass"],
        &State::new(),
        OPTIONS,
        &dir("file-empty"),
    )
    .await
    .unwrap();
    assert_eq!(result.files.len(), 1);
    assert!(result.files[0].lossy);

    // Both empty: skipped, and the reason says so.
    let (client, transport) = self::client();
    script_one_pass(&transport);
    transport.push_json(200, json!({"location": CDN}));
    transport.push_response(200, vec![], Vec::new());
    transport.push_json(200, json!({"data": [{"imageUrl": THUMB}]}));
    transport.push_response(200, vec![], Vec::new());
    let result = run(
        &client,
        &["pass"],
        &State::new(),
        OPTIONS,
        &dir("file-empty-both"),
    )
    .await
    .unwrap();
    assert!(result.files.is_empty());
    assert!(result.skipped[0].reason.contains("empty"));
}

// ---------------------------------------------------------------- state

fn sample_result() -> ImportResult {
    ImportResult {
        sections: Map::new(),
        bindings: vec![
            Binding {
                address: "experience".to_owned(),
                id: "100".to_owned(),
            },
            Binding {
                address: "passes.vip".to_owned(),
                id: "7".to_owned(),
            },
        ],
        files: vec![ImportedFile {
            address: "passes.vip".to_owned(),
            property: "icon".to_owned(),
            path: "assets/passes/vip/icon.png".to_owned(),
            sha256: "abc".to_owned(),
            remote_id: "123".to_owned(),
            lossy: true,
            bytes: 3,
            staged: false,
        }],
        skipped: Vec::new(),
        notes: Vec::new(),
        observed: Vec::new(),
        unbound: Vec::new(),
        warnings: Warnings::new(),
    }
}

#[test]
fn apply_to_state_binds_ids_and_files() {
    let mut state = State::new();
    apply_to_state(&mut state, &sample_result());
    assert_eq!(state.resource("experience").unwrap().id, "100");
    let vip = state.resource("passes.vip").unwrap();
    assert_eq!(vip.id, "7");
    assert_eq!(
        vip.files.get("icon"),
        Some(&FileBinding::new("abc", "123", true))
    );
    assert_eq!(state.serial, 0);
}

#[test]
fn apply_to_state_replaces_a_binding_to_a_different_id() {
    let mut state = State::new();
    state.bind("passes.vip", "999");
    state.bind_file("passes.vip", "icon", FileBinding::new("old", "1", false));
    apply_to_state(&mut state, &sample_result());
    let vip = state.resource("passes.vip").unwrap();
    assert_eq!(vip.id, "7");
    assert_eq!(vip.files.get("icon").unwrap().sha256, "abc");
}

// ---------------------------------------------------------------- merge

fn map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

#[test]
fn merge_into_an_empty_map() {
    let mut target = Map::new();
    let imported = map(json!({"passes": {"vip": {"price": 5, "tags": ["a"]}}, "experience": {}}));
    let added = merge_into_sections(&mut target, &imported);
    assert_eq!(target, imported);
    assert_eq!(added, ["passes.vip.price", "passes.vip.tags", "experience"]);
}

#[test]
fn merge_keeps_existing_values() {
    let mut target = map(json!({"passes": {"vip": {"price": 10}}}));
    let imported = map(json!({"passes": {"vip": {"price": 5}}}));
    let added = merge_into_sections(&mut target, &imported);
    assert!(added.is_empty());
    assert_eq!(target["passes"]["vip"]["price"], json!(10));
}

#[test]
fn merge_adds_a_label_beside_existing_ones() {
    let mut target = map(json!({"passes": {"vip": {"price": 10}}}));
    let imported = map(json!({"passes": {"vip": {"price": 5}, "gold": {"price": 1}, "empty": {}}}));
    let added = merge_into_sections(&mut target, &imported);
    assert_eq!(added, ["passes.gold.price", "passes.empty"]);
    assert_eq!(
        target["passes"],
        json!({"vip": {"price": 10}, "gold": {"price": 1}, "empty": {}})
    );
}

#[test]
fn merge_adds_a_property_to_an_existing_resource() {
    let mut target = map(json!({"passes": {"vip": {"price": 10}}, "experience": {}}));
    let imported = map(json!({
        "passes": {"vip": {"price": 5, "forSale": true}},
        "experience": {"socialLinks": {"discord": {"title": "x"}}}
    }));
    let added = merge_into_sections(&mut target, &imported);
    assert_eq!(
        added,
        ["passes.vip.forSale", "experience.socialLinks.discord.title"]
    );
    assert_eq!(
        target["passes"]["vip"],
        json!({"price": 10, "forSale": true})
    );
}

#[test]
fn merge_never_adds_into_a_non_map() {
    let mut target = map(json!({"passes": null, "experience": {"socialLinks": "none"}}));
    let imported = map(json!({
        "passes": {"vip": {"price": 5}},
        "experience": {"socialLinks": {"discord": {"title": "x"}}}
    }));
    let added = merge_into_sections(&mut target, &imported);
    assert!(added.is_empty());
    assert_eq!(target["passes"], Value::Null);
    assert_eq!(target["experience"]["socialLinks"], json!("none"));
}

// ---------------------------------------------------------------- import, then plan

/// Route the sources the round trip depends on. Sources of the definitions that are not routed here
/// (the cookie-only ones) answer 404, so import writes nothing from them.
fn route_everything(transport: &RoutedTransport) {
    // Places first: the experience routes below are prefixes of the place URLs.
    transport.route_json(
        Method::Get,
        "develop.roblox.com/v1/universes/100/places",
        200,
        place_list(&[10]),
    );
    transport.route_json(
        Method::Get,
        "cloud/v2/universes/100/places/10",
        200,
        json!({"displayName": "Lobby", "description": "Welcome", "root": true, "serverSize": 24}),
    );
    transport.route_json(
        Method::Get,
        "place-version-history-api/v1/10/history",
        200,
        json!({"placeVersions": [{"version": 5}]}),
    );
    transport.route_json(
        Method::Get,
        "asset-delivery-api/v1/assetId/10",
        200,
        json!({"location": "https://c0.rbxcdn.com/place"}),
    );
    transport.route_bytes(
        Method::Get,
        "https://c0.rbxcdn.com/place",
        200,
        vec![],
        b"PLACE-BYTES".to_vec(),
    );
    // Passes.
    transport.route_json(
        Method::Get,
        "game-passes/v1/universes/100/game-passes/creator",
        200,
        pass_list(&[1]),
    );
    transport.route_json(
        Method::Get,
        "game-passes/1/creator",
        200,
        pass_body("VIP", 5, true),
    );
    transport.route_json(
        Method::Get,
        "asset-delivery-api/v1/assetId/123",
        200,
        json!({"location": CDN}),
    );
    transport.route_bytes(Method::Get, CDN, 200, vec![], b"ICON-BYTES".to_vec());
    // The experience.
    route_experience(transport);
}

#[tokio::test]
async fn import_then_plan_reports_no_changes() {
    let directory = dir("roundtrip");
    let kinds = ["experience", "pass", "place"];

    let (client, transport) = routed_client();
    route_everything(&transport);
    let result = run(&client, &kinds, &State::new(), OPTIONS, &directory)
        .await
        .unwrap();
    // Everything bound to a routed source was read. What import skipped came only from unrouted sources.
    let routed = [
        ("experience", "experience", vec!["cloud", "public"]),
        ("pass", "passes.vip", vec!["main"]),
        ("place", "places.start", vec!["main", "history"]),
    ];
    for (kind, address, sources) in &routed {
        let skipped = skipped_from(&result, &definition(kind), address, sources);
        assert!(skipped.is_empty(), "{skipped:?}");
    }
    assert!(
        result.skipped.iter().all(|s| s.reason.contains("404")),
        "{:?}",
        result.skipped
    );
    assert_eq!(result.files.len(), 2);
    let keys: Vec<&String> = result.sections.keys().collect();
    assert_eq!(keys, ["experience", "passes", "places"]);
    assert_eq!(
        section(&result, "passes")["vip"]["icon"],
        json!("assets/passes/vip/icon.png")
    );
    assert_eq!(
        section(&result, "places")["start"]["file"],
        json!("assets/places/start/file.rbxl")
    );
    assert_eq!(
        std::fs::read(directory.join("assets/places/start/file.rbxl")).unwrap(),
        b"PLACE-BYTES"
    );

    // A fresh state, built only from the import result.
    let mut state = State::new();
    apply_to_state(&mut state, &result);
    let sections = result.sections.clone();

    let (client, transport) = routed_client();
    route_everything(&transport);
    let definitions: Vec<Definition> = kinds.iter().map(|k| definition(k)).collect();
    let planned = plan(
        &client,
        &PlanInput {
            definitions: &definitions,
            sections: &sections,
            state: &state,
            universe: "100",
            project_dir: &directory,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    let addresses: Vec<&str> = planned
        .resources
        .iter()
        .map(|r| r.address.as_str())
        .collect();
    assert_eq!(addresses, ["experience", "passes.vip", "places.start"]);
    for resource in &planned.resources {
        assert_eq!(resource.action, Action::None, "{resource:?}");
        assert!(resource.changes.is_empty(), "{resource:?}");
        // Whatever the plan could not read, import could not read either: it never wrote it.
        for skipped in &resource.skipped {
            assert!(
                result.skipped.iter().any(|s| s.address == resource.address
                    && s.property.as_deref() == Some(skipped.name.as_str())),
                "plan skipped a property import wrote: {resource:?}"
            );
        }
    }
    assert!(!planned.has_changes());
}

// ------------------------------------------- an additional import: the overrides

fn project_text(text: &str) -> Project {
    Project::from_yaml_str(text).unwrap()
}

fn result_of(sections: Value) -> ImportResult {
    ImportResult {
        sections: sections.as_object().unwrap().clone(),
        bindings: Vec::new(),
        files: Vec::new(),
        skipped: Vec::new(),
        notes: Vec::new(),
        observed: Vec::new(),
        unbound: Vec::new(),
        warnings: Warnings::new(),
    }
}

/// What `import_overrides` writes for `staging`, and the project as `plan` would see it for
/// staging once those overrides are in.
fn overrides_for(
    project: &Project,
    kinds: &[&str],
    sections: Value,
) -> (OverridesUpdate, Map<String, Value>) {
    overrides_for_result(project, kinds, &result_of(sections))
}

fn overrides_for_result(
    project: &Project,
    kinds: &[&str],
    result: &ImportResult,
) -> (OverridesUpdate, Map<String, Value>) {
    let definitions: Vec<Definition> = kinds.iter().map(|k| definition(k)).collect();
    let environment = project.environment("staging").unwrap();
    let update = import_overrides(&definitions, project, environment, result);
    let mut after = project.clone();
    for environment in &mut after.environments {
        if environment.name == "staging" {
            environment.overrides = Some(update.overrides.clone());
        }
    }
    let resolved = after.resolved_sections(after.environment("staging").unwrap());
    (update, resolved)
}

const TWO: &str = "\
environments:
  production: { universe: 100 }
  staging: { universe: 200 }
";

#[test]
fn a_first_import_is_not_additional() {
    let only = project_text(&format!(
        "environments:\n  production: {{ universe: 100 }}\n{}",
        "experience:\n  visibility: public\n"
    ));
    assert!(!is_additional_import(&only, "production"));
    // Another environment, but nothing described yet.
    assert!(!is_additional_import(&project_text(TWO), "staging"));
    let described = project_text(&format!("{TWO}experience:\n  visibility: public\n"));
    assert!(is_additional_import(&described, "staging"));
    assert!(is_additional_import(&described, "production"));
    // Empty sections are not content.
    let empty = project_text(&format!("{TWO}passes: {{}}\n"));
    assert!(!is_additional_import(&empty, "staging"));
}

#[test]
fn a_singleton_difference_goes_into_overrides_and_an_equal_value_does_not() {
    let project = project_text(&format!(
        "{TWO}experience:\n  visibility: private\n  active: true\n"
    ));
    let (update, resolved) = overrides_for(
        &project,
        &["experience"],
        json!({"experience": {"visibility": "public", "active": true}}),
    );
    assert_eq!(update.written, vec!["experience.visibility"]);
    assert_eq!(
        Value::Object(update.overrides),
        json!({"experience": {"visibility": "public"}})
    );
    assert_eq!(resolved["experience"]["visibility"], json!("public"));
    // The project itself is not touched: the function only reads it.
    assert_eq!(
        project.sections["experience"]["visibility"],
        json!("private")
    );
}

#[test]
fn a_labelled_kind_writes_the_difference_the_extra_resource_whole_and_leaves_the_rest() {
    let project = project_text(&format!(
        "{TWO}passes:\n  vip:\n    name: VIP\n    price: 499\n  gold:\n    name: Gold\n    price: 999\n"
    ));
    let (update, resolved) = overrides_for(
        &project,
        &["pass"],
        json!({"passes": {
            "vip": {"name": "VIP", "price": 599},
            "beta": {"name": "Beta", "price": 299}
        }}),
    );
    assert_eq!(
        Value::Object(update.overrides),
        json!({"passes": {
            "vip": {"price": 599},
            "beta": {"name": "Beta", "price": 299}
        }})
    );
    assert_eq!(
        update.written,
        vec!["passes.vip.price", "passes.beta.name", "passes.beta.price"]
    );
    // `gold` is the project's: staging keeps it, and the next plan offers to create it.
    assert_eq!(resolved["passes"]["gold"]["price"], json!(999));
    assert_eq!(resolved["passes"]["vip"]["price"], json!(599));
    assert_eq!(resolved["passes"]["beta"]["name"], json!("Beta"));
}

#[test]
fn the_labels_an_additional_import_writes_whole_are_named() {
    let project = project_text(&format!(
        "{TWO}passes:\n  vip:\n    name: VIP\n    price: 499\n"
    ));
    let (update, _) = overrides_for(
        &project,
        &["pass"],
        json!({"passes": {
            "vip": {"name": "VIP", "price": 599},
            "beta": {"name": "Beta", "price": 299},
            "gamma": {"name": "Gamma"}
        }}),
    );
    // `vip` is the project's, with a difference, which is no new label; the other two are.
    assert_eq!(update.new_labels, ["passes.beta", "passes.gamma"]);
    // A project that already has a label in this environment's overrides does not add it again.
    let again = project_text(
        "environments:\n  production: { universe: 100 }\n  staging:\n    universe: 200\n    overrides:\n      passes:\n        beta:\n          name: Beta\npasses:\n  vip:\n    name: VIP\n    price: 499\n",
    );
    let (update, _) = overrides_for(
        &again,
        &["pass"],
        json!({"passes": {"beta": {"name": "Beta"}, "gamma": {"name": "Gamma"}}}),
    );
    assert_eq!(update.new_labels, ["passes.gamma"]);
}

#[test]
fn values_equal_by_the_propertys_own_comparison_are_not_written() {
    let project = project_text(&format!(
        "{TWO}passes:\n  vip:\n    name: VIP\n    price: 499.0\nanalyticsAlerts:\n  slow:\n    filter: {{ a: 1, b: {{ x: 1, y: 2 }} }}\n"
    ));
    let (update, _) = overrides_for(
        &project,
        &["pass", "analyticsAlert"],
        json!({
            "passes": {"vip": {"name": "VIP", "price": 499}},
            "analyticsAlerts": {"slow": {"filter": {"b": {"y": 2.0, "x": 1}, "a": 1}}}
        }),
    );
    assert!(update.written.is_empty(), "{:?}", update.written);
    assert!(update.overrides.is_empty());
}

#[test]
fn a_json_property_is_one_value_and_a_removed_key_is_removed() {
    let project = project_text(&format!(
        "{TWO}analyticsAlerts:\n  slow:\n    filter: {{ a: 1, b: 2, c: {{ d: 4, e: 5 }} }}\n"
    ));
    let live = json!({"a": 1, "c": {"d": 4}, "f": 6});
    let (update, resolved) = overrides_for(
        &project,
        &["analyticsAlert"],
        json!({"analyticsAlerts": {"slow": {"filter": live}}}),
    );
    assert_eq!(update.written, vec!["analyticsAlerts.slow.filter"]);
    // Overrides merge map into map, so what Roblox lacks is written as a removal.
    assert_eq!(
        update.overrides["analyticsAlerts"]["slow"]["filter"],
        json!({"b": null, "c": {"e": null}, "f": 6})
    );
    assert_eq!(resolved["analyticsAlerts"]["slow"]["filter"], live);
    // A json value the project does not set is written whole.
    let bare = project_text(&format!("{TWO}analyticsAlerts:\n  slow:\n    name: x\n"));
    let (update, _) = overrides_for(
        &bare,
        &["analyticsAlert"],
        json!({"analyticsAlerts": {"slow": {"name": "x", "filter": {"a": {"b": 1}}}}}),
    );
    assert_eq!(
        update.overrides["analyticsAlerts"]["slow"]["filter"],
        json!({"a": {"b": 1}})
    );
}

#[test]
fn an_override_that_no_longer_matches_is_replaced_and_one_that_still_does_is_kept() {
    let text = String::from(
        "environments:\n  production: { universe: 100 }\n  staging:\n    universe: 200\n    overrides:\n      passes:\n        vip:\n          price: 599\n          name: Staging VIP\npasses:\n  vip:\n    name: VIP\n    price: 499\n",
    );
    let project = project_text(&text);
    let (update, resolved) = overrides_for(
        &project,
        &["pass"],
        json!({"passes": {"vip": {"name": "Staging VIP", "price": 649}}}),
    );
    assert_eq!(update.written, vec!["passes.vip.price"]);
    assert_eq!(
        update.overrides["passes"]["vip"],
        json!({"price": 649, "name": "Staging VIP"})
    );
    assert_eq!(resolved["passes"]["vip"]["price"], json!(649));

    // Importing what the overrides already say adds nothing.
    let (update, _) = overrides_for(
        &project,
        &["pass"],
        json!({"passes": {"vip": {"name": "Staging VIP", "price": 599}}}),
    );
    assert!(update.written.is_empty());
    assert_eq!(
        Value::Object(update.overrides),
        Value::Object(
            project
                .environment("staging")
                .unwrap()
                .overrides
                .clone()
                .unwrap()
        )
    );
}

#[test]
fn a_property_roblox_leaves_unset_removes_what_the_project_sets() {
    let project = project_text(&format!(
        "{TWO}passes:\n  vip:\n    name: VIP\n    price: 499\n"
    ));
    // Live has no price: the project's shared price is masked for staging with a null.
    let (update, resolved) = overrides_for(
        &project,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP"}}}),
    );
    assert_eq!(update.written, vec!["passes.vip.price"]);
    assert_eq!(update.overrides["passes"]["vip"], json!({"price": null}));
    assert!(resolved["passes"]["vip"].get("price").is_none());
    // A price that only an override set is simply dropped.
    let text = "environments:\n  production: { universe: 100 }\n  staging:\n    universe: 200\n    overrides:\n      passes:\n        vip:\n          price: 599\npasses:\n  vip:\n    name: VIP\n";
    let project = project_text(text);
    let (update, _) = overrides_for(
        &project,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP"}}}),
    );
    assert_eq!(update.written, vec!["passes.vip.price"]);
    assert!(update.overrides.is_empty());
}

#[test]
fn what_import_could_not_read_or_list_is_left_alone() {
    let project = project_text(&format!(
        "{TWO}passes:\n  vip:\n    name: VIP\n    price: 499\n  gold:\n    name: Gold\nexperience:\n  visibility: private\n"
    ));
    let mut result = result_of(json!({"passes": {"vip": {"name": "VIP"}}}));
    // The price could not be read; the experience was not listed at all.
    result.skipped.push(SkippedImport {
        address: "passes.vip".to_owned(),
        property: Some("price".to_owned()),
        reason: "HTTP 403".to_owned(),
    });
    let (update, _) = overrides_for_result(&project, &["pass", "experience"], &result);
    assert!(update.written.is_empty(), "{:?}", update.written);
    assert!(update.overrides.is_empty());
}

#[test]
fn a_file_property_is_the_same_when_it_names_the_same_path() {
    let project = project_text(&format!(
        "{TWO}passes:\n  vip:\n    name: VIP\n    icon: assets/passes/vip/icon.png\n"
    ));
    let (update, _) = overrides_for(
        &project,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP", "icon": "assets/passes/vip/icon.png"}}}),
    );
    assert!(update.written.is_empty());
    let (update, resolved) = overrides_for(
        &project,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP", "icon": "assets/staging/passes/vip/icon.png"}}}),
    );
    assert_eq!(update.written, vec!["passes.vip.icon"]);
    assert_eq!(
        resolved["passes"]["vip"]["icon"],
        json!("assets/staging/passes/vip/icon.png")
    );
}

#[tokio::test]
async fn an_additional_import_downloads_under_the_environment_and_keeps_no_second_copy() {
    let project_dir = dir("additional-files");
    std::fs::create_dir_all(project_dir.join("assets/passes/vip")).unwrap();
    std::fs::write(project_dir.join("assets/passes/vip/icon.png"), b"PNG BYTES").unwrap();
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        "game-passes/v1/universes/100/game-passes/creator",
        200,
        json!({"gamePasses": [{"gamePassId": 555}, {"gamePassId": 556}]}),
    );
    for (id, icon) in [(555, 7), (556, 8)] {
        transport.route_json(
            Method::Get,
            &format!("game-passes/{id}/creator"),
            200,
            json!({
                "gamePassId": id, "name": format!("Pass {id}"), "description": "",
                "isForSale": true, "priceInformation": {"defaultPriceInRobux": 1},
                "isManagedPricingEnabled": null, "isTrialEnabled": null, "iconAssetId": icon
            }),
        );
    }
    transport.route_json(
        Method::Get,
        "asset-delivery-api/v1/assetId/7",
        200,
        json!({"location": "https://cdn.test/seven"}),
    );
    transport.route_json(
        Method::Get,
        "asset-delivery-api/v1/assetId/8",
        200,
        json!({"location": "https://cdn.test/eight"}),
    );
    transport.route_bytes(
        Method::Get,
        "cdn.test/seven",
        200,
        Vec::new(),
        b"PNG BYTES".to_vec(),
    );
    transport.route_bytes(
        Method::Get,
        "cdn.test/eight",
        200,
        Vec::new(),
        b"OTHER".to_vec(),
    );
    let definitions = vec![definition("pass")];
    let sections: Map<String, Value> = json!({"passes": {
        "pass555": {"icon": "assets/passes/vip/icon.png"}
    }})
    .as_object()
    .unwrap()
    .clone();
    let state = State::new();
    let result = import_additional(
        &client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &project_dir,
            other_tables: &[],
            unknown_tables: &[],
            state: &state,
            options: OPTIONS,
        },
        &AdditionalImport {
            environment: "staging",
            sections: &sections,
        },
    )
    .await
    .unwrap();
    let paths: Vec<(&str, &str)> = result
        .files
        .iter()
        .map(|f| (f.address.as_str(), f.path.as_str()))
        .collect();
    // The same bytes as the file the project names: that path, no copy. The other: the new folder.
    assert_eq!(
        paths,
        vec![
            ("passes.pass555", "assets/passes/vip/icon.png"),
            ("passes.pass556", "assets/staging/passes/pass556/icon.png")
        ]
    );
    assert!(!project_dir.join("assets/staging/passes/pass555").exists());
    assert_eq!(
        std::fs::read(project_dir.join("assets/staging/passes/pass556/icon.png")).unwrap(),
        b"OTHER"
    );
}

// Round 11, fix 2: what import says of a started replacement it found the old item of.

#[tokio::test]
async fn a_started_replacement_import_finds_the_old_item_of_stays_pending_and_the_note_says_how_to_settle_it()
 {
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, pass_body("Gold", 1, false));
    let mut state = State::new();
    state.bind("passes.gold", "1");
    state.add_pending("passes.gold", "2026-12-01T10:00:00Z");
    let result = run(&client, &["pass"], &state, OPTIONS, &dir("pending-note"))
        .await
        .unwrap();
    let warning = result
        .warnings
        .iter()
        .find(|w| w.context == "passes.gold")
        .unwrap_or_else(|| panic!("no warning: {:?}", result.warnings));
    let said = &warning.found;
    // Adopting the new item replaces the binding, which `bind` does only with `--force`, and then
    // the old item (1) stays on Roblox; binding the old item again clears the entry and keeps it.
    assert!(
        said.contains("rollout state bind passes.gold <id> --force"),
        "{said}"
    );
    assert!(said.contains("1 then stays on Roblox, unmanaged"), "{said}");
    assert!(said.contains("rollout state bind passes.gold 1"), "{said}");
    assert!(said.contains("rollout state unbind passes.gold"), "{said}");
}

// Round 13, fix 2: import does not settle a create an earlier run started (the eleventh review's
// finding 9). Binding an address ends its pending entry, so an import that bound `passes.vip` while
// a create of it was unsettled lifted the hold, and the next plan created the renamed label.

/// What import says of a section whose new items it did not bind because one create is unsettled
/// (round 15, the twelfth review's finding 3: it used to look at the one address an item would have
/// taken, and an item that would take another label was bound beside the entry). `items` are the ones
/// it left out, as it names them.
fn left_alone(entry: &str, items: &str) -> String {
    format!(
        "no new item imported while {entry}, a create an earlier run started, is unsettled: the item it made may be among the items left out: {items}. Settle it as rollout plan says, then import again."
    )
}

#[tokio::test]
async fn import_does_not_bind_an_address_with_a_started_create_and_adds_no_label_for_it() {
    // Roblox has pass 1, "Gold". An earlier run started creating `passes.gold` and never recorded
    // it, and nothing binds the address. Import would have labelled the pass `gold`, bound the
    // address and cleared the entry.
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, pass_body("Gold", 499, false));
    let mut state = State::new();
    state.add_pending("passes.gold", "2026-12-01T10:00:00Z");
    let result = run(&client, &["pass"], &state, OPTIONS, &dir("pending-unbound"))
        .await
        .unwrap();
    // No binding, and no label for it in the sections.
    assert!(result.bindings.is_empty(), "{:?}", result.bindings);
    assert!(
        result.sections.get("passes").is_none(),
        "{:?}",
        result.sections
    );
    // It says so, once for the section, with the ID and the name of the item it left out.
    assert_eq!(
        result.skipped,
        [SkippedImport {
            address: "passes".to_owned(),
            property: None,
            reason: left_alone("passes.gold", "1 (\"Gold\")"),
        }]
    );
    // What was recorded is what was there: applying the result to state leaves the entry.
    let mut after = state.clone();
    apply_to_state(&mut after, &result);
    assert!(after.is_pending("passes.gold"));
    assert!(after.resource("passes.gold").is_none());
}

#[tokio::test]
async fn an_item_left_alone_for_a_started_create_downloads_no_file() {
    // Nothing of it is imported, so its icon is not downloaded: a file in the project for a label
    // that is not there would be one for nobody.
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, pass_body("Gold", 499, true));
    let mut state = State::new();
    state.add_pending("passes.gold", "2026-12-01T10:00:00Z");
    let result = run(
        &client,
        &["pass"],
        &state,
        OPTIONS,
        &dir("pending-no-files"),
    )
    .await
    .unwrap();
    assert!(result.files.is_empty(), "{:?}", result.files);
    assert_eq!(
        requested(&transport).len(),
        2,
        "{:?}",
        requested(&transport)
    );
}

#[tokio::test]
async fn import_without_a_started_create_binds_as_before() {
    // The same pass, with nothing pending: the label, the binding and the values.
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, pass_body("Gold", 499, false));
    let result = run(
        &client,
        &["pass"],
        &State::new(),
        OPTIONS,
        &dir("pending-none"),
    )
    .await
    .unwrap();
    assert_eq!(
        result.bindings,
        [Binding {
            address: "passes.gold".to_owned(),
            id: "1".to_owned()
        }]
    );
    assert!(section(&result, "passes").get("gold").is_some());
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
}

#[tokio::test]
async fn another_label_in_the_section_is_imported_beside_an_address_left_alone() {
    // Pass 2 is bound as `silver` and not pending: it is imported. Pass 1, "Gold", would take the
    // address that has a started create: it is left alone.
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1, 2]));
    transport.push_json(200, pass_body("Gold", 499, false));
    let mut second = pass_body("Silver", 99, false);
    second["gamePassId"] = json!(2);
    transport.push_json(200, second);
    let mut state = State::new();
    state.bind("passes.silver", "2");
    state.add_pending("passes.gold", "2026-12-01T10:00:00Z");
    let result = run(&client, &["pass"], &state, OPTIONS, &dir("pending-beside"))
        .await
        .unwrap();
    assert_eq!(
        result.bindings,
        [Binding {
            address: "passes.silver".to_owned(),
            id: "2".to_owned()
        }]
    );
    assert!(section(&result, "passes").get("silver").is_some());
    assert!(section(&result, "passes").get("gold").is_none());
    assert_eq!(result.skipped.len(), 1, "{:?}", result.skipped);
    assert_eq!(result.skipped[0].address, "passes");
    assert_eq!(
        result.skipped[0].reason,
        left_alone("passes.gold", "1 (\"Gold\")")
    );
}

// Round 15, fix 2 (the twelfth review's finding 3): while a section has a create an earlier run
// started and nobody has settled, and its address is not bound, import binds no new item in the
// section, whatever label the item would have had. Round 13 looked only at the address the item would
// have taken: an item that would take another label was bound beside the entry, and the person who
// then followed the plan's advice had two labels for one item.

/// Pass `id`, named `name`.
fn a_pass(id: u64, name: &str) -> Value {
    let mut body = pass_body(name, 499, false);
    body["gamePassId"] = json!(id);
    body
}

#[tokio::test]
async fn an_item_that_would_take_another_label_is_left_alone_while_a_create_of_the_section_waits() {
    // The project's label for the pass is `vipPass`; a create of it was started and never recorded.
    // Roblox has pass 1, "VIP". Import would label it `vip`, which is not the address the entry is
    // under, bind it, add `vip` beside `vipPass`, and say nothing of the entry.
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, a_pass(1, "VIP"));
    let mut state = State::new();
    state.add_pending("passes.vipPass", "2026-12-01T10:00:00Z");
    let result = run(
        &client,
        &["pass"],
        &state,
        OPTIONS,
        &dir("held-other-label"),
    )
    .await
    .unwrap();
    assert!(result.bindings.is_empty(), "{:?}", result.bindings);
    assert!(
        result.sections.get("passes").is_none(),
        "{:?}",
        result.sections
    );
    assert_eq!(
        result.skipped,
        [SkippedImport {
            address: "passes".to_owned(),
            property: None,
            reason: left_alone("passes.vipPass", "1 (\"VIP\")"),
        }]
    );
    // What is recorded is what was there: the entry is still pending, and nothing is bound.
    let mut after = state.clone();
    apply_to_state(&mut after, &result);
    assert!(after.is_pending("passes.vipPass"));
    assert!(after.resource("passes.vip").is_none());
    assert!(after.resources.is_empty(), "{:?}", after.resources);
}

#[tokio::test]
async fn the_note_is_one_entry_for_the_section_however_many_items_it_leaves_out() {
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1, 2]));
    transport.push_json(200, a_pass(1, "Gold"));
    transport.push_json(200, a_pass(2, "Silver"));
    let mut state = State::new();
    state.add_pending("passes.vipPass", "2026-12-01T10:00:00Z");
    let result = run(&client, &["pass"], &state, OPTIONS, &dir("held-two-items"))
        .await
        .unwrap();
    assert!(result.bindings.is_empty());
    assert_eq!(result.skipped.len(), 1, "{:?}", result.skipped);
    assert_eq!(result.skipped[0].address, "passes");
    assert_eq!(
        result.skipped[0].reason,
        left_alone("passes.vipPass", "1 (\"Gold\"), 2 (\"Silver\")")
    );
}

#[tokio::test]
async fn several_entries_that_wait_are_named_together_in_the_one_note() {
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, a_pass(1, "Gold"));
    let mut state = State::new();
    for address in ["passes.b", "passes.c", "passes.a"] {
        state.add_pending(address, "2026-12-01T10:00:00Z");
    }
    let result = run(
        &client,
        &["pass"],
        &state,
        OPTIONS,
        &dir("held-three-entries"),
    )
    .await
    .unwrap();
    assert_eq!(result.skipped.len(), 1, "{:?}", result.skipped);
    assert_eq!(
        result.skipped[0].reason,
        "no new item imported while passes.a, passes.b and passes.c, creates an earlier run started, are unsettled: the items they made may be among the items left out: 1 (\"Gold\"). Settle them as rollout plan says, then import again."
    );
    let mut two = State::new();
    two.add_pending("passes.a", "2026-12-01T10:00:00Z");
    two.add_pending("passes.b", "2026-12-01T10:00:00Z");
    let (second_client, second_transport) = self::client();
    second_transport.push_json(200, pass_list(&[1]));
    second_transport.push_json(200, a_pass(1, "Gold"));
    let result = run(
        &second_client,
        &["pass"],
        &two,
        OPTIONS,
        &dir("held-two-entries"),
    )
    .await
    .unwrap();
    assert!(
        result.skipped[0]
            .reason
            .starts_with("no new item imported while passes.a and passes.b, creates an earlier"),
        "{}",
        result.skipped[0].reason
    );
}

#[tokio::test]
async fn more_than_five_items_left_out_are_counted_after_the_fifth() {
    let (client, transport) = client();
    let ids: Vec<u64> = (1..=7).collect();
    transport.push_json(200, pass_list(&ids));
    for id in &ids {
        transport.push_json(200, a_pass(*id, &format!("P{id}")));
    }
    let mut state = State::new();
    state.add_pending("passes.vipPass", "2026-12-01T10:00:00Z");
    let result = run(
        &client,
        &["pass"],
        &state,
        OPTIONS,
        &dir("held-seven-items"),
    )
    .await
    .unwrap();
    assert!(result.bindings.is_empty());
    assert_eq!(
        result.skipped[0].reason,
        left_alone(
            "passes.vipPass",
            "1 (\"P1\"), 2 (\"P2\"), 3 (\"P3\"), 4 (\"P4\"), 5 (\"P5\") and 2 more"
        )
    );
}

#[tokio::test]
async fn an_entry_of_another_section_holds_nothing_here() {
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, a_pass(1, "Gold"));
    let mut state = State::new();
    state.add_pending("badges.gold", "2026-12-01T10:00:00Z");
    let result = run(&client, &["pass"], &state, OPTIONS, &dir("held-elsewhere"))
        .await
        .unwrap();
    assert_eq!(
        result.bindings,
        [Binding {
            address: "passes.gold".to_owned(),
            id: "1".to_owned()
        }]
    );
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
}

#[tokio::test]
async fn a_started_create_of_a_bound_address_holds_the_section_of_a_kind_with_no_project_made_id() {
    // `passes.gold` is bound to pass 1 and has an entry: a create was started for a bound address (round
    // 33: a pass has no ID the project makes, so a new item beside the old one cannot be told from what the
    // create made). Pass 1 is read as usual; pass 2 is new, and is left out until the entry is settled.
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1, 2]));
    transport.push_json(200, a_pass(1, "Gold"));
    transport.push_json(200, a_pass(2, "Silver"));
    let mut state = State::new();
    state.bind("passes.gold", "1");
    state.add_pending("passes.gold", "2026-12-01T10:00:00Z");
    let result = run(
        &client,
        &["pass"],
        &state,
        OPTIONS,
        &dir("held-replacement"),
    )
    .await
    .unwrap();
    let addresses: Vec<&str> = result
        .bindings
        .iter()
        .map(|binding| binding.address.as_str())
        .collect();
    assert_eq!(addresses, ["passes.gold"]);
    assert_eq!(
        result.skipped,
        [SkippedImport {
            address: "passes".to_owned(),
            property: None,
            reason: left_alone("passes.gold", "2 (\"Silver\")"),
        }]
    );
    // The replacement's entry is still said to be there, as before.
    assert!(
        result.warnings.iter().any(|w| w.context == "passes.gold"),
        "{:?}",
        result.warnings
    );
}

#[tokio::test]
async fn an_entry_that_waits_is_named_with_the_one_that_is_bound() {
    // Pass 1 is bound as `gold` with an entry (a create was started), and `passes.vipPass` has an
    // entry and is bound to nothing: both hold the section, whatever the kind. Pass 1 is read as usual,
    // pass 2 is new and is left out.
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1, 2]));
    transport.push_json(200, a_pass(1, "Gold"));
    transport.push_json(200, a_pass(2, "Silver"));
    let mut state = State::new();
    state.bind("passes.gold", "1");
    state.add_pending("passes.gold", "2026-12-01T10:00:00Z");
    state.add_pending("passes.vipPass", "2026-12-01T10:00:00Z");
    let result = run(&client, &["pass"], &state, OPTIONS, &dir("held-both"))
        .await
        .unwrap();
    assert_eq!(
        result.bindings,
        [Binding {
            address: "passes.gold".to_owned(),
            id: "1".to_owned()
        }]
    );
    assert!(section(&result, "passes").get("gold").is_some());
    assert!(section(&result, "passes").get("silver").is_none());
    assert_eq!(
        result.skipped,
        [SkippedImport {
            address: "passes".to_owned(),
            property: None,
            reason: "no new item imported while passes.gold and passes.vipPass, creates an earlier run started, are unsettled: the items they made may be among the items left out: 2 (\"Silver\"). Settle them as rollout plan says, then import again.".to_owned(),
        }]
    );
}

#[tokio::test]
async fn nothing_is_said_when_the_section_holds_nothing_new() {
    // The only pass is bound already (as `gold`, and the entry is the project's other label): there
    // is nothing to leave out, so nothing is said of it.
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1]));
    transport.push_json(200, a_pass(1, "Gold"));
    let mut state = State::new();
    state.bind("passes.gold", "1");
    state.add_pending("passes.vipPass", "2026-12-01T10:00:00Z");
    let result = run(
        &client,
        &["pass"],
        &state,
        OPTIONS,
        &dir("held-nothing-new"),
    )
    .await
    .unwrap();
    assert_eq!(result.bindings.len(), 1);
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
}

#[tokio::test]
async fn once_the_entry_is_settled_the_section_imports_as_before() {
    // The person bound `passes.vipPass` to pass 1 (which clears the entry). The next import finds
    // pass 1 bound under that label, keeps it, and imports the new pass 2 under a label of its own.
    let (client, transport) = client();
    transport.push_json(200, pass_list(&[1, 2]));
    transport.push_json(200, a_pass(1, "VIP"));
    transport.push_json(200, a_pass(2, "Silver"));
    let mut state = State::new();
    state.add_pending("passes.vipPass", "2026-12-01T10:00:00Z");
    state.bind("passes.vipPass", "1");
    state.clear_pending("passes.vipPass");
    let result = run(&client, &["pass"], &state, OPTIONS, &dir("held-settled"))
        .await
        .unwrap();
    let addresses: Vec<&str> = result
        .bindings
        .iter()
        .map(|binding| binding.address.as_str())
        .collect();
    assert_eq!(addresses, ["passes.vipPass", "passes.silver"]);
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
}

// ---------------------------------------------------------------- round 32: a file the project names

async fn run_in_project<T: Transport>(
    client: &Client<T, FakeClock>,
    state: &State,
    options: ImportOptions,
    project_dir: &Path,
    project: Value,
) -> ImportResult {
    let definitions = vec![definition("pass")];
    let Value::Object(sections) = project else {
        panic!("a project is a map");
    };
    import_in_project(
        client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir,
            other_tables: &[],
            unknown_tables: &[],
            state,
            options,
        },
        &sections,
    )
    .await
    .unwrap()
}

fn vip_with_a_recorded_file(directory: &Path) -> (State, Value) {
    std::fs::create_dir_all(directory.join("art")).unwrap();
    std::fs::write(directory.join("art/vip.png"), b"MINE").unwrap();
    let mut state = State::new();
    state.bind("passes.vip", "1");
    state.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new(&sha(b"MINE"), "1", false),
    );
    (state, json!({"passes": {"vip": {"icon": "art/vip.png"}}}))
}

#[tokio::test]
async fn a_recorded_file_the_project_names_at_another_path_is_left_alone_without_a_download() {
    let (client, transport) = client();
    script_one_pass(&transport);
    let directory = dir("file-named-elsewhere");
    let (mut state, project) = vip_with_a_recorded_file(&directory);
    let before = state.resource("passes.vip").unwrap().files["icon"].clone();
    let result = run_in_project(&client, &state, OPTIONS, &directory, project).await;
    // No request for the file, none written, none recorded, and a line that says so.
    assert_eq!(transport.requests().len(), 2, "{:?}", requested(&transport));
    assert!(!directory.join("assets/passes/vip/icon.png").exists());
    assert!(result.files.is_empty());
    let reason = &result.skipped[0].reason;
    assert!(
        reason.contains("art/vip.png") && reason.contains("record"),
        "{reason}"
    );
    apply_to_state(&mut state, &result);
    assert_eq!(state.resource("passes.vip").unwrap().files["icon"], before);
}

#[tokio::test]
async fn a_recorded_file_the_project_names_at_another_path_is_not_recorded_over_with_overwrite() {
    let (client, transport) = client();
    script_one_pass(&transport);
    script_download(&transport, b"THEIRS");
    let directory = dir("file-named-elsewhere-overwrite");
    let (mut state, project) = vip_with_a_recorded_file(&directory);
    let before = state.resource("passes.vip").unwrap().files["icon"].clone();
    let options = ImportOptions {
        download_files: true,
        overwrite_files: true,
    };
    let result = run_in_project(&client, &state, options, &directory, project).await;
    assert_eq!(
        std::fs::read(directory.join("assets/passes/vip/icon.png")).unwrap(),
        b"THEIRS"
    );
    assert_eq!(
        std::fs::read(directory.join("art/vip.png")).unwrap(),
        b"MINE"
    );
    assert!(result.files.is_empty());
    apply_to_state(&mut state, &result);
    assert_eq!(state.resource("passes.vip").unwrap().files["icon"], before);
}

#[tokio::test]
async fn a_file_the_project_names_at_import_own_path_is_still_kept_when_state_records_it() {
    // Today's guard: the project names the path import would use, a file is there, and state has a record.
    let (client, transport) = client();
    script_one_pass(&transport);
    let directory = dir("file-named-own");
    let target = directory.join("assets/passes/vip/icon.png");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"MINE").unwrap();
    let mut state = State::new();
    state.bind("passes.vip", "1");
    state.bind_file("passes.vip", "icon", FileBinding::new("old", "1", false));
    let project = json!({"passes": {"vip": {"icon": "assets/passes/vip/icon.png"}}});
    let result = run_in_project(&client, &state, OPTIONS, &directory, project).await;
    assert_eq!(transport.requests().len(), 2);
    assert_eq!(
        result.skipped[0].reason,
        "a file already exists at assets/passes/vip/icon.png"
    );
    assert!(result.files.is_empty());
}
