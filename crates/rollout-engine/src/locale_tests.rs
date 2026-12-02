//! Tests for the locales an experience supports (`locales`), through the engine, over the built-in
//! definitions: a list that keeps the entries of type Locale and leaves the languages to the
//! `languages` kind, a label that is the code, and one call that adds or removes an entry.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Every test that applies checks that each request that is
//! not a GET is one it expected, with its exact body, and that no request fell outside the routes.
//! Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rollout_http::testing::RoutedTransport;
use rollout_http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{Binding, ImportInput, ImportOptions, ImportResult, apply_to_state, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::reader::{ReadContext, list_items, read_context_full};
use crate::testing::{RoutedClient, definition, routed_client};

const SOURCE: &str = "source-language/games/100";
/// The one list and the one call that changes it. Routes for the two lists with a row for each
/// language go before this one, since their URLs contain it.
const LANGUAGES: &str = "supported-languages/games/100";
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
        .join("../../target/w-engine-locale-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn locales() -> Vec<Definition> {
    vec![definition("locale")]
}

/// The two kinds that share the list, in the order the built-in list has them.
fn both() -> Vec<Definition> {
    vec![definition("language"), definition("locale")]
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

    /// The list holds these rows, whatever the number of requests, and the call that changes it
    /// answers with an empty object.
    fn list(&self, rows: Vec<Value>) {
        self.route(Method::Get, LANGUAGES, 200, supported(rows));
        self.route(Method::Patch, LANGUAGES, 200, json!({}));
    }

    /// The first request for the list is answered with `first`, every later one with `later`.
    fn list_then(&self, first: Vec<Value>, later: Vec<Value>) {
        self.transport
            .route_json_times(Method::Get, LANGUAGES, 200, supported(first), 1);
        self.list(later);
    }

    /// The source language is `code`, and the two lists with a row for each language have one for
    /// `es`.
    fn languages_around(&self, code: &str) {
        self.route(Method::Get, SOURCE, 200, json!({"languageCode": code}));
        self.route(
            Method::Get,
            TRANSLATION_LIST,
            200,
            json!({"data": [{
                "languageCode": "es",
                "isAutomaticTranslationEnabled": false,
                "isImageTranslationEnabled": false
            }]}),
        );
        self.route(
            Method::Get,
            DISPLAY_LIST,
            200,
            json!({"data": [{
                "languageCode": "es",
                "isUniverseDisplayInfoAutomaticTranslationEnabled": false
            }]}),
        );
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
        for (request, (method, suffix, body)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request.url.ends_with(suffix),
                "{} does not end with {suffix}",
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

fn row(code: &str, kind: &str, name: &str) -> Value {
    json!({"languageCode": code, "languageCodeType": kind, "name": name})
}

fn supported(rows: Vec<Value>) -> Value {
    json!({"data": rows})
}

/// What Roblox answers for an experience in English that is offered in Spanish, with the two
/// locales it is offered in too.
fn english_spanish_and_two_locales() -> Vec<Value> {
    vec![
        row("en", "Language", "English"),
        row("es", "Language", "Spanish"),
        row("es_mx", "Locale", "Spanish (Mexico)"),
        row("fr_ca", "Locale", "French (Canada)"),
    ]
}

fn add_locale(code: &str) -> Value {
    json!([{"languageCode": code, "languageCodeType": "Locale"}])
}

fn delete_locale(code: &str) -> Value {
    json!([{"languageCode": code, "languageCodeType": "Locale", "delete": true}])
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_import(env: &Env, definitions: &[Definition], state: &State) -> ImportResult {
    import(
        &env.client,
        &ImportInput {
            definitions,
            universe: "100",
            project_dir: &env.dir,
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

async fn run_plan(env: &Env, definitions: &[Definition], project: Value, state: &State) -> Plan {
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions,
            sections: &sections,
            state,
            universe: "100",
            project_dir: &env.dir,
        },
    )
    .await
    .unwrap()
}

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply(env: &Env, definitions: &[Definition], project: Value, state: State) -> Applied {
    let sections = sections(project);
    let input = ApplyInput {
        definitions,
        sections: &sections,
        universe: "100",
        project_dir: &env.dir,
        options: ApplyOptions {
            allow_purchases: false,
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

fn binding(address: &str, id: &str) -> Binding {
    Binding {
        address: address.to_owned(),
        id: id.to_owned(),
    }
}

// ---------------------------------------------------------------- import

#[tokio::test]
async fn import_names_each_locale_by_its_code_and_leaves_the_languages_alone() {
    let env = Env::new("import");
    env.list(english_spanish_and_two_locales());
    let imported = run_import(&env, &locales(), &State::new()).await;

    // A locale's name is read-only, so a label stands for the item and holds nothing.
    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({"locales": {"es_mx": {}, "fr_ca": {}}})
    );
    assert_eq!(
        imported.bindings,
        [
            binding("locales.es_mx", "es_mx"),
            binding("locales.fr_ca", "fr_ca")
        ]
    );
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert!(imported.files.is_empty());
    assert!(env.writes().is_empty());
    env.assert_matched();
    // One request for the list, and none for the source language: nothing is left out as it.
    assert_eq!(env.gets_at(LANGUAGES), 1);
    assert_eq!(env.gets_at(SOURCE), 0);

    // What import wrote is what a plan finds, once the state has the bindings.
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let second = run_plan(
        &env,
        &locales(),
        Value::Object(imported.sections.clone()),
        &state,
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert_eq!(second.resources.len(), 2);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn import_with_no_locale_has_no_section() {
    let env = Env::new("import-none");
    env.list(vec![
        row("en", "Language", "English"),
        row("es", "Language", "Spanish"),
    ]);
    let imported = run_import(&env, &locales(), &State::new()).await;
    assert!(imported.sections.is_empty(), "{:?}", imported.sections);
    assert!(imported.bindings.is_empty());
    assert!(imported.skipped.is_empty());
}

#[tokio::test]
async fn languages_and_locales_split_one_list_by_type_even_when_a_code_is_in_both() {
    let env = Env::new("import-both");
    env.languages_around("en");
    env.list(vec![
        row("en", "Language", "English"),
        row("es", "Language", "Spanish"),
        row("es", "Locale", "Spanish"),
        row("es_mx", "Locale", "Spanish (Mexico)"),
    ]);
    let imported = run_import(&env, &both(), &State::new()).await;

    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({
            "languages": {"es": {
                "automaticTranslation": false,
                "imageTranslation": false,
                "nameTranslation": false
            }},
            "locales": {"es": {}, "es_mx": {}}
        })
    );
    assert_eq!(
        imported.bindings,
        [
            binding("languages.es", "es"),
            binding("locales.es", "es"),
            binding("locales.es_mx", "es_mx"),
        ]
    );
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    // Each kind lists the list for itself; the source language is read once, for the languages.
    assert_eq!(env.gets_at(LANGUAGES), 2);
    assert_eq!(env.gets_at(SOURCE), 1);
    assert!(env.writes().is_empty());
    env.assert_matched();

    // The plan that follows finds nothing to do in either kind.
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let second = run_plan(
        &env,
        &both(),
        Value::Object(imported.sections.clone()),
        &state,
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    // One language and two locales.
    assert_eq!(second.resources.len(), 3);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
}

#[tokio::test]
async fn each_kind_lists_only_its_own_type_through_the_reader() {
    let env = Env::new("list-both");
    env.languages_around("en");
    env.list(vec![
        row("en", "Language", "English"),
        row("es", "Language", "Spanish"),
        row("es", "Locale", "Spanish"),
        row("es_mx", "Locale", "Spanish (Mexico)"),
    ]);
    let context = ReadContext {
        experience_id: "100",
        parent_id: Some("100"),
    };
    let mut ids = Vec::new();
    for definition in both() {
        let mut warnings = rollout_lenient::Warnings::new();
        let ctx = read_context_full(&env.client, &definition, None, &context, &mut warnings).await;
        let items = list_items(&env.client, &definition, &context, &ctx, &mut warnings)
            .await
            .unwrap();
        ids.push((
            definition.kind.clone(),
            items.into_iter().map(|i| i.id).collect::<Vec<_>>(),
        ));
    }
    assert_eq!(
        ids,
        [
            ("language".to_owned(), vec!["es".to_owned()]),
            (
                "locale".to_owned(),
                vec!["es".to_owned(), "es_mx".to_owned()]
            ),
        ]
    );
}

// ------------------------------------------------------------------ plan

#[tokio::test]
async fn a_locale_in_the_list_is_there_and_one_that_is_not_is_a_create() {
    let env = Env::new("plan");
    env.list(english_spanish_and_two_locales());
    let found = run_plan(
        &env,
        &locales(),
        json!({"locales": {"es_mx": {}, "pt_br": {}}}),
        &State::new(),
    )
    .await;
    let there = resource(&found, "locales.es_mx");
    assert_eq!(there.action, Action::None);
    assert!(there.skipped.is_empty());
    let missing = resource(&found, "locales.pt_br");
    assert_eq!(missing.action, Action::Create);
    assert_eq!(missing.id.as_deref(), Some("pt_br"));
    assert!(missing.changes.is_empty());
    // One read of the list, whatever the number of items, and none of the source language.
    assert_eq!(env.gets_at(LANGUAGES), 1);
    assert_eq!(env.gets_at(SOURCE), 0);
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn a_language_is_not_a_locale_and_the_plan_creates_it_as_one() {
    let env = Env::new("plan-language-code");
    env.list(english_spanish_and_two_locales());
    // `es` is listed as a language, so a locale with that code is not there.
    let found = run_plan(
        &env,
        &locales(),
        json!({"locales": {"es": {}}}),
        &State::new(),
    )
    .await;
    assert_eq!(resource(&found, "locales.es").action, Action::Create);
}

#[tokio::test]
async fn no_locale_is_left_out_as_the_source_language() {
    let env = Env::new("plan-source");
    env.list(vec![
        row("en", "Language", "English"),
        row("en", "Locale", "English"),
    ]);
    let found = run_plan(
        &env,
        &locales(),
        json!({"locales": {"en": {}}}),
        &State::new(),
    )
    .await;
    // The locale with the source language's code is listed like any other, and the source language
    // itself is never read.
    assert_eq!(resource(&found, "locales.en").action, Action::None);
    assert_eq!(env.gets_at(SOURCE), 0);
    env.assert_matched();
}

#[tokio::test]
async fn the_list_decides_existence_even_when_state_binds_the_locale() {
    let env = Env::new("plan-bound-gone");
    env.list(vec![row("en", "Language", "English")]);
    // State says `es_mx` was added, and Roblox no longer lists it: it is created again.
    let state = bound(&[("locales.es_mx", "es_mx")]);
    let found = run_plan(&env, &locales(), json!({"locales": {"es_mx": {}}}), &state).await;
    assert_eq!(resource(&found, "locales.es_mx").action, Action::Create);
}

#[tokio::test]
async fn a_property_of_a_locale_cannot_be_set() {
    let env = Env::new("plan-name");
    env.list(english_spanish_and_two_locales());
    let sections = sections(json!({"locales": {"es_mx": {"name": "Spanish"}}}));
    let error = plan(
        &env.client,
        &PlanInput {
            definitions: &locales(),
            sections: &sections,
            state: &State::new(),
            universe: "100",
            project_dir: &env.dir,
        },
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("read-only"), "{error}");
    assert!(env.writes().is_empty());
}

// ----------------------------------------------------------------- apply

#[tokio::test]
async fn an_apply_adds_one_locale_and_removes_another_with_one_patch_each() {
    let env = Env::new("apply-both");
    // The plan sees the list as it is; the confirmations that follow see it changed.
    env.list_then(
        vec![
            row("en", "Language", "English"),
            row("es_mx", "Locale", "Spanish (Mexico)"),
            row("pt_br", "Locale", "Portuguese (Brazil)"),
        ],
        vec![
            row("en", "Language", "English"),
            row("es_mx", "Locale", "Spanish (Mexico)"),
            row("fr_ca", "Locale", "French (Canada)"),
        ],
    );
    // `pt_br` was added by rollout earlier; the project no longer names it. `es_mx` is named and
    // already there.
    let state = bound(&[("locales.pt_br", "pt_br")]);
    let applied = run_apply(
        &env,
        &locales(),
        json!({"locales": {"es_mx": {}, "fr_ca": {}}}),
        state,
    )
    .await;

    env.assert_writes(&[
        (Method::Patch, LANGUAGES, add_locale("fr_ca")),
        (Method::Patch, LANGUAGES, delete_locale("pt_br")),
    ]);
    let created = result(&applied, "locales.fr_ca");
    assert_eq!(created.outcome, Outcome::Created);
    assert_eq!(created.id.as_deref(), Some("fr_ca"));
    assert!(created.error.is_none(), "{:?}", created.error);
    assert!(created.unconfirmed.is_empty(), "{:?}", created.unconfirmed);
    assert!(created.skipped.is_empty());
    let removed = result(&applied, "locales.pt_br");
    assert_eq!(removed.outcome, Outcome::Removed);
    assert!(removed.error.is_none(), "{:?}", removed.error);
    assert_eq!(
        result(&applied, "locales.es_mx").outcome,
        Outcome::Unchanged
    );
    // The state holds what is there now.
    assert_eq!(applied.state.resource("locales.fr_ca").unwrap().id, "fr_ca");
    assert!(applied.state.resource("locales.pt_br").is_none());
    assert!(applied.state.resource("locales.es_mx").is_none());
    assert!(applied.report.succeeded());
    // Neither call can spend Robux, and neither is skipped for it.
    for request in env.writes() {
        assert_eq!(request.method, Method::Patch);
    }
}

#[tokio::test]
async fn a_locale_that_is_not_listed_is_added_with_a_one_element_list_of_its_type() {
    let env = Env::new("apply-add");
    env.list(english_spanish_and_two_locales());
    let applied = run_apply(
        &env,
        &locales(),
        json!({"locales": {"es_mx": {}, "pt_br": {}}}),
        State::new(),
    )
    .await;
    env.assert_writes(&[(Method::Patch, LANGUAGES, add_locale("pt_br"))]);
    let pt = result(&applied, "locales.pt_br");
    assert_eq!(pt.outcome, Outcome::Created);
    assert_eq!(pt.id.as_deref(), Some("pt_br"));
    // The list never shows it, so the create is reported and not confirmed.
    assert_eq!(pt.unconfirmed.len(), 1, "{:?}", pt.unconfirmed);
    assert_eq!(pt.unconfirmed[0].name, "(list)");
    assert_eq!(
        pt.unconfirmed[0].reason,
        "Roblox's list does not have it yet"
    );
    assert_eq!(applied.state.resource("locales.pt_br").unwrap().id, "pt_br");
    assert_eq!(
        result(&applied, "locales.es_mx").outcome,
        Outcome::Unchanged
    );
}

#[tokio::test]
async fn a_locale_taken_out_of_the_project_is_deleted_and_its_language_is_not() {
    let env = Env::new("apply-remove");
    env.list_then(
        english_spanish_and_two_locales(),
        vec![
            row("en", "Language", "English"),
            row("es", "Language", "Spanish"),
            row("fr_ca", "Locale", "French (Canada)"),
        ],
    );
    // A language and a locale have the same code; only the locale is bound and taken out.
    let state = bound(&[("locales.es_mx", "es_mx")]);
    let applied = run_apply(&env, &locales(), json!({"locales": {"fr_ca": {}}}), state).await;
    env.assert_writes(&[(Method::Patch, LANGUAGES, delete_locale("es_mx"))]);
    let es = result(&applied, "locales.es_mx");
    assert_eq!(es.outcome, Outcome::Removed);
    assert!(applied.state.resource("locales.es_mx").is_none());
    assert_eq!(
        result(&applied, "locales.fr_ca").outcome,
        Outcome::Unchanged
    );
}

#[tokio::test]
async fn a_failed_call_is_reported_and_the_state_keeps_what_was_not_done() {
    let env = Env::new("apply-failed");
    env.route(
        Method::Get,
        LANGUAGES,
        200,
        supported(english_spanish_and_two_locales()),
    );
    env.route(
        Method::Patch,
        LANGUAGES,
        400,
        json!({"errors": [{"code": 22, "message": "Invalid language code"}]}),
    );
    let applied = run_apply(
        &env,
        &locales(),
        json!({"locales": {"es_mx": {}, "xx": {}}}),
        State::new(),
    )
    .await;
    // The call was made once, with the body for the locale, and was refused.
    env.assert_writes(&[(Method::Patch, LANGUAGES, add_locale("xx"))]);
    let failed = result(&applied, "locales.xx");
    assert_eq!(failed.outcome, Outcome::Failed);
    assert!(
        failed
            .error
            .as_deref()
            .unwrap_or("")
            .contains("Invalid language code"),
        "{:?}",
        failed.error
    );
    assert!(applied.state.resource("locales.xx").is_none());
    assert!(!applied.report.succeeded());
}
