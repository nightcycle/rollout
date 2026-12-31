//! Tests, through the engine and over the built-in definitions, for the automatic translation
//! reports: the quota and the eligibility of the experience, and whether Roblox allows automatic
//! translation into each language.
//!
//! All of them are read only: a plan never offers a change for one, an apply sends nothing for one,
//! import leaves them out of the project, and a project that names one is refused. Every client is
//! over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can
//! open a connection. Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Plan, PlanInput, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const CLOUD: &str = "cloud/v2/universes/100";
const PUBLIC: &str = "develop/v1/universes/100";
const QUOTA: &str = "automatic-translation/games/100/quota";
const FEATURE: &str = "automatic-translation/games/100/feature-status";
const TARGETS: &str = "automatic-translation/languages/en/target-languages";
const SOURCE: &str = "source-language/games/100";
const LANGUAGES: &str = "supported-languages/games/100";
const TRANSLATION_LIST: &str = "supported-languages/games/100/automatic-translation-status";
const DISPLAY_LIST: &str =
    "supported-languages/games/100/universe-display-info-automatic-translation-settings";

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-translation-report-tests")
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

    fn route(&self, method: Method, fragment: &str, status: u16, body: Value) {
        self.transport.route_json(method, fragment, status, body);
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

    /// The experience, its quota and its eligibility, as the spec shapes them.
    fn experience(&self) {
        self.experience_base();
        self.route(
            Method::Get,
            QUOTA,
            200,
            json!({
                "monthlyQuota": {"previousRefreshDate": "2026-12-01T00:00:00Z",
                    "nextRefreshDate": "2027-01-01T00:00:00Z", "remaining": 480, "capacity": 500},
                "bankQuota": {"remaining": 20, "capacity": 100}
            }),
        );
        self.route(
            Method::Get,
            FEATURE,
            200,
            json!({"gameId": 100, "isAutomaticTranslationAllowed": true,
                "isAutomaticTranslationSwitchesUIEnabled": true}),
        );
    }

    fn experience_base(&self) {
        self.route(
            Method::Get,
            CLOUD,
            200,
            json!({"displayName": "Game", "voiceChatEnabled": false, "visibility": "PUBLIC"}),
        );
        self.route(Method::Get, PUBLIC, 200, json!({"isActive": true}));
    }

    /// The languages: English (the source) and Spanish, with the allowed list for English.
    fn languages(&self, targets: Value) {
        self.route(Method::Get, TARGETS, 200, targets);
        self.languages_without_targets();
    }

    fn languages_without_targets(&self) {
        self.route(Method::Get, SOURCE, 200, json!({"languageCode": "en"}));
        self.route(
            Method::Get,
            TRANSLATION_LIST,
            200,
            json!({"data": [{"languageCode": "es", "isAutomaticTranslationEnabled": false,
                "isImageTranslationEnabled": false}]}),
        );
        self.route(
            Method::Get,
            DISPLAY_LIST,
            200,
            json!({"data": [{"languageCode": "es",
                "isUniverseDisplayInfoAutomaticTranslationEnabled": false}]}),
        );
        self.route(
            Method::Get,
            LANGUAGES,
            200,
            json!({"data": [
                {"languageCode": "en", "languageCodeType": "Language", "name": "English"},
                {"languageCode": "es", "languageCodeType": "Language", "name": "Spanish"},
            ]}),
        );
    }
}

fn allowed_targets() -> Value {
    json!({"sourceLanguage": "en", "targetLanguages": [
        {"languageCode": "es", "isAutomaticTranslationAllowed": true},
        {"languageCode": "fr", "isAutomaticTranslationAllowed": false},
    ]})
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

fn kinds() -> [Definition; 2] {
    [definition("experience"), definition("language")]
}

async fn run_plan(env: &Env, project: Value) -> Plan {
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions: &kinds(),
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

async fn run_apply(env: &Env, project: Value) -> ApplyReport {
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
    let mut state = State::new();
    let mut version = None;
    apply(&env.client, &input, &mut state, &mut version, &store)
        .await
        .unwrap()
}

async fn run_import(env: &Env) -> ImportResult {
    import(
        &env.client,
        &ImportInput {
            definitions: &kinds(),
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

const REPORTED: [&str; 9] = [
    "translationQuota.monthly.remaining",
    "translationQuota.monthly.capacity",
    "translationQuota.monthly.previousRefresh",
    "translationQuota.monthly.nextRefresh",
    "translationQuota.bank.remaining",
    "translationQuota.bank.capacity",
    "translationEligibility.allowed",
    "translationEligibility.switchesEnabled",
    "automaticTranslationAllowed",
];

fn mentions_a_report(text: &str) -> bool {
    REPORTED.iter().any(|name| text.contains(name))
}

#[tokio::test]
async fn a_plan_reads_the_reports_and_never_offers_a_change_for_one() {
    let env = Env::new("plan");
    env.experience();
    env.languages(allowed_targets());
    let found = run_plan(
        &env,
        json!({"experience": {"voiceChat": false}, "languages": {"es": {}}}),
    )
    .await;
    assert!(!found.has_changes(), "{:?}", found.resources);
    assert!(found.warnings.is_empty(), "{:?}", found.warnings);
    for resource in &found.resources {
        assert!(
            resource.changes.iter().all(|c| !mentions_a_report(&c.name)),
            "{}",
            resource.address
        );
    }
    // A read-only value the project does not name is not read by a plan: nothing asks for it, so
    // there is no change and no warning, and no call is made for it.
    for fragment in [QUOTA, FEATURE, TARGETS] {
        assert_eq!(env.gets(fragment), 0, "{fragment}");
    }
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn an_apply_sends_nothing_for_them_beside_a_real_change() {
    let env = Env::new("apply");
    env.experience();
    env.languages(allowed_targets());
    env.route(Method::Patch, CLOUD, 200, json!({"voiceChatEnabled": true}));
    let report = run_apply(
        &env,
        json!({"experience": {"voiceChat": true}, "languages": {"es": {}}}),
    )
    .await;
    assert!(report.succeeded(), "{report:?}");
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert!(writes[0].url.contains(CLOUD));
    let Some(Body::Json(body)) = &writes[0].body else {
        panic!("expected a JSON body: {:?}", writes[0].body);
    };
    assert!(
        !mentions_a_report(&body.to_string()) && !body.to_string().contains("uota"),
        "{body}"
    );
    // Nothing was written to the translation operations.
    assert!(
        writes
            .iter()
            .all(|w| !w.url.contains("automatic-translation"))
    );
}

#[tokio::test]
async fn a_project_that_names_a_report_is_refused_before_anything_is_written() {
    for (project, name) in [
        (
            json!({"experience": {"translationQuota.monthly.remaining": 5}}),
            "translationQuota.monthly.remaining",
        ),
        (
            json!({"experience": {"translationEligibility.allowed": true}}),
            "translationEligibility.allowed",
        ),
        (
            json!({"languages": {"es": {"automaticTranslationAllowed": true}}}),
            "automaticTranslationAllowed",
        ),
    ] {
        let env = Env::new("refused");
        env.experience();
        env.languages(allowed_targets());
        let sections = sections(project);
        let error = plan(
            &env.client,
            &PlanInput {
                definitions: &kinds(),
                sections: &sections,
                state: &State::new(),
                universe: "100",
                project_dir: &env.dir,
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("read-only"), "{name}: {error}");
        assert!(env.writes().is_empty());
    }
}

#[tokio::test]
async fn import_leaves_the_reports_out_of_the_project() {
    let env = Env::new("import");
    env.experience();
    env.languages(allowed_targets());
    let imported = run_import(&env).await;
    let experience = imported.sections["experience"].to_string();
    assert!(!mentions_a_report(&experience), "{experience}");
    assert!(!experience.contains("uota"), "{experience}");
    let languages = imported.sections["languages"].to_string();
    assert!(!mentions_a_report(&languages), "{languages}");
    assert_eq!(env.gets(QUOTA), 1);
    assert_eq!(env.gets(FEATURE), 1);
    assert_eq!(env.gets(TARGETS), 1);
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_failed_report_is_unknown_and_import_goes_on() {
    let env = Env::new("failed");
    env.experience_base();
    env.languages_without_targets();
    // The feature is off (the spec's 503), the quota is mistyped and the allowed list is gone.
    env.route(
        Method::Get,
        FEATURE,
        503,
        json!({"errors": [{"code": 17, "message": "Feature is disabled"}]}),
    );
    env.route(
        Method::Get,
        QUOTA,
        200,
        json!({"monthlyQuota": {"remaining": "many"}}),
    );
    env.route(
        Method::Get,
        TARGETS,
        403,
        json!({"errors": [{"code": 0, "message": "denied"}]}),
    );
    let imported = run_import(&env).await;
    assert_eq!(imported.sections["experience"]["voiceChat"], json!(false));
    assert!(imported.sections["languages"].get("es").is_some());
    let text = imported
        .sections
        .values()
        .map(Value::to_string)
        .collect::<String>();
    assert!(!mentions_a_report(&text), "{text}");
    assert!(env.writes().is_empty());
}
