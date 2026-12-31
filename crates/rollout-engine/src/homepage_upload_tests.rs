//! Tests for the homepage thumbnails an experience has (`homepageThumbnails`), through the engine,
//! over the built-in definition: a thumbnail the project names by its own label, made by uploading one
//! image and polling for the operation that makes it, replaced when the image changes, removed when the
//! label is taken out, and imported with its image.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Every test that applies checks that each request that is not a
//! GET is one it expected, and that no request fell outside the routes. Each test uses a directory of
//! its own. None of this has been run against Roblox.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, Clock, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{FileBinding, MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::file_sha256;
use crate::import::{Binding, ImportInput, ImportOptions, ImportResult, apply_to_state, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{
    COOKIE, KEY, RoutedClient, definition, header, routed_client_with_clock,
    routed_client_without_cookie,
};

/// The thumbnails of experience 100: the list and the delete share the path, the upload adds
/// `/uploads`, and the poll `/uploads/status`.
const THUMBS: &str = "/thumbnail-personalization-api/v1/universes/100/thumbnails";
const UPLOAD: &str = "/thumbnail-personalization-api/v1/universes/100/thumbnails/uploads";
const CDN: &str = "https://c0.rbxcdn.com/homepage";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-homepage-upload-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn kinds() -> [Definition; 1] {
    [definition("homepageThumbnail")]
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
    clock: FakeClock,
    dir: PathBuf,
}

impl Env {
    fn new(name: &str) -> Self {
        let (client, transport, clock) = routed_client_with_clock();
        Self {
            client,
            transport,
            clock,
            dir: dir(name),
        }
    }

    /// A client with a key and a cookie its policy forbids sending.
    fn key_only(name: &str) -> Self {
        let (client, transport) = routed_client_without_cookie(true);
        Self {
            client,
            transport,
            clock: FakeClock::new(),
            dir: dir(name),
        }
    }

    fn route(&self, method: Method, fragment: &str, status: u16, body: Value) {
        self.transport.route_json(method, fragment, status, body);
    }

    fn route_times(&self, method: Method, fragment: &str, body: Value, times: usize) {
        self.transport
            .route_json_times(method, fragment, 200, body, times);
    }

    /// The poll answers `answers` in turn, and then the last one for ever. Registered before the
    /// list's route: the list's path is a prefix of the poll's.
    fn poll(&self, answers: Vec<Value>) {
        let last = answers.len().saturating_sub(1);
        for (index, answer) in answers.into_iter().enumerate() {
            if index == last {
                self.route(Method::Get, "uploads/status", 200, answer);
            } else {
                self.route_times(Method::Get, "uploads/status", answer, 1);
            }
        }
    }

    /// The list answers `first` once and `later` after that.
    fn list_then(&self, first: Value, later: Value) {
        self.route_times(Method::Get, THUMBS, first, 1);
        self.route(Method::Get, THUMBS, 200, later);
    }

    fn file(&self, name: &str, bytes: &[u8]) {
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn hash(&self, name: &str) -> String {
        file_sha256(&self.dir.join(name)).unwrap()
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

    fn count(&self, method: Method, fragment: &str) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.method == method && r.url.contains(fragment))
            .count()
    }

    fn slept(&self) -> Vec<u64> {
        self.clock.sleeps().iter().map(Duration::as_secs).collect()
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

    /// The writes were exactly these, in order (each URL ends with the text given, query included),
    /// and no request fell outside the routes.
    fn assert_writes(&self, expected: &[(Method, &str)]) {
        let writes = self.writes();
        let seen: Vec<String> = writes
            .iter()
            .map(|r| format!("{} {}", r.method, r.url))
            .collect();
        assert_eq!(writes.len(), expected.len(), "unexpected writes: {seen:?}");
        for (request, (method, suffix)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request.url.ends_with(suffix),
                "{} does not end with {suffix}",
                request.url
            );
        }
        self.assert_matched();
    }
}

/// The text of a multipart body, and its content type's boundary.
fn form_text(request: &HttpRequest) -> String {
    match request.body.as_ref().unwrap() {
        Body::Bytes { content_type, data } => {
            assert!(
                content_type.starts_with("multipart/form-data"),
                "{content_type}"
            );
            String::from_utf8_lossy(data).into_owned()
        }
        other => panic!("expected a multipart body, found {other:?}"),
    }
}

/// One homepage thumbnail as the list gives it, with every field the spec describes.
fn row(id: &str, asset: u64, moderation: &str) -> Value {
    json!({
        "homepageThumbnailId": id,
        "assetId": asset,
        "moderationStatus": moderation,
        "personalizedConfigStatus": "Active",
        "homepageThumbnailStatus": "Active",
    })
}

fn page(rows: Vec<Value>) -> Value {
    json!({"homepageThumbnails": rows, "nextCursor": null})
}

/// What the upload answers: the file's name, and the operation that processes it.
fn started(name: &str, operation: &str) -> Value {
    json!({"fileToOperationIdDict": {name: operation}})
}

/// What the poll answers while an operation is not finished: Roblox lists the finished ones only.
fn waiting() -> Value {
    json!({"uploadStatus": 1, "uploadThumbnailStatusDict": {}})
}

/// What the poll answers once `operation` has made the thumbnail.
fn finished(operation: &str, id: &str, asset: u64, moderation: &str) -> Value {
    json!({
        "uploadStatus": 2,
        "uploadThumbnailStatusDict": {
            operation: {"homepageThumbnailId": id, "assetId": asset, "moderationStatus": moderation}
        }
    })
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    let definitions = kinds();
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
    .unwrap()
}

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply(env: &Env, project: Value, state: State) -> Applied {
    let definitions = kinds();
    let sections = sections(project);
    let input = ApplyInput {
        definitions: &definitions,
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

async fn run_import(env: &Env, state: &State) -> ImportResult {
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
                download_files: true,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap()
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

/// State as a project has it once `address` was uploaded, or imported, from the file `name`.
fn bind(state: &mut State, env: &Env, address: &str, id: &str, asset: &str, name: &str) {
    state.bind(address, id);
    state.bind_file(
        address,
        "image",
        FileBinding::new(&env.hash(name), asset, false),
    );
}

fn hero_project() -> Value {
    json!({"homepageThumbnails": {"hero": {"image": "art/hero.png"}}})
}

// ------------------------------------------------------------------------ a plan

#[tokio::test]
async fn a_plan_uploads_a_label_the_list_has_no_thumbnail_for_and_sends_nothing() {
    let env = Env::new("plan-create");
    env.file("art/hero.png", b"HERO-PNG");
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    let planned = run_plan(&env, hero_project(), &State::new()).await;
    let hero = resource(&planned, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::Create);
    assert_eq!(hero.id, None);
    assert!(hero.skipped.is_empty(), "{:?}", hero.skipped);
    assert_eq!(
        hero.changes
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["image"]
    );
    assert_eq!(hero.uploads.len(), 1);
    assert_eq!(hero.uploads[0].sha256, env.hash("art/hero.png"));
    assert!(planned.has_changes());
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn a_label_with_no_image_cannot_be_created_and_nothing_is_sent() {
    let env = Env::new("plan-no-image");
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    let project = json!({"homepageThumbnails": {"hero": {}}});
    let planned = run_plan(&env, project.clone(), &State::new()).await;
    let hero = resource(&planned, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::None);
    assert!(hero.changes.is_empty());
    assert_eq!(hero.skipped.len(), 1, "{:?}", hero.skipped);
    assert_eq!(hero.skipped[0].name, "image");
    assert_eq!(
        hero.skipped[0].reason,
        "Roblox requires files: set homepageThumbnails.hero.image"
    );
    assert!(!planned.has_changes());
    let applied = run_apply(&env, project, State::new()).await;
    assert_ne!(
        result(&applied, "homepageThumbnails.hero").outcome,
        Outcome::Created
    );
    env.assert_writes(&[]);
}

// ------------------------------------------------------------------------ an upload

#[tokio::test]
async fn an_apply_sends_one_file_part_polls_the_operation_and_binds_the_new_id() {
    let env = Env::new("apply-create");
    env.file("art/hero.png", b"HERO-PNG");
    // The poll is asked for twice: the first answer lists no finished operation, the second lists this one.
    env.poll(vec![waiting(), finished("op-1", "t-1", 9_001, "Reviewing")]);
    // The upload answers with a name that is not the file's: the operation is the answer's only member.
    env.route(Method::Post, UPLOAD, 200, started("Hero.PNG", "op-1"));
    // A label with no ID needs no list to be created, so the list is read once: to confirm what was made.
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Reviewing")]),
    );
    let applied = run_apply(&env, hero_project(), State::new()).await;

    // The upload is the only write, and its answer names the operation the poll is then asked about.
    env.assert_writes(&[(Method::Post, UPLOAD)]);
    let posts = env.writes();
    let form = form_text(&posts[0]);
    // One part, named as the spec names it, with the file's own name and its type, and its bytes.
    assert_eq!(form.matches("Content-Disposition").count(), 1, "{form}");
    assert!(
        form.contains(
            "Content-Disposition: form-data; name=\"files\"; filename=\"hero.png\"\r\nContent-Type: image/png\r\n\r\nHERO-PNG\r\n"
        ),
        "{form}"
    );
    let polls: Vec<String> = env
        .requests()
        .into_iter()
        .filter(|r| r.url.contains("uploads/status"))
        .map(|r| r.url)
        .collect();
    assert_eq!(polls.len(), 2, "{polls:?}");
    for url in &polls {
        assert!(url.ends_with("/uploads/status?operationIds=op-1"), "{url}");
    }
    // The waits are the ones for any operation, and nothing really slept.
    assert_eq!(env.slept(), [1, 2]);
    assert_eq!(env.clock.now(), Duration::from_secs(3));

    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Created, "{:?}", hero.error);
    assert_eq!(hero.id.as_deref(), Some("t-1"));
    assert_eq!(hero.written, ["image"]);
    assert!(hero.unconfirmed.is_empty(), "{:?}", hero.unconfirmed);
    assert!(hero.skipped.is_empty(), "{:?}", hero.skipped);
    // The ID the poll gave is the one state holds, with the file's hash and the asset the list reads.
    let bound = applied.state.resource("homepageThumbnails.hero").unwrap();
    assert_eq!(bound.id, "t-1");
    assert_eq!(
        bound.files["image"],
        FileBinding::new(&env.hash("art/hero.png"), "9001", false)
    );
    assert!(!applied.state.is_pending("homepageThumbnails.hero"));

    // What was made is what a plan finds: its moderation is reported, and is no change.
    let second = run_plan(&env, hero_project(), &applied.state).await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert_eq!(
        resource(&second, "homepageThumbnails.hero").id.as_deref(),
        Some("t-1")
    );
}

#[tokio::test]
async fn a_poll_that_lists_only_other_operations_is_not_done() {
    let env = Env::new("poll-others");
    env.file("art/hero.png", b"HERO-PNG");
    env.poll(vec![
        // Another operation finished, and null is not a finished one.
        json!({"uploadStatus": 2, "uploadThumbnailStatusDict": {
            "op-9": {"homepageThumbnailId": "t-9", "assetId": 1, "moderationStatus": "Approved"},
            "op-1": null
        }}),
        finished("op-1", "t-1", 9_001, "Approved"),
    ]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-1"));
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let applied = run_apply(&env, hero_project(), State::new()).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Created, "{:?}", hero.error);
    assert_eq!(hero.id.as_deref(), Some("t-1"));
    assert_eq!(env.count(Method::Get, "uploads/status"), 2);
    assert_eq!(env.slept(), [1, 2]);
}

#[tokio::test]
async fn an_answer_that_names_no_single_operation_makes_nothing_and_leaves_the_create_started() {
    for (name, answer, said) in [
        (
            "two",
            json!({"fileToOperationIdDict": {"a.png": "op-1", "b.png": "op-2"}}),
            "2 operations",
        ),
        (
            "none",
            json!({"fileToOperationIdDict": {}}),
            "named no operation",
        ),
        (
            "null",
            json!({"fileToOperationIdDict": {"hero.png": null}}),
            "named no operation",
        ),
        ("missing", json!({}), "named no operation"),
        (
            "list",
            json!({"fileToOperationIdDict": ["op-1"]}),
            "not a map",
        ),
    ] {
        let env = Env::new(&format!("no-operation-{name}"));
        env.file("art/hero.png", b"HERO-PNG");
        env.route(Method::Post, UPLOAD, 200, answer);
        env.route(Method::Get, THUMBS, 200, page(vec![]));
        let applied = run_apply(&env, hero_project(), State::new()).await;
        let hero = result(&applied, "homepageThumbnails.hero");
        assert_eq!(hero.outcome, Outcome::Failed, "{name}");
        let error = hero.error.as_deref().unwrap();
        assert!(error.contains(said), "{name}: {error}");
        // Nothing was polled, nothing is bound, and the upload may have made a thumbnail: the create
        // stays recorded, so that nothing uploads the image again until a person settles it.
        assert_eq!(env.count(Method::Get, "uploads/status"), 0, "{name}");
        assert!(applied.state.resource("homepageThumbnails.hero").is_none());
        assert!(
            applied.state.is_pending("homepageThumbnails.hero"),
            "{name}"
        );
        env.assert_writes(&[(Method::Post, UPLOAD)]);
    }
}

#[tokio::test]
async fn an_operation_that_never_finishes_fails_after_five_minutes_and_the_label_is_held() {
    let env = Env::new("never-finishes");
    env.file("art/hero.png", b"HERO-PNG");
    env.poll(vec![waiting()]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-1"));
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    let applied = run_apply(&env, hero_project(), State::new()).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed);
    let error = hero.error.as_deref().unwrap();
    assert!(error.contains("op-1"), "{error}");
    assert!(
        error.contains("had not finished after 5 minutes"),
        "{error}"
    );
    assert!(error.contains("rollout state bind"), "{error}");
    assert!(applied.state.resource("homepageThumbnails.hero").is_none());
    // The same waits as any operation: 1, 2, 4 and 8 seconds, then every 15, for five minutes.
    let slept = env.slept();
    assert_eq!(slept.iter().sum::<u64>(), 300);
    assert_eq!(slept.len(), 23);
    assert_eq!(env.count(Method::Get, "uploads/status"), 23);
    env.assert_writes(&[(Method::Post, UPLOAD)]);

    // The thumbnail may yet appear, so the next plan makes no second upload of the image: the label is
    // held until a person says what became of it.
    assert!(applied.state.is_pending("homepageThumbnails.hero"));
    let next = run_plan(&env, hero_project(), &applied.state).await;
    let hero = resource(&next, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::None);
    assert_eq!(hero.skipped.len(), 1, "{:?}", hero.skipped);
    assert!(
        hero.skipped[0].reason.contains("rollout state bind")
            && hero.skipped[0].reason.contains("rollout state unbind"),
        "{}",
        hero.skipped[0].reason
    );
    assert!(!next.pending_creates().is_empty());
    assert_eq!(env.writes().len(), 1);
}

#[tokio::test]
async fn a_finished_operation_with_no_thumbnail_id_fails_and_says_what_roblox_reported() {
    let env = Env::new("no-id");
    env.file("art/hero.png", b"HERO-PNG");
    env.poll(vec![json!({
        "uploadStatus": 2,
        "uploadThumbnailStatusDict": {"op-1": {"homepageThumbnailId": null, "assetId": 9001, "moderationStatus": "Rejected"}}
    })]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-1"));
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    let applied = run_apply(&env, hero_project(), State::new()).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed);
    let error = hero.error.as_deref().unwrap();
    assert!(
        error.contains("no usable ID at `/homepageThumbnailId`"),
        "{error}"
    );
    // The member Roblox gave for the operation is in the message, so that a person sees why.
    assert!(error.contains("the finished operation said"), "{error}");
    assert!(error.contains("Rejected"), "{error}");
    assert!(applied.state.resource("homepageThumbnails.hero").is_none());
    assert!(applied.state.is_pending("homepageThumbnails.hero"));
    // One poll was enough: the member was there.
    assert_eq!(env.count(Method::Get, "uploads/status"), 1);
    env.assert_writes(&[(Method::Post, UPLOAD)]);
}

#[tokio::test]
async fn an_upload_roblox_refuses_binds_nothing_and_leaves_no_started_create() {
    let env = Env::new("upload-refused");
    env.file("art/hero.png", b"HERO-PNG");
    env.route(Method::Post, UPLOAD, 400, json!("The file is not an image"));
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    let applied = run_apply(&env, hero_project(), State::new()).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed);
    assert!(
        hero.error.as_deref().unwrap().contains("400"),
        "{:?}",
        hero.error
    );
    assert!(applied.state.resource("homepageThumbnails.hero").is_none());
    // A 4xx is Roblox refusing the request outright: nothing was made, so nothing is held.
    assert!(!applied.state.is_pending("homepageThumbnails.hero"));
    assert_eq!(env.count(Method::Get, "uploads/status"), 0);
    env.assert_writes(&[(Method::Post, UPLOAD)]);
}

// ------------------------------------------------------------------------ a changed file

/// The project and state of a thumbnail made earlier from `art/hero.png`, which has changed since.
fn changed_hero(env: &Env) -> State {
    env.file("art/hero.png", b"HERO-PNG-2");
    env.file("art/old.png", b"HERO-PNG");
    let mut state = State::new();
    bind(
        &mut state,
        env,
        "homepageThumbnails.hero",
        "t-old",
        "9000",
        "art/old.png",
    );
    state
}

#[tokio::test]
async fn a_changed_file_uploads_the_new_thumbnail_and_removes_the_old_one_once_the_list_shows_it() {
    let env = Env::new("replace");
    let state = changed_hero(&env);
    env.poll(vec![finished("op-2", "t-new", 9_002, "Approved")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    env.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    env.list_then(
        page(vec![row("t-old", 9_000, "Approved")]),
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );

    let planned = run_plan(&env, hero_project(), &state).await;
    let hero = resource(&planned, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::Replace, "{hero:?}");
    assert_eq!(hero.id.as_deref(), Some("t-old"));
    assert_eq!(
        hero.changes
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["image"]
    );
    assert!(env.writes().is_empty());

    let applied = run_apply(&env, hero_project(), state).await;
    // The new image is uploaded first and the old thumbnail removed after it, and no other write.
    env.assert_writes(&[
        (Method::Post, UPLOAD),
        (Method::Delete, "/thumbnails?homepageThumbnailIds=t-old"),
    ]);
    let writes = env.writes();
    assert!(form_text(&writes[0]).contains("HERO-PNG-2"));
    assert!(writes[1].body.is_none());
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Replaced, "{:?}", hero.error);
    assert_eq!(hero.id.as_deref(), Some("t-new"));
    // The label stands for the new thumbnail, with the new file's hash and the asset it reads.
    let bound = applied.state.resource("homepageThumbnails.hero").unwrap();
    assert_eq!(bound.id, "t-new");
    assert_eq!(
        bound.files["image"],
        FileBinding::new(&env.hash("art/hero.png"), "9002", false)
    );
}

#[tokio::test]
async fn a_replacement_the_list_does_not_show_keeps_the_old_thumbnail_and_records_it_to_be_removed_later()
 {
    let env = Env::new("replace-unlisted");
    let state = changed_hero(&env);
    env.poll(vec![finished("op-2", "t-new", 9_002, "Reviewing")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    env.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    // The list never shows the new thumbnail.
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-old", 9_000, "Approved")]),
    );
    let applied = run_apply(&env, hero_project(), state).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed);
    let error = hero.error.as_deref().unwrap();
    assert!(error.contains("t-new"), "{error}");
    assert!(error.contains("t-old"), "{error}");
    assert!(
        error.contains("the list does not show the new item"),
        "{error}"
    );
    assert!(
        error.contains("rollout state unbind homepageThumbnails.hero~old=t-new"),
        "{error}"
    );
    // The new thumbnail is recorded, and the old one is not removed, but recorded to be removed later.
    assert_eq!(
        applied
            .state
            .resource("homepageThumbnails.hero")
            .unwrap()
            .id,
        "t-new"
    );
    assert_eq!(
        applied
            .state
            .resource("homepageThumbnails.hero~old=t-new")
            .map(|b| b.id.as_str()),
        Some("t-old")
    );
    env.assert_writes(&[(Method::Post, UPLOAD)]);
}

#[tokio::test]
async fn a_replacement_whose_old_removal_roblox_refuses_says_which_thumbnail_is_left() {
    let env = Env::new("replace-refused");
    let state = changed_hero(&env);
    env.poll(vec![finished("op-2", "t-new", 9_002, "Approved")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    // The old one is in use, and Roblox says it did not remove it.
    env.route(Method::Delete, THUMBS, 200, json!({"t-old": false}));
    env.list_then(
        page(vec![row("t-old", 9_000, "Approved")]),
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
    let applied = run_apply(&env, hero_project(), state).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed);
    let error = hero.error.as_deref().unwrap();
    assert!(
        error.contains("the new item (ID t-new) is recorded"),
        "{error}"
    );
    assert!(
        error.contains("the old item t-old could not be removed"),
        "{error}"
    );
    assert_eq!(
        applied
            .state
            .resource("homepageThumbnails.hero")
            .unwrap()
            .id,
        "t-new"
    );
}

#[tokio::test]
async fn an_unchanged_file_is_no_change_and_a_changed_one_is_seen_by_its_hash() {
    let env = Env::new("unchanged");
    env.file("art/hero.png", b"HERO-PNG");
    let mut state = State::new();
    bind(
        &mut state,
        &env,
        "homepageThumbnails.hero",
        "t-1",
        "9001",
        "art/hero.png",
    );
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let planned = run_plan(&env, hero_project(), &state).await;
    assert!(!planned.has_changes(), "{:?}", planned.resources);
    assert_eq!(
        resource(&planned, "homepageThumbnails.hero").action,
        Action::None
    );
    // The same bytes under another name are the same file, and other bytes are another.
    env.file("art/hero.png", b"HERO-PNG-CHANGED");
    let planned = run_plan(&env, hero_project(), &state).await;
    assert_eq!(
        resource(&planned, "homepageThumbnails.hero").action,
        Action::Replace
    );
    env.assert_writes(&[]);
}

#[tokio::test]
async fn the_upload_the_poll_the_list_and_the_delete_send_only_the_key_and_no_cookie() {
    let env = Env::key_only("key-only");
    let state = changed_hero(&env);
    env.poll(vec![finished("op-2", "t-new", 9_002, "Approved")]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-2"));
    env.route(Method::Delete, THUMBS, 200, json!({"t-old": true}));
    env.list_then(
        page(vec![row("t-old", 9_000, "Approved")]),
        page(vec![
            row("t-old", 9_000, "Approved"),
            row("t-new", 9_002, "Approved"),
        ]),
    );
    let applied = run_apply(&env, hero_project(), state).await;
    assert_eq!(
        result(&applied, "homepageThumbnails.hero").outcome,
        Outcome::Replaced
    );
    let requests = env.requests();
    // The list, the upload, the poll, the list and the delete.
    assert!(requests.len() >= 5, "{requests:?}");
    for request in &requests {
        assert_eq!(header(request, "x-api-key"), Some(KEY), "{}", request.url);
        assert_eq!(header(request, "cookie"), None, "{}", request.url);
        assert!(!format!("{request:?}").contains(COOKIE), "{}", request.url);
    }
}

// ------------------------------------------------------------------------ a removal

fn bound_one(id: &str) -> State {
    let mut state = State::new();
    state.bind("homepageThumbnails.hero", id);
    state
}

#[tokio::test]
async fn a_label_taken_out_of_the_project_removes_the_thumbnail_with_one_delete() {
    let env = Env::new("remove");
    // The thumbnail is in the active personalization configuration (the row says so): rollout
    // warns and goes on, since the document does not say what Roblox does about it.
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    env.route(Method::Delete, THUMBS, 200, json!({"t-1": true}));
    let state = bound_one("t-1");
    let planned = run_plan(&env, json!({}), &state).await;
    assert_eq!(
        resource(&planned, "homepageThumbnails.hero").action,
        Action::Remove
    );
    let applied = run_apply(&env, json!({}), state).await;
    assert_eq!(
        result(&applied, "homepageThumbnails.hero").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("homepageThumbnails.hero").is_none());
    // One call, with the ID in the query and no body.
    env.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-1")]);
    assert!(env.writes()[0].body.is_none());
    assert_eq!(env.count(Method::Get, "uploads/status"), 0);
}

#[tokio::test]
async fn a_removal_answered_false_while_the_list_still_shows_it_fails_and_keeps_the_label() {
    let env = Env::new("remove-false");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    env.route(Method::Delete, THUMBS, 200, json!({"t-1": false}));
    let applied = run_apply(&env, json!({}), bound_one("t-1")).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Failed);
    let error = hero.error.as_deref().unwrap();
    assert!(error.contains("did not remove t-1"), "{error}");
    assert!(error.contains("rollout state unbind"), "{error}");
    // Still bound, so the next run asks again.
    assert_eq!(
        applied
            .state
            .resource("homepageThumbnails.hero")
            .unwrap()
            .id,
        "t-1"
    );
    env.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-1")]);
}

#[tokio::test]
async fn a_removal_answered_false_for_a_thumbnail_the_list_lacks_is_forgotten_with_a_warning() {
    let env = Env::new("remove-gone");
    // Deleted in Creator Hub since: the list is complete and does not have it.
    env.route(Method::Get, THUMBS, 200, page(vec![]));
    env.route(Method::Delete, THUMBS, 200, json!({"t-1": false}));
    let applied = run_apply(&env, json!({}), bound_one("t-1")).await;
    assert_eq!(
        result(&applied, "homepageThumbnails.hero").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("homepageThumbnails.hero").is_none());
    assert!(
        applied
            .report
            .warnings
            .iter()
            .any(|w| w.context == "homepageThumbnails.hero" && w.found.contains("already gone")),
        "{:?}",
        applied.report.warnings
    );
}

#[tokio::test]
async fn a_removal_answered_404_for_a_thumbnail_the_list_lacks_is_a_thumbnail_that_is_gone() {
    // The list shows it to the plan, and not to the read that follows the 404 (round 30: a 404 is
    // read against the list as `false` is).
    let env = Env::new("remove-404");
    env.list_then(page(vec![row("t-1", 9_001, "Approved")]), page(vec![]));
    env.route(Method::Delete, THUMBS, 404, json!("not found"));
    let applied = run_apply(&env, json!({}), bound_one("t-1")).await;
    assert_eq!(
        result(&applied, "homepageThumbnails.hero").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("homepageThumbnails.hero").is_none());
    assert!(
        applied
            .report
            .warnings
            .iter()
            .any(|w| w.found.contains("already gone")),
        "{:?}",
        applied.report.warnings
    );
}

#[tokio::test]
async fn an_answer_with_no_flag_for_the_thumbnail_is_warned_of_and_not_taken_as_a_removal() {
    for (name, answer) in [
        ("empty", json!({})),
        ("other", json!({"t-2": true})),
        ("text", json!({"t-1": "yes"})),
        ("list", json!(["t-1"])),
    ] {
        let env = Env::new(&format!("remove-no-flag-{name}"));
        env.route(
            Method::Get,
            THUMBS,
            200,
            page(vec![row("t-1", 9_001, "Approved")]),
        );
        env.route(Method::Delete, THUMBS, 200, answer);
        let applied = run_apply(&env, json!({}), bound_one("t-1")).await;
        assert_eq!(
            result(&applied, "homepageThumbnails.hero").outcome,
            Outcome::Failed,
            "{name}"
        );
        assert!(
            applied.state.resource("homepageThumbnails.hero").is_some(),
            "{name}"
        );
        assert!(
            applied
                .report
                .warnings
                .iter()
                .any(|w| w.context == "homepageThumbnails.hero" && w.expected == "boolean"),
            "{name}: {:?}",
            applied.report.warnings
        );
    }
}

// ------------------------------------------------------------------------ import

#[tokio::test]
async fn import_names_each_thumbnail_after_the_kind_downloads_its_image_and_binds_its_id() {
    let env = Env::new("import");
    env.route(
        Method::Get,
        "nextCursor=c2",
        200,
        page_with_cursor(vec![row("t-3", 3_003, "Rejected")], None),
    );
    env.route(
        Method::Get,
        THUMBS,
        200,
        page_with_cursor(
            vec![
                row("t-1", 1_001, "Approved"),
                row("t-2", 2_002, "Reviewing"),
            ],
            Some("c2"),
        ),
    );
    for (id, asset) in [("t-1", 1_001), ("t-2", 2_002), ("t-3", 3_003)] {
        env.route(
            Method::Get,
            &format!("asset-delivery-api/v1/assetId/{asset}"),
            200,
            json!({"location": format!("{CDN}-{id}")}),
        );
        env.transport.route_bytes(
            Method::Get,
            &format!("{CDN}-{id}"),
            200,
            vec![],
            format!("PNG-{id}").into_bytes(),
        );
    }
    let imported = run_import(&env, &State::new()).await;
    let path = |label: &str| format!("assets/homepageThumbnails/{label}/image.png");
    // Nothing Roblox says names a thumbnail, so each is named after the kind, and its image is a file.
    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({"homepageThumbnails": {
            "homepageThumbnail": {"image": path("homepageThumbnail")},
            "homepageThumbnail2": {"image": path("homepageThumbnail2")},
            "homepageThumbnail3": {"image": path("homepageThumbnail3")}
        }})
    );
    assert_eq!(
        imported.bindings,
        [
            Binding {
                address: "homepageThumbnails.homepageThumbnail".to_owned(),
                id: "t-1".to_owned()
            },
            Binding {
                address: "homepageThumbnails.homepageThumbnail2".to_owned(),
                id: "t-2".to_owned()
            },
            Binding {
                address: "homepageThumbnails.homepageThumbnail3".to_owned(),
                id: "t-3".to_owned()
            },
        ]
    );
    assert_eq!(
        std::fs::read(env.dir.join(path("homepageThumbnail2"))).unwrap(),
        b"PNG-t-2"
    );
    assert_eq!(imported.files.len(), 3);
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert!(env.writes().is_empty());
    env.assert_matched();

    // What import wrote is what a plan finds, once state has the bindings.
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let second = run_plan(&env, Value::Object(imported.sections.clone()), &state).await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert_eq!(second.resources.len(), 3);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
    env.assert_matched();
}

fn page_with_cursor(rows: Vec<Value>, next: Option<&str>) -> Value {
    json!({"homepageThumbnails": rows, "nextCursor": next})
}

#[tokio::test]
async fn an_imported_thumbnail_that_was_never_uploaded_by_rollout_is_removed_like_any_other() {
    // Roblox's list does not say who made a thumbnail, so import binds every one it lists, and a label
    // taken out of the project afterwards removes the thumbnail whoever made it.
    let env = Env::new("import-then-remove");
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 1_001, "Approved")]),
    );
    env.route(
        Method::Get,
        "asset-delivery-api/v1/assetId/1001",
        200,
        json!({"location": format!("{CDN}-t-1")}),
    );
    env.transport.route_bytes(
        Method::Get,
        &format!("{CDN}-t-1"),
        200,
        vec![],
        b"PNG-t-1".to_vec(),
    );
    env.route(Method::Delete, THUMBS, 200, json!({"t-1": true}));
    let imported = run_import(&env, &State::new()).await;
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let applied = run_apply(&env, json!({}), state).await;
    assert_eq!(
        result(&applied, "homepageThumbnails.homepageThumbnail").outcome,
        Outcome::Removed
    );
    env.assert_writes(&[(Method::Delete, "/thumbnails?homepageThumbnailIds=t-1")]);
}

// ------------------------------------------------------------------------ environments

#[tokio::test]
async fn a_label_shared_by_two_environments_is_each_ones_own_thumbnail() {
    // Production has the label bound to its thumbnail and the file unchanged: nothing to do.
    let production = Env::new("environment-production");
    production.file("art/hero.png", b"HERO-PNG");
    let mut production_state = State::new();
    bind(
        &mut production_state,
        &production,
        "homepageThumbnails.hero",
        "t-prod",
        "9001",
        "art/hero.png",
    );
    production.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-prod", 9_001, "Approved")]),
    );
    let planned = run_plan(&production, hero_project(), &production_state).await;
    assert!(!planned.has_changes(), "{:?}", planned.resources);

    // Staging shares the project and has its own state, which binds nothing: the label is uploaded
    // there, whatever production holds, and the thumbnail it lists is not the label's.
    let staging = Env::new("environment-staging");
    staging.file("art/hero.png", b"HERO-PNG");
    staging.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-other", 7_000, "Approved")]),
    );
    let planned = run_plan(&staging, hero_project(), &State::new()).await;
    let hero = resource(&planned, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::Create);
    assert_eq!(hero.id, None);
    assert!(staging.writes().is_empty());
}

#[tokio::test]
async fn a_label_bound_to_a_thumbnail_this_experience_does_not_list_is_not_read_as_another() {
    // State binds the label to an ID this experience's list lacks (bound by hand, or from another
    // environment): nothing of it is read or written, and a plan says why.
    let env = Env::new("environment-stale");
    env.file("art/hero.png", b"HERO-PNG");
    let mut state = State::new();
    bind(
        &mut state,
        &env,
        "homepageThumbnails.hero",
        "t-elsewhere",
        "7001",
        "art/hero.png",
    );
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-here", 7_000, "Approved")]),
    );
    let planned = run_plan(&env, hero_project(), &state).await;
    let hero = resource(&planned, "homepageThumbnails.hero");
    assert_eq!(hero.action, Action::None, "{hero:?}");
    assert!(hero.changes.is_empty());
    assert_eq!(hero.skipped.len(), 1, "{:?}", hero.skipped);
    assert!(
        hero.skipped[0].reason.contains("no longer has it"),
        "{}",
        hero.skipped[0].reason
    );
    assert!(!planned.has_changes());
    env.assert_writes(&[]);

    // Adopted with `rollout state bind` alone, with no record of a file, the label is not known to
    // hold the image the project names: the first plan replaces it (`rollout import` records the file).
    let adopted = run_plan(&env, hero_project(), &bound_one("t-here")).await;
    assert_eq!(
        resource(&adopted, "homepageThumbnails.hero").action,
        Action::Replace
    );
    env.assert_writes(&[]);
}

#[tokio::test]
async fn a_poll_whose_map_is_not_a_map_is_warned_of_and_waited_through() {
    let env = Env::new("poll-wrong-shape");
    env.file("art/hero.png", b"HERO-PNG");
    env.poll(vec![
        json!({"uploadStatus": 1, "uploadThumbnailStatusDict": ["op-1"]}),
        finished("op-1", "t-1", 9_001, "Approved"),
    ]);
    env.route(Method::Post, UPLOAD, 200, started("hero.png", "op-1"));
    env.route(
        Method::Get,
        THUMBS,
        200,
        page(vec![row("t-1", 9_001, "Approved")]),
    );
    let applied = run_apply(&env, hero_project(), State::new()).await;
    let hero = result(&applied, "homepageThumbnails.hero");
    assert_eq!(hero.outcome, Outcome::Created, "{:?}", hero.error);
    assert!(
        applied.report.warnings.iter().any(|w| {
            w.pointer == "/uploadThumbnailStatusDict"
                && w.expected == "object"
                && w.found == "array"
        }),
        "{:?}",
        applied.report.warnings
    );
    assert_eq!(env.count(Method::Get, "uploads/status"), 2);
}

#[path = "round29_tests.rs"]
mod round29;

#[path = "round30_tests.rs"]
mod round30;

#[path = "round31_tests.rs"]
mod round31;

#[path = "round32_tests.rs"]
mod round32;

#[path = "round33_tests.rs"]
mod round33;
