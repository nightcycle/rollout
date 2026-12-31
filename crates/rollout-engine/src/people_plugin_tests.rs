//! Tests for the three kinds of translator and for plugins, through the engine, over the built-in
//! definitions.
//!
//! The three kinds of translator share one list on Roblox, and a user and a group can have the same
//! ID. A plugin has no list and no parent: it is known only from state.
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
use crate::import::{Binding, ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::testing::{RoutedClient, definition, routed_client, routed_client_without_cookie};

/// The list of everyone who may translate experience 100, and the call that changes it. Routes are
/// by method too, so the one fragment serves both.
const LIST: &str = "game-localization-roles/games/100/roles/translator/assignees";
const ROLES: &str = "game-localization-roles/games/100";
/// The batch read of plugins, and one plugin's update.
const PLUGINS: &str = "/v1/plugins";
const PLUGIN_4242: &str = "/v1/plugins/4242";

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-people-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The three kinds of translator, in the order the built-in list has them.
fn people() -> Vec<Definition> {
    vec![
        definition("translator"),
        definition("translatorGroup"),
        definition("translatorGroupRole"),
    ]
}

fn plugins() -> Vec<Definition> {
    vec![definition("plugin")]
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

    /// An environment whose client has a key and no cookie, or a cookie its policy forbids.
    fn without_cookie(name: &str, key_only: bool) -> Self {
        let (client, transport) = routed_client_without_cookie(key_only);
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
        self.route(Method::Get, LIST, 200, json!({"data": rows}));
        self.route(Method::Patch, ROLES, 200, json!({}));
    }

    /// The first request for the list is answered with `first`, every later one with `later`.
    fn list_then(&self, first: Vec<Value>, later: Vec<Value>) {
        self.transport
            .route_json_times(Method::Get, LIST, 200, json!({"data": first}), 1);
        self.list(later);
    }

    /// The first read of the plugins is answered with `first`, every later one with `later`.
    fn plugins_then(&self, first: Value, later: Value) {
        self.transport
            .route_json_times(Method::Get, PLUGINS, 200, first, 1);
        self.route(Method::Get, PLUGINS, 200, later);
        self.route(Method::Patch, PLUGIN_4242, 200, json!({}));
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    fn gets(&self, fragment: &str) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method == Method::Get && r.url.contains(fragment))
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
        for (request, (method, fragment, body)) in writes.iter().zip(expected) {
            assert_eq!(request.method, *method, "{}", request.url);
            assert!(
                request.url.ends_with(fragment),
                "{} does not end with {fragment}",
                request.url
            );
            assert_eq!(body_of(request), body, "{}", request.url);
        }
        self.assert_matched();
    }

    /// Nothing was sent that changes anything, and no request fell outside the routes.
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

/// One row of the list.
fn assignee(id: u64, kind: &str, name: &str) -> Value {
    json!({"id": id, "type": kind, "name": name})
}

/// A plugin as the batch read gives it, with every field the kind reads.
fn plugin_row(id: u64, name: &str, comments: bool) -> Value {
    json!({
        "id": id,
        "name": name,
        "description": format!("{name} description"),
        "commentsEnabled": comments,
        "versionId": 9,
        "created": "2026-01-01T00:00:00Z",
        "updated": "2026-02-01T00:00:00Z"
    })
}

fn plugin_rows(rows: Vec<Value>) -> Value {
    json!({"data": rows})
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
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

// ------------------------------------------------------------ translators: import

#[tokio::test]
async fn import_splits_one_list_into_the_three_kinds_by_type_even_when_ids_collide() {
    let env = Env::new("import");
    env.list(vec![
        assignee(156, "user", "alice"),
        assignee(156, "group", "The Group"),
        assignee(77, "groupRole", "Moderators"),
    ]);
    let imported = run_import(&env, &people(), &State::new()).await;

    // A name Roblox gives is read-only, so a label stands for the item and holds nothing.
    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({
            "translators": {"156": {}},
            "translatorGroups": {"156": {}},
            "translatorGroupRoles": {"77": {}}
        })
    );
    assert_eq!(
        imported.bindings,
        [
            Binding {
                address: "translators.156".to_owned(),
                id: "156".to_owned()
            },
            Binding {
                address: "translatorGroups.156".to_owned(),
                id: "156".to_owned()
            },
            Binding {
                address: "translatorGroupRoles.77".to_owned(),
                id: "77".to_owned()
            },
        ]
    );
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert!(env.writes().is_empty());
    env.assert_matched();
    let import_gets = env.gets(LIST).len();

    // What import wrote is what a plan finds: nothing to do, in each of the three kinds.
    let second = run_plan(
        &env,
        &people(),
        Value::Object(imported.sections.clone()),
        &State::new(),
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert_eq!(second.resources.len(), 3);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
    assert!(env.writes().is_empty());
    env.assert_matched();
    let plan_gets = env.gets(LIST).len() - import_gets;

    // The three kinds read the same list, and each asks for it: three requests in import and three
    // in plan. Only a read source that does not use the item's ID is shared between items.
    assert_eq!(import_gets, 3);
    assert_eq!(plan_gets, 3);
    // The list is asked for the translator role of the experience, and nothing else.
    for request in env.gets(LIST) {
        assert!(
            request
                .url
                .ends_with("/v1/game-localization-roles/games/100/roles/translator/assignees"),
            "{}",
            request.url
        );
    }
}

#[tokio::test]
async fn import_leaves_a_kind_with_no_row_of_its_type_out() {
    let env = Env::new("import-one-type");
    env.list(vec![assignee(9, "group", "Only Group")]);
    let imported = run_import(&env, &people(), &State::new()).await;
    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({"translatorGroups": {"9": {}}})
    );
    assert_eq!(imported.bindings.len(), 1);
    assert_eq!(imported.bindings[0].address, "translatorGroups.9");
}

#[tokio::test]
async fn import_with_a_key_that_lacks_the_scope_leaves_each_kind_out_with_the_reason() {
    let env = Env::new("import-403");
    env.route(
        Method::Get,
        LIST,
        403,
        json!({"errors": [{"code": 0, "message": "no scope"}]}),
    );
    let imported = run_import(&env, &people(), &State::new()).await;
    assert!(imported.sections.is_empty(), "{:?}", imported.sections);
    assert!(imported.bindings.is_empty());
    let addresses: Vec<&str> = imported
        .skipped
        .iter()
        .map(|s| s.address.as_str())
        .collect();
    assert_eq!(
        addresses,
        ["translators", "translatorGroups", "translatorGroupRoles"]
    );
    for skipped in &imported.skipped {
        assert!(
            skipped.reason.contains("could not be listed"),
            "{skipped:?}"
        );
        assert!(skipped.reason.contains("403"), "{skipped:?}");
    }
    assert!(env.writes().is_empty());
    env.assert_matched();
}

// ------------------------------------------------------------- translators: create

#[tokio::test]
async fn a_user_in_the_project_and_not_in_the_list_is_created_and_then_confirmed() {
    let env = Env::new("create-user");
    env.list_then(vec![], vec![assignee(200, "user", "carol")]);
    let project = json!({"translators": {"200": {}}});

    let planned = run_plan(&env, &people(), project.clone(), &State::new()).await;
    let user = resource(&planned, "translators.200");
    assert_eq!(user.action, Action::Create);
    assert_eq!(user.id.as_deref(), Some("200"));
    assert!(user.changes.is_empty());
    assert!(user.skipped.is_empty());
    assert!(env.writes().is_empty());

    // The plan consumed the empty list; the confirmation after the write sees the new row.
    let env = Env::new("create-user-apply");
    env.list_then(vec![], vec![assignee(200, "user", "carol")]);
    let applied = run_apply(&env, &people(), project, State::new()).await;
    let user = result(&applied, "translators.200");
    assert_eq!(user.outcome, Outcome::Created);
    assert!(user.error.is_none(), "{:?}", user.error);
    // The list has it, so there is nothing unconfirmed.
    assert!(user.unconfirmed.is_empty(), "{:?}", user.unconfirmed);
    assert!(user.skipped.is_empty(), "{:?}", user.skipped);
    assert_eq!(applied.state.resource("translators.200").unwrap().id, "200");
    // The ID is a JSON number, not text.
    env.assert_writes(&[(
        Method::Patch,
        "/v1/game-localization-roles/games/100",
        json!({"assigneeId": 200, "assigneeType": "user", "role": "translator", "revoke": false}),
    )]);
    assert!(
        matches!(body_of(&env.writes()[0]), Value::Object(o) if o["assigneeId"].is_u64()),
        "assigneeId is not a number"
    );
    // The plan reads the list, and the confirmation reads it again.
    assert_eq!(env.gets(LIST).len(), 2);
}

#[tokio::test]
async fn a_created_translator_the_list_does_not_show_is_unconfirmed_not_failed() {
    let env = Env::new("create-unconfirmed");
    env.list(vec![]);
    let applied = run_apply(
        &env,
        &people(),
        json!({"translators": {"200": {}}}),
        State::new(),
    )
    .await;
    let user = result(&applied, "translators.200");
    assert_eq!(user.outcome, Outcome::Created);
    assert!(user.error.is_none());
    assert_eq!(user.unconfirmed.len(), 1, "{:?}", user.unconfirmed);
    assert_eq!(user.unconfirmed[0].name, "(list)");
    assert_eq!(
        user.unconfirmed[0].reason,
        "Roblox's list does not have it yet"
    );
    // It is bound all the same: the write was made.
    assert_eq!(applied.state.resource("translators.200").unwrap().id, "200");
    env.assert_writes(&[(
        Method::Patch,
        "/v1/game-localization-roles/games/100",
        json!({"assigneeId": 200, "assigneeType": "user", "role": "translator", "revoke": false}),
    )]);
}

#[tokio::test]
async fn a_group_with_the_id_of_a_listed_user_is_still_a_create_and_says_group() {
    let env = Env::new("create-group-collision");
    // Each kind lists on its own: the two plans see the user alone, and the group's confirmation
    // sees both.
    env.transport.route_json_times(
        Method::Get,
        LIST,
        200,
        json!({"data": [assignee(200, "user", "carol")]}),
        2,
    );
    env.list(vec![
        assignee(200, "user", "carol"),
        assignee(200, "group", "The Group"),
    ]);
    let project = json!({"translators": {"200": {}}, "translatorGroups": {"200": {}}});

    let applied = run_apply(&env, &people(), project, State::new()).await;
    // The user is there already: the filter keeps the group's row from standing for it, and the
    // user's row from standing for the group.
    assert_eq!(
        result(&applied, "translators.200").outcome,
        Outcome::Unchanged
    );
    let group = result(&applied, "translatorGroups.200");
    assert_eq!(group.outcome, Outcome::Created);
    assert!(group.unconfirmed.is_empty(), "{:?}", group.unconfirmed);
    assert_eq!(
        applied.state.resource("translatorGroups.200").unwrap().id,
        "200"
    );
    env.assert_writes(&[(
        Method::Patch,
        "/v1/game-localization-roles/games/100",
        json!({"assigneeId": 200, "assigneeType": "group", "role": "translator", "revoke": false}),
    )]);
}

#[tokio::test]
async fn a_group_role_is_created_with_its_own_type() {
    let env = Env::new("create-role");
    env.list_then(vec![], vec![assignee(77, "groupRole", "Moderators")]);
    let applied = run_apply(
        &env,
        &people(),
        json!({"translatorGroupRoles": {"77": {}}}),
        State::new(),
    )
    .await;
    let role = result(&applied, "translatorGroupRoles.77");
    assert_eq!(role.outcome, Outcome::Created);
    assert!(role.unconfirmed.is_empty(), "{:?}", role.unconfirmed);
    env.assert_writes(&[(
        Method::Patch,
        "/v1/game-localization-roles/games/100",
        json!({"assigneeId": 77, "assigneeType": "groupRole", "role": "translator", "revoke": false}),
    )]);
}

// ------------------------------------------------------------- translators: remove

#[tokio::test]
async fn a_user_removed_from_the_project_is_revoked_and_the_group_with_its_id_is_untouched() {
    let live = vec![
        assignee(200, "user", "carol"),
        assignee(200, "group", "The Group"),
    ];
    let state = bound(&[("translators.200", "200"), ("translatorGroups.200", "200")]);
    let project = json!({"translatorGroups": {"200": {}}});

    let env = Env::new("remove-plan");
    env.list(live.clone());
    let planned = run_plan(&env, &people(), project.clone(), &state).await;
    assert_eq!(resource(&planned, "translators.200").action, Action::Remove);
    assert_eq!(
        resource(&planned, "translators.200").id.as_deref(),
        Some("200")
    );
    assert_eq!(
        resource(&planned, "translatorGroups.200").action,
        Action::None
    );
    assert!(env.writes().is_empty());

    let env = Env::new("remove-apply");
    // After the revoke the list holds the group alone.
    env.list_then(live, vec![assignee(200, "group", "The Group")]);
    let applied = run_apply(&env, &people(), project, state).await;
    assert_eq!(
        result(&applied, "translators.200").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("translators.200").is_none());
    // The group, which has the same ID, is still managed, and nothing was sent for it.
    assert_eq!(
        applied.state.resource("translatorGroups.200").unwrap().id,
        "200"
    );
    assert!(
        applied
            .report
            .resources
            .iter()
            .all(|r| r.address != "translatorGroups.200" || r.outcome != Outcome::Removed)
    );
    env.assert_writes(&[(
        Method::Patch,
        "/v1/game-localization-roles/games/100",
        json!({"assigneeId": 200, "assigneeType": "user", "role": "translator", "revoke": true}),
    )]);
}

// ------------------------------------------------------- translators: a bad label

#[tokio::test]
async fn a_label_that_is_not_a_number_is_reported_and_nothing_is_sent() {
    let project = json!({"translators": {"alice": {}}});

    let env = Env::new("label-plan");
    env.list(vec![]);
    let planned = run_plan(&env, &people(), project.clone(), &State::new()).await;
    // The label is the ID, so the plan can tell the call cannot be built: it is a skip with the
    // builder's reason, and nothing is planned.
    let alice = resource(&planned, "translators.alice");
    assert_eq!(alice.action, Action::None);
    assert_eq!(alice.id.as_deref(), Some("alice"));
    assert!(alice.changes.is_empty());
    assert_eq!(alice.skipped.len(), 1, "{:?}", alice.skipped);
    assert_eq!(alice.skipped[0].name, "(create)");
    assert_eq!(
        alice.skipped[0].reason,
        "target `create`: fixed `/assigneeId`: expected an ID of digits to send as a number, found \"alice\""
    );
    assert!(!planned.has_changes());
    assert!(env.writes().is_empty());
    env.assert_matched();

    let env = Env::new("label-apply");
    env.list(vec![]);
    let applied = run_apply(&env, &people(), project, State::new()).await;
    let alice = result(&applied, "translators.alice");
    assert_eq!(alice.outcome, Outcome::Unchanged);
    assert!(alice.written.is_empty());
    assert!(alice.error.is_none());
    assert_eq!(alice.skipped.len(), 1);
    assert_eq!(
        alice.skipped[0].reason,
        "target `create`: fixed `/assigneeId`: expected an ID of digits to send as a number, found \"alice\""
    );
    assert!(applied.report.succeeded());
    assert!(applied.state.resource("translators.alice").is_none());
    env.assert_no_writes();
}

// ------------------------------------------------- translators: a key without the scope

#[tokio::test]
async fn with_no_scope_each_kind_is_left_unread_nothing_is_written_and_the_rest_goes_ahead() {
    let env = Env::new("plan-403");
    env.route(
        Method::Get,
        LIST,
        403,
        json!({"errors": [{"code": 0, "message": "no scope"}]}),
    );
    env.route(
        Method::Get,
        PLUGINS,
        200,
        plugin_rows(vec![plugin_row(4242, "Editor", true)]),
    );
    env.route(Method::Patch, PLUGIN_4242, 200, json!({}));
    let mut definitions = people();
    definitions.extend(plugins());
    let project = json!({
        "translators": {"200": {}},
        "translatorGroups": {"200": {}},
        "translatorGroupRoles": {"200": {}},
        "plugins": {"editor": {"name": "Editor 2"}}
    });
    let state = bound(&[("plugins.editor", "4242")]);

    let planned = run_plan(&env, &definitions, project.clone(), &state).await;
    for address in [
        "translators.200",
        "translatorGroups.200",
        "translatorGroupRoles.200",
    ] {
        let found = resource(&planned, address);
        // Nothing says whether it exists, so nothing is created.
        assert_eq!(found.action, Action::None, "{address}");
        assert_eq!(found.skipped.len(), 1, "{address}: {:?}", found.skipped);
        assert_eq!(found.skipped[0].name, "(list)");
        assert!(
            found.skipped[0].reason.contains("could not tell whether"),
            "{:?}",
            found.skipped
        );
        assert!(
            found.skipped[0].reason.contains("403"),
            "{:?}",
            found.skipped
        );
    }
    // The plugin is planned as if nothing had gone wrong.
    let plugin = resource(&planned, "plugins.editor");
    assert_eq!(plugin.action, Action::Update);
    assert_eq!(plugin.changes.len(), 1);
    assert!(env.writes().is_empty());

    let applied = run_apply(&env, &definitions, project, state).await;
    for address in [
        "translators.200",
        "translatorGroups.200",
        "translatorGroupRoles.200",
    ] {
        let found = result(&applied, address);
        assert_ne!(found.outcome, Outcome::Created, "{address}");
        assert_ne!(found.outcome, Outcome::Failed, "{address}");
        assert!(applied.state.resource(address).is_none(), "{address}");
    }
    assert_eq!(result(&applied, "plugins.editor").outcome, Outcome::Updated);
    // The only write is the plugin's.
    env.assert_writes(&[(Method::Patch, PLUGIN_4242, json!({"name": "Editor 2"}))]);
}

// ------------------------------------------------------------------ plugins: plan

fn editor_project() -> Value {
    json!({"plugins": {"editor": {"name": "Editor 2", "commentsEnabled": false}}})
}

#[tokio::test]
async fn a_bound_plugin_is_read_by_id_and_picked_from_a_response_that_holds_another_first() {
    let env = Env::new("plugin-plan");
    env.route(
        Method::Get,
        PLUGINS,
        200,
        plugin_rows(vec![
            plugin_row(1, "Someone else's", false),
            plugin_row(4242, "Editor", true),
        ]),
    );
    let state = bound(&[("plugins.editor", "4242")]);
    let planned = run_plan(&env, &plugins(), editor_project(), &state).await;

    let editor = resource(&planned, "plugins.editor");
    assert_eq!(editor.action, Action::Update);
    assert_eq!(editor.id.as_deref(), Some("4242"));
    let changes: Vec<(&str, Option<&Value>, &Value)> = editor
        .changes
        .iter()
        .map(|c| (c.name.as_str(), c.from.as_ref(), &c.to))
        .collect();
    assert_eq!(
        changes,
        [
            ("name", Some(&json!("Editor")), &json!("Editor 2")),
            ("commentsEnabled", Some(&json!(true)), &json!(false)),
        ]
    );
    assert!(editor.skipped.is_empty(), "{:?}", editor.skipped);
    // One batch read, with the ID in the query, and nothing else.
    let requests = env.transport.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0].method, Method::Get);
    assert!(
        requests[0].url.ends_with("/v1/plugins?pluginIds=4242"),
        "{}",
        requests[0].url
    );
    env.assert_no_writes();
}

#[tokio::test]
async fn two_changed_settings_of_a_plugin_are_one_patch_with_those_two_fields() {
    let env = Env::new("plugin-apply");
    env.plugins_then(
        plugin_rows(vec![plugin_row(4242, "Editor", true)]),
        plugin_rows(vec![plugin_row(4242, "Editor 2", false)]),
    );
    let state = bound(&[("plugins.editor", "4242")]);
    let applied = run_apply(&env, &plugins(), editor_project(), state).await;

    let editor = result(&applied, "plugins.editor");
    assert_eq!(editor.outcome, Outcome::Updated);
    assert_eq!(editor.written, ["name", "commentsEnabled"]);
    assert!(editor.unconfirmed.is_empty(), "{:?}", editor.unconfirmed);
    assert!(editor.skipped.is_empty(), "{:?}", editor.skipped);
    assert!(editor.error.is_none(), "{:?}", editor.error);
    assert_eq!(applied.state.resource("plugins.editor").unwrap().id, "4242");
    env.assert_writes(&[(
        Method::Patch,
        PLUGIN_4242,
        json!({"name": "Editor 2", "commentsEnabled": false}),
    )]);
    // The plan reads, and the confirmation reads again; both name the plugin.
    let reads = env.gets(PLUGINS);
    assert_eq!(reads.len(), 2);
    for read in reads {
        assert!(read.url.ends_with("?pluginIds=4242"), "{}", read.url);
    }
}

#[tokio::test]
async fn a_plugin_with_the_values_the_project_sets_has_nothing_to_do() {
    let env = Env::new("plugin-clean");
    env.route(
        Method::Get,
        PLUGINS,
        200,
        plugin_rows(vec![plugin_row(4242, "Editor 2", false)]),
    );
    let state = bound(&[("plugins.editor", "4242")]);
    let planned = run_plan(&env, &plugins(), editor_project(), &state).await;
    assert!(!planned.has_changes());
    assert_eq!(resource(&planned, "plugins.editor").action, Action::None);
    env.assert_no_writes();
}

// ------------------------------------------------------------ plugins: the cookie

#[tokio::test]
async fn a_plugin_change_with_no_cookie_is_skipped_with_the_reason_and_nothing_is_sent() {
    for (key_only, name) in [(false, "plugin-no-cookie"), (true, "plugin-key-only")] {
        let env = Env::without_cookie(name, key_only);
        env.route(
            Method::Get,
            PLUGINS,
            200,
            plugin_rows(vec![plugin_row(4242, "Editor", true)]),
        );
        env.route(Method::Patch, PLUGIN_4242, 200, json!({}));
        let state = bound(&[("plugins.editor", "4242")]);

        let applied = run_apply(&env, &plugins(), editor_project(), state).await;
        let editor = result(&applied, "plugins.editor");
        assert_eq!(editor.outcome, Outcome::Skipped, "key_only {key_only}");
        assert!(editor.written.is_empty());
        assert!(!editor.skipped.is_empty(), "key_only {key_only}");
        let reason = if key_only {
            "this operation only accepts a cookie, and the project is set to key-only"
        } else {
            "this operation only accepts a cookie; set ROBLOSECURITY"
        };
        let skipped: Vec<(&str, &str)> = editor
            .skipped
            .iter()
            .map(|s| (s.name.as_str(), s.reason.as_str()))
            .collect();
        assert_eq!(
            skipped,
            [("name", reason), ("commentsEnabled", reason)],
            "key_only {key_only}"
        );
        env.assert_no_writes();
    }
}

// ----------------------------------------------------- plugins: unreadable or not there

#[tokio::test]
async fn a_response_with_no_row_for_the_plugin_leaves_its_properties_unread_and_plans_no_write() {
    let env = Env::new("plugin-no-row");
    env.route(
        Method::Get,
        PLUGINS,
        200,
        plugin_rows(vec![plugin_row(1, "Someone else's", true)]),
    );
    let state = bound(&[("plugins.editor", "4242")]);
    let planned = run_plan(&env, &plugins(), editor_project(), &state).await;
    let editor = resource(&planned, "plugins.editor");
    assert_eq!(editor.action, Action::None);
    assert!(editor.changes.is_empty());
    let names: Vec<&str> = editor.skipped.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["name", "commentsEnabled"]);
    for skipped in &editor.skipped {
        assert_eq!(
            skipped.reason,
            "the live value could not be read: no element of /data has id 4242"
        );
    }
    assert!(!planned.has_changes());
    env.assert_no_writes();

    // Apply sends nothing either.
    let state = bound(&[("plugins.editor", "4242")]);
    let applied = run_apply(&env, &plugins(), editor_project(), state).await;
    assert_ne!(result(&applied, "plugins.editor").outcome, Outcome::Updated);
    env.assert_no_writes();
}

#[tokio::test]
async fn a_plugin_in_the_project_and_not_bound_cannot_be_created_and_nothing_is_sent() {
    let env = Env::new("plugin-unbound");
    let planned = run_plan(&env, &plugins(), editor_project(), &State::new()).await;
    let editor = resource(&planned, "plugins.editor");
    // An unbound label of a kind with no `create` is a skip in the plan, not a create. The plugin
    // kind has no `list`, so the reason points at `state bind`.
    assert_eq!(editor.action, Action::None);
    assert_eq!(editor.id, None);
    assert!(editor.changes.is_empty());
    assert!(!planned.has_changes());
    assert_eq!(editor.skipped.len(), 1);
    assert_eq!(editor.skipped[0].name, "(create)");
    assert_eq!(
        editor.skipped[0].reason,
        "rollout cannot create a plugin: adopt an existing one with rollout state bind plugins.editor <id>"
    );
    assert!(env.transport.requests().is_empty());

    let applied = run_apply(&env, &plugins(), editor_project(), State::new()).await;
    let editor = result(&applied, "plugins.editor");
    assert_eq!(editor.outcome, Outcome::Unchanged);
    assert_eq!(editor.skipped.len(), 1);
    assert_eq!(editor.skipped[0].name, "(create)");
    assert_eq!(
        editor.skipped[0].reason,
        "rollout cannot create a plugin: adopt an existing one with rollout state bind plugins.editor <id>"
    );
    assert!(applied.state.resource("plugins.editor").is_none());
    assert!(env.transport.requests().is_empty());
}

// --------------------------------------------------------------- plugins: remove, import

#[tokio::test]
async fn a_plugin_removed_from_the_project_is_dropped_from_state_with_no_request() {
    let env = Env::new("plugin-remove");
    let state = bound(&[("plugins.editor", "4242")]);
    let planned = run_plan(&env, &plugins(), json!({}), &state).await;
    assert_eq!(resource(&planned, "plugins.editor").action, Action::Remove);

    let applied = run_apply(&env, &plugins(), json!({}), state).await;
    assert_eq!(result(&applied, "plugins.editor").outcome, Outcome::Removed);
    assert!(applied.state.resource("plugins.editor").is_none());
    assert!(
        env.transport.requests().is_empty(),
        "{:?}",
        env.transport.requests()
    );
}

#[tokio::test]
async fn import_reads_the_bound_plugin_and_writes_its_three_settings() {
    let env = Env::new("plugin-import");
    env.route(
        Method::Get,
        PLUGINS,
        200,
        plugin_rows(vec![
            plugin_row(1, "Someone else's", false),
            plugin_row(4242, "Editor", true),
        ]),
    );
    let state = bound(&[("plugins.editor", "4242")]);
    let imported = run_import(&env, &plugins(), &state).await;
    assert_eq!(
        Value::Object(imported.sections.clone()),
        json!({"plugins": {"editor": {
            "name": "Editor",
            "description": "Editor description",
            "commentsEnabled": true
        }}})
    );
    assert_eq!(
        imported.bindings,
        [Binding {
            address: "plugins.editor".to_owned(),
            id: "4242".to_owned()
        }]
    );
    // Nothing can be discovered, and the kind says so once.
    let kind_skips: Vec<_> = imported
        .skipped
        .iter()
        .filter(|s| s.property.is_none())
        .collect();
    assert_eq!(kind_skips.len(), 1, "{:?}", imported.skipped);
    assert_eq!(kind_skips[0].address, "plugins");
    assert_eq!(
        kind_skips[0].reason,
        "Roblox cannot list these; rollout knows only the ones in its state. Adopt one with rollout state bind."
    );
    assert_eq!(env.gets(PLUGINS).len(), 1);
    env.assert_no_writes();

    // What import wrote is what a plan finds.
    let second = run_plan(
        &env,
        &plugins(),
        Value::Object(imported.sections.clone()),
        &state,
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
}
