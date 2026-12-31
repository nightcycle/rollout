//! Tests for the `dashboard` kind through the engine, over the built-in definition: import, create,
//! update (a metadata call and a publish, each quoting an etag read just before it), removal, and
//! what a dashboard with no name or no document is planned as.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Every test that applies checks that each request that is
//! not a GET is one it expected, with its exact body, and that no request fell outside the routes.
//! Each test uses a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client};

/// What every request to the dashboards of experience 100 contains, and the one dashboard the
/// single-dashboard tests use.
const ROOT: &str = "analytics-custom-dashboards/v1/universes/100/custom-dashboards";
const D1: &str = "analytics-custom-dashboards/v1/universes/100/custom-dashboards/d1";
const ACTIVE: &str = "DASHBOARD_LIFECYCLE_STATE_ACTIVE";
const DELETED: &str = "DASHBOARD_LIFECYCLE_STATE_DELETED";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-dashboard-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn dashboards() -> Vec<Definition> {
    vec![definition("dashboard")]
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

    /// The first `times` matching requests are answered with `body`.
    fn route_times(&self, method: Method, fragment: &str, body: Value, times: usize) {
        self.transport
            .route_json_times(method, fragment, 200, body, times);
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

    /// The requests, as `METHOD tail-of-the-path`, in order.
    fn sequence(&self) -> Vec<String> {
        self.requests()
            .iter()
            .map(|r| {
                let tail = r.url.split("/universes/100/").nth(1).unwrap_or(&r.url);
                format!("{} {tail}", r.method)
            })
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
        for (request, (method, tail, body)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request.url.ends_with(tail),
                "{} does not end with {tail}",
                request.url
            );
            assert_eq!(body_of(request), body, "{}", request.url);
        }
        self.assert_matched();
    }

    fn assert_no_writes(&self) {
        self.assert_writes(&[]);
    }
}

fn body_of(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

/// A row of the list.
fn row(id: &str, name: &str, state: &str) -> Value {
    json!({"dashboardId": id, "universeId": "100", "name": name, "lifecycleState": state})
}

/// A document as the project writes it.
fn document(title: &str) -> Value {
    json!({"schemaVersion": 1, "config": {"title": title}})
}

/// A dashboard as the read gives it, with every field the kind reads.
fn detail(id: &str, name: &str, pinned: bool, etag: &str, document: Value) -> Value {
    json!({"dashboard": {
        "metadata": {
            "dashboardId": id,
            "name": name,
            "description": format!("{name} description"),
            "isPinned": pinned,
            "headEtag": etag,
            "latestPublishedVersion": "v1"
        },
        "document": document
    }})
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions: &dashboards(),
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
        definitions: &dashboards(),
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
    import(
        &env.client,
        &ImportInput {
            definitions: &dashboards(),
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

fn bound(label: &str, id: &str) -> State {
    let mut state = State::new();
    state.bind(&format!("dashboards.{label}"), id);
    state
}

// ------------------------------------------------------------------------------------ import

#[tokio::test]
async fn import_reads_both_pages_and_leaves_a_deleted_dashboard_out() {
    let env = Env::new("import");
    // The single-dashboard routes first: their URLs also contain the list's.
    env.route(
        Method::Get,
        "/custom-dashboards/d1",
        200,
        detail("d1", "Alpha", true, "e1", document("alpha")),
    );
    env.route(
        Method::Get,
        "/custom-dashboards/d2",
        200,
        detail("d2", "Beta", false, "e2", document("beta")),
    );
    env.route(
        Method::Get,
        "pageToken=p2",
        200,
        json!({"dashboards": [row("d2", "Beta", ACTIVE), row("d3", "Gone", DELETED)]}),
    );
    env.route(
        Method::Get,
        ROOT,
        200,
        json!({"dashboards": [row("d1", "Alpha", ACTIVE)], "nextPageToken": "p2"}),
    );

    let imported = run_import(&env, &State::new()).await;

    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({"dashboards": {
            "alpha": {
                "name": "Alpha",
                "description": "Alpha description",
                "isPinned": true,
                "document": document("alpha")
            },
            "beta": {
                "name": "Beta",
                "description": "Beta description",
                "isPinned": false,
                "document": document("beta")
            }
        }})
    );
    let bindings: Vec<(&str, &str)> = imported
        .bindings
        .iter()
        .map(|b| (b.address.as_str(), b.id.as_str()))
        .collect();
    assert_eq!(
        bindings,
        [("dashboards.alpha", "d1"), ("dashboards.beta", "d2")]
    );
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    // The deleted one was neither read nor written.
    assert!(
        env.requests().iter().all(|r| !r.url.contains("/d3")),
        "{:?}",
        env.sequence()
    );
    env.assert_no_writes();

    // What import wrote is what a plan finds: nothing to do, and nothing that could not be read.
    let mut state = State::new();
    for binding in &imported.bindings {
        state.bind(&binding.address, &binding.id);
    }
    let second = run_plan(&env, Value::Object(imported.sections.clone()), &state).await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert_eq!(second.resources.len(), 2);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
    assert!(second.warnings.is_empty(), "{:?}", second.warnings);
    env.assert_no_writes();
}

#[tokio::test]
async fn a_list_with_no_dashboards_field_is_no_items_and_no_warning() {
    let env = Env::new("import-none");
    // What Roblox sends when there are none: the field is left out altogether.
    env.route(Method::Get, ROOT, 200, json!({}));

    let imported = run_import(&env, &State::new()).await;
    assert!(imported.sections.is_empty(), "{:?}", imported.sections);
    assert!(imported.bindings.is_empty());
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);

    // A plan over an empty project, with nothing bound, lists nothing and says nothing.
    let planned = run_plan(&env, json!({}), &State::new()).await;
    assert!(planned.resources.is_empty());
    assert!(!planned.has_changes());
    assert!(planned.warnings.is_empty(), "{:?}", planned.warnings);
    env.assert_no_writes();
}

// ------------------------------------------------------------------------------------ create

fn new_dashboard(extra: Value) -> Value {
    let mut fields = json!({"name": "Main", "document": document("main")});
    for (key, value) in extra.as_object().cloned().unwrap_or_default() {
        fields[key] = value;
    }
    json!({"dashboards": {"main": fields}})
}

#[tokio::test]
async fn a_dashboard_in_the_project_and_not_bound_is_created_with_one_post_and_bound_to_its_id() {
    let env = Env::new("create");
    let planned = run_plan(&env, new_dashboard(json!({})), &State::new()).await;
    let main = resource(&planned, "dashboards.main");
    assert_eq!(main.action, Action::Create);
    assert_eq!(main.id, None);
    let names: Vec<&str> = main.changes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["name", "document"]);
    assert!(main.skipped.is_empty(), "{:?}", main.skipped);
    assert!(env.requests().is_empty());

    env.route(
        Method::Post,
        ROOT,
        200,
        json!({"dashboard": {"metadata": {"dashboardId": "d9"}}}),
    );
    env.route(
        Method::Get,
        "/custom-dashboards/d9",
        200,
        detail("d9", "Main", false, "e1", document("main")),
    );
    let applied = run_apply(&env, new_dashboard(json!({})), State::new()).await;

    // The one write is the create, and its body holds what the project set and nothing else: the
    // spec has no `isPinned` on a create.
    env.assert_writes(&[(
        Method::Post,
        ROOT,
        json!({"name": "Main", "document": document("main")}),
    )]);
    let main = result(&applied, "dashboards.main");
    assert_eq!(main.outcome, Outcome::Created, "{main:?}");
    assert_eq!(main.id.as_deref(), Some("d9"));
    assert_eq!(main.written, ["name", "document"]);
    assert!(main.unconfirmed.is_empty(), "{main:?}");
    assert!(applied.report.succeeded());
    assert_eq!(applied.state.resource("dashboards.main").unwrap().id, "d9");
}

#[tokio::test]
async fn a_pinned_dashboard_is_created_and_then_pinned_quoting_an_etag_read_after_the_create() {
    let env = Env::new("create-pinned");
    env.route(
        Method::Post,
        ROOT,
        200,
        json!({"dashboard": {"metadata": {"dashboardId": "d9"}}}),
    );
    // The read after the create gives the etag the pin quotes; the last read confirms.
    env.route_times(
        Method::Get,
        "/custom-dashboards/d9",
        detail("d9", "Main", false, "e-after-create", document("main")),
        1,
    );
    env.route(
        Method::Get,
        "/custom-dashboards/d9",
        200,
        detail("d9", "Main", true, "e-after-pin", document("main")),
    );
    env.route(
        Method::Patch,
        "/custom-dashboards/d9/metadata",
        200,
        json!({}),
    );

    let applied = run_apply(&env, new_dashboard(json!({"isPinned": true})), State::new()).await;

    assert_eq!(
        env.sequence(),
        [
            "POST custom-dashboards",
            "GET custom-dashboards/d9",
            "PATCH custom-dashboards/d9/metadata",
            "GET custom-dashboards/d9",
        ]
    );
    env.assert_writes(&[
        (
            Method::Post,
            ROOT,
            json!({"name": "Main", "document": document("main")}),
        ),
        (
            Method::Patch,
            "/custom-dashboards/d9/metadata",
            json!({"expectedHeadEtag": "e-after-create", "patch": {"isPinned": true}}),
        ),
    ]);
    let main = result(&applied, "dashboards.main");
    assert_eq!(main.outcome, Outcome::Created, "{main:?}");
    assert_eq!(main.written, ["name", "document", "isPinned"]);
    assert!(main.unconfirmed.is_empty(), "{main:?}");
    assert!(applied.report.succeeded());
}

// ------------------------------------------------------------------------------------ update

/// The read answers four times: for the plan, for the fresh read before the metadata call, for
/// the fresh read before the publish, and for the read-back after it. The etags differ.
fn read_four_times(env: &Env) {
    let old = document("old");
    env.route_times(
        Method::Get,
        D1,
        detail("d1", "Old", false, "e-plan", old.clone()),
        1,
    );
    env.route_times(
        Method::Get,
        D1,
        detail("d1", "Old", false, "e-first", old.clone()),
        1,
    );
    env.route_times(
        Method::Get,
        D1,
        detail("d1", "New", false, "e-second", old),
        1,
    );
    env.route(
        Method::Get,
        D1,
        200,
        detail("d1", "New", false, "e-after", document("new")),
    );
}

#[tokio::test]
async fn a_changed_name_and_document_are_two_calls_each_quoting_an_etag_read_just_before_it() {
    let env = Env::new("update");
    read_four_times(&env);
    env.route(Method::Patch, "/d1/metadata", 200, json!({}));
    env.route(Method::Post, "/d1/publish", 200, json!({}));

    let project = json!({"dashboards": {"main": {
        "name": "New",
        "description": "Old description",
        "isPinned": false,
        "document": document("new")
    }}});
    let applied = run_apply(&env, project, bound("main", "d1")).await;

    assert_eq!(
        env.sequence(),
        [
            "GET custom-dashboards/d1",
            "GET custom-dashboards/d1",
            "PATCH custom-dashboards/d1/metadata",
            "GET custom-dashboards/d1",
            "POST custom-dashboards/d1/publish",
            "GET custom-dashboards/d1",
        ]
    );
    env.assert_writes(&[
        (
            Method::Patch,
            "/d1/metadata",
            json!({"expectedHeadEtag": "e-first", "patch": {"name": "New"}}),
        ),
        (
            Method::Post,
            "/d1/publish",
            json!({"expectedHeadEtag": "e-second", "document": document("new")}),
        ),
    ]);
    let main = result(&applied, "dashboards.main");
    assert_eq!(main.outcome, Outcome::Updated, "{main:?}");
    assert_eq!(main.written, ["name", "document"]);
    assert!(main.unconfirmed.is_empty(), "{main:?}");
    assert!(main.error.is_none());
    assert!(applied.report.succeeded());
}

#[tokio::test]
async fn a_fresh_read_that_fails_before_the_publish_leaves_the_publish_unsent_and_the_name_written()
{
    let env = Env::new("update-fresh-fails");
    let old = document("old");
    env.route_times(
        Method::Get,
        D1,
        detail("d1", "Old", false, "e-plan", old.clone()),
        1,
    );
    env.route_times(
        Method::Get,
        D1,
        detail("d1", "Old", false, "e-first", old),
        1,
    );
    // The read before the publish fails, and so does every one after it.
    env.route(
        Method::Get,
        D1,
        500,
        json!({"errors": [{"code": 0, "message": "down"}]}),
    );
    env.route(Method::Patch, "/d1/metadata", 200, json!({}));

    let project = json!({"dashboards": {"main": {"name": "New", "document": document("new")}}});
    let applied = run_apply(&env, project, bound("main", "d1")).await;

    // The metadata call went; the publish did not.
    env.assert_writes(&[(
        Method::Patch,
        "/d1/metadata",
        json!({"expectedHeadEtag": "e-first", "patch": {"name": "New"}}),
    )]);
    let main = result(&applied, "dashboards.main");
    assert_eq!(main.outcome, Outcome::Failed, "{main:?}");
    assert_eq!(main.written, ["name"]);
    assert_eq!(
        main.error.as_deref(),
        Some(
            "target `publish`: fixed `/expectedHeadEtag`: `$read.dashboard:/dashboard/metadata/headEtag` could not be read: HTTP 500: down (parameter `/expectedHeadEtag`)"
        )
    );
    assert!(!applied.report.succeeded());
    // It stays bound: it exists, and only the document was not written.
    assert_eq!(applied.state.resource("dashboards.main").unwrap().id, "d1");
}

// ------------------------------------------------------------------------------------ remove

#[tokio::test]
async fn a_removed_dashboard_is_deleted_quoting_its_etag_and_state_forgets_it() {
    let env = Env::new("remove");
    env.route(
        Method::Get,
        D1,
        200,
        detail("d1", "Old", false, "e-now", document("old")),
    );
    env.route(Method::Post, "/d1/delete", 200, json!({}));

    let state = bound("main", "d1");
    let planned = run_plan(&env, json!({}), &state).await;
    assert_eq!(resource(&planned, "dashboards.main").action, Action::Remove);
    assert!(env.requests().is_empty());

    let applied = run_apply(&env, json!({}), state).await;
    assert_eq!(
        env.sequence(),
        [
            "GET custom-dashboards/d1",
            "POST custom-dashboards/d1/delete"
        ]
    );
    env.assert_writes(&[(
        Method::Post,
        "/d1/delete",
        json!({"expectedHeadEtag": "e-now"}),
    )]);
    assert_eq!(
        result(&applied, "dashboards.main").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("dashboards.main").is_none());
    assert!(applied.report.succeeded());
}

// ------------------------------------------------------------------------------------ what is required

/// The spec requires no field on a create: `name`, `description` and `document` are each
/// optional. So a dashboard with no `name`, no `document`, or neither, is planned as a create of
/// what it does set, and created by a POST that holds exactly that. The label is not used as a
/// name.
#[tokio::test]
async fn a_dashboard_with_no_name_or_no_document_is_created_with_what_it_has() {
    let cases = [
        (
            json!({"document": document("main")}),
            vec!["document"],
            json!({"document": document("main")}),
        ),
        (
            json!({"name": "Main"}),
            vec!["name"],
            json!({"name": "Main"}),
        ),
        (json!({}), vec![], json!({})),
    ];
    for (fields, names, body) in cases {
        let env = Env::new("required");
        let project = json!({"dashboards": {"main": fields}});
        let planned = run_plan(&env, project.clone(), &State::new()).await;
        let main = resource(&planned, "dashboards.main");
        assert_eq!(main.action, Action::Create, "{fields:?}");
        assert!(main.skipped.is_empty(), "{:?}", main.skipped);
        let planned_names: Vec<&str> = main.changes.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(planned_names, names);
        assert!(planned.has_changes());

        env.route(
            Method::Post,
            ROOT,
            200,
            json!({"dashboard": {"metadata": {"dashboardId": "d9"}}}),
        );
        env.route(
            Method::Get,
            "/custom-dashboards/d9",
            200,
            detail("d9", "Main", false, "e", document("main")),
        );
        let applied = run_apply(&env, project, State::new()).await;
        env.assert_writes(&[(Method::Post, ROOT, body)]);
        let main = result(&applied, "dashboards.main");
        assert_eq!(main.outcome, Outcome::Created, "{main:?}");
        assert_eq!(main.written, names);
        assert!(applied.report.succeeded());
    }
}
