//! Tests for the events a group hosts (`groupEvents`), through the engine, over the built-in
//! definitions: the list that tells them from the events a user hosts, the group's ID that is
//! written when an event is created, and the one call each of creating and deleting one is.
//!
//! Roblox gives an event one host field, which names a user or a group, so `events` and
//! `groupEvents` share one list and each keeps only its own. Every client is over a
//! `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection. Every test that applies checks that each request that is not a GET is one it
//! expected, with its exact body, and that no request fell outside the routes. Each test uses a
//! directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::import::{Binding, ImportInput, ImportOptions, ImportResult, apply_to_state, import};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan};
use crate::reader::{ReadContext, list_items, read_context_full};
use crate::testing::{RoutedClient, definition, routed_client};

/// The list and the create, which differ by method; one event's read, update and delete, which
/// differ by method too. A route for an event is by its ID.
const LIST: &str = "universes/100/game-events";

fn one(id: &str) -> String {
    format!("/v3/game-events/{id}")
}

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-group-event-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The two kinds that share the list, in the order the built-in list has them.
fn both() -> Vec<Definition> {
    vec![definition("event"), definition("groupEvent")]
}

fn group_events() -> Vec<Definition> {
    vec![definition("groupEvent")]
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

    /// The list holds these events, and each of them can be read by its own ID.
    fn events(&self, events: &[Value]) {
        self.route(Method::Get, LIST, 200, json!({"gameEvents": events}));
        for event in events {
            let id = event["id"].as_str().unwrap();
            self.route(Method::Get, &one(id), 200, event.clone());
        }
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

    /// The writes were exactly these, in order, with exactly these bodies (`None` for a call with
    /// no body), and no request fell outside the routes.
    fn assert_writes(&self, expected: &[(Method, &str, Option<Value>)]) {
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
                request
                    .url
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .ends_with(suffix),
                "{} does not end with {suffix}",
                request.url
            );
            match (body, request.body.as_ref()) {
                (Some(expected), Some(Body::Json(found))) => {
                    assert_eq!(found, expected, "{}", request.url)
                }
                (None, None) => {}
                (expected, found) => {
                    panic!("{}: expected {expected:?}, found {found:?}", request.url)
                }
            }
        }
        self.assert_matched();
    }
}

/// An event as Roblox answers for one, with every field of the spec's `GameEventResponse`. A
/// `host` of `None` is a null one.
fn event(id: &str, title: &str, host: Option<(&str, u64)>) -> Value {
    json!({
        "id": id,
        "title": title,
        "displayTitle": title,
        "subtitle": "Join us",
        "displaySubtitle": "Join us",
        "description": "A long event",
        "displayDescription": "A long event",
        "startTime": "2027-06-01T00:00:00+00:00",
        "endTime": "2027-06-08T00:00:00+00:00",
        "universeId": 100,
        "placeId": 1234,
        "host": host.map(|(kind, id)| json!({
            "hostType": kind,
            "hostId": id,
            "hostName": "Builders",
            "hasVerifiedBadge": false
        })),
        "visibility": "public",
        "featuringStatus": "enabled",
        "tagline": "Summer!",
        "categories": [{"category": "festival", "rank": 0}],
        "thumbnails": [{"mediaId": 3, "rank": 0}],
        "allThumbnailsCreated": true,
        "userRsvpStatus": "none",
        "createTime": "2027-01-01T00:00:00+00:00",
        "updateTime": "2027-01-02T00:00:00+00:00"
    })
}

/// The properties import writes for an event that `event` made, which is every one that is not
/// read-only, and the group's ID when the kind has it.
fn imported(title: &str, group: Option<u64>) -> Value {
    let mut properties = json!({
        "title": title,
        "subtitle": "Join us",
        "description": "A long event",
        "tagline": "Summer!",
        "startTime": "2027-06-01T00:00:00+00:00",
        "endTime": "2027-06-08T00:00:00+00:00",
        "visibility": "public",
        "featuringStatus": "enabled",
        "placeId": 1234,
        "categories": [{"category": "festival", "rank": 0}],
        "thumbnails": [{"mediaId": 3, "rank": 0}]
    });
    if let Some(group) = group {
        properties["groupId"] = json!(group);
    }
    properties
}

fn binding(address: &str, id: &str) -> Binding {
    Binding {
        address: address.to_owned(),
        id: id.to_owned(),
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

/// The IDs of the events one kind lists.
async fn listed(env: &Env, definition: &Definition) -> Vec<String> {
    let context = ReadContext {
        experience_id: "100",
        parent_id: Some("100"),
    };
    let mut warnings = rbx_web::lenient::Warnings::new();
    let ctx = read_context_full(&env.client, definition, None, &context, &mut warnings).await;
    list_items(&env.client, definition, &context, &ctx, &mut warnings)
        .await
        .unwrap()
        .into_iter()
        .map(|item| item.id)
        .collect()
}

/// A user's event, two events a group hosts, and one that has no host.
fn mixed() -> Vec<Value> {
    vec![
        event("101", "Beach Party", Some(("user", 9))),
        event("202", "Summer Festival", Some(("group", 4000))),
        event("303", "Winter Fair", Some(("group", 4001))),
        event("404", "Mystery", None),
    ]
}

// ------------------------------------------------------------- the list

#[tokio::test]
async fn an_event_a_group_hosts_is_listed_by_one_kind_and_not_the_other_and_the_reverse() {
    let env = Env::new("list");
    env.events(&mixed());
    let events = listed(&env, &definition("event")).await;
    let group = listed(&env, &definition("groupEvent")).await;
    // The events of a user, and the one with no host, stay with `event`.
    assert_eq!(events, ["101", "404"]);
    assert_eq!(group, ["202", "303"]);
    // Each is asked for the same list, and no event is in both.
    assert_eq!(env.gets_at(LIST), 2);
    assert!(events.iter().all(|id| !group.contains(id)));
    assert_eq!(events.len() + group.len(), mixed().len());
    env.assert_matched();
}

#[tokio::test]
async fn the_list_is_asked_for_every_event_past_and_future_in_pages_of_a_hundred() {
    let env = Env::new("list-params");
    env.events(&mixed());
    listed(&env, &definition("groupEvent")).await;
    let requests = env.transport.requests();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0].url.ends_with(
            "/virtual-events/v3/universes/100/game-events?pageSize=100&endsAfter=1970-01-01T00%3A00%3A00Z"
        ),
        "{}",
        requests[0].url
    );
}

#[tokio::test]
async fn a_list_that_comes_in_pages_is_followed_for_both_kinds() {
    let env = Env::new("list-pages");
    let first = json!({"gameEvents": [
        event("101", "Beach Party", Some(("user", 9))),
        event("202", "Summer Festival", Some(("group", 4000)))
    ], "nextPageToken": "page-2"});
    let second = json!({"gameEvents": [
        event("303", "Winter Fair", Some(("group", 4001))),
        event("404", "Mystery", None)
    ], "nextPageToken": null});
    env.route(Method::Get, "pageToken=page-2", 200, second);
    env.route(Method::Get, LIST, 200, first);
    assert_eq!(listed(&env, &definition("event")).await, ["101", "404"]);
    assert_eq!(
        listed(&env, &definition("groupEvent")).await,
        ["202", "303"]
    );
    env.assert_matched();
}

// ---------------------------------------------------------------- import

#[tokio::test]
async fn import_writes_each_event_into_the_section_of_its_host_and_the_group_with_it() {
    let env = Env::new("import");
    env.events(&mixed());
    let imported_project = run_import(&env, &both(), &State::new()).await;

    // The host is where the group's ID comes from, so it is written for a group's events and
    // there is nothing to write for a user's. An event with no host is a user's.
    assert_eq!(
        Value::Object(imported_project.sections.clone()),
        json!({
            "events": {
                "beachParty": imported("Beach Party", None),
                "mystery": imported("Mystery", None)
            },
            "groupEvents": {
                "summerFestival": imported("Summer Festival", Some(4000)),
                "winterFair": imported("Winter Fair", Some(4001))
            }
        })
    );
    assert_eq!(
        imported_project.bindings,
        [
            binding("events.beachParty", "101"),
            binding("events.mystery", "404"),
            binding("groupEvents.summerFestival", "202"),
            binding("groupEvents.winterFair", "303"),
        ]
    );
    assert!(
        imported_project.skipped.is_empty(),
        "{:?}",
        imported_project.skipped
    );
    assert!(env.writes().is_empty());
    env.assert_matched();
    // Each kind asks for the list, and reads each of its own events once.
    assert_eq!(env.gets_at(LIST), 2);
    for id in ["101", "202", "303", "404"] {
        assert_eq!(env.gets_at(&one(id)), 1, "{id}");
    }

    // What import wrote is what a plan finds, once the state has the bindings.
    let mut state = State::new();
    apply_to_state(&mut state, &imported_project);
    let second = run_plan(
        &env,
        &both(),
        Value::Object(imported_project.sections.clone()),
        &state,
    )
    .await;
    assert!(!second.has_changes(), "{:?}", second.resources);
    assert_eq!(second.resources.len(), 4);
    assert!(
        second.resources.iter().all(|r| r.skipped.is_empty()),
        "{:?}",
        second.resources
    );
    assert!(env.writes().is_empty());
    env.assert_matched();
}

#[tokio::test]
async fn import_over_one_kind_finds_only_its_events() {
    let env = Env::new("import-one");
    env.events(&mixed());
    let groups = run_import(&env, &group_events(), &State::new()).await;
    assert_eq!(
        Value::Object(groups.sections.clone()),
        json!({"groupEvents": {
            "summerFestival": imported("Summer Festival", Some(4000)),
            "winterFair": imported("Winter Fair", Some(4001))
        }})
    );
    // The events of a user were not read, since no kind that was asked for lists them.
    assert_eq!(env.gets_at(&one("101")), 0);
    assert_eq!(env.gets_at(&one("404")), 0);

    let env = Env::new("import-users");
    env.events(&mixed());
    let users = run_import(&env, &[definition("event")], &State::new()).await;
    assert_eq!(
        Value::Object(users.sections.clone()),
        json!({"events": {
            "beachParty": imported("Beach Party", None),
            "mystery": imported("Mystery", None)
        }})
    );
    assert_eq!(env.gets_at(&one("202")), 0);
    assert_eq!(env.gets_at(&one("303")), 0);
}

#[tokio::test]
async fn import_with_no_group_event_has_no_section() {
    let env = Env::new("import-none");
    env.events(&[event("101", "Beach Party", Some(("user", 9)))]);
    let found = run_import(&env, &both(), &State::new()).await;
    assert_eq!(
        Value::Object(found.sections.clone()),
        json!({"events": {"beachParty": imported("Beach Party", None)}})
    );
    assert_eq!(found.bindings, [binding("events.beachParty", "101")]);
}

// ------------------------------------------------------------------ plan

#[tokio::test]
async fn a_group_events_group_cannot_be_changed_so_the_plan_skips_it_with_the_reason() {
    let env = Env::new("plan-group");
    env.events(&mixed());
    let state = bound(&[("groupEvents.summerFestival", "202")]);
    // The title is the same, and the group is not the one that hosts the event.
    let project = json!({"groupEvents": {"summerFestival": {
        "groupId": 4001,
        "title": "Summer Festival"
    }}});
    let found = run_plan(&env, &group_events(), project, &state).await;
    let event = resource(&found, "groupEvents.summerFestival");
    assert_eq!(event.action, Action::None);
    assert!(event.changes.is_empty(), "{:?}", event.changes);
    assert_eq!(event.skipped.len(), 1, "{:?}", event.skipped);
    assert_eq!(event.skipped[0].name, "groupId");
    assert_eq!(
        event.skipped[0].reason,
        "groupId can only be set when the item is created"
    );
    assert!(!found.has_changes());
    assert!(env.writes().is_empty());

    // The group that hosts it is no change.
    let project = json!({"groupEvents": {"summerFestival": {
        "groupId": 4000,
        "title": "Summer Festival"
    }}});
    let found = run_plan(&env, &group_events(), project, &state).await;
    let event = resource(&found, "groupEvents.summerFestival");
    assert_eq!(event.action, Action::None);
    assert!(event.skipped.is_empty(), "{:?}", event.skipped);
}

#[tokio::test]
async fn an_event_not_in_state_is_a_create_whatever_the_list_holds() {
    let env = Env::new("plan-create");
    env.events(&mixed());
    let project = json!({"groupEvents": {"launch": {"groupId": 4000, "title": "Launch"}}});
    let found = run_plan(&env, &group_events(), project, &State::new()).await;
    let launch = resource(&found, "groupEvents.launch");
    assert_eq!(launch.action, Action::Create);
    assert!(launch.id.is_none());
    // Roblox hands out the ID, so the plan reads no list for an event it will create.
    assert_eq!(env.gets_at(LIST), 0);
    assert!(env.writes().is_empty());
}

// ----------------------------------------------------------------- apply

fn launch() -> Value {
    json!({
        "groupId": 4000,
        "title": "Summer Festival",
        "subtitle": "Join us",
        "startTime": "2027-06-01T00:00:00Z",
        "endTime": "2027-06-08T00:00:00Z"
    })
}

#[tokio::test]
async fn an_apply_creates_one_group_event_with_its_group_and_deletes_another() {
    let env = Env::new("apply-both");
    // What the create answers, and what the read that confirms it finds.
    let made = event("404", "Summer Festival", Some(("group", 4000)));
    env.route(Method::Post, LIST, 200, made.clone());
    env.route(Method::Get, &one("404"), 200, made);
    env.route(Method::Delete, &one("303"), 204, Value::Null);
    // `winterFair` was made by rollout earlier, and the project no longer names it.
    let state = bound(&[("groupEvents.winterFair", "303")]);
    let applied = run_apply(
        &env,
        &group_events(),
        json!({"groupEvents": {"summerFestival": launch()}}),
        state,
    )
    .await;

    env.assert_writes(&[
        (
            Method::Post,
            "/virtual-events/v3/universes/100/game-events",
            Some(json!({
                "groupId": 4000,
                "title": "Summer Festival",
                "subtitle": "Join us",
                "startTime": "2027-06-01T00:00:00Z",
                "endTime": "2027-06-08T00:00:00Z"
            })),
        ),
        (Method::Delete, "/virtual-events/v3/game-events/303", None),
    ]);
    // The group's ID is a JSON number, as the spec types the field.
    let create = &env.writes()[0];
    let Some(Body::Json(sent)) = create.body.as_ref() else {
        panic!("expected a JSON body");
    };
    assert!(sent["groupId"].is_i64(), "{sent}");

    let created = result(&applied, "groupEvents.summerFestival");
    assert_eq!(created.outcome, Outcome::Created);
    assert_eq!(created.id.as_deref(), Some("404"));
    assert!(created.error.is_none(), "{:?}", created.error);
    assert!(created.unconfirmed.is_empty(), "{:?}", created.unconfirmed);
    assert!(created.skipped.is_empty(), "{:?}", created.skipped);
    let removed = result(&applied, "groupEvents.winterFair");
    assert_eq!(removed.outcome, Outcome::Removed);
    assert!(removed.error.is_none(), "{:?}", removed.error);
    assert_eq!(
        applied
            .state
            .resource("groupEvents.summerFestival")
            .unwrap()
            .id,
        "404"
    );
    assert!(applied.state.resource("groupEvents.winterFair").is_none());
    assert!(applied.report.succeeded());
}

#[tokio::test]
async fn a_changed_title_is_one_patch_with_the_title_alone() {
    let env = Env::new("apply-title");
    env.route(
        Method::Get,
        &one("202"),
        200,
        event("202", "Summer Festival", Some(("group", 4000))),
    );
    env.route(
        Method::Patch,
        &one("202"),
        200,
        event("202", "Summer Fest", Some(("group", 4000))),
    );
    let state = bound(&[("groupEvents.summerFestival", "202")]);
    let project = json!({"groupEvents": {"summerFestival": {
        "groupId": 4000,
        "title": "Summer Fest"
    }}});
    let applied = run_apply(&env, &group_events(), project, state).await;
    env.assert_writes(&[(
        Method::Patch,
        "/virtual-events/v3/game-events/202",
        Some(json!({"title": "Summer Fest"})),
    )]);
    let updated = result(&applied, "groupEvents.summerFestival");
    assert_eq!(updated.outcome, Outcome::Updated);
    assert_eq!(updated.written, ["title"]);
}

#[tokio::test]
async fn a_create_with_no_group_is_hosted_by_the_user_and_is_then_an_event_of_the_other_kind() {
    // The format cannot require the group's ID, which the spec does not require: this is what a
    // project that leaves it out gets, and why the property's comment says to set it.
    let env = Env::new("apply-no-group");
    let made = event("505", "Summer Festival", Some(("user", 9)));
    env.route(Method::Post, LIST, 200, made.clone());
    env.route(Method::Get, &one("505"), 200, made.clone());
    let applied = run_apply(
        &env,
        &group_events(),
        json!({"groupEvents": {"summerFestival": {
            "title": "Summer Festival",
            "subtitle": "Join us",
            "startTime": "2027-06-01T00:00:00Z",
            "endTime": "2027-06-08T00:00:00Z"
        }}}),
        State::new(),
    )
    .await;
    env.assert_writes(&[(
        Method::Post,
        "/virtual-events/v3/universes/100/game-events",
        Some(json!({
            "title": "Summer Festival",
            "subtitle": "Join us",
            "startTime": "2027-06-01T00:00:00Z",
            "endTime": "2027-06-08T00:00:00Z"
        })),
    )]);
    assert_eq!(
        result(&applied, "groupEvents.summerFestival").outcome,
        Outcome::Created
    );

    // Roblox now lists it with the user's events, and not with the group's.
    let env = Env::new("list-no-group");
    env.events(&[made]);
    assert_eq!(listed(&env, &definition("event")).await, ["505"]);
    assert!(listed(&env, &definition("groupEvent")).await.is_empty());
}

#[tokio::test]
async fn a_failed_create_is_reported_and_binds_nothing() {
    let env = Env::new("apply-refused");
    env.route(
        Method::Post,
        LIST,
        403,
        json!({"message": "Caller lacks permission or quota is exhausted."}),
    );
    let applied = run_apply(
        &env,
        &group_events(),
        json!({"groupEvents": {"summerFestival": launch()}}),
        State::new(),
    )
    .await;
    let failed = result(&applied, "groupEvents.summerFestival");
    assert_eq!(failed.outcome, Outcome::Failed);
    assert!(
        failed
            .error
            .as_deref()
            .unwrap_or("")
            .contains("Caller lacks permission"),
        "{:?}",
        failed.error
    );
    assert!(
        applied
            .state
            .resource("groupEvents.summerFestival")
            .is_none()
    );
    assert!(!applied.report.succeeded());
    // The call was made once, and no read followed.
    assert_eq!(env.writes().len(), 1);
}
