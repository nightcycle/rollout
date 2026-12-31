//! The fifteenth reading's finding 2, through the engine: a property marked `money` that a create
//! takes only in a parameter (`$property.<name>`) holds the create without `--allow-spending`, as one
//! that goes in its body does. The plan said the create spends money, and apply sent it all the same,
//! since the call counted only the properties written to its body.
//!
//! No built-in kind marks such a property, so a patch file does, as the reading did: the per-language
//! thumbnail's `language`, which is in the path of the upload. A replacement makes a new item from the
//! project's values through the same create, so it is held too. Every client is over a
//! `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{HttpRequest, Method};
use rollout_resources::{Definition, builtin_with_patches};
use rollout_state::{FileBinding, MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::testing::{RoutedClient, routed_client};
use crate::{file_sha256, money_changes, spends_money};

const SOURCE: &str = "source-language/games/100";
const IMAGES: &str = "game-thumbnails/games/100/images";
const UPLOAD_ES: &str = "game-thumbnails/games/100/language-codes/es/image";
const UPLOAD_FR: &str = "game-thumbnails/games/100/language-codes/fr/image";
const DELETE_ES: &str = "game-thumbnails/games/100/language-codes/es/images/555";

/// The built-in thumbnail of another language, with its `language` marked `money`: a patch file's
/// words, which no built-in definition says.
fn priced() -> Vec<Definition> {
    let patch = json!({"properties": {"language": {"money": true}}});
    builtin_with_patches(&[("localizedThumbnail", &patch)])
        .unwrap()
        .into_iter()
        .filter(|d| d.kind == "localizedThumbnail")
        .collect()
}

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-money-param-tests")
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

fn asset(id: &str, alt: &str) -> Value {
    json!({"mediaAssetId": id, "mediaAssetAltText": alt, "state": "Approved", "mediaAssetUrl": format!("https://t0.rbxcdn.com/{id}")})
}

fn listed(groups: Vec<(&str, Vec<Value>)>) -> Value {
    json!({"data": groups.into_iter().map(|(language, assets)| json!({"languageCode": language, "mediaAssets": assets})).collect::<Vec<_>>()})
}

impl Env {
    fn new(name: &str) -> Self {
        let (client, transport) = routed_client();
        let env = Self {
            client,
            transport,
            dir: dir(name),
        };
        std::fs::write(env.dir.join("hero.png"), b"HERO-PNG").unwrap();
        env.transport
            .route_json(Method::Get, SOURCE, 200, json!({"languageCode": "en"}));
        env
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    fn lines(&self) -> Vec<String> {
        self.writes()
            .iter()
            .map(|r| format!("{} {}", r.method, r.url))
            .collect()
    }

    /// The list answers `first` once, then `later`.
    fn list_then(&self, first: Value, later: Value) {
        self.transport
            .route_json_times(Method::Get, IMAGES, 200, first, 1);
        self.transport.route_json(Method::Get, IMAGES, 200, later);
    }
}

fn hero_in(language: &str) -> Map<String, Value> {
    json!({"localizedThumbnails": {"hero": {"language": language, "image": "hero.png"}}})
        .as_object()
        .cloned()
        .unwrap()
}

async fn planned(env: &Env, sections: &Map<String, Value>, state: &State) -> Plan {
    plan(
        &env.client,
        &PlanInput {
            definitions: &priced(),
            sections,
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

async fn applied(
    env: &Env,
    sections: &Map<String, Value>,
    state: &State,
    allow_spending: bool,
) -> (ApplyReport, State) {
    let store = MemoryStore::new();
    let mut state = state.clone();
    let report = apply(
        &env.client,
        &ApplyInput {
            definitions: &priced(),
            sections,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending,
                publish: false,
                written_by: "test",
                written_at: "2026-12-02T15:00:00Z",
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
    (report, state)
}

fn hero(report: &ApplyReport) -> &ResourceResult {
    report
        .resources
        .iter()
        .find(|r| r.address == "localizedThumbnails.hero")
        .unwrap()
}

/// `r3`: the plan says the create spends money, and apply, given no flag, sends it.
#[tokio::test]
async fn a_money_property_named_only_in_the_creates_parameters_holds_the_create_without_the_flag() {
    let env = Env::new("create-held");
    env.transport
        .route_json(Method::Post, UPLOAD_ES, 200, json!({"mediaAssetId": "555"}));
    env.list_then(
        listed(vec![("en", vec![asset("100", "Harbor")])]),
        listed(vec![
            ("en", vec![asset("100", "Harbor")]),
            ("es", vec![asset("555", "")]),
        ]),
    );
    let sections = hero_in("es");
    // The plan says it: the create carries the property, through its path.
    let found = planned(&env, &sections, &State::new()).await;
    let resource = &found.resources[0];
    assert_eq!(resource.action, Action::Create);
    let definitions = priced();
    assert!(spends_money(&definitions[0], resource));
    let money: Vec<&str> = money_changes(&definitions[0], resource)
        .iter()
        .map(|change| change.name)
        .collect();
    assert_eq!(money, ["language"]);
    assert!(env.writes().is_empty());

    // Apply holds it: nothing is sent, nothing is recorded as started, and the reason is the flag.
    let (report, state) = applied(&env, &sections, &State::new(), false).await;
    assert!(
        env.writes().is_empty(),
        "sent without --allow-spending: {:?}",
        env.lines()
    );
    let held = hero(&report);
    assert_eq!(held.outcome, Outcome::Skipped, "{held:?}");
    assert_eq!(held.skipped.len(), 1, "{:?}", held.skipped);
    assert_eq!(held.skipped[0].name, "(create)");
    assert_eq!(
        held.skipped[0].reason,
        "this spends money; pass --allow-spending"
    );
    assert!(state.resource("localizedThumbnails.hero").is_none());
    assert!(state.pending.is_empty(), "{:?}", state.pending);
}

/// With the flag the create goes out, once, to the language in its path.
#[tokio::test]
async fn the_same_create_goes_out_once_with_the_flag() {
    let env = Env::new("create-allowed");
    env.transport
        .route_json(Method::Post, UPLOAD_ES, 200, json!({"mediaAssetId": "555"}));
    env.list_then(
        listed(vec![("en", vec![asset("100", "Harbor")])]),
        listed(vec![
            ("en", vec![asset("100", "Harbor")]),
            ("es", vec![asset("555", "")]),
        ]),
    );
    let (report, state) = applied(&env, &hero_in("es"), &State::new(), true).await;
    assert_eq!(env.lines().len(), 1, "{:?}", env.lines());
    assert!(env.writes()[0].url.ends_with(UPLOAD_ES));
    assert_eq!(hero(&report).outcome, Outcome::Created);
    assert_eq!(
        state
            .resource("localizedThumbnails.hero")
            .map(|r| r.id.as_str()),
        Some("555")
    );
}

/// Roblox with `hero` in Spanish (the thumbnail `555`), and a French one that a replacement would
/// make (`777`), listed all the time: what is read when the plan is made and what is read afterwards
/// are one list, so the harness does not depend on how often the list is asked for.
fn spanish_hero_that_the_project_wants_in_french(env: &Env) -> State {
    env.transport.route_json(
        Method::Get,
        IMAGES,
        200,
        listed(vec![
            ("en", vec![asset("100", "Harbor")]),
            ("es", vec![asset("555", "")]),
            ("fr", vec![asset("777", "")]),
        ]),
    );
    env.transport
        .route_json(Method::Post, UPLOAD_FR, 200, json!({"mediaAssetId": "777"}));
    env.transport
        .route_json(Method::Delete, DELETE_ES, 200, json!({}));
    let mut state = State::new();
    state.bind("localizedThumbnails.hero", "555");
    state.bind_file(
        "localizedThumbnails.hero",
        "image",
        FileBinding::new(
            &file_sha256(&env.dir.join("hero.png")).unwrap(),
            "555",
            false,
        ),
    );
    state
}

/// A replacement makes a new item from the project's values by the same create: it is held for the
/// same reason, and the old item is kept.
#[tokio::test]
async fn a_replacement_that_carries_the_money_property_in_a_parameter_is_held_too() {
    let env = Env::new("replacement-held");
    let state = spanish_hero_that_the_project_wants_in_french(&env);
    let sections = hero_in("fr");
    let found = planned(&env, &sections, &state).await;
    assert_eq!(found.resources[0].action, Action::Replace);
    let definitions = priced();
    assert!(spends_money(&definitions[0], &found.resources[0]));

    let (report, state) = applied(&env, &sections, &state, false).await;
    assert!(
        env.writes().is_empty(),
        "sent without --allow-spending: {:?}",
        env.lines()
    );
    let held = hero(&report);
    assert_eq!(held.outcome, Outcome::Skipped, "{held:?}");
    assert!(
        held.skipped
            .iter()
            .any(|s| s.reason == "this spends money; pass --allow-spending"),
        "{:?}",
        held.skipped
    );
    // The old thumbnail is still the one the label stands for.
    assert_eq!(
        state
            .resource("localizedThumbnails.hero")
            .map(|r| r.id.as_str()),
        Some("555")
    );
}

/// With the flag the replacement is made: the new thumbnail first, then the old one is removed.
#[tokio::test]
async fn the_same_replacement_goes_out_with_the_flag() {
    let env = Env::new("replacement-allowed");
    let state = spanish_hero_that_the_project_wants_in_french(&env);
    let (report, state) = applied(&env, &hero_in("fr"), &state, true).await;
    let lines = env.lines();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("POST ") && lines[0].ends_with(UPLOAD_FR),
        "{lines:?}"
    );
    assert!(
        lines[1].starts_with("DELETE ") && lines[1].ends_with(DELETE_ES),
        "{lines:?}"
    );
    assert_eq!(
        hero(&report).outcome,
        Outcome::Replaced,
        "{:?}",
        hero(&report)
    );
    assert_eq!(
        state
            .resource("localizedThumbnails.hero")
            .map(|r| r.id.as_str()),
        Some("777")
    );
}
