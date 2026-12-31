//! The `localizationEntry` kind through the engine: an entry of a localization table, with its translations.
//!
//! Roblox has no call that reads one entry and none that reads which tables an experience uses. So the list
//! is made once for each table the project names and each table state's entries are in (`list.scope`), an
//! entry's ID is its table and the three parts of its identifier with each part escaped (`id: pieces`), and
//! one operation, the table's update, makes an entry, changes it and takes it away. These tests run the
//! list over pages and tables, the plan, create, update and removal, a translation added, changed, left out
//! and taken away, an entry the answer lists as failed, a replacement, and an import whose project the next
//! plan finds unchanged.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing
//! here can open a connection. Every request that is not a GET is checked with its method, its path and
//! its exact body.

use std::path::Path;

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{
    ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply, apply_plan,
};
use crate::import::{ImportInput, ImportOptions, ImportResult, apply_to_state, import_in_project};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan, plan, plan_for_apply};
use crate::reader::{ContextRead, ReadContext, list_items, list_read};
use crate::seal::Sealing;
use crate::testing::{RoutedClient, definition, routed_client};
use crate::{EngineError, merge_into_sections_for};
use rbx_web::lenient::Warnings;

const TABLE: &str = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";
const OTHER: &str = "9a8b7c6d-1111-2222-3333-444455556666";

/// What follows the host in the URL of every call of the kind.
const TABLES: &str = "legacy-localization-tables/v1/localization-table/tables";

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
}

impl Env {
    fn new() -> Self {
        let (client, transport) = routed_client();
        Self { client, transport }
    }

    fn route(&self, method: Method, fragment: &str, body: Value) {
        self.transport.route_json(method, fragment, 200, body);
    }

    /// The first `times` reads of a table's list answer `first`, every later one `later`.
    fn list_then(&self, table: &str, times: usize, first: Vec<Value>, later: Vec<Value>) {
        self.transport.route_json_times(
            Method::Get,
            &format!("tables/{table}/entries"),
            200,
            page(first, None),
            times,
        );
        self.list(table, later);
    }

    /// Every read of a table's list answers with these entries, on one page.
    fn list(&self, table: &str, entries: Vec<Value>) {
        self.route(
            Method::Get,
            &format!("tables/{table}/entries"),
            page(entries, None),
        );
    }

    /// The table's update answers that nothing failed.
    fn accepts(&self, table: &str) {
        self.route(
            Method::Patch,
            &format!("tables/{table}"),
            json!({"failedEntriesAndTranslations": [], "modifiedEntriesAndTranslations": []}),
        );
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    fn reads(&self) -> Vec<String> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method == Method::Get)
            .map(|r| r.url)
            .collect()
    }

    /// Every request that is not a GET, as `METHOD path-and-query-after-the-host`.
    fn lines(&self) -> Vec<String> {
        self.writes()
            .iter()
            .map(|r| {
                format!(
                    "{} {}",
                    r.method,
                    r.url.trim_start_matches("https://apis.roblox.com/")
                )
            })
            .collect()
    }
}

fn body(request: &HttpRequest) -> &Value {
    match request.body.as_ref() {
        Some(Body::Json(value)) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

fn project_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn kind() -> Definition {
    definition("localizationEntry")
}

async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    plan(
        &env.client,
        &PlanInput {
            definitions: &[kind()],
            sections: &sections(project),
            state,
            universe: "100",
            project_dir: project_dir(),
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
    let store = MemoryStore::new();
    let mut state = state;
    let report = apply(
        &env.client,
        &ApplyInput {
            definitions: &[kind()],
            sections: &sections(project),
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "test",
                written_at: "2026-12-03T15:00:00Z",
                lock_owner: "me",
                now: 1_000,
                lock_seconds: 600,
            },
        },
        &mut state,
        &mut None,
        &store,
    )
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
        .unwrap_or_else(|| panic!("no result for {address}"))
}

fn resource<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap_or_else(|| panic!("no resource {address}"))
}

fn state_with(bindings: &[(&str, &str)]) -> State {
    let mut state = State::new();
    for (address, id) in bindings {
        state.bind(address, id);
    }
    state
}

/// An entry as Roblox lists it: its identifier, its metadata and its translations, each with what the
/// document lists of a translation.
fn entry(key: &str, context: &str, source: &str, translations: &[(&str, &str)]) -> Value {
    json!({
        "identifier": {"key": key, "context": context, "source": source, "entryFormat": "Legacy"},
        "metadata": {"example": "", "gameLocations": [], "entryFormat": "Legacy"},
        "translations": translations
            .iter()
            .map(|(locale, text)| json!({
                "locale": locale,
                "translationText": text,
                "translator": {"id": 1, "agentType": "User"},
                "updatedTime": "2026-12-01T00:00:00Z",
                "feedbackCount": 0
            }))
            .collect::<Vec<_>>(),
        "createdTime": "2026-12-01T00:00:00Z"
    })
}

fn page(entries: Vec<Value>, next: Option<&str>) -> Value {
    json!({"previousPageCursor": null, "nextPageCursor": next, "data": entries})
}

/// What the project says of an entry.
fn project_entry(key: &str, context: &str, source: &str, translations: Value) -> Value {
    json!({
        "table": TABLE,
        "key": key,
        "context": context,
        "source": source,
        "translations": translations
    })
}

fn read_context() -> ReadContext<'static> {
    ReadContext {
        experience_id: "100",
        parent_id: Some("100"),
    }
}

fn scope(tables: &[&str]) -> ContextRead {
    ContextRead {
        scope: Some(tables.iter().map(|t| (*t).to_owned()).collect()),
        ..ContextRead::default()
    }
}

// ------------------------------------------------------------------ the list

/// `l1`: each entry gets the ID its table and its identifier make, with each part escaped, and an empty
/// part is an empty text between slashes: a key with a slash, a context with a percent sign, an entry with
/// no key (the game scraped it), and an entry whose context is missing or null.
#[tokio::test]
async fn the_list_gives_each_entry_the_id_of_its_table_and_its_identifier() {
    let env = Env::new();
    let mut no_context = entry("k1", "", "s1", &[]);
    no_context["identifier"]
        .as_object_mut()
        .unwrap()
        .remove("context");
    let mut null_key_and_context = entry("", "", "s2", &[]);
    null_key_and_context["identifier"]["key"] = Value::Null;
    null_key_and_context["identifier"]["context"] = Value::Null;
    env.list(
        TABLE,
        vec![
            entry("Play", "Menu", "Play", &[("es", "Jugar")]),
            entry("menu/play", "100%", "a/b", &[]),
            entry("", "", "Bare text", &[]),
            no_context,
            null_key_and_context,
        ],
    );
    let mut warnings = Warnings::new();
    let items = list_items(
        &env.client,
        &kind(),
        &read_context(),
        &scope(&[TABLE]),
        &mut warnings,
    )
    .await
    .unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            format!("{TABLE}/Play/Menu/Play"),
            format!("{TABLE}/menu%2Fplay/100%25/a%2Fb"),
            format!("{TABLE}///Bare text"),
            format!("{TABLE}/k1//s1"),
            format!("{TABLE}///s2"),
        ]
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    // The IDs are all different, and each item keeps the table it was listed in as a member.
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len());
    for item in &items {
        assert_eq!(item.item["table"], json!(TABLE), "{}", item.id);
    }
}

/// `l2`: two entries whose parts joined to one text when parts were joined as they are (`a/b` and `c`,
/// against `a` and `b/c`) are two entries, and the list gives both.
#[tokio::test]
async fn two_entries_whose_parts_would_join_to_one_text_are_two_entries() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry("a/b", "c", "s", &[]), entry("a", "b/c", "s", &[])],
    );
    let items = list_items(
        &env.client,
        &kind(),
        &read_context(),
        &scope(&[TABLE]),
        &mut Warnings::new(),
    )
    .await
    .unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [format!("{TABLE}/a%2Fb/c/s"), format!("{TABLE}/a/b%2Fc/s")]
    );
}

/// `l3`: the list is made once for each table, with the table in the path and the experience in the
/// query, and the entries of every table are one list. The same key in two tables is two IDs.
#[tokio::test]
async fn the_list_is_made_once_for_each_table_and_the_same_key_in_two_is_two_entries() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
    env.list(
        OTHER,
        vec![entry("Play", "", "Play", &[("es", "Jugar ya")])],
    );
    let items = list_items(
        &env.client,
        &kind(),
        &read_context(),
        &scope(&[TABLE, OTHER]),
        &mut Warnings::new(),
    )
    .await
    .unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [format!("{TABLE}/Play//Play"), format!("{OTHER}/Play//Play")]
    );
    assert_eq!(items[0].item["table"], json!(TABLE));
    assert_eq!(items[1].item["table"], json!(OTHER));
    assert_eq!(
        env.reads(),
        [
            format!(
                "https://apis.roblox.com/{TABLES}/{TABLE}/entries?gameId=100&entryFormat=Legacy"
            ),
            format!(
                "https://apis.roblox.com/{TABLES}/{OTHER}/entries?gameId=100&entryFormat=Legacy"
            ),
        ]
    );
}

/// `l4`: a table's pages are followed with the cursor the table gave, and a cursor of one table is not
/// mixed up with another's: both tables use the cursor `p2`.
#[tokio::test]
async fn each_tables_pages_are_followed_with_its_own_cursor() {
    let env = Env::new();
    // The second page of each table, in the order the tables are read (a cursor is answered once), then
    // the first page of each.
    for second in ["SecondOfOne", "SecondOfTwo"] {
        env.transport.route_json_times(
            Method::Get,
            "cursor=p2",
            200,
            page(vec![entry(second, "", "second", &[])], None),
            1,
        );
    }
    for (table, first) in [(TABLE, "FirstOfOne"), (OTHER, "FirstOfTwo")] {
        env.route(
            Method::Get,
            &format!("tables/{table}/entries"),
            page(vec![entry(first, "", "first", &[])], Some("p2")),
        );
    }
    let items = list_items(
        &env.client,
        &kind(),
        &read_context(),
        &scope(&[TABLE, OTHER]),
        &mut Warnings::new(),
    )
    .await
    .unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            format!("{TABLE}/FirstOfOne//first"),
            format!("{TABLE}/SecondOfOne//second"),
            format!("{OTHER}/FirstOfTwo//first"),
            format!("{OTHER}/SecondOfTwo//second"),
        ]
    );
    // Four requests, each table's first page and then its second.
    let reads = env.reads();
    assert_eq!(reads.len(), 4, "{reads:?}");
    assert!(
        reads[0].contains(TABLE) && !reads[0].contains("cursor"),
        "{reads:?}"
    );
    assert!(
        reads[1].contains(TABLE) && reads[1].contains("cursor=p2"),
        "{reads:?}"
    );
    assert!(
        reads[2].contains(OTHER) && !reads[2].contains("cursor"),
        "{reads:?}"
    );
    assert!(
        reads[3].contains(OTHER) && reads[3].contains("cursor=p2"),
        "{reads:?}"
    );
}

/// `l8`: an identifier that Roblox damaged is read as the rules for an ID of pieces say, with no panic and
/// no guess: a field that is null or missing from an object that is there is the empty text, a whole
/// number is its digits, any text is a piece, and a row whose identifier is missing, or is not an object,
/// or whose field is another kind of value, has no ID and makes the list unreadable in full.
#[tokio::test]
async fn an_identifier_damaged_in_each_way_is_read_as_the_rules_say() {
    // (what the row has at that place, the ID the row gets or `None` for a row with no usable ID)
    let cases: Vec<(&str, Option<Value>, Option<&str>)> = vec![
        ("/identifier/context", Some(Value::Null), Some("t/k//s")),
        ("/identifier/context", None, Some("t/k//s")),
        ("/identifier/context", Some(json!("")), Some("t/k//s")),
        ("/identifier/context", Some(json!(5)), Some("t/k/5/s")),
        ("/identifier/context", Some(json!("  ")), Some("t/k/  /s")),
        ("/identifier/context", Some(json!(1.5)), None),
        ("/identifier/context", Some(json!(true)), None),
        ("/identifier/context", Some(json!([])), None),
        ("/identifier/context", Some(json!({})), None),
        ("/identifier/key", Some(Value::Null), Some("t//c/s")),
        ("/identifier/key", None, Some("t//c/s")),
        ("/identifier/source", None, Some("t/k/c/")),
        ("/identifier", None, None),
        ("/identifier", Some(Value::Null), None),
        ("/identifier", Some(json!("Play")), None),
        ("/identifier", Some(json!([])), None),
    ];
    for (place, damage, expected) in cases {
        let mut row = entry("k", "c", "s", &[]);
        let (parent, field) = place.rsplit_once('/').unwrap();
        let holder = if parent.is_empty() {
            &mut row
        } else {
            row.pointer_mut(parent).unwrap()
        };
        match &damage {
            Some(value) => {
                holder
                    .as_object_mut()
                    .unwrap()
                    .insert(field.to_owned(), value.clone());
            }
            None => {
                holder.as_object_mut().unwrap().remove(field);
            }
        }
        let env = Env::new();
        env.list("t", vec![row]);
        let read = list_read(
            &env.client,
            &kind(),
            &read_context(),
            &scope(&["t"]),
            &mut Warnings::new(),
        )
        .await
        .unwrap();
        let ids: Vec<&str> = read.items.iter().map(|i| i.id.as_str()).collect();
        match expected {
            Some(id) => {
                assert_eq!(ids, [id], "{place} = {damage:?}");
                assert!(read.complete && read.items_whole, "{place} = {damage:?}");
            }
            None => {
                assert!(ids.is_empty(), "{place} = {damage:?}: {ids:?}");
                assert!(!read.complete && !read.items_whole, "{place} = {damage:?}");
            }
        }
    }
}

/// `l5`: a list that was not told which tables to read is an error, and never a whole list of nothing.
#[tokio::test]
async fn a_list_read_that_was_not_given_its_tables_fails_and_never_lists_nothing() {
    let env = Env::new();
    let error = list_read(
        &env.client,
        &kind(),
        &read_context(),
        &ContextRead::default(),
        &mut Warnings::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "could not list localizationEntry: this list is made for each `table` the project names, and this read was not given them"
    );
    assert!(env.reads().is_empty());
}

/// `l6`: a table that cannot be read fails the whole list, with the table named: a list cannot be partial.
#[tokio::test]
async fn a_table_that_cannot_be_listed_fails_the_list_and_is_named() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[])]);
    env.transport.route_json(
        Method::Get,
        &format!("tables/{OTHER}/entries"),
        403,
        json!({"errors": [{"code": 2, "message": "You do not have permission to get this table."}]}),
    );
    let error = list_items(
        &env.client,
        &kind(),
        &read_context(),
        &scope(&[TABLE, OTHER]),
        &mut Warnings::new(),
    )
    .await
    .unwrap_err();
    let EngineError::List { message, .. } = &error else {
        panic!("a list error, found {error:?}");
    };
    assert!(
        message.starts_with(&format!("table `{OTHER}`: HTTP 403")),
        "{message}"
    );
}

/// `l7`: an empty list of tables is a whole list of nothing, and no call is made.
#[tokio::test]
async fn no_table_named_means_no_call_and_no_items() {
    let env = Env::new();
    let read = list_read(
        &env.client,
        &kind(),
        &read_context(),
        &scope(&[]),
        &mut Warnings::new(),
    )
    .await
    .unwrap();
    assert!(read.items.is_empty() && read.complete);
    assert!(env.reads().is_empty());
}

// ------------------------------------------------------------------ the plan

fn play_state() -> State {
    state_with(&[(
        "localizationEntries.play",
        &format!("{TABLE}/Play/Menu/Play"),
    )])
}

/// `p1`: an entry that matches what the project says is no change, and what Roblox has that the project
/// leaves out (a translation made by the automatic translation) is said once and is no change.
#[tokio::test]
async fn an_entry_that_matches_the_project_is_no_change_and_an_extra_translation_is_kept() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry(
            "Play",
            "Menu",
            "Play",
            &[("es", "Jugar"), ("fr", "Jouer")],
        )],
    );
    let project = json!({"localizationEntries": {
        "play": project_entry("Play", "Menu", "Play", json!({"es": "Jugar"}))
    }});
    let found = run_plan(&env, project, &play_state()).await;
    let play = resource(&found, "localizationEntries.play");
    assert_eq!(play.action, Action::None, "{:?}", play.skipped);
    assert!(
        play.changes.is_empty() && play.skipped.is_empty(),
        "{play:?}"
    );
    assert_eq!(play.notes.len(), 1);
    assert_eq!(play.notes[0].name, "translations");
    assert_eq!(
        play.notes[0].text,
        "1 on Roblox not in the project; Roblox keeps them"
    );
    assert!(!found.has_changes());
    assert!(env.writes().is_empty());
}

/// `p2`: a translation added, one changed, one left out and one taken away are the changes of one entry,
/// and the plan lists the locales that differ and no others.
#[tokio::test]
async fn a_translation_added_changed_left_out_and_taken_away() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry(
            "Play",
            "Menu",
            "Play",
            &[("es", "Jugar"), ("fr", "Jouer"), ("it", "Giocare")],
        )],
    );
    let project = json!({"localizationEntries": {
        "play": project_entry(
            "Play", "Menu", "Play",
            // es changes, de is added, fr is taken away, and it is left out
            json!({"es": "Juega", "de": "Spielen", "fr": null})
        )
    }});
    let found = run_plan(&env, project, &play_state()).await;
    let play = resource(&found, "localizationEntries.play");
    assert_eq!(play.action, Action::Update, "{:?}", play.skipped);
    assert_eq!(play.changes.len(), 1);
    let change = &play.changes[0];
    assert_eq!(change.name, "translations");
    assert_eq!(change.from, Some(json!({"es": "Jugar", "fr": "Jouer"})));
    assert_eq!(
        change.to,
        json!({"es": "Juega", "de": "Spielen", "fr": null})
    );
    assert_eq!(
        change.note.as_deref(),
        Some(
            "sets these entries on Roblox and takes away the ones set to null; it keeps every other entry"
        )
    );
    // `it` is what Roblox has and the project leaves out: kept, and said.
    assert_eq!(
        play.notes[0].text,
        "1 on Roblox not in the project; Roblox keeps them"
    );
}

/// `p3`: a translation set to null that Roblox does not have is no change.
#[tokio::test]
async fn taking_away_a_translation_roblox_does_not_have_is_no_change() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")])],
    );
    let project = json!({"localizationEntries": {
        "play": project_entry("Play", "Menu", "Play", json!({"fr": null}))
    }});
    let found = run_plan(&env, project, &play_state()).await;
    assert!(!found.has_changes(), "{:?}", found.resources);
}

/// `p4`: a label the project has and state does not is a create, and the table's list is read to see that
/// the entry is not there: its ID is made of the project's values.
#[tokio::test]
async fn an_entry_the_table_does_not_have_is_a_create() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Other", "", "Other", &[])]);
    let project = json!({"localizationEntries": {
        "play": project_entry("Play", "Menu", "Play", json!({"es": "Jugar"}))
    }});
    let found = run_plan(&env, project, &State::new()).await;
    let play = resource(&found, "localizationEntries.play");
    assert_eq!(play.action, Action::Create, "{:?}", play.skipped);
    let names: Vec<&str> = play.changes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["table", "key", "context", "source", "translations"]);
    // The table was read, once, to look the new ID up.
    assert_eq!(
        env.reads(),
        [format!(
            "https://apis.roblox.com/{TABLES}/{TABLE}/entries?gameId=100&entryFormat=Legacy"
        )]
    );
    assert!(env.writes().is_empty());
}

/// `p5`: an entry the table has under no label is not made again, and the plan says how to adopt it, with
/// the ID escaped as the command takes it.
#[tokio::test]
async fn an_entry_the_table_already_has_is_a_skip_that_gives_the_command_that_adopts_it() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry("menu/play", "", "Play", &[("es", "Jugar")])],
    );
    let project = json!({"localizationEntries": {
        "play": project_entry("menu/play", "", "Play", json!({"es": "Jugar"}))
    }});
    let found = run_plan(&env, project, &State::new()).await;
    let play = resource(&found, "localizationEntries.play");
    assert_eq!(play.action, Action::None);
    assert_eq!(play.skipped.len(), 1);
    assert!(
        play.skipped[0].reason.contains(&format!(
            "rollout state bind localizationEntries.play {TABLE}/menu%2Fplay//Play"
        )),
        "{}",
        play.skipped[0].reason
    );
    assert!(env.writes().is_empty());
}

/// `p6`: the project does not set the table of a create: nothing stands in for it, and the skip says what
/// to set. What it leaves out of the identifier is empty and is not a skip.
#[tokio::test]
async fn a_create_needs_the_table_and_not_the_other_parts_of_the_identifier() {
    let env = Env::new();
    let project = json!({"localizationEntries": {
        "play": {"key": "Play"},
        "bare": {"table": TABLE, "source": "Bare text"}
    }});
    env.list(TABLE, vec![]);
    let found = run_plan(&env, project, &State::new()).await;
    let play = resource(&found, "localizationEntries.play");
    assert_eq!(play.action, Action::None);
    assert_eq!(
        play.skipped[0].reason,
        "a localizationEntry cannot be created without it: Roblox's call takes it in a parameter; set localizationEntries.play.table"
    );
    let bare = resource(&found, "localizationEntries.bare");
    assert_eq!(bare.action, Action::Create, "{:?}", bare.skipped);
}

/// `p7`: the project's table is read even when no entry of it is bound, and a table that only state's
/// entries are in is read too, once each: the tables are the union.
#[tokio::test]
async fn the_tables_read_are_the_projects_and_those_of_the_entries_state_holds() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[])]);
    env.list(OTHER, vec![entry("Old", "", "Old", &[])]);
    // The project names `TABLE` for the new label; state holds an entry of `OTHER` whose label has left.
    let project = json!({"localizationEntries": {
        "fresh": project_entry("Fresh", "", "Fresh", json!({}))
    }});
    let state = state_with(&[("localizationEntries.old", &format!("{OTHER}/Old//Old"))]);
    let found = run_plan(&env, project, &state).await;
    assert_eq!(
        resource(&found, "localizationEntries.old").action,
        Action::Remove
    );
    assert_eq!(
        resource(&found, "localizationEntries.fresh").action,
        Action::Create
    );
    let reads = env.reads();
    assert_eq!(reads.len(), 2, "{reads:?}");
    assert!(
        reads[0].contains(TABLE) && reads[1].contains(OTHER),
        "{reads:?}"
    );
}

/// `p8`: a field Roblox damaged makes that one property unknown, with a warning, and nothing else of the
/// entry: the translations are skipped, and the example is still compared.
#[tokio::test]
async fn a_damaged_translations_field_makes_that_property_unknown_and_nothing_else() {
    let env = Env::new();
    let mut damaged = entry("Play", "Menu", "Play", &[]);
    damaged["translations"] = json!({"es": "Jugar"});
    damaged["metadata"]["example"] = json!("Old example");
    env.list(TABLE, vec![damaged]);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Play", "context": "Menu", "source": "Play",
        "example": "New example",
        "translations": {"es": "Jugar"}
    }}});
    let found = run_plan(&env, project, &play_state()).await;
    let play = resource(&found, "localizationEntries.play");
    assert_eq!(play.action, Action::Update, "{:?}", play.skipped);
    assert_eq!(play.changes.len(), 1);
    assert_eq!(play.changes[0].name, "example");
    assert_eq!(play.skipped.len(), 1);
    assert_eq!(play.skipped[0].name, "translations");
    assert!(
        found.warnings.iter().any(|w| w.pointer == "/translations"
            && w.expected == "a list of objects, to read the map from"),
        "{:?}",
        found.warnings
    );
}

/// `p9`: a row of the list with no identifier has no ID, so the list cannot be read in full: nothing is
/// guessed. A bound entry is skipped with the reason, and a label that is not bound is not created, since
/// the row may be the entry.
#[tokio::test]
async fn a_row_with_no_identifier_makes_the_list_unreadable_and_nothing_is_guessed() {
    let env = Env::new();
    let mut headless = entry("Lost", "", "Lost", &[]);
    headless.as_object_mut().unwrap().remove("identifier");
    env.list(
        TABLE,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")]), headless],
    );
    let project = json!({"localizationEntries": {
        "play": project_entry("Play", "Menu", "Play", json!({"es": "Juega"})),
        "fresh": project_entry("Fresh", "", "Fresh", json!({}))
    }});
    let found = run_plan(&env, project, &play_state()).await;
    let play = resource(&found, "localizationEntries.play");
    assert_eq!(play.action, Action::None);
    assert!(
        play.skipped
            .iter()
            .all(|s| s.reason.contains("a row of the list had no usable ID")),
        "{:?}",
        play.skipped
    );
    let fresh = resource(&found, "localizationEntries.fresh");
    assert_eq!(fresh.action, Action::None);
    assert!(
        fresh.skipped[0]
            .reason
            .contains("could not tell whether the localizationEntry"),
        "{:?}",
        fresh.skipped
    );
    assert!(env.writes().is_empty());
}

/// `p10`: two labels whose parts would have joined to one text when parts were joined as they are
/// (`a/b` and `c`, against `a` and `b/c`) are two entries, and both are created.
#[tokio::test]
async fn two_labels_whose_parts_would_join_to_one_text_are_two_entries_to_create() {
    let env = Env::new();
    env.list(TABLE, vec![]);
    let project = json!({"localizationEntries": {
        "first": project_entry("a/b", "c", "s", json!({})),
        "second": project_entry("a", "b/c", "s", json!({}))
    }});
    let found = run_plan(&env, project, &State::new()).await;
    for label in ["first", "second"] {
        let planned = resource(&found, &format!("localizationEntries.{label}"));
        assert_eq!(
            planned.action,
            Action::Create,
            "{label}: {:?}",
            planned.skipped
        );
    }
}

/// `p11`: two labels that make one ID are not both created: the entry would be made twice, or one label
/// would stand for what the other made. Neither is made, and each skip names the other.
#[tokio::test]
async fn two_labels_that_make_one_id_are_not_created() {
    let env = Env::new();
    env.list(TABLE, vec![]);
    let project = json!({"localizationEntries": {
        "first": project_entry("Play", "Menu", "Play", json!({"es": "Jugar"})),
        "second": project_entry("Play", "Menu", "Play", json!({"es": "Juega"}))
    }});
    let found = run_plan(&env, project, &State::new()).await;
    for (label, other) in [("first", "second"), ("second", "first")] {
        let planned = resource(&found, &format!("localizationEntries.{label}"));
        assert_eq!(planned.action, Action::None, "{label}");
        assert!(
            planned.skipped[0]
                .reason
                .contains(&format!("localizationEntries.{other}")),
            "{label}: {}",
            planned.skipped[0].reason
        );
    }
}

// ------------------------------------------------------------------ apply

fn patch_url() -> String {
    format!("https://apis.roblox.com/{TABLES}/{TABLE}?gameId=100")
}

/// `a1`: a create sends one PATCH to the table with the entry, its identifier and its translations, and the
/// label is bound to the ID the project's values make. Roblox's list then shows the entry, and the create
/// is confirmed.
#[tokio::test]
async fn a_create_sends_the_entry_and_binds_the_id_its_values_make() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![],
        vec![entry(
            "Play",
            "Menu",
            "Play",
            &[("es", "Jugar"), ("fr", "Jouer")],
        )],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Play", "context": "Menu", "source": "Play",
        "example": "",
        "translations": {"es": "Jugar", "fr": "Jouer"}
    }}});
    let applied = run_apply(&env, project, State::new()).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{:?}", env.lines());
    assert_eq!(writes[0].method, Method::Patch);
    assert_eq!(writes[0].url, patch_url());
    assert_eq!(
        body(&writes[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "metadata": {"example": ""},
            "translations": [
                {"locale": "es", "translationText": "Jugar"},
                {"locale": "fr", "translationText": "Jouer"}
            ]
        }]})
    );
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Created, "{play:?}");
    assert!(play.unconfirmed.is_empty(), "{:?}", play.unconfirmed);
    assert_eq!(
        applied
            .state
            .resource("localizationEntries.play")
            .map(|r| r.id.as_str()),
        Some(format!("{TABLE}/Play/Menu/Play").as_str())
    );
}

/// `a2`: an entry with no context and no example: the body names the entry and what is set, and the ID has an
/// empty piece that the list then gives the entry just the same.
#[tokio::test]
async fn an_entry_with_no_context_is_made_without_one_and_found_by_its_id() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![],
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let applied = run_apply(&env, project, State::new()).await;
    assert_eq!(
        body(&env.writes()[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "", "source": "Play", "entryFormat": "Legacy"},
            "translations": [{"locale": "es", "translationText": "Jugar"}]
        }]})
    );
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Created, "{play:?}");
    assert!(play.unconfirmed.is_empty(), "{:?}", play.unconfirmed);
    assert_eq!(
        applied
            .state
            .resource("localizationEntries.play")
            .map(|r| r.id.as_str()),
        Some(format!("{TABLE}/Play//Play").as_str())
    );
}

/// `a3`: an update names the entry by the pieces of its ID, and sends the translations that changed: one
/// changed, one added, one taken away with the deletion flag. The one the project leaves out is not sent.
/// The read afterwards shows them, so the update is confirmed.
#[tokio::test]
async fn an_update_sends_the_translations_that_changed_and_the_flag_for_the_one_taken_away() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry(
            "Play",
            "Menu",
            "Play",
            &[("es", "Jugar"), ("fr", "Jouer"), ("it", "Giocare")],
        )],
        vec![entry(
            "Play",
            "Menu",
            "Play",
            &[("es", "Juega"), ("it", "Giocare"), ("de", "Spielen")],
        )],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {
        "play": project_entry(
            "Play", "Menu", "Play",
            json!({"es": "Juega", "de": "Spielen", "fr": null})
        )
    }});
    let applied = run_apply(&env, project, play_state()).await;
    // The translation taken away goes in a call of its own, after the call that carries the others.
    let writes = env.writes();
    assert_eq!(writes.len(), 2, "{:?}", env.lines());
    for write in &writes {
        assert_eq!(write.method, Method::Patch);
        assert_eq!(write.url, patch_url());
    }
    assert_eq!(
        body(&writes[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "translations": [
                {"locale": "es", "translationText": "Juega"},
                {"locale": "de", "translationText": "Spielen"}
            ]
        }]})
    );
    assert_eq!(
        body(&writes[1]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "translations": [
                {"locale": "fr", "translationText": "Jouer", "delete": true}
            ]
        }]})
    );
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Updated, "{play:?}");
    assert!(play.unconfirmed.is_empty(), "{:?}", play.unconfirmed);
    assert_eq!(
        applied
            .state
            .resource("localizationEntries.play")
            .map(|r| r.id.as_str()),
        Some(format!("{TABLE}/Play/Menu/Play").as_str())
    );
}

/// `a3b`: the live run of 2026-12-03 (E4): a translation's deletion sent with no text was refused (`HTTP 500`),
/// and the same deletion with the translation's text took it away. The deletion carries the text Roblox has,
/// read by the plan, beside the flag; a translation the project changes carries its own new text, and one
/// Roblox does not have is not sent at all.
#[tokio::test]
async fn a_translation_taken_away_is_sent_with_the_text_roblox_has() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry("Hello", "Greeting", "Hello", &[("es", "Buenas")])],
        vec![entry("Hello", "Greeting", "Hello", &[])],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {
        "hello": project_entry("Hello", "Greeting", "Hello", json!({"es": null, "fr": null}))
    }});
    let state = state_with(&[(
        "localizationEntries.hello",
        &format!("{TABLE}/Hello/Greeting/Hello"),
    )]);
    let applied = run_apply(&env, project, state).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{:?}", env.lines());
    assert_eq!(
        body(&writes[0]),
        &json!({"entries": [{
            "identifier": {"key": "Hello", "context": "Greeting", "source": "Hello", "entryFormat": "Legacy"},
            "translations": [
                {"locale": "es", "translationText": "Buenas", "delete": true}
            ]
        }]})
    );
    let hello = result(&applied, "localizationEntries.hello");
    assert_eq!(hello.outcome, Outcome::Updated, "{hello:?}");
    assert!(hello.unconfirmed.is_empty(), "{:?}", hello.unconfirmed);
}

/// `a4`: the example changes and no translation does: the body has the example and no translations, which
/// Roblox then keeps.
#[tokio::test]
async fn an_update_of_the_example_alone_sends_no_translations() {
    let env = Env::new();
    let mut after = entry("Play", "Menu", "Play", &[("es", "Jugar")]);
    after["metadata"]["example"] = json!("A new example");
    env.list_then(
        TABLE,
        1,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")])],
        vec![after],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Play", "context": "Menu", "source": "Play",
        "example": "A new example"
    }}});
    let applied = run_apply(&env, project, play_state()).await;
    assert_eq!(
        body(&env.writes()[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "metadata": {"example": "A new example"}
        }]})
    );
    assert_eq!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Updated
    );
}

/// `a5`: an update of an entry whose parts hold a slash, a percent sign and an empty part names it by the
/// pieces of its ID taken apart again.
#[tokio::test]
async fn an_entry_whose_parts_hold_a_slash_is_updated_by_its_parts_not_by_its_id() {
    let env = Env::new();
    let id = format!("{TABLE}/menu%2Fplay//100%25");
    env.list_then(
        TABLE,
        1,
        vec![entry("menu/play", "", "100%", &[("es", "Jugar")])],
        vec![entry("menu/play", "", "100%", &[("es", "Juega")])],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {
        "play": {"table": TABLE, "key": "menu/play", "source": "100%", "translations": {"es": "Juega"}}
    }});
    let applied = run_apply(
        &env,
        project,
        state_with(&[("localizationEntries.play", &id)]),
    )
    .await;
    assert_eq!(
        body(&env.writes()[0]),
        &json!({"entries": [{
            "identifier": {"key": "menu/play", "context": "", "source": "100%", "entryFormat": "Legacy"},
            "translations": [{"locale": "es", "translationText": "Juega"}]
        }]})
    );
    assert_eq!(env.writes()[0].url, patch_url());
    assert_eq!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Updated
    );
}

/// `a6`: taking a label out of the project sends the entry with the deletion flag, from the pieces of its
/// ID, and state forgets it. The table is read first, and the deletion is sent because the list shows the entry.
#[tokio::test]
async fn a_removal_sends_the_entry_with_the_deletion_flag_and_state_forgets_it() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")])],
    );
    env.accepts(TABLE);
    let applied = run_apply(&env, json!({}), play_state()).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{:?}", env.lines());
    assert_eq!(writes[0].method, Method::Patch);
    assert_eq!(writes[0].url, patch_url());
    assert_eq!(
        body(&writes[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "delete": true
        }]})
    );
    assert_eq!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Removed
    );
    assert!(applied.state.resource("localizationEntries.play").is_none());
    // The table was read, to plan the removal and to see that the list shows the entry before the
    // deletion was sent, and once more to confirm it.
    assert!(!env.reads().is_empty());
}

/// `a7`: the answer lists a failed entry: the call was made and the entry was not changed, and the resource
/// is failed, with the reason Roblox gave. A create that failed binds nothing.
#[tokio::test]
async fn an_entry_the_answer_lists_as_failed_fails_the_resource_and_binds_nothing() {
    let env = Env::new();
    env.list(TABLE, vec![]);
    env.route(
        Method::Patch,
        &format!("tables/{TABLE}"),
        json!({
            "failedEntriesAndTranslations": [{
                "error": {"errorCode": 7, "errorMessage": "Translation text is too long"},
                "identifier": {"key": "Play", "context": "Menu", "source": "Play"}
            }],
            "modifiedEntriesAndTranslations": []
        }),
    );
    let project = json!({"localizationEntries": {
        "play": project_entry("Play", "Menu", "Play", json!({"es": "Jugar"}))
    }});
    let applied = run_apply(&env, project, State::new()).await;
    assert_eq!(env.writes().len(), 1);
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Failed, "{play:?}");
    let message = play.error.as_deref().unwrap_or_default();
    assert!(
        message.contains("Translation text is too long"),
        "{message}"
    );
    assert!(message.contains("\"errorCode\":7"), "{message}");
    assert!(applied.state.resource("localizationEntries.play").is_none());
}

/// The answer of the live run of 2026-12-03 (E1): the table's update answered 200 and listed the entry among
/// the failures, as `LocalizationTargetNotSupported`, because Spanish was not a language of the experience.
fn refused_translation() -> Value {
    json!({
        "failedEntriesAndTranslations": [{
            "error": {
                "errorCode": 0,
                "errorMessage": "LocalizationTargetNotSupported"
            },
            "identifier": {"key": "Hello", "context": "Greeting", "source": "Hello"},
            "translation": {"locale": "es", "translationText": "Hola"}
        }],
        "modifiedEntriesAndTranslations": []
    })
}

/// An entry as the list shows it after the live run's create: made, its example set, and no translation.
fn hello_with_example() -> Value {
    let mut made = entry("Hello", "Greeting", "Hello", &[]);
    made["metadata"]["example"] = json!("A greeting");
    made
}

/// `a7b`: the live run of 2026-12-03 (E1): a create whose translations Roblox refuses still makes the entry.
/// The answer lists the entry among the failures and the list shows it, so it is bound; the example the read
/// shows is confirmed, the translation it does not show is reported as not written with Roblox's error code
/// and message, and the resource fails, so the run does not pass for a translation that is not there.
#[tokio::test]
async fn a_create_whose_translation_is_refused_binds_the_entry_the_list_shows() {
    let env = Env::new();
    env.list_then(TABLE, 1, vec![], vec![hello_with_example()]);
    env.route(
        Method::Patch,
        &format!("tables/{TABLE}"),
        refused_translation(),
    );
    let project = json!({"localizationEntries": {"hello": {
        "table": TABLE, "key": "Hello", "context": "Greeting", "source": "Hello",
        "example": "A greeting", "translations": {"es": "Hola"}
    }}});
    let applied = run_apply(&env, project, State::new()).await;
    assert_eq!(env.writes().len(), 1, "{:?}", env.lines());
    let hello = result(&applied, "localizationEntries.hello");
    assert_eq!(hello.outcome, Outcome::Failed, "{hello:?}");
    assert_eq!(
        applied
            .state
            .resource("localizationEntries.hello")
            .map(|r| r.id.as_str()),
        Some(format!("{TABLE}/Hello/Greeting/Hello").as_str()),
        "{hello:?}"
    );
    let names: Vec<&str> = hello.unconfirmed.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names, ["translations"], "{:?}", hello.unconfirmed);
    let reason = &hello.unconfirmed[0].reason;
    assert!(reason.starts_with("not written"), "{reason}");
    assert!(
        reason.contains("LocalizationTargetNotSupported"),
        "{reason}"
    );
    assert!(reason.contains("\"errorCode\":0"), "{reason}");
    let message = hello.error.as_deref().unwrap_or_default();
    assert!(message.contains("reported a failure"), "{message}");
    assert!(message.contains("translations"), "{message}");
    assert!(!hello.written.is_empty(), "{hello:?}");
}

/// `a7c`: the same answer, and the list does not show the entry: only then is the create failed, as it was,
/// and nothing is bound.
#[tokio::test]
async fn a_create_the_list_does_not_show_after_a_reported_failure_is_a_failed_create() {
    let env = Env::new();
    env.list(TABLE, vec![]);
    env.route(
        Method::Patch,
        &format!("tables/{TABLE}"),
        refused_translation(),
    );
    let project = json!({"localizationEntries": {"hello": {
        "table": TABLE, "key": "Hello", "context": "Greeting", "source": "Hello",
        "translations": {"es": "Hola"}
    }}});
    let applied = run_apply(&env, project, State::new()).await;
    let hello = result(&applied, "localizationEntries.hello");
    assert_eq!(hello.outcome, Outcome::Failed, "{hello:?}");
    let message = hello.error.as_deref().unwrap_or_default();
    assert!(
        message.contains("LocalizationTargetNotSupported"),
        "{message}"
    );
    assert!(
        applied
            .state
            .resource("localizationEntries.hello")
            .is_none()
    );
}

/// `a7d`: an update whose answer lists a failure: the property the read shows written is confirmed (the
/// example), the one it does not show is not written (the translation), with Roblox's error, and the entry
/// stays in state.
#[tokio::test]
async fn an_update_with_a_reported_failure_confirms_what_the_read_shows_and_reports_the_rest() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry("Hello", "Greeting", "Hello", &[])],
        vec![hello_with_example()],
    );
    env.route(
        Method::Patch,
        &format!("tables/{TABLE}"),
        refused_translation(),
    );
    let project = json!({"localizationEntries": {"hello": {
        "table": TABLE, "key": "Hello", "context": "Greeting", "source": "Hello",
        "example": "A greeting", "translations": {"es": "Hola"}
    }}});
    let state = state_with(&[(
        "localizationEntries.hello",
        &format!("{TABLE}/Hello/Greeting/Hello"),
    )]);
    let applied = run_apply(&env, project, state).await;
    let hello = result(&applied, "localizationEntries.hello");
    assert_eq!(hello.outcome, Outcome::Failed, "{hello:?}");
    let names: Vec<&str> = hello.unconfirmed.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names, ["translations"], "{:?}", hello.unconfirmed);
    assert!(
        hello.unconfirmed[0]
            .reason
            .contains("LocalizationTargetNotSupported")
    );
    assert!(
        applied
            .state
            .resource("localizationEntries.hello")
            .is_some()
    );
}

/// `a7e`: a failure listed for something the read shows written (a translation Roblox did make) is no failure
/// of the resource: every property is confirmed, and the answer's list is said in a note.
#[tokio::test]
async fn a_reported_failure_that_the_read_does_not_bear_out_is_a_note_not_a_failure() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry("Hello", "Greeting", "Hello", &[])],
        vec![entry("Hello", "Greeting", "Hello", &[("es", "Hola")])],
    );
    env.route(
        Method::Patch,
        &format!("tables/{TABLE}"),
        refused_translation(),
    );
    let project = json!({"localizationEntries": {"hello": project_entry(
        "Hello", "Greeting", "Hello", json!({"es": "Hola"})
    )}});
    let state = state_with(&[(
        "localizationEntries.hello",
        &format!("{TABLE}/Hello/Greeting/Hello"),
    )]);
    let applied = run_apply(&env, project, state).await;
    let hello = result(&applied, "localizationEntries.hello");
    assert_eq!(hello.outcome, Outcome::Updated, "{hello:?}");
    assert!(hello.unconfirmed.is_empty(), "{:?}", hello.unconfirmed);
    assert!(
        hello
            .notes
            .iter()
            .any(|n| n.text.contains("LocalizationTargetNotSupported")),
        "{:?}",
        hello.notes
    );
}

/// `a8`: the same for an update, and for a removal: the entry stays in state, so the next run asks again.
#[tokio::test]
async fn a_failed_entry_in_an_update_or_a_removal_keeps_the_entry_in_state() {
    let failed = json!({
        "failedEntriesAndTranslations": [{
            "error": {"errorCode": 4, "errorMessage": "Entry not found"},
            "identifier": {"key": "Play", "context": "Menu", "source": "Play"}
        }],
        "modifiedEntriesAndTranslations": []
    });
    // An update.
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")])],
    );
    env.route(Method::Patch, &format!("tables/{TABLE}"), failed.clone());
    let project = json!({"localizationEntries": {
        "play": project_entry("Play", "Menu", "Play", json!({"es": "Juega"}))
    }});
    let applied = run_apply(&env, project, play_state()).await;
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Failed, "{play:?}");
    assert!(
        play.error
            .as_deref()
            .unwrap_or_default()
            .contains("Entry not found")
    );
    assert!(applied.state.resource("localizationEntries.play").is_some());
    // A removal.
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")])],
    );
    env.route(Method::Patch, &format!("tables/{TABLE}"), failed);
    let applied = run_apply(&env, json!({}), play_state()).await;
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Failed, "{play:?}");
    assert!(
        play.error
            .as_deref()
            .unwrap_or_default()
            .contains("Entry not found")
    );
    assert!(applied.state.resource("localizationEntries.play").is_some());
}

/// `a9`: a changed key is a replacement: the entry is made under the new key, with the translations the
/// project lists, and the old one is deleted by the pieces of its own ID. State then holds the new ID.
#[tokio::test]
async fn a_changed_key_makes_the_entry_again_and_deletes_the_old_one() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry(
            "Play",
            "Menu",
            "Play",
            &[("es", "Jugar"), ("fr", "Jouer")],
        )],
        vec![
            entry("Play", "Menu", "Play", &[("es", "Jugar"), ("fr", "Jouer")]),
            entry("PlayNow", "Menu", "Play", &[("es", "Jugar")]),
        ],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {
        "play": project_entry("PlayNow", "Menu", "Play", json!({"es": "Jugar"}))
    }});
    // The plan says replace.
    let planning = Env::new();
    planning.list(
        TABLE,
        vec![entry(
            "Play",
            "Menu",
            "Play",
            &[("es", "Jugar"), ("fr", "Jouer")],
        )],
    );
    let found = run_plan(&planning, project.clone(), &play_state()).await;
    assert_eq!(
        resource(&found, "localizationEntries.play").action,
        Action::Replace
    );

    let applied = run_apply(&env, project, play_state()).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 2, "{:?}", env.lines());
    assert_eq!(
        body(&writes[0]),
        &json!({"entries": [{
            "identifier": {"key": "PlayNow", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "translations": [{"locale": "es", "translationText": "Jugar"}]
        }]})
    );
    assert_eq!(
        body(&writes[1]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "delete": true
        }]})
    );
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Replaced, "{play:?}");
    assert_eq!(
        applied
            .state
            .resource("localizationEntries.play")
            .map(|r| r.id.as_str()),
        Some(format!("{TABLE}/PlayNow/Menu/Play").as_str())
    );
}

/// `a10`: a changed table is a replacement too, and both tables are read (the project's new one and the old
/// one state holds), so the old entry is found where it is.
#[tokio::test]
async fn a_changed_table_reads_both_tables_and_moves_the_entry() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")])],
    );
    env.list(OTHER, vec![]);
    let project = json!({"localizationEntries": {"play": {
        "table": OTHER, "key": "Play", "context": "Menu", "source": "Play",
        "translations": {"es": "Jugar"}
    }}});
    let found = run_plan(&env, project, &play_state()).await;
    assert_eq!(
        resource(&found, "localizationEntries.play").action,
        Action::Replace
    );
    let reads = env.reads();
    assert_eq!(reads.len(), 2, "{reads:?}");
    assert!(reads.iter().any(|r| r.contains(OTHER)) && reads.iter().any(|r| r.contains(TABLE)));
}

/// `a11`: the plan a person read is the plan apply runs: `apply_plan` of a plan made with the tables the
/// project names reads the same tables, in the plan and in the read that confirms the write.
#[tokio::test]
async fn a_plan_carried_out_reads_the_tables_it_was_made_for() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")])],
        vec![entry("Play", "Menu", "Play", &[("es", "Juega")])],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {
        "play": project_entry("Play", "Menu", "Play", json!({"es": "Juega"}))
    }});
    let store = MemoryStore::new();
    let mut state = play_state();
    let sections = sections(project);
    let planned = plan_for_apply(
        &env.client,
        &PlanInput {
            definitions: &[kind()],
            sections: &sections,
            state: &state,
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
        },
        &store,
        &Sealing::none(),
    )
    .await
    .unwrap();
    let report = apply_plan(
        &env.client,
        &ApplyInput {
            definitions: &[kind()],
            sections: &sections,
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "test",
                written_at: "2026-12-03T15:00:00Z",
                lock_owner: "me",
                now: 1_000,
                lock_seconds: 600,
            },
        },
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(
        report.resources[0].outcome,
        Outcome::Updated,
        "{:?}",
        report.resources[0]
    );
    // The plan's read and the confirming read, both of the table the project names.
    let reads = env.reads();
    assert_eq!(reads.len(), 2, "{reads:?}");
    assert!(reads.iter().all(|r| r.contains(TABLE)), "{reads:?}");
}

/// `a12`: the read that confirms a write lists the table the entry is in, and not every table the project
/// names: the plan lists both tables, and the confirmation of the entry that changed lists only its own.
#[tokio::test]
async fn the_read_that_confirms_a_write_lists_only_the_entrys_own_table() {
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")])],
        vec![entry("Play", "Menu", "Play", &[("es", "Juega")])],
    );
    env.list(OTHER, vec![entry("Quit", "", "Quit", &[("es", "Salir")])]);
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {
        "play": project_entry("Play", "Menu", "Play", json!({"es": "Juega"})),
        "quit": {"table": OTHER, "key": "Quit", "source": "Quit", "translations": {"es": "Salir"}}
    }});
    let state = state_with(&[
        (
            "localizationEntries.play",
            &format!("{TABLE}/Play/Menu/Play"),
        ),
        ("localizationEntries.quit", &format!("{OTHER}/Quit//Quit")),
    ]);
    let applied = run_apply(&env, project, state).await;
    assert_eq!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Updated
    );
    assert_eq!(
        result(&applied, "localizationEntries.quit").outcome,
        Outcome::Unchanged
    );
    // The plan's two reads, and the one that confirms the write: three, the last of the table of the entry.
    let reads = env.reads();
    assert_eq!(reads.len(), 3, "{reads:?}");
    assert!(
        reads[0].contains(TABLE) && reads[1].contains(OTHER),
        "{reads:?}"
    );
    assert!(reads[2].contains(TABLE), "{reads:?}");
}

// ------------------------------------------------------------------ import

async fn run_import(env: &Env, project: &Value, state: &State) -> ImportResult {
    import_in_project(
        &env.client,
        &ImportInput {
            definitions: &[kind()],
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
            state,
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
        &sections(project.clone()),
    )
    .await
    .unwrap()
}

/// `i1`: import reads the table the project names, writes each entry under a label from its key with the
/// parts that are not empty and its translations, binds each to the ID its parts make, and a plan of what it
/// wrote finds nothing to change.
#[tokio::test]
async fn import_writes_a_project_the_next_plan_finds_unchanged() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![
            entry("Play", "Menu", "Play", &[("es", "Jugar"), ("fr", "Jouer")]),
            entry("menu/quit", "", "Quit", &[("es", "Salir")]),
            entry("", "", "Bare text", &[]),
        ],
    );
    // The project names the table through an entry that is not on Roblox; import leaves it as it is.
    let named = json!({"localizationEntries": {"seed": {"table": TABLE}}});
    let imported = run_import(&env, &named, &State::new()).await;
    let section = imported.sections["localizationEntries"]
        .as_object()
        .unwrap();
    assert_eq!(section.len(), 3, "{section:?}");
    assert_eq!(
        section["play"],
        json!({
            "table": TABLE,
            "key": "Play",
            "context": "Menu",
            "source": "Play",
            "translations": {"es": "Jugar", "fr": "Jouer"}
        })
    );
    // The label of an entry with a key that has a slash, and of one with no key.
    let labels: Vec<&String> = section.keys().collect();
    assert!(
        labels.iter().any(|l| l.as_str() == "menuQuit"),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|l| l.as_str() == "localizationEntry"),
        "{labels:?}"
    );
    // The empty parts are not written.
    let bare = &section["localizationEntry"];
    assert_eq!(bare, &json!({"table": TABLE, "source": "Bare text"}));
    let ids: Vec<&str> = imported.bindings.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            format!("{TABLE}/Play/Menu/Play"),
            format!("{TABLE}/menu%2Fquit//Quit"),
            format!("{TABLE}///Bare text"),
        ]
    );

    // What was imported, with the stand-in that named the table taken out, is a project the next plan
    // finds unchanged.
    let mut written = Map::new();
    merge_into_sections_for(&[kind()], &mut written, &imported.sections);
    let mut state = State::new();
    apply_to_state(&mut state, &imported);
    let again = Env::new();
    again.list(
        TABLE,
        vec![
            entry("Play", "Menu", "Play", &[("es", "Jugar"), ("fr", "Jouer")]),
            entry("menu/quit", "", "Quit", &[("es", "Salir")]),
            entry("", "", "Bare text", &[]),
        ],
    );
    let found = run_plan(&again, Value::Object(written), &state).await;
    assert!(!found.has_changes(), "{:#?}", found.resources);
    assert!(found.warnings.is_empty(), "{:?}", found.warnings);
    assert!(found.resources.iter().all(|r| r.skipped.is_empty()));
    assert_eq!(found.resources.len(), 3);
}

/// `i2`: a project that names no table has nothing for import to read, and import says so.
#[tokio::test]
async fn import_of_a_project_that_names_no_table_reads_nothing_and_says_so() {
    let env = Env::new();
    let imported = run_import(&env, &json!({}), &State::new()).await;
    assert!(imported.sections.is_empty());
    assert!(env.reads().is_empty());
    assert_eq!(imported.skipped.len(), 1);
    assert_eq!(imported.skipped[0].address, "localizationEntries");
    assert_eq!(imported.skipped[0].property, None);
    assert_eq!(
        imported.skipped[0].reason,
        crate::unnamed_scope_reason("localizationEntries", "table")
    );
}

/// `i3`: the tables state's entries are in are read by import too, when the project names none.
#[tokio::test]
async fn import_reads_the_tables_state_holds_entries_of() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
    let state = state_with(&[("localizationEntries.play", &format!("{TABLE}/Play//Play"))]);
    let imported = run_import(&env, &json!({}), &state).await;
    assert_eq!(
        imported.sections["localizationEntries"]["play"],
        json!({"table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}})
    );
    assert_eq!(imported.bindings.len(), 1);
    assert_eq!(imported.bindings[0].address, "localizationEntries.play");
}

// ------------------------------------------------------------------ round 23: the twentieth reading

const UPPER: &str = "3F2C0A52-5B0F-4D6A-9C1E-7A5B8E2D4F10";

fn bindings_of(imported: &ImportResult) -> Vec<(String, String)> {
    imported
        .bindings
        .iter()
        .map(|b| (b.address.clone(), b.id.clone()))
        .collect()
}

/// What `rollout import` does to the project and to state, then what the guide says: take the stand-in out.
fn after_import(
    imported: &ImportResult,
    project: &Value,
    take_out: &str,
) -> (Map<String, Value>, State) {
    let mut merged = sections(project.clone());
    merge_into_sections_for(&[kind()], &mut merged, &imported.sections);
    let mut state = State::new();
    apply_to_state(&mut state, imported);
    if let Some(Value::Object(entries)) = merged.get_mut("localizationEntries") {
        entries.remove(take_out);
    }
    (merged, state)
}

/// `f1a` (R2): the stand-in label `seed` is the project's, for an entry with nothing in it. A found entry
/// whose key suggests `seed` is given another label, so taking the stand-in out, as the guide says, removes
/// nothing that exists.
#[tokio::test]
async fn import_never_gives_a_found_entry_the_label_of_the_stand_in() {
    let live = vec![
        entry("Seed", "", "Seed packet", &[("es", "Paquete de semillas")]),
        entry("Play", "", "Play", &[("es", "Jugar")]),
    ];
    let env = Env::new();
    env.list(TABLE, live.clone());
    let project = json!({"localizationEntries": {"seed": {"table": TABLE}}});
    let imported = run_import(&env, &project, &State::new()).await;
    let bound = bindings_of(&imported);
    assert!(
        bound
            .iter()
            .all(|(address, _)| address != "localizationEntries.seed"),
        "{bound:?}"
    );
    assert!(
        bound
            .iter()
            .any(|(_, id)| *id == format!("{TABLE}/Seed//Seed packet")),
        "{bound:?}"
    );
    let (merged, state) = after_import(&imported, &project, "seed");
    let again = Env::new();
    again.list(TABLE, live);
    let found = run_plan(&again, Value::Object(merged), &state).await;
    assert!(
        found.resources.iter().all(|r| r.action != Action::Remove),
        "{:#?}",
        found.resources
    );
    assert!(!found.has_changes(), "{:#?}", found.resources);
}

/// `f1b` (R3): an unbound label of the project names another entry (key `Menu.Play`), and a found entry's key
/// suggests the same label. The found entry gets another label, and the project's label stays unbound, so
/// the next plan makes `Menu.Play` and takes nothing away.
#[tokio::test]
async fn import_never_binds_an_unbound_project_label_to_another_entry() {
    let live = vec![entry(
        "Play",
        "",
        "Play",
        &[("es", "Jugar"), ("fr", "Jouer")],
    )];
    let env = Env::new();
    env.list(TABLE, live.clone());
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Menu.Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let imported = run_import(&env, &project, &State::new()).await;
    let bound = bindings_of(&imported);
    assert!(
        bound
            .iter()
            .all(|(address, _)| address != "localizationEntries.play"),
        "{bound:?}"
    );
    assert_eq!(bound.len(), 1, "{bound:?}");
    assert_eq!(bound[0].1, format!("{TABLE}/Play//Play"));
}

/// `f1c`: a project label whose values make the found entry's ID is the label it gets, whatever label its
/// key would have suggested.
#[tokio::test]
async fn import_gives_a_found_entry_the_project_label_whose_values_make_its_id() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
    let project = json!({"localizationEntries": {"hello": {
        "table": TABLE, "key": "Play", "source": "Play"
    }}});
    let imported = run_import(&env, &project, &State::new()).await;
    assert_eq!(
        bindings_of(&imported),
        [(
            "localizationEntries.hello".to_owned(),
            format!("{TABLE}/Play//Play")
        )]
    );
}

fn state_of(id: &str) -> State {
    state_with(&[("localizationEntries.menuPlay", id)])
}

/// `f2a` (R4): an ID bound by hand with a `/` left unescaped has five pieces where the list's `id` has four,
/// so `$id.1..3` would name another entry. Plan and apply send nothing for it, and say why.
#[tokio::test]
async fn an_id_with_more_pieces_than_the_list_has_is_refused_by_plan_and_apply() {
    let id = format!("{TABLE}/menu/play//Play");
    let live = vec![
        entry("menu/play", "", "Play", &[("es", "Jugar")]),
        entry("menu", "play", "", &[("es", "Menu")]),
    ];
    let env = Env::new();
    env.list(TABLE, live.clone());
    env.accepts(TABLE);
    let found = run_plan(&env, json!({}), &state_of(&id)).await;
    let held = resource(&found, "localizationEntries.menuPlay");
    assert_eq!(held.action, Action::None);
    assert!(
        held.skipped[0].reason.contains("5 pieces") && held.skipped[0].reason.contains("4"),
        "{}",
        held.skipped[0].reason
    );
    let env = Env::new();
    env.list(TABLE, live);
    env.accepts(TABLE);
    let applied = run_apply(&env, json!({}), state_of(&id)).await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());
    assert!(
        applied
            .state
            .resource("localizationEntries.menuPlay")
            .is_some()
    );
    assert_ne!(
        result(&applied, "localizationEntries.menuPlay").outcome,
        Outcome::Removed
    );
}

/// `f2b`: a removal reads the table first and sends the deletion only when the list shows the ID.
#[tokio::test]
async fn a_removal_is_sent_only_for_an_entry_the_list_shows() {
    let env = Env::new();
    env.list(
        TABLE,
        vec![entry("Play", "Menu", "Play", &[("es", "Jugar")])],
    );
    env.accepts(TABLE);
    let applied = run_apply(&env, json!({}), play_state()).await;
    let reads = env.reads();
    assert!(!reads.is_empty());
    assert_eq!(env.writes().len(), 1, "{:?}", env.lines());
    assert_eq!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Removed
    );
}

/// `f2c`: an ID the complete list does not show is forgotten, as for other kinds, and nothing is sent.
#[tokio::test]
async fn an_entry_the_complete_list_does_not_show_is_forgotten_without_a_deletion() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Other", "", "Other", &[])]);
    env.accepts(TABLE);
    let applied = run_apply(&env, json!({}), play_state()).await;
    assert!(env.writes().is_empty(), "{:?}", env.lines());
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Removed, "{play:?}");
    assert!(applied.state.resource("localizationEntries.play").is_none());
}

/// `f3a`: a create, an update and a removal name the entry alike: all three parts, `""` for one the project
/// leaves out, and the format Legacy in each identifier; and the list says the format.
#[tokio::test]
async fn every_call_names_an_entry_by_three_parts_and_its_format() {
    // A create with no context.
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![],
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    run_apply(&env, project, State::new()).await;
    assert_eq!(
        body(&env.writes()[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "", "source": "Play", "entryFormat": "Legacy"},
            "translations": [{"locale": "es", "translationText": "Jugar"}]
        }]})
    );
    assert!(
        env.reads().iter().all(|r| r.contains("entryFormat=Legacy")),
        "{:?}",
        env.reads()
    );
    // An update.
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
        vec![entry("Play", "", "Play", &[("es", "Juega")])],
    );
    env.accepts(TABLE);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Juega"}
    }}});
    run_apply(
        &env,
        project,
        state_with(&[("localizationEntries.play", &format!("{TABLE}/Play//Play"))]),
    )
    .await;
    assert_eq!(
        body(&env.writes()[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "", "source": "Play", "entryFormat": "Legacy"},
            "translations": [{"locale": "es", "translationText": "Juega"}]
        }]})
    );
    // A removal.
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[])]);
    env.accepts(TABLE);
    run_apply(
        &env,
        json!({}),
        state_with(&[("localizationEntries.play", &format!("{TABLE}/Play//Play"))]),
    )
    .await;
    assert_eq!(
        body(&env.writes()[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "", "source": "Play", "entryFormat": "Legacy"},
            "delete": true
        }]})
    );
}

/// `f4a` (R5): the list after the create shows neither entry. The old entry is not deleted, the
/// replacement is reported as not finished, and the message says why. (The key changes by more than case: a
/// key changed only in case is held by the plan, before any create.)
#[tokio::test]
async fn a_replacement_that_the_list_does_not_show_keeps_the_old_entry() {
    let state = state_with(&[("localizationEntries.play", &format!("{TABLE}/Play//Play"))]);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Menu.Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
        vec![],
    );
    env.accepts(TABLE);
    let applied = run_apply(&env, project, state).await;
    assert_eq!(env.writes().len(), 1, "{:?}", env.lines());
    let play = result(&applied, "localizationEntries.play");
    assert_eq!(play.outcome, Outcome::Failed, "{play:?}");
    let error = play.error.clone().unwrap_or_default();
    assert!(
        error.contains("not finished") && error.contains(&format!("{TABLE}/Play//Play")),
        "{error}"
    );
}

/// `f4b`: the list shows only the new entry (the create overwrote the old one): nothing is deleted either.
#[tokio::test]
async fn a_replacement_whose_list_shows_one_row_deletes_nothing() {
    let state = state_with(&[("localizationEntries.play", &format!("{TABLE}/Play//Play"))]);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Menu.Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let env = Env::new();
    env.list_then(
        TABLE,
        1,
        vec![entry("Play", "", "Play", &[("es", "Jugar")])],
        vec![entry("Menu.Play", "", "Play", &[("es", "Jugar")])],
    );
    env.accepts(TABLE);
    let applied = run_apply(&env, project, state).await;
    assert_eq!(env.writes().len(), 1, "{:?}", env.lines());
    assert_eq!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Failed
    );
}

/// `f5` (R1): the stand-in `seed: { table: T }` carries no part of an identifier: its create is skipped at
/// plan time, with what to set, and nothing is sent.
#[tokio::test]
async fn a_create_that_names_no_part_of_the_identifier_is_a_skip() {
    for seed in [
        json!({"table": TABLE}),
        json!({"table": TABLE, "key": "", "context": "", "source": ""}),
    ] {
        let env = Env::new();
        env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
        env.accepts(TABLE);
        let project = json!({"localizationEntries": {"seed": seed}});
        let found = run_plan(&env, project.clone(), &State::new()).await;
        let planned = resource(&found, "localizationEntries.seed");
        assert_eq!(planned.action, Action::None, "{planned:?}");
        assert!(
            planned.skipped[0].reason.contains("set at least one of"),
            "{}",
            planned.skipped[0].reason
        );
        let applied = run_apply(&env, project, State::new()).await;
        assert!(env.writes().is_empty(), "{:?}", env.lines());
        assert!(applied.state.resource("localizationEntries.seed").is_none());
    }
}

/// `f6a` (R6): a table written in capitals is the table in small letters: one list, and the ID made of the
/// small letters.
#[tokio::test]
async fn a_table_written_two_ways_is_one_table() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
    let project = json!({"localizationEntries": {
        "play": {"table": UPPER, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}},
        "quit": {"table": TABLE, "key": "Quit", "source": "Quit"}
    }});
    let found = run_plan(&env, project, &State::new()).await;
    assert_eq!(env.reads().len(), 1, "{:?}", env.reads());
    assert!(!env.reads()[0].contains(UPPER), "{:?}", env.reads());
    assert_eq!(
        resource(&found, "localizationEntries.play").action,
        Action::None,
        "the entry is listed, so it is adopted and not created"
    );
    assert!(
        resource(&found, "localizationEntries.play").skipped[0]
            .reason
            .contains(&format!("{TABLE}/Play//Play"))
    );
}

/// `f6b`: state's table in capitals and the project's in small letters are one table to list and one ID to
/// compare, so import gives each entry one label.
#[tokio::test]
async fn import_lists_a_table_once_when_state_and_the_project_spell_it_differently() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
    let state = state_with(&[("localizationEntries.play", &format!("{UPPER}/Play//Play"))]);
    let project =
        json!({"localizationEntries": {"play": {"table": TABLE, "key": "Play", "source": "Play"}}});
    let imported = run_import(&env, &project, &state).await;
    assert_eq!(env.reads().len(), 1, "{:?}", env.reads());
    assert_eq!(
        bindings_of(&imported),
        [(
            "localizationEntries.play".to_owned(),
            format!("{TABLE}/Play//Play")
        )]
    );
}

/// `f6c`: a table that is not a UUID is refused where it is written.
#[tokio::test]
async fn a_table_that_is_not_a_uuid_is_refused_with_its_location() {
    let env = Env::new();
    let error = plan(
        &env.client,
        &PlanInput {
            definitions: &[kind()],
            sections: &sections(json!({"localizationEntries": {
                "play": {"table": "my table", "key": "Play"}
            }})),
            state: &State::new(),
            universe: "100",
            project_dir: project_dir(),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("localizationEntries.play.table"), "{text}");
    assert!(text.contains("UUID"), "{text}");
    assert!(env.reads().is_empty());
}

/// `f7` (R7): one table cannot be read. The entry of the table that can be is planned and changed as
/// usual; the entry of the table that cannot is skipped with the table and the reason; and the removal of an
/// entry of that table is held, with the command that forgets it.
#[tokio::test]
async fn one_table_that_cannot_be_read_holds_only_its_own_entries() {
    let state = state_with(&[
        ("localizationEntries.play", &format!("{TABLE}/Play//Play")),
        ("localizationEntries.old", &format!("{OTHER}/Old//Old")),
        ("localizationEntries.kept", &format!("{OTHER}/Kept//Kept")),
    ]);
    let project = json!({"localizationEntries": {
        "play": {"table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Juega"}},
        "kept": {"table": OTHER, "key": "Kept", "source": "Kept", "translations": {"es": "Hola"}}
    }});
    let setup = || {
        let env = Env::new();
        env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
        env.transport.route_json(
            Method::Get,
            &format!("tables/{OTHER}/entries"),
            400,
            json!({"errors": [{"code": 4, "message": "Table does not exist."}]}),
        );
        env.accepts(TABLE);
        env.transport.route_json(
            Method::Patch,
            &format!("tables/{OTHER}"),
            400,
            json!({"errors": [{"code": 4, "message": "Table does not exist."}]}),
        );
        env
    };
    let env = setup();
    let found = run_plan(&env, project.clone(), &state).await;
    assert_eq!(
        resource(&found, "localizationEntries.play").action,
        Action::Update
    );
    let kept = resource(&found, "localizationEntries.kept");
    assert_eq!(kept.action, Action::None);
    let why = kept
        .skipped
        .iter()
        .map(|s| s.reason.clone())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        why.contains(OTHER) && why.contains("Table does not exist"),
        "{why}"
    );
    let old = resource(&found, "localizationEntries.old");
    assert_eq!(old.action, Action::None);
    let why = old.skipped[0].reason.clone();
    assert!(
        why.contains(OTHER)
            && why.contains("Table does not exist")
            && why.contains("rollout state unbind localizationEntries.old"),
        "{why}"
    );

    let env = setup();
    let applied = run_apply(&env, project, state).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{:?}", env.lines());
    assert_eq!(writes[0].url, patch_url());
    assert_eq!(
        result(&applied, "localizationEntries.play").outcome,
        Outcome::Updated
    );
    assert!(applied.state.resource("localizationEntries.old").is_some());
    assert!(applied.state.resource("localizationEntries.kept").is_some());
}

/// `f6d`: an entry state binds under a table in capitals, and the project writes in small letters, is the
/// same entry: one list, nothing to change, nothing removed and nothing made again.
#[tokio::test]
async fn an_id_state_holds_with_the_table_in_capitals_is_the_entry_the_list_shows() {
    let env = Env::new();
    env.list(TABLE, vec![entry("Play", "", "Play", &[("es", "Jugar")])]);
    let state = state_with(&[("localizationEntries.play", &format!("{UPPER}/Play//Play"))]);
    let project = json!({"localizationEntries": {"play": {
        "table": TABLE, "key": "Play", "source": "Play", "translations": {"es": "Jugar"}
    }}});
    let found = run_plan(&env, project, &state).await;
    assert_eq!(env.reads().len(), 1, "{:?}", env.reads());
    assert!(!found.has_changes(), "{:#?}", found.resources);
    assert!(found.resources.iter().all(|r| r.skipped.is_empty()));
}
