//! A key that lacks the localization scope, through an import over the built-in definitions: the
//! reads it is refused for are made again with the cookie, and say so; with `auth: key-only` they
//! are skipped with the key's reason. No request carries both credentials.
//!
//! The transport answers 403 to a GET that carries the API key for the source language, the
//! translations and the thumbnails, and routes everything else. Nothing here can open a
//! connection.

use std::path::PathBuf;

use rbx_web::client::CookiePolicy;
use rbx_web::http::Method;
use rollout_state::State;
use serde_json::{Value, json};

use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::testing::{KeyRefusingTransport, client_over, definition};

const SOURCE: &str = "source-language/games/100";
const LANGUAGES: &str = "supported-languages/games/100";
const NAMES: &str = "name-description/games/100";
const IMAGES: &str = "game-thumbnails/games/100/images";
const TRANSLATION_LIST: &str = "supported-languages/games/100/automatic-translation-status";
const DISPLAY_LIST: &str =
    "supported-languages/games/100/universe-display-info-automatic-translation-settings";

fn transport() -> KeyRefusingTransport {
    let transport = KeyRefusingTransport::new(&[SOURCE, NAMES, IMAGES]);
    let routes = &transport.routes;
    routes.route_json(Method::Get, SOURCE, 200, json!({"languageCode": "en"}));
    routes.route_json(
        Method::Get,
        TRANSLATION_LIST,
        200,
        json!({"data": [{"languageCode": "es", "isAutomaticTranslationEnabled": false,
                         "isImageTranslationEnabled": false}]}),
    );
    routes.route_json(
        Method::Get,
        DISPLAY_LIST,
        200,
        json!({"data": [{"languageCode": "es",
                         "isUniverseDisplayInfoAutomaticTranslationEnabled": false}]}),
    );
    routes.route_json(
        Method::Get,
        LANGUAGES,
        200,
        json!({"data": [
            {"languageCode": "en", "languageCodeType": "Language", "name": "English"},
            {"languageCode": "es", "languageCodeType": "Language", "name": "Spanish"}]}),
    );
    routes.route_json(
        Method::Get,
        NAMES,
        200,
        json!({"data": [
            {"languageCode": "en", "name": "Game", "description": "A game"},
            {"languageCode": "es", "name": "Juego", "description": "Un juego"}]}),
    );
    routes.route_json(
        Method::Get,
        IMAGES,
        200,
        json!({"data": [{"languageCode": "en", "mediaAssets": [
            {"mediaAssetId": 55, "mediaAssetAltText": "Lobby", "imageUrl": "https://tr.rbxcdn.com/x"}]}]}),
    );
    transport
}

fn dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-cookie-fallback-tests")
        .join(format!("{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn run_import(policy: CookiePolicy) -> (ImportResult, KeyRefusingTransport) {
    let transport = transport();
    let client = client_over(transport.clone(), policy);
    let definitions = [
        definition("language"),
        definition("translation"),
        definition("thumbnail"),
    ];
    let state = State::new();
    let dir = dir();
    let imported = import(
        &client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &dir,
            other_tables: &[],
            unknown_tables: &[],
            state: &state,
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap();
    (imported, transport)
}

fn no_request_carried_both(transport: &KeyRefusingTransport) {
    for request in transport.requests() {
        let key = crate::testing::header(&request, "x-api-key").is_some();
        let cookie = crate::testing::header(&request, "cookie").is_some();
        assert!(!(key && cookie), "{} carried both", request.url);
    }
}

#[tokio::test]
async fn a_key_without_the_scope_reads_the_localization_reads_with_the_cookie() {
    let (imported, transport) = run_import(CookiePolicy::Allow).await;
    // The reads that were refused for the key were read, and what they returned is in the project.
    // The only thing left out is the thumbnail's image file, which these tests do not download.
    assert!(
        imported
            .skipped
            .iter()
            .all(|s| s.reason == "downloads are off"),
        "{:?}",
        imported.skipped
    );
    assert_eq!(
        imported.sections.get("languages"),
        Some(&json!({"es": {
            "automaticTranslation": false,
            "imageTranslation": false,
            "nameTranslation": false
        }}))
    );
    assert_eq!(
        imported.sections.get("translations"),
        Some(&json!({"es": {"name": "Juego", "description": "Un juego"}}))
    );
    let thumbnails = imported.sections.get("thumbnails");
    assert!(
        thumbnails.is_some_and(Value::is_object),
        "{:?}",
        imported.sections
    );
    // Each refused URL was asked for with the key alone first, and the last answer came to the
    // cookie alone.
    for fragment in [SOURCE, NAMES, IMAGES] {
        let carried = transport.credentials_at(fragment);
        assert_eq!(carried.first(), Some(&(true, false)), "{fragment}");
        assert!(carried.contains(&(false, true)), "{fragment}: {carried:?}");
        assert!(
            carried.iter().all(|(key, cookie)| key != cookie),
            "{fragment}: {carried:?}"
        );
    }
    no_request_carried_both(&transport);
    // The user is told, once for each operation.
    let said: Vec<String> = imported
        .warnings
        .iter()
        .filter(|w| w.found.starts_with("the API key was refused for "))
        .map(|w| w.found.clone())
        .collect();
    for operation in [
        "GET gameinternationalization/v1/source-language/games/{gameId}",
        "GET gameinternationalization/v1/name-description/games/{gameId}",
        "GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images",
    ] {
        let lines: Vec<&String> = said.iter().filter(|s| s.contains(operation)).collect();
        assert_eq!(lines.len(), 1, "{operation}: {said:?}");
        assert!(
            lines[0].ends_with("(Insufficient scope); read with the cookie instead"),
            "{}",
            lines[0]
        );
    }
    let text = format!("{said:?}");
    assert!(!text.contains(crate::testing::KEY) && !text.contains(crate::testing::COOKIE));
}

#[tokio::test]
async fn with_key_only_the_same_reads_are_skipped_with_the_keys_reason() {
    let (imported, transport) = run_import(CookiePolicy::KeyOnly).await;
    assert!(
        !imported.skipped.is_empty(),
        "{:?}",
        imported.sections.keys().collect::<Vec<_>>()
    );
    for skipped in &imported.skipped {
        assert!(skipped.reason.contains("403"), "{skipped:?}");
    }
    assert!(imported.sections.get("translations").is_none());
    assert!(imported.sections.get("thumbnails").is_none());
    // The cookie was never sent, and no warning says one was.
    assert!(
        transport
            .requests()
            .iter()
            .all(|r| crate::testing::header(r, "cookie").is_none())
    );
    assert!(
        imported
            .warnings
            .iter()
            .all(|w| !w.found.starts_with("the API key was refused"))
    );
}
