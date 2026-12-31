//! Tests for context values, selecting from an array, and a value in a parameter, through the
//! engine. Every client here is over a `RoutedTransport` with a `FakeClock`, and every store is a
//! `MemoryStore`: nothing in this file can open a connection. Every test checks that each request
//! that is not a GET is one it expected.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::testing::{RoutedClient, routed_client};

/// The source language, the icon in a language, and what is allowed from that language.
const EXPERIENCE: &str = r#"
kind: experience
singleton: true
context:
  language: language:/languageCode
read:
  language:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $id }
  icons:
    op: GET gameinternationalization/v1/game-icon/games/{gameId}
    params: { gameId: $id }
  targets:
    op: GET gameinternationalization/v1/automatic-translation/languages/{languageCode}/target-languages
    params: { languageCode: $context.language, gameId: $id }
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  setLanguage:
    op: PATCH gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $id, languageCode: $value }
    body: none
  uploadIcon:
    op: POST gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}
    params: { gameId: $id, languageCode: $context.language }
    body: multipart
properties:
  sourceLanguage:
    type: string
    read: language:/languageCode
    write: setLanguage:/
  icon:
    type: file
    read: icons:/data/[languageCode=$context.language]/imageId
    omitted-when-unset: true
    extension: png
    write: uploadIcon:/Files
  iconId:
    type: string
    read: icons:/data/[languageCode=$context.language]/imageId
    omitted-when-unset: true
    read-only: true
  translatedFrom:
    type: string
    read: targets:/sourceLanguage
  displayName:
    type: string
    read: cloud:/displayName
"#;

/// Target languages of the source language: a list whose parameters use a context value.
const TARGETS: &str = r#"
kind: target
section: targets
parent: experience
label:
  from: item:/languageCode
context:
  language: lang:/languageCode
list:
  op: GET gameinternationalization/v1/automatic-translation/languages/{languageCode}/target-languages
  params: { languageCode: $context.language, gameId: $experience.id }
  items: /targetLanguages
  id: /languageCode
read:
  lang:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $experience.id }
properties:
  allowed:
    type: boolean
    read: item:/isAutomaticTranslationAllowed
  from:
    type: string
    read: lang:/languageCode
"#;

/// The experience with the icon's ID settable, and something to write each property that is
/// compared: a plan does not offer a change to a property that nothing writes.
fn settable_experience() -> String {
    EXPERIENCE
        .replace(
            "    omitted-when-unset: true
    read-only: true
",
            "    omitted-when-unset: true
    write: setLanguage:/
",
        )
        .replace(
            "    read: targets:/sourceLanguage
",
            "    read: targets:/sourceLanguage
    write: setLanguage:/
",
        )
        .replace(
            "    read: cloud:/displayName
",
            "    read: cloud:/displayName
    write: setLanguage:/
",
        )
}

fn definitions(texts: &[&str]) -> Vec<Definition> {
    texts
        .iter()
        .map(|t| Definition::from_yaml_str(t).unwrap())
        .collect()
}

/// A directory of its own for each call. Tests run in parallel and several share a helper, so
/// a directory named only after the helper would be removed by one test while another made it.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-context-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn language(code: &str) -> Value {
    json!({"languageCode": code, "name": "Name", "nativeName": "Native"})
}

fn icons() -> Value {
    json!({"data": [
        {"languageCode": "en", "imageId": "11", "imageUrl": "u", "state": "Approved"},
        {"languageCode": "fr", "imageId": "22", "imageUrl": "u", "state": "Approved"},
        {"languageCode": "fr", "imageId": "33", "imageUrl": "u", "state": "Approved"}
    ]})
}

fn targets(source: &str) -> Value {
    json!({"sourceLanguage": source, "targetLanguages": [
        {"languageCode": "de", "isAutomaticTranslationAllowed": true},
        {"languageCode": "es", "isAutomaticTranslationAllowed": false}
    ]})
}

/// The routes every test starts with: the experience reads, answering for French.
fn routes(transport: &RoutedTransport) {
    transport
        .route_json(
            Method::Get,
            "source-language/games/100",
            200,
            language("fr"),
        )
        .route_json(Method::Get, "game-icon/games/100", 200, icons())
        .route_json(
            Method::Get,
            "automatic-translation/languages/fr/target-languages",
            200,
            targets("fr"),
        )
        .route_json(
            Method::Get,
            "cloud/v2/universes/100",
            200,
            json!({"displayName": "Old name"}),
        );
}

fn gets(transport: &RoutedTransport, fragment: &str) -> usize {
    transport
        .requests()
        .iter()
        .filter(|r| r.method == Method::Get && r.url.contains(fragment))
        .count()
}

/// No request fell outside the routes, and none that is not a GET was made.
fn assert_no_writes(transport: &RoutedTransport) {
    assert!(
        transport.unmatched().is_empty(),
        "{:?}",
        transport.unmatched()
    );
    assert_eq!(writes(transport), Vec::<String>::new());
}

fn writes(transport: &RoutedTransport) -> Vec<String> {
    transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| format!("{} {}", r.method, r.url))
        .collect()
}

async fn run_plan(
    client: &RoutedClient,
    definitions: &[Definition],
    project: Value,
    state: &State,
) -> Plan {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    plan(
        client,
        &PlanInput {
            definitions,
            sections: &sections,
            state,
            universe: "100",
            project_dir: &dir("plan"),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

// ------------------------------------------------------------ plan

#[tokio::test]
async fn a_singleton_reads_its_context_once_and_compares_through_a_selection_step() {
    let (client, transport) = routed_client();
    routes(&transport);
    let found = run_plan(
        &client,
        &definitions(&[EXPERIENCE]),
        json!({"experience": {
            "sourceLanguage": "fr",
            "translatedFrom": "fr",
            "displayName": "Old name"
        }}),
        &State::new(),
    )
    .await;
    assert!(!found.has_changes(), "{:?}", found.resources);
    // The source that gives the context value is also read by a property: one call.
    assert_eq!(gets(&transport, "source-language/games/100"), 1);
    // The dependent source is called with the value in its path.
    assert_eq!(
        gets(
            &transport,
            "automatic-translation/languages/fr/target-languages"
        ),
        1
    );
    // The icons source is read for the selected property only.
    assert_eq!(gets(&transport, "game-icon/games/100"), 0);
    assert_no_writes(&transport);
}

#[tokio::test]
async fn a_property_read_through_a_selection_step_is_compared() {
    let (client, transport) = routed_client();
    routes(&transport);
    // The read-only property cannot be set, so give the icon its own string property.
    let text = settable_experience();
    let defs = definitions(&[&text]);
    let same = run_plan(
        &client,
        &defs,
        json!({"experience": {"iconId": "22"}}),
        &State::new(),
    )
    .await;
    assert!(!same.has_changes());
    let different = run_plan(
        &client,
        &defs,
        json!({"experience": {"iconId": "99"}}),
        &State::new(),
    )
    .await;
    let resource = &different.resources[0];
    assert_eq!(resource.action, Action::Update);
    assert_eq!(resource.changes[0].name, "iconId");
    assert_eq!(resource.changes[0].from, Some(json!("22")));
    assert_eq!(resource.changes[0].to, json!("99"));
    // Each plan read the language once, for context, and the icons once.
    assert_eq!(gets(&transport, "source-language/games/100"), 2);
    assert_eq!(gets(&transport, "game-icon/games/100"), 2);
    assert_no_writes(&transport);
}

#[tokio::test]
async fn a_failed_context_skips_what_depends_on_it_and_plans_the_rest() {
    let (client, transport) = routed_client();
    transport
        .route_json(
            Method::Get,
            "source-language/games/100",
            403,
            json!({"message": "no permission"}),
        )
        .route_json(Method::Get, "game-icon/games/100", 200, icons())
        .route_json(
            Method::Get,
            "cloud/v2/universes/100",
            200,
            json!({"displayName": "Old name"}),
        );
    let text = settable_experience();
    let found = run_plan(
        &client,
        &definitions(&[&text]),
        json!({"experience": {
            "iconId": "22",
            "translatedFrom": "fr",
            "displayName": "New name"
        }}),
        &State::new(),
    )
    .await;
    let resource = &found.resources[0];
    let mut skipped: Vec<(&str, &str)> = resource
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect();
    skipped.sort();
    assert_eq!(skipped.len(), 2, "{skipped:?}");
    for (name, reason) in &skipped {
        assert!(
            ["iconId", "translatedFrom"].contains(name),
            "{name}: {reason}"
        );
        assert!(
            reason.contains("context value `language` could not be read"),
            "{name}: {reason}"
        );
        assert!(reason.contains("403"), "{name}: {reason}");
    }
    // The unrelated property is planned.
    assert_eq!(resource.changes.len(), 1);
    assert_eq!(resource.changes[0].name, "displayName");
    // The dependent source was never called.
    assert_eq!(gets(&transport, "automatic-translation"), 0);
    assert_no_writes(&transport);
}

#[tokio::test]
async fn a_list_kind_reads_its_context_once_for_every_item() {
    let (client, transport) = routed_client();
    routes(&transport);
    let mut state = State::new();
    state.bind("targets.german", "de");
    state.bind("targets.spanish", "es");
    let found = run_plan(
        &client,
        &definitions(&[TARGETS]),
        json!({"targets": {
            "german": {"allowed": true, "from": "fr"},
            "spanish": {"allowed": false, "from": "fr"}
        }}),
        &state,
    )
    .await;
    assert!(!found.has_changes(), "{:?}", found.resources);
    assert_eq!(found.resources.len(), 2);
    // Two items, one read of the context, shared with the property that reads the same source.
    assert_eq!(gets(&transport, "source-language/games/100"), 1);
    assert_eq!(gets(&transport, "target-languages"), 1);
    assert_no_writes(&transport);
}

#[tokio::test]
async fn a_list_kind_whose_context_fails_reports_every_resource_as_unreadable() {
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        "source-language/games/100",
        403,
        json!({"message": "no permission"}),
    );
    let mut state = State::new();
    state.bind("targets.german", "de");
    let found = run_plan(
        &client,
        &definitions(&[TARGETS]),
        json!({"targets": {"german": {"allowed": true}}}),
        &state,
    )
    .await;
    let skipped = &found.resources[0].skipped;
    assert_eq!(skipped.len(), 1);
    assert!(
        skipped[0]
            .reason
            .contains("context value `language` could not be read"),
        "{}",
        skipped[0].reason
    );
    assert_eq!(gets(&transport, "target-languages"), 0);
    assert_no_writes(&transport);
}

// ------------------------------------------------------------ import

async fn run_import(client: &RoutedClient, definitions: &[Definition], name: &str) -> ImportResult {
    let state = State::new();
    import(
        client,
        &ImportInput {
            definitions,
            universe: "100",
            project_dir: &dir(name),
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
    .unwrap()
}

#[tokio::test]
async fn import_reads_the_context_once_for_a_kind_with_a_list() {
    let (client, transport) = routed_client();
    routes(&transport);
    let found = run_import(&client, &definitions(&[TARGETS]), "import-ok").await;
    assert!(found.skipped.is_empty(), "{:?}", found.skipped);
    let section = found.sections["targets"].as_object().unwrap();
    assert_eq!(section.len(), 2);
    assert_eq!(section["de"]["allowed"], json!(true));
    assert_eq!(section["de"]["from"], json!("fr"));
    assert_eq!(gets(&transport, "source-language/games/100"), 1);
    assert_eq!(gets(&transport, "target-languages"), 1);
    assert_no_writes(&transport);
}

#[tokio::test]
async fn import_skips_a_kind_whose_context_fails_with_the_reason() {
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        "source-language/games/100",
        403,
        json!({"message": "no permission"}),
    );
    let found = run_import(&client, &definitions(&[TARGETS]), "import-failed").await;
    assert!(found.sections.is_empty());
    assert_eq!(found.skipped.len(), 1);
    let skipped = &found.skipped[0];
    assert_eq!(skipped.address, "targets");
    assert_eq!(skipped.property, None);
    assert!(
        skipped
            .reason
            .contains("could not be listed: context value `language` could not be read"),
        "{}",
        skipped.reason
    );
    assert_eq!(gets(&transport, "target-languages"), 0);
    assert_no_writes(&transport);
}

#[tokio::test]
async fn import_reads_a_singleton_through_a_selection_step() {
    let (client, transport) = routed_client();
    routes(&transport);
    let found = run_import(&client, &definitions(&[EXPERIENCE]), "import-singleton").await;
    let experience = &found.sections["experience"];
    assert_eq!(experience["sourceLanguage"], json!("fr"));
    // The language source is read for the context and for the property: one call.
    assert_eq!(gets(&transport, "source-language/games/100"), 1);
    assert_no_writes(&transport);
}

// ------------------------------------------------------------ apply

struct Applied {
    report: ApplyReport,
    transport: RoutedTransport,
}

async fn run_apply(
    name: &str,
    definitions: &[Definition],
    project: Value,
    setup: impl FnOnce(&RoutedTransport, &std::path::Path),
) -> Applied {
    let (client, transport) = routed_client();
    let dir = dir(name);
    setup(&transport, &dir);
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    let input = ApplyInput {
        definitions,
        sections: &sections,
        universe: "100",
        project_dir: &dir,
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
    let mut state = State::new();
    let mut version = None;
    let store = MemoryStore::new();
    let report = apply(&client, &input, &mut state, &mut version, &store)
        .await
        .unwrap();
    Applied { report, transport }
}

fn assert_writes(applied: &Applied, expected: &[(Method, &str)]) {
    let writes: Vec<HttpRequest> = applied
        .transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .collect();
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
            "{} / {fragment}",
            request.url
        );
    }
    assert!(
        applied.transport.unmatched().is_empty(),
        "{:?}",
        applied.transport.unmatched()
    );
}

#[tokio::test]
async fn an_upload_whose_path_uses_a_context_value_goes_to_the_right_url() {
    let applied = run_apply(
        "apply-upload",
        &definitions(&[EXPERIENCE]),
        json!({"experience": {"icon": "icon.png"}}),
        |transport, dir| {
            std::fs::write(dir.join("icon.png"), b"png bytes").unwrap();
            // What the plan reads of the icon before the upload: another file, so that the read
            // after the upload can be told from it.
            transport.route_json_times(
                Method::Get,
                "game-icon/games/100",
                200,
                json!({"data": [{"languageCode": "fr", "imageId": "21", "imageUrl": "u", "state": "Approved"}]}),
                1,
            );
            routes(transport);
            transport.route_json(
                Method::Post,
                "game-icon/games/100/language-codes/fr",
                200,
                json!({}),
            );
        },
    )
    .await;
    assert_writes(
        &applied,
        &[(Method::Post, "game-icon/games/100/language-codes/fr")],
    );
    let result = &applied.report.resources[0];
    assert_eq!(result.outcome, Outcome::Updated, "{result:?}");
    assert_eq!(result.written, ["icon"]);
    assert!(result.unconfirmed.is_empty(), "{:?}", result.unconfirmed);
    // The context was read once for the definition, and the confirm read called the icons.
    assert_eq!(gets(&applied.transport, "source-language/games/100"), 1);
    // The plan read the icons before the upload, and the confirm read again after it.
    assert_eq!(gets(&applied.transport, "game-icon/games/100"), 2);
}

#[tokio::test]
async fn a_value_target_sends_the_new_value_in_the_query_and_the_confirm_read_sees_it() {
    let applied = run_apply(
        "apply-value",
        &definitions(&[EXPERIENCE]),
        json!({"experience": {"sourceLanguage": "de"}}),
        |transport, _| {
            // The plan answers French; after the write, German.
            transport
                .route_json_times(
                    Method::Get,
                    "source-language/games/100",
                    200,
                    language("fr"),
                    1,
                )
                .route_json(
                    Method::Get,
                    "source-language/games/100",
                    200,
                    language("de"),
                )
                .route_json(Method::Patch, "source-language/games/100", 200, json!({}));
        },
    )
    .await;
    assert_writes(
        &applied,
        &[(Method::Patch, "source-language/games/100?languageCode=de")],
    );
    let patch = applied
        .transport
        .requests()
        .into_iter()
        .find(|r| r.method == Method::Patch)
        .unwrap();
    assert!(patch.body.is_none(), "{:?}", patch.body);
    let result = &applied.report.resources[0];
    assert_eq!(result.outcome, Outcome::Updated, "{result:?}");
    assert_eq!(result.written, ["sourceLanguage"]);
    assert!(result.unconfirmed.is_empty(), "{:?}", result.unconfirmed);
    assert_eq!(gets(&applied.transport, "source-language/games/100"), 2);
}

#[tokio::test]
async fn a_failed_context_fails_the_write_without_making_it() {
    let applied = run_apply(
        "apply-failed",
        &definitions(&[EXPERIENCE]),
        json!({"experience": {"icon": "icon.png"}}),
        |transport, dir| {
            std::fs::write(dir.join("icon.png"), b"png bytes").unwrap();
            transport.route_json(
                Method::Get,
                "source-language/games/100",
                403,
                json!({"message": "no permission"}),
            );
            // The plan reads the icons whatever the context says; it cannot choose among them.
            transport.route_json(Method::Get, "game-icon/games/100", 200, icons());
        },
    )
    .await;
    assert_writes(&applied, &[]);
    let result = &applied.report.resources[0];
    assert_eq!(result.outcome, Outcome::Failed, "{result:?}");
    let error = result.error.as_deref().unwrap();
    assert!(
        error.contains("context value `language` could not be read"),
        "{error}"
    );
    assert!(error.contains("403"), "{error}");
    assert!(result.written.is_empty());
    assert!(!applied.report.succeeded());
}

#[tokio::test]
async fn an_import_location_resolves_a_selection_step() {
    let text = EXPERIENCE.replace(
        "    extension: png\n",
        "    extension: png\n    import:\n      - op: GET gameinternationalization/v1/game-icon/games/{gameId}\n        params: { gameId: $id }\n        location: \"/data/[languageCode=$context.language]/imageUrl\"\n",
    );
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        "source-language/games/100",
        200,
        language("fr"),
    );
    transport.route_json(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"displayName": "Old name"}),
    );
    transport.route_json(
        Method::Get,
        "automatic-translation/languages/fr/target-languages",
        200,
        targets("fr"),
    );
    transport.route_json(
        Method::Get,
        "game-icon/games/100",
        200,
        json!({"data": [
            {"languageCode": "en", "imageId": "11", "imageUrl": "https://c0.rbxcdn.com/en", "state": "Approved"},
            {"languageCode": "fr", "imageId": "22", "imageUrl": "https://c0.rbxcdn.com/fr", "state": "Approved"}
        ]}),
    );
    transport.route_bytes(
        Method::Get,
        "https://c0.rbxcdn.com/fr",
        200,
        vec![],
        b"FRENCH".to_vec(),
    );
    let state = State::new();
    let definitions = definitions(&[&text]);
    let found = import(
        &client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &dir("import-location"),
            other_tables: &[],
            unknown_tables: &[],
            state: &state,
            options: ImportOptions {
                download_files: true,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(found.files.len(), 1, "{:?}", found.skipped);
    assert_eq!(found.files[0].remote_id, "22");
    assert_eq!(found.files[0].bytes, 6);
    assert_eq!(gets(&transport, "https://c0.rbxcdn.com/fr"), 1);
    assert_eq!(gets(&transport, "https://c0.rbxcdn.com/en"), 0);
    assert_no_writes(&transport);
}

/// The experience with a plain update target for its display name.
fn with_main_target() -> String {
    EXPERIENCE
        .replace(
            "update:\n",
            "update:\n  main:\n    op: PATCH apis/cloud/v2/universes/{universeId}\n    params: { universeId: $id }\n    body: json\n    mask: updateMask\n",
        )
        .replace(
            "    read: cloud:/displayName\n",
            "    read: cloud:/displayName\n    write: main:/displayName\n",
        )
}

fn touches_context_source(transport: &RoutedTransport) -> bool {
    transport.requests().iter().any(|r| {
        r.url.contains("source-language")
            || r.url.contains("game-icon")
            || r.url.contains("automatic-translation")
    })
}

#[tokio::test]
async fn an_unrelated_property_plans_without_touching_the_context_source() {
    let (client, transport) = routed_client();
    routes(&transport);
    let text = with_main_target();
    let found = run_plan(
        &client,
        &definitions(&[&text]),
        json!({"experience": {"displayName": "New name"}}),
        &State::new(),
    )
    .await;
    assert_eq!(found.resources[0].changes.len(), 1);
    assert!(
        !touches_context_source(&transport),
        "{:?}",
        transport.requests()
    );
    assert_no_writes(&transport);
}

#[tokio::test]
async fn a_dependent_property_requests_the_context_source_once() {
    let (client, transport) = routed_client();
    routes(&transport);
    let text = EXPERIENCE.replace("    read-only: true\n", "");
    run_plan(
        &client,
        &definitions(&[&text]),
        json!({"experience": {"iconId": "22"}}),
        &State::new(),
    )
    .await;
    assert_eq!(gets(&transport, "source-language/games/100"), 1);
    assert_eq!(gets(&transport, "game-icon/games/100"), 1);
}

#[tokio::test]
async fn an_unrelated_property_applies_without_touching_the_context_source() {
    let text = with_main_target();
    let applied = run_apply(
        "apply-unrelated",
        &definitions(&[&text]),
        json!({"experience": {"displayName": "New name"}}),
        |transport, _| {
            transport
                .route_json_times(
                    Method::Get,
                    "cloud/v2/universes/100",
                    200,
                    json!({"displayName": "Old name"}),
                    1,
                )
                .route_json(
                    Method::Get,
                    "cloud/v2/universes/100",
                    200,
                    json!({"displayName": "New name"}),
                )
                .route_json(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
        },
    )
    .await;
    assert_writes(&applied, &[(Method::Patch, "cloud/v2/universes/100")]);
    let result = &applied.report.resources[0];
    assert_eq!(result.outcome, Outcome::Updated, "{result:?}");
    assert!(result.unconfirmed.is_empty(), "{:?}", result.unconfirmed);
    assert!(!touches_context_source(&applied.transport));
}
