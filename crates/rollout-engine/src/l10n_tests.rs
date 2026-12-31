//! Tests for the languages an experience supports and its translated name and description,
//! through the engine, over the built-in definitions: a list that leaves out the source language
//! and the locales, items with no properties, a change that is one element of a list, and a
//! failure reported inside a success.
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
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{Binding, ImportInput, ImportOptions, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::reader::{EngineError, ReadContext, list_items, read_context_full};
use crate::testing::{RoutedClient, definition, routed_client};

const SOURCE: &str = "source-language/games/100";
const LANGUAGES: &str = "supported-languages/games/100";
const NAMES: &str = "name-description/games/100";
/// The two lists with a row for each language. Routes for them go before `LANGUAGES`, which every
/// one of these URLs contains.
const TRANSLATION_LIST: &str = "supported-languages/games/100/automatic-translation-status";
const DISPLAY_LIST: &str =
    "supported-languages/games/100/universe-display-info-automatic-translation-settings";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-l10n-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The two kinds, in the order the built-in list has them.
fn kinds() -> [Definition; 2] {
    [definition("language"), definition("translation")]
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

    /// The first request for the translations is answered with `first`, every later one with
    /// `later`.
    fn names_then(&self, first: Value, later: Value) {
        self.transport
            .route_json_times(Method::Get, NAMES, 200, first, 1);
        self.route(Method::Get, NAMES, 200, later);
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

    /// The list of allowed target languages for English, which the language kind also reads.
    fn targets(&self) {
        self.route(
            Method::Get,
            "automatic-translation/languages/en/target-languages",
            200,
            json!({"sourceLanguage": "en", "targetLanguages": [
                {"languageCode": "es", "isAutomaticTranslationAllowed": true},
                {"languageCode": "fr", "isAutomaticTranslationAllowed": true},
            ]}),
        );
    }

    /// The two lists answer with these rows, whatever the number of requests.
    fn settings(&self, translation: Value, display: Value) {
        self.targets();
        self.route(Method::Get, TRANSLATION_LIST, 200, translation);
        self.route(Method::Get, DISPLAY_LIST, 200, display);
    }

    /// The first request for each list is answered with the first rows, every later one with
    /// the second.
    fn settings_then(&self, first: (Value, Value), later: (Value, Value)) {
        self.targets();
        for (fragment, first, later) in [
            (TRANSLATION_LIST, first.0, later.0),
            (DISPLAY_LIST, first.1, later.1),
        ] {
            self.transport
                .route_json_times(Method::Get, fragment, 200, first, 1);
            self.route(Method::Get, fragment, 200, later);
        }
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    fn gets(&self, fragment: &str) -> usize {
        self.transport
            .requests()
            .iter()
            .filter(|r| r.method == Method::Get && r.url.contains(fragment))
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

    /// The writes were exactly these, in order, with exactly these bodies, and no request fell
    /// outside the routes.
    fn assert_writes(&self, expected: &[(Method, &str, Value)]) {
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
        for (request, (method, fragment, body)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request.url.contains(fragment),
                "{} does not contain {fragment}",
                request.url
            );
            assert_eq!(body_of(request), body, "{}", request.url);
        }
        self.assert_matched();
    }
}

fn body_of(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

fn language_row(code: &str, kind: &str, name: &str) -> Value {
    json!({"languageCode": code, "languageCodeType": kind, "name": name})
}

fn supported(rows: Vec<Value>) -> Value {
    json!({"data": rows})
}

fn row(code: &str, name: &str, description: &str) -> Value {
    json!({"languageCode": code, "name": name, "description": description})
}

fn rows(rows: Vec<Value>) -> Value {
    json!({"data": rows})
}

fn translation_row(code: &str, automatic: bool, image: bool) -> Value {
    json!({
        "languageCode": code,
        "isAutomaticTranslationEnabled": automatic,
        "isImageTranslationEnabled": image
    })
}

fn translation_rows(rows: Vec<Value>) -> Value {
    json!({"data": rows})
}

fn display_row(code: &str, enabled: bool) -> Value {
    json!({"languageCode": code, "isUniverseDisplayInfoAutomaticTranslationEnabled": enabled})
}

fn display_rows(rows: Vec<Value>) -> Value {
    json!({"data": rows})
}

/// English, Spanish and one locale: what Roblox answers for an experience in English that is also
/// offered in Spanish.
fn english_and_spanish() -> Value {
    supported(vec![
        language_row("en", "Language", "English"),
        language_row("es", "Language", "Spanish"),
        language_row("es-mx", "Locale", "Spanish (Mexico)"),
    ])
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions: &kinds(),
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
    let sections = sections(project);
    let input = ApplyInput {
        definitions: &kinds(),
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

fn bound(addresses: &[(&str, &str)]) -> State {
    let mut state = State::new();
    for (address, id) in addresses {
        state.bind(address, id);
    }
    state
}

fn element(update: &str, field: &str, text: &str) -> Value {
    json!({"languageCode": "es", "updateType": update, field: text})
}

/// No call has two elements for one language code (Roblox refuses it: error 49).
fn assert_no_duplicate_codes(env: &Env) {
    for request in env.writes() {
        if !request.url.contains(NAMES) {
            continue;
        }
        let elements = body_of(&request)["data"].as_array().cloned().unwrap();
        assert_eq!(elements.len(), 1, "{}: {elements:?}", request.url);
    }
}

fn name_element(text: &str) -> Value {
    element("Name", "name", text)
}

fn description_element(text: &str) -> Value {
    element("Description", "description", text)
}

// ---------------------------------------------------------------- import

#[tokio::test]
async fn import_names_the_other_languages_and_translations_and_leaves_the_rest() {
    let env = Env::new("import");
    env.source("en");
    env.settings(
        translation_rows(vec![translation_row("es", false, false)]),
        display_rows(vec![display_row("es", false)]),
    );
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![
            row("en", "Game", "A game"),
            row("es", "Juego", "Un juego"),
        ]),
    );
    let state = State::new();
    let definitions = kinds();
    let imported = import(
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
    )
    .await
    .unwrap();
    // A language has its three settings, and nothing else: its name is read-only.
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
    assert_eq!(
        imported.bindings,
        [
            Binding {
                address: "languages.es".to_owned(),
                id: "es".to_owned()
            },
            Binding {
                address: "translations.es".to_owned(),
                id: "es".to_owned()
            },
        ]
    );
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert!(env.writes().is_empty());
    env.assert_matched();

    // What import wrote is what a plan finds: nothing to do.
    let second = run_plan(
        &env,
        Value::Object(imported.sections.clone()),
        &State::new(),
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
    assert_eq!(second.resources.len(), 2);
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn import_with_no_other_language_has_no_sections() {
    let env = Env::new("import-none");
    env.source("en");
    env.route(
        Method::Get,
        LANGUAGES,
        200,
        supported(vec![language_row("en", "Language", "English")]),
    );
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("en", "Game", "A game")]),
    );
    let state = State::new();
    let definitions = kinds();
    let imported = import(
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
    )
    .await
    .unwrap();
    assert!(imported.sections.is_empty(), "{:?}", imported.sections);
    assert!(imported.bindings.is_empty());
}

#[tokio::test]
async fn import_says_why_when_the_source_language_cannot_be_read() {
    let env = Env::new("import-403");
    env.route(
        Method::Get,
        SOURCE,
        403,
        json!({"errors": [{"code": 0, "message": "no scope"}]}),
    );
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(Method::Get, NAMES, 200, rows(vec![row("es", "Juego", "x")]));
    let state = State::new();
    let definitions = kinds();
    let imported = import(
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
    )
    .await
    .unwrap();
    // No item is taken to be there or not: both kinds are left out, with the reason.
    assert!(imported.sections.is_empty(), "{:?}", imported.sections);
    assert!(imported.bindings.is_empty());
    let addresses: Vec<&str> = imported
        .skipped
        .iter()
        .map(|s| s.address.as_str())
        .collect();
    assert_eq!(addresses, ["languages", "translations"]);
    for skipped in &imported.skipped {
        assert!(
            skipped.reason.contains("could not be listed"),
            "{skipped:?}"
        );
        assert!(skipped.reason.contains("`language`"), "{skipped:?}");
        assert!(skipped.reason.contains("403"), "{skipped:?}");
    }
    // Neither list was asked for: its filter could not be applied.
    assert_eq!(env.gets(LANGUAGES), 0);
    assert_eq!(env.gets(NAMES), 0);
}

// ------------------------------------------------------------------ plan

#[tokio::test]
async fn a_language_in_the_list_is_there_and_one_that_is_not_is_a_create() {
    let env = Env::new("plan-languages");
    env.source("en");
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    let found = run_plan(
        &env,
        json!({"languages": {"es": {}, "fr": {}}}),
        &State::new(),
    )
    .await;
    let es = resource(&found, "languages.es");
    assert_eq!(es.action, Action::None);
    assert!(es.skipped.is_empty());
    let fr = resource(&found, "languages.fr");
    assert_eq!(fr.action, Action::Create);
    assert_eq!(fr.id.as_deref(), Some("fr"));
    assert!(fr.changes.is_empty());
    // One read of the source language and one of the list, whatever the number of items.
    assert_eq!(env.gets(SOURCE), 1);
    assert_eq!(env.gets(LANGUAGES), 1);
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn a_locale_is_not_a_language_and_the_plan_creates_it_as_one() {
    let env = Env::new("plan-locale");
    env.source("en");
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    let found = run_plan(&env, json!({"languages": {"es-mx": {}}}), &State::new()).await;
    assert_eq!(resource(&found, "languages.es-mx").action, Action::Create);
}

#[tokio::test]
async fn naming_the_source_language_plans_a_create_every_run() {
    let env = Env::new("plan-source");
    env.source("en");
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("en", "Game", "A game")]),
    );
    let project = json!({
        "languages": {"en": {}},
        "translations": {"en": {"name": "Game"}}
    });
    let found = run_plan(&env, project, &State::new()).await;
    // The list leaves the source language out, so it never exists: the plan says create.
    assert_eq!(resource(&found, "languages.en").action, Action::Create);
    let translation = resource(&found, "translations.en");
    assert_eq!(translation.action, Action::Create);
    assert_eq!(translation.changes.len(), 1);
    assert_eq!(translation.changes[0].name, "name");
}

#[tokio::test]
async fn the_list_decides_existence_even_when_state_binds_the_item() {
    let env = Env::new("plan-bound-gone");
    env.source("en");
    env.route(
        Method::Get,
        LANGUAGES,
        200,
        supported(vec![language_row("en", "Language", "English")]),
    );
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("en", "Game", "A game")]),
    );
    // State says `es` was added, and Roblox no longer lists it: it is created again.
    let state = bound(&[("languages.es", "es"), ("translations.es", "es")]);
    let project = json!({
        "languages": {"es": {}},
        "translations": {"es": {"name": "Juego", "description": "Un juego"}}
    });
    let found = run_plan(&env, project, &state).await;
    assert_eq!(resource(&found, "languages.es").action, Action::Create);
    let translation = resource(&found, "translations.es");
    assert_eq!(translation.action, Action::Create);
    assert!(translation.skipped.is_empty(), "{:?}", translation.skipped);
}

#[tokio::test]
async fn a_translation_that_differs_is_an_update_of_that_property() {
    let env = Env::new("plan-update");
    env.source("en");
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![
            row("en", "Game", "A game"),
            row("es", "Juego", "Viejo"),
        ]),
    );
    let project = json!({"translations": {"es": {"name": "Juego", "description": "Nuevo"}}});
    let found = run_plan(&env, project, &State::new()).await;
    let translation = resource(&found, "translations.es");
    assert_eq!(translation.action, Action::Update);
    assert_eq!(translation.changes.len(), 1);
    assert_eq!(translation.changes[0].name, "description");
    assert_eq!(translation.changes[0].from, Some(json!("Viejo")));
    assert_eq!(translation.changes[0].to, json!("Nuevo"));
}

#[tokio::test]
async fn a_source_language_that_cannot_be_read_leaves_both_kinds_unread_with_a_reason() {
    let env = Env::new("plan-403");
    env.route(
        Method::Get,
        SOURCE,
        403,
        json!({"errors": [{"code": 0, "message": "no scope"}]}),
    );
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(Method::Get, NAMES, 200, rows(vec![row("es", "Juego", "x")]));
    let project = json!({
        "languages": {"es": {}, "fr": {}},
        "translations": {"es": {"name": "Juego"}}
    });
    let found = run_plan(&env, project, &State::new()).await;
    // Nothing is taken to exist or to be missing, and nothing is to be written.
    assert!(!found.has_changes(), "{:?}", found.resources);
    for address in ["languages.es", "languages.fr", "translations.es"] {
        let one = resource(&found, address);
        assert_eq!(one.action, Action::None, "{address}");
        assert_eq!(one.skipped.len(), 1, "{address}: {:?}", one.skipped);
        let reason = &one.skipped[0].reason;
        assert!(reason.contains("`language`"), "{address}: {reason}");
        assert!(reason.contains("403"), "{address}: {reason}");
    }
    assert_eq!(resource(&found, "languages.es").skipped[0].name, "(list)");
    assert_eq!(resource(&found, "translations.es").skipped[0].name, "name");
    assert_eq!(env.gets(LANGUAGES), 0);
    assert_eq!(env.gets(NAMES), 0);
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn listing_with_a_source_language_that_cannot_be_read_fails_with_a_reason() {
    let env = Env::new("list-403");
    env.route(
        Method::Get,
        SOURCE,
        403,
        json!({"errors": [{"code": 0, "message": "no scope"}]}),
    );
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    let definition = definition("language");
    let context = ReadContext {
        experience_id: "100",
        parent_id: Some("100"),
    };
    let mut warnings = rbx_web::lenient::Warnings::new();
    let ctx = read_context_full(&env.client, &definition, None, &context, &mut warnings).await;
    let error = list_items(&env.client, &definition, &context, &ctx, &mut warnings)
        .await
        .unwrap_err();
    let EngineError::List { kind, message } = error else {
        panic!("expected a list error");
    };
    assert_eq!(kind, "language");
    assert!(message.contains("context value `language`"), "{message}");
    assert!(message.contains("403"), "{message}");
    assert_eq!(env.gets(LANGUAGES), 0);
}

// ----------------------------------------------------------------- apply

#[tokio::test]
async fn a_language_that_is_not_listed_is_added_with_one_patch() {
    let env = Env::new("apply-add");
    env.source("en");
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(Method::Patch, LANGUAGES, 200, json!({}));
    let applied = run_apply(
        &env,
        json!({"languages": {"es": {}, "fr": {}}}),
        State::new(),
    )
    .await;
    env.assert_writes(&[(
        Method::Patch,
        LANGUAGES,
        json!([{"languageCode": "fr", "languageCodeType": "Language"}]),
    )]);
    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Created);
    assert_eq!(fr.id.as_deref(), Some("fr"));
    assert!(fr.error.is_none());
    assert_eq!(applied.state.resource("languages.fr").unwrap().id, "fr");
    assert!(applied.state.resource("languages.es").is_none());
    assert_eq!(result(&applied, "languages.es").outcome, Outcome::Unchanged);
}

#[tokio::test]
async fn a_language_taken_out_of_the_project_is_deleted_with_one_patch() {
    let env = Env::new("apply-remove");
    env.source("en");
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(Method::Patch, LANGUAGES, 200, json!({}));
    let applied = run_apply(&env, json!({}), bound(&[("languages.es", "es")])).await;
    env.assert_writes(&[(
        Method::Patch,
        LANGUAGES,
        json!([{"languageCode": "es", "languageCodeType": "Language", "delete": true}]),
    )]);
    let es = result(&applied, "languages.es");
    assert_eq!(es.outcome, Outcome::Removed);
    assert!(applied.state.resource("languages.es").is_none());
}

#[tokio::test]
async fn a_changed_description_alone_sends_only_its_element() {
    let env = Env::new("apply-description");
    env.source("en");
    env.names_then(
        rows(vec![
            row("en", "Game", "A game"),
            row("es", "Juego", "Viejo"),
        ]),
        rows(vec![
            row("en", "Game", "A game"),
            row("es", "Juego", "Nuevo"),
        ]),
    );
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let project = json!({"translations": {"es": {"name": "Juego", "description": "Nuevo"}}});
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[(
        Method::Patch,
        NAMES,
        json!({"data": [description_element("Nuevo")]}),
    )]);
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Updated);
    assert_eq!(es.written, ["description"]);
    assert!(es.unconfirmed.is_empty(), "{:?}", es.unconfirmed);
    assert!(es.error.is_none());
    // An item named by the project is recorded when it is first written.
    assert_eq!(applied.state.resource("translations.es").unwrap().id, "es");
}

#[tokio::test]
async fn a_changed_name_alone_sends_only_its_element() {
    let env = Env::new("apply-name");
    env.source("en");
    env.names_then(
        rows(vec![row("es", "Viejo", "Un juego")]),
        rows(vec![row("es", "Juego", "Un juego")]),
    );
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let project = json!({"translations": {"es": {"name": "Juego", "description": "Un juego"}}});
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[(
        Method::Patch,
        NAMES,
        json!({"data": [name_element("Juego")]}),
    )]);
    let es = result(&applied, "translations.es");
    assert_eq!(es.written, ["name"]);
    assert!(es.unconfirmed.is_empty(), "{:?}", es.unconfirmed);
}

#[tokio::test]
async fn both_changed_are_two_calls_name_first() {
    let env = Env::new("apply-both");
    env.source("en");
    env.names_then(
        rows(vec![row("es", "Viejo", "Viejo")]),
        rows(vec![row("es", "Juego", "Un juego")]),
    );
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let project = json!({"translations": {"es": {"description": "Un juego", "name": "Juego"}}});
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[
        (
            Method::Patch,
            NAMES,
            json!({"data": [name_element("Juego")]}),
        ),
        (
            Method::Patch,
            NAMES,
            json!({"data": [description_element("Un juego")]}),
        ),
    ]);
    assert_no_duplicate_codes(&env);
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Updated);
    assert_eq!(es.written, ["name", "description"]);
    assert!(es.unconfirmed.is_empty(), "{:?}", es.unconfirmed);
}

#[tokio::test]
async fn a_translation_for_a_language_with_no_row_is_a_create_then_the_description() {
    let env = Env::new("apply-create");
    env.source("en");
    env.names_then(
        rows(vec![row("en", "Game", "A game")]),
        rows(vec![
            row("en", "Game", "A game"),
            row("es", "Juego", "Un juego"),
        ]),
    );
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let project = json!({"translations": {"es": {"name": "Juego", "description": "Un juego"}}});
    let applied = run_apply(&env, project, State::new()).await;
    // The create sets the name, and the description is written after it, in a call of its own.
    env.assert_writes(&[
        (
            Method::Patch,
            NAMES,
            json!({"data": [name_element("Juego")]}),
        ),
        (
            Method::Patch,
            NAMES,
            json!({"data": [description_element("Un juego")]}),
        ),
    ]);
    assert_no_duplicate_codes(&env);
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Created);
    assert_eq!(es.id.as_deref(), Some("es"));
    assert_eq!(es.written, ["name", "description"]);
    assert!(es.unconfirmed.is_empty(), "{:?}", es.unconfirmed);
    assert_eq!(applied.state.resource("translations.es").unwrap().id, "es");
}

#[tokio::test]
async fn a_new_translation_with_only_a_description_sends_only_that_element() {
    let env = Env::new("apply-create-description");
    env.source("en");
    env.names_then(
        rows(vec![row("en", "Game", "A game")]),
        rows(vec![row("en", "Game", "A game"), row("es", "", "Un juego")]),
    );
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let project = json!({"translations": {"es": {"description": "Un juego"}}});
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[(
        Method::Patch,
        NAMES,
        json!({"data": [description_element("Un juego")]}),
    )]);
    assert_no_duplicate_codes(&env);
    let es = result(&applied, "translations.es");
    // No create is sent, and the item is still reported as created and bound.
    assert_eq!(es.outcome, Outcome::Created);
    assert_eq!(es.id.as_deref(), Some("es"));
    assert_eq!(es.written, ["description"]);
    assert_eq!(applied.state.resource("translations.es").unwrap().id, "es");
}

#[tokio::test]
async fn a_failure_on_the_description_call_counts_the_name_as_written_and_not_the_description() {
    let env = Env::new("apply-second-call-fails");
    env.source("en");
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("es", "Viejo", "Viejo")]),
    );
    env.transport.route_json_times(
        Method::Patch,
        NAMES,
        200,
        json!({"failedOperations": []}),
        1,
    );
    env.route(
        Method::Patch,
        NAMES,
        200,
        json!({"failedOperations": [{"languageCode": "es", "updateType": "Description"}]}),
    );
    let project = json!({"translations": {"es": {"name": "Juego", "description": "Un juego"}}});
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[
        (
            Method::Patch,
            NAMES,
            json!({"data": [name_element("Juego")]}),
        ),
        (
            Method::Patch,
            NAMES,
            json!({"data": [description_element("Un juego")]}),
        ),
    ]);
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Failed);
    assert_eq!(es.written, ["name"]);
    assert!(es.error.as_deref().unwrap().contains("reported a failure"));
}

#[tokio::test]
async fn a_translation_with_nothing_set_is_skipped_and_says_what_to_set() {
    let env = Env::new("plan-empty-translation");
    env.source("en");
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("en", "Game", "A game")]),
    );
    let project = json!({"translations": {"es": {}}});
    let found = run_plan(&env, project.clone(), &State::new()).await;
    let es = resource(&found, "translations.es");
    assert_eq!(es.action, Action::None);
    assert_eq!(es.skipped.len(), 1);
    assert_eq!(
        es.skipped[0].reason,
        "nothing to write: set name or description"
    );
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[]);
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Unchanged);
    assert_eq!(
        es.skipped[0].reason,
        "nothing to write: set name or description"
    );
    assert!(applied.state.resource("translations.es").is_none());
}

#[tokio::test]
async fn a_failed_operation_makes_the_resource_failed_and_nothing_is_written() {
    let env = Env::new("apply-failed");
    env.source("en");
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("es", "Juego", "Viejo")]),
    );
    env.route(
        Method::Patch,
        NAMES,
        200,
        json!({"failedOperations": [{"languageCode": "es", "updateType": "Description"}]}),
    );
    let project = json!({"translations": {"es": {"name": "Juego", "description": "Nuevo"}}});
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[(
        Method::Patch,
        NAMES,
        json!({"data": [description_element("Nuevo")]}),
    )]);
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Failed);
    let error = es.error.as_deref().unwrap();
    assert!(error.contains("reported a failure"), "{error}");
    assert!(
        error.contains("failedOperations") || error.contains("Description"),
        "{error}"
    );
    assert!(error.contains(r#""updateType":"Description""#), "{error}");
    assert!(es.written.is_empty(), "{:?}", es.written);
    assert!(!applied.report.succeeded());
    // Nothing was read back: nothing was written.
    assert_eq!(env.gets(NAMES), 1);
}

#[tokio::test]
async fn a_failed_operation_on_a_create_binds_nothing() {
    let env = Env::new("apply-failed-create");
    env.source("en");
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("en", "Game", "A game")]),
    );
    env.route(
        Method::Patch,
        NAMES,
        200,
        json!({"failedOperations": [{"languageCode": "es", "updateType": "Name"}]}),
    );
    let project = json!({"translations": {"es": {"name": "Juego"}}});
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[(
        Method::Patch,
        NAMES,
        json!({"data": [name_element("Juego")]}),
    )]);
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Failed);
    assert!(es.written.is_empty());
    assert!(applied.state.resource("translations.es").is_none());
}

#[tokio::test]
async fn removing_a_translation_blanks_both_values_in_two_calls() {
    let env = Env::new("apply-remove-translation");
    env.source("en");
    env.route(Method::Get, NAMES, 200, rows(vec![row("es", "", "")]));
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let applied = run_apply(&env, json!({}), bound(&[("translations.es", "es")])).await;
    env.assert_writes(&[
        (Method::Patch, NAMES, json!({"data": [name_element("")]})),
        (
            Method::Patch,
            NAMES,
            json!({"data": [description_element("")]}),
        ),
    ]);
    assert_no_duplicate_codes(&env);
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Removed);
    assert!(es.unconfirmed.is_empty(), "{:?}", es.unconfirmed);
    assert!(applied.state.resource("translations.es").is_none());
}

#[tokio::test]
async fn one_apply_adds_the_language_before_its_translation() {
    let env = Env::new("apply-order");
    env.source("en");
    env.route(
        Method::Get,
        LANGUAGES,
        200,
        supported(vec![language_row("en", "Language", "English")]),
    );
    env.names_then(
        rows(vec![row("en", "Game", "A game")]),
        rows(vec![
            row("en", "Game", "A game"),
            row("fr", "Jeu", "Un jeu"),
        ]),
    );
    env.route(Method::Patch, LANGUAGES, 200, json!({}));
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let project = json!({
        "translations": {"fr": {"name": "Jeu", "description": "Un jeu"}},
        "languages": {"fr": {}}
    });
    let applied = run_apply(&env, project, State::new()).await;
    // The sections are written in the other order: the kinds run in the order of the built-in list.
    let french = |update: &str, field: &str, text: &str| json!({"languageCode": "fr", "updateType": update, field: text});
    env.assert_writes(&[
        (
            Method::Patch,
            LANGUAGES,
            json!([{"languageCode": "fr", "languageCodeType": "Language"}]),
        ),
        (
            Method::Patch,
            NAMES,
            json!({"data": [french("Name", "name", "Jeu")]}),
        ),
        (
            Method::Patch,
            NAMES,
            json!({"data": [french("Description", "description", "Un jeu")]}),
        ),
    ]);
    assert_no_duplicate_codes(&env);
    let order: Vec<&str> = applied
        .report
        .resources
        .iter()
        .map(|r| r.address.as_str())
        .collect();
    assert_eq!(order, ["languages.fr", "translations.fr"]);
    assert_eq!(result(&applied, "languages.fr").outcome, Outcome::Created);
    assert_eq!(
        result(&applied, "translations.fr").outcome,
        Outcome::Created
    );
}

#[tokio::test]
async fn the_source_language_is_not_found_again_when_apply_reads_back() {
    // The project names the source language: it is created on every run, since the list never has
    // it, and the read back cannot see it.
    let env = Env::new("apply-source-readback");
    env.source("en");
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("en", "Game", "A game")]),
    );
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let project = json!({"translations": {"en": {"name": "Game"}}});
    let applied = run_apply(&env, project, State::new()).await;
    let en = result(&applied, "translations.en");
    assert_eq!(en.outcome, Outcome::Created);
    assert_eq!(en.unconfirmed.len(), 1);
    assert_eq!(en.unconfirmed[0].name, "name");
    assert!(
        en.unconfirmed[0].reason.contains("no longer has it"),
        "{:?}",
        en.unconfirmed
    );
    let sent = env.writes();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        body_of(&sent[0]),
        &json!({"data": [{"languageCode": "en", "updateType": "Name", "name": "Game"}]})
    );
}

#[tokio::test]
async fn nothing_to_do_makes_no_write_and_no_second_list() {
    let env = Env::new("apply-nothing");
    env.source("en");
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("es", "Juego", "Un juego")]),
    );
    let project = json!({
        "languages": {"es": {}},
        "translations": {"es": {"name": "Juego", "description": "Un juego"}}
    });
    let applied = run_apply(&env, project, State::new()).await;
    assert!(applied.report.succeeded());
    assert!(
        applied
            .report
            .resources
            .iter()
            .all(|r| r.outcome == Outcome::Unchanged)
    );
    assert!(env.writes().is_empty());
    env.assert_matched();
}

// ------------------------------------------------- the three automatic translation settings

const SETTING_PATCH: &str = "supported-languages/games/100/languages";

/// The three settings and where each is written.
const SETTINGS: [(&str, &str); 3] = [
    ("automaticTranslation", "automatic-translation-status"),
    ("imageTranslation", "image-translation-status"),
    (
        "nameTranslation",
        "universe-display-info-automatic-translation-settings",
    ),
];

/// Routes for the writes of one language's settings. They go before the route for `LANGUAGES`,
/// which these URLs contain.
fn route_setting_writes(env: &Env, code: &str) {
    for (_, tail) in SETTINGS {
        env.route(
            Method::Patch,
            &format!("{SETTING_PATCH}/{code}/{tail}"),
            200,
            json!({}),
        );
    }
}

async fn import_languages(env: &Env, state: &State) -> crate::import::ImportResult {
    let definitions = kinds();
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
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn import_reads_each_languages_settings_from_two_requests_and_a_second_plan_is_clean() {
    let env = Env::new("settings-import");
    env.source("en");
    env.settings(
        translation_rows(vec![
            translation_row("es", true, false),
            translation_row("fr", false, true),
        ]),
        display_rows(vec![display_row("es", false), display_row("fr", true)]),
    );
    env.route(
        Method::Get,
        LANGUAGES,
        200,
        supported(vec![
            language_row("en", "Language", "English"),
            language_row("es", "Language", "Spanish"),
            language_row("fr", "Language", "French"),
        ]),
    );
    env.route(
        Method::Get,
        NAMES,
        200,
        rows(vec![row("en", "Game", "A game")]),
    );
    let imported = import_languages(&env, &State::new()).await;
    assert_eq!(
        imported.sections.get("languages"),
        Some(&json!({
            "es": {
                "automaticTranslation": true,
                "imageTranslation": false,
                "nameTranslation": false
            },
            "fr": {
                "automaticTranslation": false,
                "imageTranslation": true,
                "nameTranslation": true
            }
        }))
    );
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    // Two languages, and one request for each of the two lists.
    assert_eq!(env.gets_at(TRANSLATION_LIST), 1);
    assert_eq!(env.gets_at(DISPLAY_LIST), 1);
    assert_eq!(env.gets_at("supported-languages/games/100"), 1);
    assert!(env.writes().is_empty());
    env.assert_matched();

    let second = run_plan(
        &env,
        Value::Object(imported.sections.clone()),
        &State::new(),
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
    // The plan asked for each list once more, however many languages the project names.
    assert_eq!(env.gets_at(TRANSLATION_LIST), 2);
    assert_eq!(env.gets_at(DISPLAY_LIST), 2);
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn a_changed_setting_is_one_patch_whose_body_is_the_value_by_itself() {
    for (property, tail) in SETTINGS {
        for desired in [true, false] {
            let env = Env::new("settings-apply");
            env.source("en");
            // The plan sees the opposite of what the project says. The read after the write sees it.
            let live = |value: bool| -> (Value, Value) {
                (
                    translation_rows(vec![translation_row(
                        "es",
                        property == "automaticTranslation" && value,
                        property == "imageTranslation" && value,
                    )]),
                    display_rows(vec![display_row(
                        "es",
                        property == "nameTranslation" && value,
                    )]),
                )
            };
            env.settings_then(live(!desired), live(desired));
            route_setting_writes(&env, "es");
            env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
            let project = json!({"languages": {"es": {property: desired}}});
            let applied = run_apply(&env, project, State::new()).await;
            env.assert_writes(&[(
                Method::Patch,
                &format!("{SETTING_PATCH}/es/{tail}"),
                json!(desired),
            )]);
            // The body is the value by itself, as the bytes `true` or `false`.
            let sent = env.writes();
            assert_eq!(
                serde_json::to_string(body_of(&sent[0])).unwrap(),
                desired.to_string()
            );
            let es = result(&applied, "languages.es");
            assert_eq!(es.outcome, Outcome::Updated, "{property} {desired}");
            assert_eq!(es.written, [property]);
            assert!(es.unconfirmed.is_empty(), "{:?}", es.unconfirmed);
            assert!(es.error.is_none());
            assert!(applied.report.succeeded());
        }
    }
}

#[tokio::test]
async fn a_setting_already_as_the_project_says_makes_no_write() {
    let env = Env::new("settings-same");
    env.source("en");
    env.settings(
        translation_rows(vec![translation_row("es", true, false)]),
        display_rows(vec![display_row("es", true)]),
    );
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    let project = json!({"languages": {"es": {
        "automaticTranslation": true, "imageTranslation": false, "nameTranslation": true
    }}});
    let found = run_plan(&env, project, &State::new()).await;
    assert!(!found.has_changes(), "{:?}", found.resources);
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_language_with_a_setting_is_created_and_then_the_setting_is_written() {
    let env = Env::new("settings-create");
    env.source("en");
    // `fr` has no row when the plan reads, and one after it is added.
    env.settings_then(
        (
            translation_rows(vec![translation_row("es", false, false)]),
            display_rows(vec![display_row("es", false)]),
        ),
        (
            translation_rows(vec![
                translation_row("es", false, false),
                translation_row("fr", true, false),
            ]),
            display_rows(vec![display_row("es", false), display_row("fr", true)]),
        ),
    );
    route_setting_writes(&env, "fr");
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(Method::Patch, LANGUAGES, 200, json!({}));
    let project = json!({"languages": {"fr": {
        "automaticTranslation": true, "nameTranslation": true
    }}});
    let applied = run_apply(&env, project, State::new()).await;
    // The create first, then each setting's own call, in the order the definition writes them.
    env.assert_writes(&[
        (
            Method::Patch,
            "supported-languages/games/100",
            json!([{"languageCode": "fr", "languageCodeType": "Language"}]),
        ),
        (
            Method::Patch,
            &format!("{SETTING_PATCH}/fr/automatic-translation-status"),
            json!(true),
        ),
        (
            Method::Patch,
            &format!("{SETTING_PATCH}/fr/universe-display-info-automatic-translation-settings"),
            json!(true),
        ),
    ]);
    let writes = env.writes();
    assert!(
        writes[0].url.ends_with("supported-languages/games/100"),
        "{}",
        writes[0].url
    );
    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Created);
    assert_eq!(fr.written, ["automaticTranslation", "nameTranslation"]);
    assert!(fr.unconfirmed.is_empty(), "{:?}", fr.unconfirmed);
    assert!(fr.error.is_none());
    assert_eq!(applied.state.resource("languages.fr").unwrap().id, "fr");
}

#[tokio::test]
async fn a_language_that_has_no_row_in_a_list_cannot_be_compared_for_that_setting() {
    let env = Env::new("settings-no-row");
    env.source("en");
    // `es` is supported and has a row in the first list but none in the second.
    env.settings(
        translation_rows(vec![translation_row("es", false, false)]),
        display_rows(vec![display_row("fr", true)]),
    );
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    // When the project sets it, the setting is skipped, with the reason and a warning that names
    // the field. It is not a change, and nothing is written.
    let found = run_plan(
        &env,
        json!({"languages": {"es": {"nameTranslation": true, "automaticTranslation": false}}}),
        &State::new(),
    )
    .await;
    let es = resource(&found, "languages.es");
    assert_eq!(es.action, Action::None);
    assert_eq!(es.skipped.len(), 1, "{:?}", es.skipped);
    assert_eq!(es.skipped[0].name, "nameTranslation");
    assert_eq!(
        es.skipped[0].reason,
        "the live value could not be read: no element of /data has languageCode es"
    );
    assert!(
        found.warnings.iter().any(|w| w.found == "no such field"
            && w.pointer
                == "/data/[languageCode=$id]/isUniverseDisplayInfoAutomaticTranslationEnabled"),
        "{:?}",
        found.warnings
    );
    assert!(env.writes().is_empty());
    // When the project does not set it, the source is not read at all and nothing is printed.
    let quiet = Env::new("settings-no-row-quiet");
    quiet.source("en");
    quiet.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    let found = run_plan(&quiet, json!({"languages": {"es": {}}}), &State::new()).await;
    assert!(found.warnings.is_empty(), "{:?}", found.warnings);
    assert!(found.resources.iter().all(|r| r.skipped.is_empty()));
    assert_eq!(quiet.gets_at(TRANSLATION_LIST), 0);
    assert_eq!(quiet.gets_at(DISPLAY_LIST), 0);
}

#[tokio::test]
async fn without_the_scope_the_settings_are_skipped_with_a_reason_and_the_language_is_still_planned()
 {
    let env = Env::new("settings-403");
    env.source("en");
    for fragment in [TRANSLATION_LIST, DISPLAY_LIST] {
        env.route(
            Method::Get,
            fragment,
            403,
            json!({"errors": [{"code": 0, "message": "no scope"}]}),
        );
    }
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    let project = json!({"languages": {
        "es": {"automaticTranslation": true, "nameTranslation": true},
        "fr": {"imageTranslation": true},
        "de": {}
    }});
    let found = run_plan(&env, project, &State::new()).await;
    // Each list was asked for once, whatever the number of languages that read from it: with the
    // key, which was refused, and then with the cookie, which was refused too.
    assert_eq!(env.gets_at(TRANSLATION_LIST), 2);
    assert_eq!(env.gets_at(DISPLAY_LIST), 2);
    // The language that is there is left alone, with its settings skipped for the reason.
    let es = resource(&found, "languages.es");
    assert_eq!(es.action, Action::None);
    let names: Vec<&str> = es.skipped.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["automaticTranslation", "nameTranslation"]);
    assert!(es.skipped.iter().all(|s| s.reason.contains("403")));
    // The languages that are not there are created. The setting of the new one is not compared:
    // there is nothing live to compare it with.
    assert_eq!(resource(&found, "languages.fr").action, Action::Create);
    assert_eq!(resource(&found, "languages.de").action, Action::Create);
    assert!(resource(&found, "languages.de").skipped.is_empty());
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn without_the_scope_an_apply_still_creates_the_language_and_cannot_confirm_the_setting() {
    let env = Env::new("settings-403-apply");
    env.source("en");
    for fragment in [TRANSLATION_LIST, DISPLAY_LIST] {
        env.route(
            Method::Get,
            fragment,
            403,
            json!({"errors": [{"code": 0, "message": "no scope"}]}),
        );
    }
    route_setting_writes(&env, "fr");
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(Method::Patch, LANGUAGES, 200, json!({}));
    let project = json!({"languages": {
        "es": {"automaticTranslation": true},
        "fr": {"imageTranslation": true}
    }});
    let applied = run_apply(&env, project, State::new()).await;
    env.assert_writes(&[
        (
            Method::Patch,
            "supported-languages/games/100",
            json!([{"languageCode": "fr", "languageCodeType": "Language"}]),
        ),
        (
            Method::Patch,
            &format!("{SETTING_PATCH}/fr/image-translation-status"),
            json!(true),
        ),
    ]);
    // `es` was not touched: its setting could not be compared.
    let es = result(&applied, "languages.es");
    assert_eq!(es.outcome, Outcome::Unchanged);
    assert!(es.written.is_empty());
    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Created);
    assert_eq!(fr.written, ["imageTranslation"]);
    // The read after the write is refused too, so the setting is written and not confirmed.
    assert_eq!(fr.unconfirmed.len(), 1, "{:?}", fr.unconfirmed);
    assert!(fr.unconfirmed[0].reason.contains("403"));
}

#[tokio::test]
async fn the_list_of_supported_languages_alone_decides_whether_a_language_exists() {
    // Both lists have a row for `fr`, but the list of supported languages does not: it is created.
    let env = Env::new("settings-existence");
    env.source("en");
    env.settings(
        translation_rows(vec![translation_row("fr", true, true)]),
        display_rows(vec![display_row("fr", true)]),
    );
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    let found = run_plan(
        &env,
        json!({"languages": {"fr": {"automaticTranslation": true}}}),
        &State::new(),
    )
    .await;
    assert_eq!(resource(&found, "languages.fr").action, Action::Create);
    // And a language the list has is there even though neither list has a row for it.
    let env = Env::new("settings-existence-2");
    env.source("en");
    env.settings(translation_rows(vec![]), display_rows(vec![]));
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    let found = run_plan(&env, json!({"languages": {"es": {}}}), &State::new()).await;
    assert_eq!(resource(&found, "languages.es").action, Action::None);
}

// ------------------------------------------------- a create is confirmed by the list

/// The list of supported languages: English, Spanish and, when asked, French.
fn with_french() -> Value {
    supported(vec![
        language_row("en", "Language", "English"),
        language_row("es", "Language", "Spanish"),
        language_row("fr", "Language", "French"),
    ])
}

/// The plan sees `english_and_spanish`; every later request sees `later`.
fn list_then(env: &Env, later: Value) {
    env.transport
        .route_json_times(Method::Get, LANGUAGES, 200, english_and_spanish(), 1);
    env.route(Method::Get, LANGUAGES, 200, later);
}

const CREATE_FR: &str = "supported-languages/games/100";

fn create_fr_body() -> Value {
    json!([{"languageCode": "fr", "languageCodeType": "Language"}])
}

#[tokio::test]
async fn a_language_with_no_setting_is_confirmed_by_reading_the_list_again() {
    let env = Env::new("create-confirmed");
    env.source("en");
    list_then(&env, with_french());
    env.route(Method::Patch, LANGUAGES, 200, json!({}));
    let applied = run_apply(&env, json!({"languages": {"fr": {}}}), State::new()).await;
    env.assert_writes(&[(Method::Patch, CREATE_FR, create_fr_body())]);
    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Created);
    assert!(fr.unconfirmed.is_empty(), "{:?}", fr.unconfirmed);
    // The plan listed once and the confirmation listed once more.
    assert_eq!(env.gets_at("supported-languages/games/100"), 2);
    assert_eq!(applied.state.resource("languages.fr").unwrap().id, "fr");
}

#[tokio::test]
async fn a_language_the_list_does_not_have_yet_is_created_and_unconfirmed() {
    let env = Env::new("create-not-listed");
    env.source("en");
    list_then(&env, english_and_spanish());
    env.route(Method::Patch, LANGUAGES, 200, json!({}));
    let applied = run_apply(&env, json!({"languages": {"fr": {}}}), State::new()).await;
    env.assert_writes(&[(Method::Patch, CREATE_FR, create_fr_body())]);
    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Created);
    assert_eq!(fr.unconfirmed.len(), 1, "{:?}", fr.unconfirmed);
    assert_eq!(
        fr.unconfirmed[0].reason,
        "Roblox's list does not have it yet"
    );
    // It stays bound: the next plan shows what is true.
    assert_eq!(applied.state.resource("languages.fr").unwrap().id, "fr");
}

#[tokio::test]
async fn a_list_that_cannot_be_read_after_a_create_gives_its_reason() {
    let env = Env::new("create-list-fails");
    env.source("en");
    env.transport
        .route_json_times(Method::Get, LANGUAGES, 200, english_and_spanish(), 1);
    env.route(
        Method::Get,
        LANGUAGES,
        500,
        json!({"errors": [{"code": 0, "message": "down"}]}),
    );
    env.route(Method::Patch, LANGUAGES, 200, json!({}));
    let applied = run_apply(&env, json!({"languages": {"fr": {}}}), State::new()).await;
    env.assert_writes(&[(Method::Patch, CREATE_FR, create_fr_body())]);
    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Created);
    assert_eq!(fr.unconfirmed.len(), 1, "{:?}", fr.unconfirmed);
    assert!(
        fr.unconfirmed[0].reason.contains("500"),
        "{:?}",
        fr.unconfirmed
    );
    assert_eq!(applied.state.resource("languages.fr").unwrap().id, "fr");
}

#[tokio::test]
async fn a_language_created_with_a_setting_does_not_list_the_languages_again() {
    let env = Env::new("create-with-setting-one-list");
    env.source("en");
    env.settings_then(
        (
            translation_rows(vec![translation_row("es", false, false)]),
            display_rows(vec![display_row("es", false)]),
        ),
        (
            translation_rows(vec![
                translation_row("es", false, false),
                translation_row("fr", true, false),
            ]),
            display_rows(vec![display_row("es", false), display_row("fr", false)]),
        ),
    );
    route_setting_writes(&env, "fr");
    env.route(Method::Get, LANGUAGES, 200, english_and_spanish());
    env.route(Method::Patch, LANGUAGES, 200, json!({}));
    let applied = run_apply(
        &env,
        json!({"languages": {"fr": {"automaticTranslation": true}}}),
        State::new(),
    )
    .await;
    let fr = result(&applied, "languages.fr");
    assert_eq!(fr.outcome, Outcome::Created);
    assert!(fr.unconfirmed.is_empty(), "{:?}", fr.unconfirmed);
    // Only the plan listed the supported languages: the setting was read back from its own list.
    assert_eq!(env.gets_at("supported-languages/games/100"), 1);
}

// A removal that leaves the item gone from its list is a removal (seen live, step 18).

#[tokio::test]
async fn a_removed_translation_that_roblox_drops_from_its_list_is_removed() {
    let env = Env::new("remove-translation-dropped");
    env.source("en");
    // The removal's plan reads no list; the one read after the writes finds no row.
    env.route(Method::Get, NAMES, 200, rows(vec![]));
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let applied = run_apply(&env, json!({}), bound(&[("translations.es", "es")])).await;
    assert_eq!(env.writes().len(), 2);
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Removed, "{es:?}");
    assert!(es.unconfirmed.is_empty(), "{:?}", es.unconfirmed);
    assert!(
        applied.report.warnings.is_empty(),
        "{:?}",
        applied.report.warnings
    );
    assert!(applied.state.resource("translations.es").is_none());
    // Nothing is offered a second time.
    let again = run_plan(&env, json!({}), &applied.state).await;
    assert!(!again.has_changes(), "{again:?}");
}

#[tokio::test]
async fn a_removed_translation_whose_list_cannot_be_read_afterwards_is_not_removed() {
    let env = Env::new("remove-translation-list-fails");
    env.source("en");
    env.route(Method::Get, NAMES, 500, json!({}));
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let applied = run_apply(&env, json!({}), bound(&[("translations.es", "es")])).await;
    let es = result(&applied, "translations.es");
    assert_ne!(es.outcome, Outcome::Removed, "{es:?}");
    assert!(!es.unconfirmed.is_empty(), "{es:?}");
    assert!(applied.state.resource("translations.es").is_some());
}

#[tokio::test]
async fn an_update_whose_item_vanishes_is_still_unconfirmed_not_removed() {
    let env = Env::new("update-translation-vanishes");
    env.source("en");
    env.names_then(rows(vec![row("es", "Hola", "Un juego")]), rows(vec![]));
    env.route(Method::Patch, NAMES, 200, json!({"failedOperations": []}));
    let project = json!({"translations": {"es": {"name": "Nuevo", "description": "Un juego"}}});
    let applied = run_apply(&env, project, bound(&[("translations.es", "es")])).await;
    let es = result(&applied, "translations.es");
    assert_eq!(es.outcome, Outcome::Updated, "{es:?}");
    assert!(!es.unconfirmed.is_empty(), "{es:?}");
    assert!(applied.state.resource("translations.es").is_some());
}
