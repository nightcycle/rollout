//! Tests for a source that is shared by every item of a kind ("Sources" in `docs/13`): a source
//! whose `params` do not use `$id` is called once for a plan or an import, and its response
//! is taken by every item; a source that uses `$id` is still called for each item; a failure is
//! shared too; and the read that confirms a write calls the source again.
//!
//! Inline definitions over real operations of the embedded spec, a `RoutedTransport`, a
//! `FakeClock` and a `MemoryStore`. Every test that applies checks that each request that is not a
//! GET is one it expected. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, Outcome, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::testing::{RoutedClient, routed_client};

const LANGUAGES: &str = "/v1/supported-languages/games/100";
const SHARED: &str = "/v1/supported-languages/games/100/automatic-translation-status";
const OWN: &str = "/v1/source-language/games/";

/// A kind named by the project. `shared` answers the same for every item. `own` takes the item's
/// ID in its path.
const KIND: &str = r#"
kind: thing
section: things
parent: experience
id: label
list:
  op: GET gameinternationalization/v1/supported-languages/games/{gameId}
  params: { gameId: $experience.id }
  items: /data
  id: /languageCode
read:
  shared:
    op: GET gameinternationalization/v1/supported-languages/games/{gameId}/automatic-translation-status
    params: { gameId: $experience.id }
    optional: true
  own:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $id }
update:
  main:
    op: PATCH gameinternationalization/v1/supported-languages/games/{gameId}/languages/{languageCode}/automatic-translation-status
    params: { gameId: $experience.id, languageCode: $id }
    body: json
properties:
  on:
    type: boolean
    read: shared:/data/[languageCode=$id]/isAutomaticTranslationEnabled
    write: main:/
  mine:
    type: string
    read: own:/languageCode
"#;

fn definitions() -> [Definition; 1] {
    [Definition::from_yaml_str(KIND).unwrap()]
}

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-shared-tests")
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

    /// The URL of a request, without its query.
    fn path(request: &HttpRequest) -> &str {
        request.url.split('?').next().unwrap_or(&request.url)
    }

    /// The GETs whose path ends with `suffix`.
    fn gets(&self, suffix: &str) -> usize {
        self.transport
            .requests()
            .iter()
            .filter(|r| r.method == Method::Get && Self::path(r).ends_with(suffix))
            .count()
    }

    /// The GETs for the `own` source, one for each item.
    fn own(&self) -> Vec<String> {
        self.transport
            .requests()
            .iter()
            .filter(|r| r.method == Method::Get && Self::path(r).contains(OWN))
            .map(|r| {
                Self::path(r)
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect()
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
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
            assert!(Self::path(request).ends_with(suffix), "{}", request.url);
            match request.body.as_ref().unwrap() {
                Body::Json(value) => assert_eq!(value, body, "{}", request.url),
                other => panic!("expected a JSON body, found {other:?}"),
            }
        }
        self.assert_matched();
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

    /// The list says `es`, `fr` and `de` are there, and each item's own source answers.
    fn list_and_items(&self) {
        self.transport
            .route_json(Method::Get, OWN, 200, json!({"languageCode": "en"}));
        self.transport.route_json(
            Method::Get,
            LANGUAGES,
            200,
            json!({"data": [
                {"languageCode": "es"}, {"languageCode": "fr"}, {"languageCode": "de"}
            ]}),
        );
    }
}

fn rows(es: bool, fr: bool) -> Value {
    // `de` has no row.
    json!({"data": [
        {"languageCode": "es", "isAutomaticTranslationEnabled": es},
        {"languageCode": "fr", "isAutomaticTranslationEnabled": fr},
    ]})
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, project: Value) -> Plan {
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions: &definitions(),
            sections: &sections,
            state: &State::new(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

async fn run_import(env: &Env) -> ImportResult {
    let definitions = definitions();
    import(
        &env.client,
        &ImportInput {
            definitions: &definitions,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state: &State::new(),
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap()
}

fn all_three() -> Value {
    json!({"things": {
        "es": {"on": true, "mine": "en"},
        "fr": {"on": true, "mine": "en"},
        "de": {"on": true, "mine": "en"},
    }})
}

// ------------------------------------------------------------------ plan

#[tokio::test]
async fn a_plan_calls_the_shared_source_once_and_the_other_once_for_each_item() {
    let env = Env::new("plan");
    env.transport
        .route_json(Method::Get, SHARED, 200, rows(true, false));
    env.list_and_items();
    let found = run_plan(&env, all_three()).await;
    assert_eq!(env.gets(SHARED), 1);
    assert_eq!(env.gets(LANGUAGES), 1);
    assert_eq!(env.own(), ["es", "fr", "de"]);
    // Each item read its own row of the one response.
    let by = |address: &str| {
        found
            .resources
            .iter()
            .find(|r| r.address == address)
            .unwrap()
    };
    assert_eq!(by("things.es").action, Action::None);
    let fr = by("things.fr");
    assert_eq!(fr.action, Action::Update);
    assert_eq!(fr.changes.len(), 1);
    assert_eq!(fr.changes[0].name, "on");
    assert_eq!(fr.changes[0].from, Some(json!(false)));
    // `de` has no row: its setting is missing, and the others are not affected.
    let de = by("things.de");
    assert_eq!(de.action, Action::None);
    assert_eq!(de.skipped.len(), 1);
    assert_eq!(de.skipped[0].name, "on");
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn a_plan_that_reads_no_property_of_a_source_does_not_call_it() {
    let env = Env::new("plan-unused");
    env.list_and_items();
    // The project sets only `mine`, which reads `own`.
    let project = json!({"things": {"es": {"mine": "en"}, "fr": {"mine": "en"}}});
    let found = run_plan(&env, project).await;
    assert_eq!(env.gets(SHARED), 0);
    assert_eq!(env.own(), ["es", "fr"]);
    assert!(!found.has_changes());
}

#[tokio::test]
async fn a_failed_shared_source_fails_once_and_leaves_every_item_unread() {
    let env = Env::new("plan-failed");
    env.transport.route_json(
        Method::Get,
        SHARED,
        403,
        json!({"errors": [{"code": 0, "message": "no scope"}]}),
    );
    env.list_and_items();
    let found = run_plan(&env, all_three()).await;
    // Once with the key and, since it was refused, once with the cookie; the item reads share them.
    assert_eq!(env.gets(SHARED), 2);
    assert!(!found.has_changes(), "{:?}", found.resources);
    for address in ["things.es", "things.fr", "things.de"] {
        let one = found
            .resources
            .iter()
            .find(|r| r.address == address)
            .unwrap();
        assert_eq!(one.skipped.len(), 1, "{address}: {:?}", one.skipped);
        assert_eq!(one.skipped[0].name, "on");
        assert!(one.skipped[0].reason.contains("403"), "{:?}", one.skipped);
        // The item's other property was still read.
    }
    // The warning does not name an item, so it reads the same for each and is one entry.
    let groups = found.warnings.grouped();
    let failures: Vec<_> = groups
        .iter()
        .filter(|(w, _)| w.pointer == "shared:")
        .collect();
    assert_eq!(failures.len(), 1, "{groups:?}");
    assert!(failures[0].0.found.contains("403"));
    assert_eq!(failures[0].0.context, "read shared");
}

// ------------------------------------------------------------------ import

#[tokio::test]
async fn an_import_calls_the_shared_source_once() {
    let env = Env::new("import");
    env.transport
        .route_json(Method::Get, SHARED, 200, rows(true, false));
    env.list_and_items();
    let imported = run_import(&env).await;
    assert_eq!(env.gets(SHARED), 1);
    assert_eq!(env.own(), ["es", "fr", "de"]);
    let things = imported.sections.get("things").unwrap();
    assert_eq!(things["es"], json!({"on": true, "mine": "en"}));
    assert_eq!(things["fr"], json!({"on": false, "mine": "en"}));
    // No row for `de`: the setting is left out, and the reason is given.
    assert_eq!(things["de"], json!({"mine": "en"}));
    assert!(
        imported
            .skipped
            .iter()
            .any(|s| s.address == "things.de" && s.property.as_deref() == Some("on")),
        "{:?}",
        imported.skipped
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn an_import_shares_a_failure_of_the_shared_source() {
    let env = Env::new("import-failed");
    env.transport
        .route_json(Method::Get, SHARED, 403, json!({"errors": []}));
    env.list_and_items();
    let imported = run_import(&env).await;
    // Once with the key and, since it was refused, once with the cookie; the item reads share them.
    assert_eq!(env.gets(SHARED), 2);
    let things = imported.sections.get("things").unwrap();
    for label in ["es", "fr", "de"] {
        assert_eq!(things[label], json!({"mine": "en"}), "{label}");
    }
    let reasons: Vec<_> = imported
        .skipped
        .iter()
        .filter(|s| s.property.as_deref() == Some("on"))
        .collect();
    assert_eq!(reasons.len(), 3, "{:?}", imported.skipped);
    assert!(reasons.iter().all(|s| s.reason.contains("403")));
}

// ------------------------------------------------------------------ apply

#[tokio::test]
async fn the_read_that_confirms_a_write_calls_the_shared_source_again() {
    let env = Env::new("apply");
    // The plan sees both off. The reads after the writes see both on.
    env.transport
        .route_json_times(Method::Get, SHARED, 200, rows(false, false), 1);
    env.transport
        .route_json(Method::Get, SHARED, 200, rows(true, true));
    env.list_and_items();
    let toggle = "/v1/supported-languages/games/100/languages";
    env.transport.route_json(
        Method::Patch,
        &format!("{toggle}/es/automatic-translation-status"),
        200,
        json!({}),
    );
    env.transport.route_json(
        Method::Patch,
        &format!("{toggle}/fr/automatic-translation-status"),
        200,
        json!({}),
    );
    let sections = sections(json!({"things": {
        "es": {"on": true, "mine": "en"},
        "fr": {"on": true, "mine": "en"},
    }}));
    let store = MemoryStore::new();
    let mut state = State::new();
    let mut version = None;
    let report = apply(
        &env.client,
        &ApplyInput {
            definitions: &definitions(),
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
        },
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    env.assert_writes(&[
        (
            Method::Patch,
            "/languages/es/automatic-translation-status",
            json!(true),
        ),
        (
            Method::Patch,
            "/languages/fr/automatic-translation-status",
            json!(true),
        ),
    ]);
    // One read for the plan, and one more for each item whose write is confirmed.
    assert_eq!(env.gets(SHARED), 3);
    for result in &report.resources {
        assert_eq!(result.outcome, Outcome::Updated, "{}", result.address);
        assert_eq!(result.written, ["on"]);
        // Had the plan's answer been reused, it would still say off, and the write would not be
        // confirmed.
        assert!(result.unconfirmed.is_empty(), "{:?}", result.unconfirmed);
    }
    assert!(report.succeeded());
}
