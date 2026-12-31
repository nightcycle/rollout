//! Tests, through the engine and over the built-in definitions, for the fields rollout reports
//! from reads it already makes (the moderation of an icon, the source language's name) and for the
//! asset's three new properties (the experience that created it, whether its current revision is
//! published, and when that revision was made).
//!
//! The reported fields are read only, so import leaves them out of the project and a project that
//! names one is refused. Every client is over a `RoutedTransport` with a `FakeClock` and every
//! store is a memory store: nothing here can open a connection. Each test that applies checks
//! each request that is not a GET, with the text of its form. Each test uses a directory of its
//! own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::testing::{RoutedClient, definition, routed_client};

const ASSET: &str = "assets/v1/assets/555";
const OPERATION: &str = "operations/op-1";
const SOURCE: &str = "source-language/games/100";
const ICONS: &str = "game-icon/games/100";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-report-fields-tests")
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

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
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
        other => panic!("expected a form body, found {other:?}"),
    }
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

async fn run_apply(env: &Env, definitions: &[Definition], project: Value, state: State) -> Applied {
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

fn bound(address: &str, id: &str) -> State {
    let mut state = State::new();
    state.bind(address, id);
    state
}

/// An asset as Roblox answers for one, with every field of the spec's `AssetsUploadApi.Asset` that
/// a read returns.
fn asset_body(published: bool, experience: Option<&str>) -> Value {
    json!({
        "path": "assets/555",
        "revisionId": "4",
        "revisionCreateTime": "2026-12-01T12:30:00.123Z",
        "assetId": "555",
        "displayName": "Rig",
        "description": "A rig",
        "assetType": "Model",
        "creationContext": {
            "creator": {"userId": null, "groupId": null, "experienceId": experience},
            "creatingUniverseId": 100
        },
        "moderationResult": {"moderationState": "Approved"},
        "icon": null,
        "previews": null,
        "state": "Active",
        "facebookSocialLink": null,
        "twitterSocialLink": null,
        "youtubeSocialLink": null,
        "twitchSocialLink": null,
        "discordSocialLink": null,
        "githubSocialLink": null,
        "robloxSocialLink": null,
        "guildedSocialLink": null,
        "devForumSocialLink": null,
        "tryAssetSocialLink": null,
        "isPublished": published
    })
}

fn assets() -> Vec<Definition> {
    vec![definition("asset")]
}

// ---------------------------------------------------------------- the asset

#[tokio::test]
async fn import_writes_the_creator_experience_and_the_publication_and_leaves_the_revision_time() {
    let env = Env::new("asset-import");
    env.route(Method::Get, ASSET, 200, asset_body(true, Some("987")));
    let imported = run_import(&env, &assets(), &bound("assets.rig", "555")).await;
    let rig = &imported.sections["assets"]["rig"];
    // The experience is a creator like the other two, and so a nested map; the revision time and
    // the moderation are only reported.
    assert_eq!(rig["creator"], json!({"experience": "987"}));
    assert_eq!(rig["published"], json!(true));
    assert_eq!(rig["name"], json!("Rig"));
    assert!(rig.get("revisionTime").is_none(), "{rig}");
    assert!(rig.get("moderation").is_none(), "{rig}");
    // What is skipped is the kind, which cannot be listed, and the file, which was not downloaded:
    // nothing of the new properties.
    let skipped: Vec<(&str, Option<&str>)> = imported
        .skipped
        .iter()
        .map(|s| (s.address.as_str(), s.property.as_deref()))
        .collect();
    assert_eq!(skipped, [("assets", None), ("assets.rig", Some("file"))]);
    assert!(env.writes().is_empty());
    env.assert_matched();

    // An asset that no experience created has a null there, and nothing is written for it.
    let env = Env::new("asset-import-user");
    env.route(Method::Get, ASSET, 200, asset_body(false, None));
    let imported = run_import(&env, &assets(), &bound("assets.rig", "555")).await;
    let rig = &imported.sections["assets"]["rig"];
    assert!(rig.get("creator").is_none(), "{rig}");
    assert_eq!(rig["published"], json!(false));
}

#[tokio::test]
async fn a_project_that_names_the_revision_time_is_refused_before_anything_is_read() {
    let env = Env::new("asset-refused");
    let sections = sections(json!({"assets": {"rig": {"revisionTime": "2026-12-01T12:30:00Z"}}}));
    let error = plan(
        &env.client,
        &PlanInput {
            definitions: &assets(),
            sections: &sections,
            state: &bound("assets.rig", "555"),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("read-only"), "{error}");
    assert!(env.transport.requests().is_empty());
}

#[tokio::test]
async fn an_unpublished_revision_is_planned_as_a_change_to_published() {
    let env = Env::new("asset-plan");
    env.route(Method::Get, ASSET, 200, asset_body(false, None));
    let found = run_plan(
        &env,
        &assets(),
        json!({"assets": {"rig": {"published": true}}}),
        &bound("assets.rig", "555"),
    )
    .await;
    let rig = found.resources.iter().find(|r| r.address == "assets.rig");
    let rig = rig.unwrap();
    assert_eq!(rig.action, Action::Update);
    assert_eq!(rig.changes.len(), 1);
    assert_eq!(rig.changes[0].name, "published");
    assert_eq!(rig.changes[0].from, Some(json!(false)));
    assert_eq!(rig.changes[0].to, json!(true));
    assert!(rig.skipped.is_empty(), "{:?}", rig.skipped);
    assert!(env.writes().is_empty());

    // The same value is no change.
    let env = Env::new("asset-plan-same");
    env.route(Method::Get, ASSET, 200, asset_body(true, None));
    let found = run_plan(
        &env,
        &assets(),
        json!({"assets": {"rig": {"published": true}}}),
        &bound("assets.rig", "555"),
    )
    .await;
    assert!(!found.has_changes(), "{:?}", found.resources);
}

#[tokio::test]
async fn publishing_is_one_masked_patch_whose_document_names_the_asset_and_the_flag() {
    let env = Env::new("asset-apply");
    // The plan sees the revision unpublished and the read that confirms the write sees it published.
    env.transport
        .route_json_times(Method::Get, ASSET, 200, asset_body(false, None), 1);
    env.route(Method::Get, ASSET, 200, asset_body(true, None));
    env.route(
        Method::Patch,
        ASSET,
        200,
        json!({"path": "operations/op-1", "operationId": "op-1", "done": false}),
    );
    env.route(
        Method::Get,
        OPERATION,
        200,
        json!({
            "path": "operations/op-1",
            "operationId": "op-1",
            "done": true,
            "error": null,
            "response": {"assetId": "555", "revisionId": "5"}
        }),
    );
    let applied = run_apply(
        &env,
        &assets(),
        json!({"assets": {"rig": {"published": true}}}),
        bound("assets.rig", "555"),
    )
    .await;

    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].method, Method::Patch);
    assert!(
        writes[0]
            .url
            .ends_with("/assets/v1/assets/555?updateMask=published"),
        "{}",
        writes[0].url
    );
    let form = form_text(&writes[0]);
    assert!(form.contains("name=\"request\""), "{form}");
    assert!(form.contains("\"assetId\":\"555\""), "{form}");
    assert!(form.contains("\"published\":true"), "{form}");
    // Nothing else is in the document, and no file is sent.
    assert!(!form.contains("displayName"), "{form}");
    assert!(!form.contains("fileContent"), "{form}");
    env.assert_matched();

    let rig = result(&applied, "assets.rig");
    assert_eq!(rig.outcome, Outcome::Updated, "{:?}", rig.error);
    assert_eq!(rig.written, ["published"]);
    assert!(rig.unconfirmed.is_empty(), "{:?}", rig.unconfirmed);
    assert!(rig.skipped.is_empty(), "{:?}", rig.skipped);
    assert!(applied.report.succeeded());
    assert_eq!(applied.state.resource("assets.rig").unwrap().id, "555");
}

#[tokio::test]
async fn a_publication_that_the_read_does_not_show_is_unconfirmed_not_failed() {
    // Roblox's document does not say a request that changes no content publishes the current
    // revision, so this is what a refusal that is not an error looks like.
    let env = Env::new("asset-apply-unconfirmed");
    env.route(Method::Get, ASSET, 200, asset_body(false, None));
    env.route(
        Method::Patch,
        ASSET,
        200,
        json!({"path": "operations/op-1", "operationId": "op-1", "done": false}),
    );
    env.route(
        Method::Get,
        OPERATION,
        200,
        json!({
            "path": "operations/op-1",
            "operationId": "op-1",
            "done": true,
            "error": null,
            "response": {"assetId": "555", "revisionId": "4"}
        }),
    );
    let applied = run_apply(
        &env,
        &assets(),
        json!({"assets": {"rig": {"published": true}}}),
        bound("assets.rig", "555"),
    )
    .await;
    let rig = result(&applied, "assets.rig");
    assert_eq!(rig.outcome, Outcome::Updated, "{:?}", rig.error);
    assert_eq!(rig.unconfirmed.len(), 1, "{:?}", rig.unconfirmed);
    assert_eq!(rig.unconfirmed[0].name, "published");
    assert_eq!(
        rig.unconfirmed[0].reason,
        "written, but the live value did not change"
    );
    assert_eq!(env.writes().len(), 1);
}

#[tokio::test]
async fn a_failed_operation_is_a_failed_write_with_roblox_s_reason() {
    let env = Env::new("asset-apply-failed");
    env.route(Method::Get, ASSET, 200, asset_body(false, None));
    env.route(
        Method::Patch,
        ASSET,
        200,
        json!({"path": "operations/op-1", "operationId": "op-1", "done": false}),
    );
    env.route(
        Method::Get,
        OPERATION,
        200,
        json!({
            "path": "operations/op-1",
            "operationId": "op-1",
            "done": true,
            "error": {"code": "400", "message": "A version cannot be published."}
        }),
    );
    let applied = run_apply(
        &env,
        &assets(),
        json!({"assets": {"rig": {"published": true}}}),
        bound("assets.rig", "555"),
    )
    .await;
    let rig = result(&applied, "assets.rig");
    assert_eq!(rig.outcome, Outcome::Failed);
    assert!(
        rig.error
            .as_deref()
            .unwrap_or("")
            .contains("A version cannot be published."),
        "{:?}",
        rig.error
    );
    assert!(rig.written.is_empty());
}

// ------------------------------------------------- the icon and the source language

fn icon_row(code: &str, image: &str, state: &str) -> Value {
    json!({
        "languageCode": code,
        "imageId": image,
        "imageUrl": format!("https://t0.rbxcdn.com/{code}"),
        "state": state
    })
}

#[tokio::test]
async fn import_leaves_the_moderation_of_an_icon_out_of_the_project() {
    let env = Env::new("icon-import");
    env.route(Method::Get, SOURCE, 200, json!({"languageCode": "en"}));
    env.route(
        Method::Get,
        ICONS,
        200,
        json!({"data": [
            icon_row("en", "100", "Approved"),
            icon_row("es", "200", "PendingReview"),
        ]}),
    );
    let icons = vec![definition("icon")];
    let imported = run_import(&env, &icons, &State::new()).await;
    // The image is the only property that could be written, and it was not downloaded; the
    // moderation is only reported, so it is neither written nor skipped.
    assert_eq!(imported.sections.get("icons"), Some(&json!({"es": {}})));
    let skipped: Vec<(&str, Option<&str>)> = imported
        .skipped
        .iter()
        .map(|s| (s.address.as_str(), s.property.as_deref()))
        .collect();
    assert_eq!(skipped, [("icons.es", Some("image"))]);
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_project_that_names_the_moderation_of_an_icon_is_refused() {
    let env = Env::new("icon-refused");
    let sections = sections(json!({"icons": {"es": {"moderation": "approved"}}}));
    let error = plan(
        &env.client,
        &PlanInput {
            definitions: &[definition("icon")],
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
    assert!(error.to_string().contains("read-only"), "{error}");
    assert!(env.transport.requests().is_empty());
}

#[tokio::test]
async fn the_experience_is_imported_without_the_source_language_labels_or_the_icon_moderation() {
    let env = Env::new("experience-import");
    env.route(
        Method::Get,
        SOURCE,
        200,
        json!({"languageCode": "es", "name": "Spanish", "nativeName": "Espa\u{f1}ol"}),
    );
    env.route(
        Method::Get,
        ICONS,
        200,
        json!({"data": [icon_row("es", "200", "Rejected")]}),
    );
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"displayName": "Game", "visibility": "PUBLIC"}),
    );
    let experience = vec![definition("experience")];
    let imported = run_import(&env, &experience, &State::new()).await;
    let section = &imported.sections["experience"];
    // The code is a setting; its name and the icon's moderation are reported, not imported.
    assert_eq!(section["sourceLanguage"], json!("es"));
    for name in [
        "sourceLanguageName",
        "sourceLanguageNativeName",
        "iconModeration",
    ] {
        assert!(section.get(name).is_none(), "{name}: {section}");
    }
    assert!(env.writes().is_empty());
}
