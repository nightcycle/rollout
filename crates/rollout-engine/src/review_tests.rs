//! Tests that came from an independent review of the write engine: each is a case the review
//! reproduced, and each asserts the behaviour the engine must have. Every client is over a
//! `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection. Every test that applies checks that each request that is not a GET is one it
//! expected. Each test uses a directory of its own, cleared before use.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{LockRecord, MemoryStore, Revision, State, StateStore, StoreError, Versioned};
use serde_json::{Value, json};

use crate::apply::{
    ApplyInput, ApplyOptions, ApplyReport, OrderOutcome, Outcome, STALE_PLAN_MESSAGE, apply,
    apply_plan,
};
use crate::plan::{Action, Plan, PlanInput};
use crate::reader::EngineError;
use crate::testing::{RoutedClient, definition, plan, routed_client};

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-review-tests")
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

fn options() -> ApplyOptions<'static> {
    ApplyOptions {
        allow_purchases: false,
        allow_spending: false,
        publish: false,
        written_by: "review",
        written_at: "2026-12-01T00:00:00Z",
        lock_owner: "review",
        now: 1000,
        lock_seconds: 600,
    }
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

    fn route(&self, method: Method, url: &str, status: u16, value: Value) {
        self.transport.route_json(method, url, status, value);
    }

    fn once(&self, method: Method, url: &str, status: u16, value: Value) {
        self.transport
            .route_json_times(method, url, status, value, 1);
    }

    fn file(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.dir.join(name), bytes).unwrap();
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    /// Every write was one of these (a method and a fragment of the URL), and no request fell
    /// outside the routes.
    fn assert_writes_are_among(&self, allowed: &[(Method, &str)]) {
        for write in self.writes() {
            assert!(
                allowed
                    .iter()
                    .any(|(method, fragment)| write.method == *method
                        && write.url.contains(fragment)),
                "unexpected write: {} {}",
                write.method,
                write.url
            );
        }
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

    async fn plan(&self, defs: &[Definition], project: Value, state: &State) -> Plan {
        plan(
            &self.client,
            &PlanInput {
                definitions: defs,
                sections: project.as_object().unwrap(),
                state,
                universe: "100",
                project_dir: &self.dir,
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await
        .unwrap()
    }

    async fn apply(&self, defs: &[Definition], project: Value, state: &mut State) -> ApplyReport {
        for d in defs {
            let problems = rollout_resources::validate(d, self.client.spec());
            assert!(problems.is_empty(), "{} contract: {problems:?}", d.kind);
        }
        self.apply_unchecked(defs, project, state).await
    }

    /// As `apply`, for a definition altered in a test so that it no longer passes the contract.
    async fn apply_unchecked(
        &self,
        defs: &[Definition],
        project: Value,
        state: &mut State,
    ) -> ApplyReport {
        let store = MemoryStore::new();
        let report = apply(
            &self.client,
            &ApplyInput {
                definitions: defs,
                sections: project.as_object().unwrap(),
                universe: "100",
                project_dir: &self.dir,
                other_tables: &[],
                unknown_tables: &[],
                options: options(),
            },
            state,
            &mut None,
            &store,
        )
        .await
        .unwrap();
        assert!(store.read_lock().await.unwrap().is_none());
        if report.state_saves > 0 {
            assert_eq!(
                store.read().await.unwrap().unwrap().value.resources,
                state.resources
            );
        }
        report
    }
}

fn body(request: &HttpRequest) -> Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value.clone(),
        Body::Bytes { data, .. } => json!(String::from_utf8_lossy(data)),
    }
}

fn bound(address: &str, id: &str) -> State {
    let mut state = State::new();
    state.bind(address, id);
    state
}

/// A store that refuses every state write after the first, to see what a run says then. The first
/// write is the one that writes down the creates to come, so a create has been sent when the next
/// one is refused.
struct RefusingStore {
    inner: MemoryStore,
    refuse: AtomicBool,
    writes: AtomicUsize,
}

impl RefusingStore {
    fn new() -> Self {
        Self {
            inner: MemoryStore::new(),
            refuse: AtomicBool::new(true),
            writes: AtomicUsize::new(0),
        }
    }
}

impl StateStore for RefusingStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let nth = self.writes.fetch_add(1, Ordering::Relaxed) + 1;
        if nth > 1 && self.refuse.load(Ordering::Relaxed) {
            return Err(StoreError::Io("the disk is full".to_owned()));
        }
        self.inner.write(state, expected).await
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.inner.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

// Finding 1: a stale plan can create a second item after taking the lock.

#[tokio::test]
async fn a_stale_plan_sends_nothing_after_taking_the_lock() {
    let env = Env::new("stale-plan");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.once(
        Method::Post,
        "game-passes/v1/universes/100/game-passes",
        200,
        json!({"gamePassId":11}),
    );
    env.route(
        Method::Post,
        "game-passes/v1/universes/100/game-passes",
        200,
        json!({"gamePassId":22}),
    );
    env.route(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name":"VIP"}),
    );
    let mut first_state = State::new();
    let mut second_state = State::new();
    let planned_first = env.plan(&defs, project.clone(), &first_state).await;
    let planned_second = env.plan(&defs, project.clone(), &second_state).await;
    let store = MemoryStore::new();
    let input = ApplyInput {
        definitions: &defs,
        sections: project.as_object().unwrap(),
        universe: "100",
        project_dir: &env.dir,
        other_tables: &[],
        unknown_tables: &[],
        options: options(),
    };
    apply_plan(
        &env.client,
        &input,
        &planned_first,
        &mut first_state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    let error = apply_plan(
        &env.client,
        &input,
        &planned_second,
        &mut second_state,
        &mut None,
        &store,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, EngineError::State { message } if message == STALE_PLAN_MESSAGE),
        "{error}"
    );
    assert_eq!(
        STALE_PLAN_MESSAGE,
        "state changed after this plan was made (someone else applied). Nothing was sent. Run rollout apply again."
    );
    // Only the first run's create was sent, and its binding stands.
    assert_eq!(env.writes().len(), 1);
    assert_eq!(
        store
            .read()
            .await
            .unwrap()
            .unwrap()
            .value
            .resource("passes.vip")
            .unwrap()
            .id,
        "11"
    );
    assert!(second_state.resource("passes.vip").is_none());
    assert!(store.read_lock().await.unwrap().is_none());
    env.assert_writes_are_among(&[(Method::Post, "game-passes/v1/universes/100/game-passes")]);
}

#[tokio::test]
async fn a_plan_from_the_stored_version_still_applies() {
    let env = Env::new("fresh-plan");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.route(
        Method::Post,
        "game-passes/v1/universes/100/game-passes",
        200,
        json!({"gamePassId":11}),
    );
    env.route(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name":"VIP"}),
    );
    let store = MemoryStore::new();
    let mut state = State::new();
    let mut version = Some(store.write(&state, None).await.unwrap());
    let planned = env.plan(&defs, project.clone(), &state).await;
    let input = ApplyInput {
        definitions: &defs,
        sections: project.as_object().unwrap(),
        universe: "100",
        project_dir: &env.dir,
        other_tables: &[],
        unknown_tables: &[],
        options: options(),
    };
    let report = apply_plan(
        &env.client,
        &input,
        &planned,
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(state.resource("passes.vip").unwrap().id, "11");
}

#[tokio::test]
async fn a_failed_save_after_a_create_names_the_item_and_how_to_adopt_it() {
    let env = Env::new("save-fails");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.route(
        Method::Post,
        "game-passes/v1/universes/100/game-passes",
        200,
        json!({"gamePassId":11}),
    );
    let store = RefusingStore::new();
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let input = ApplyInput {
        definitions: &defs,
        sections: project.as_object().unwrap(),
        universe: "100",
        project_dir: &env.dir,
        other_tables: &[],
        unknown_tables: &[],
        options: options(),
    };
    let error = apply_plan(&env.client, &input, &planned, &mut state, &mut None, &store)
        .await
        .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("passes.vip"), "{text}");
    assert!(text.contains("11"), "{text}");
    assert!(text.contains("rollout state bind passes.vip 11"), "{text}");
    assert!(store.read_lock().await.unwrap().is_none());
    env.assert_writes_are_among(&[(Method::Post, "game-passes/v1/universes/100/game-passes")]);
}

// Finding 4: a replacement must not delete the old item when its new one is incomplete.

#[tokio::test]
async fn a_skipped_post_create_update_keeps_the_old_thumbnail() {
    let env = Env::new("replacement-skip");
    let mut d = definition("thumbnail");
    d.update[0].1.costs_robux = true;
    d.order = None;
    env.file("hero.png", b"new-image");
    let mut state = bound("thumbnails.hero", "10");
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    env.once(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data":[{"languageCode":"en","mediaAssets":[{"mediaAssetId":10,"mediaAssetAltText":"Hero"}]}]}),
    );
    env.route(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data":[{"languageCode":"en","mediaAssets":[{"mediaAssetId":20,"mediaAssetAltText":""}]}]}),
    );
    env.route(
        Method::Post,
        "language-codes/en/image",
        200,
        json!({"mediaAssetId":20}),
    );
    env.route(
        Method::Delete,
        "language-codes/en/images/10",
        200,
        json!({}),
    );
    let report = env
        .apply(
            &[d],
            json!({"thumbnails":{"hero":{"image":"hero.png","altText":"Hero"}}}),
            &mut state,
        )
        .await;
    let result = &report.resources[0];
    assert_ne!(result.outcome, Outcome::Replaced);
    assert_eq!(result.outcome, Outcome::Failed);
    let error = result.error.clone().unwrap();
    assert!(error.contains("20") && error.contains("10"), "{error}");
    assert!(error.contains("altText"), "{error}");
    assert!(result.skipped.iter().any(|s| s.name == "altText"));
    assert!(!env.writes().iter().any(|r| r.method == Method::Delete));
    assert_eq!(state.resource("thumbnails.hero").unwrap().id, "20");
    env.assert_writes_are_among(&[(Method::Post, "language-codes/en/image")]);
}

// Finding 7: state claims an item only after a write for it has succeeded.

#[tokio::test]
async fn a_failed_first_update_does_not_adopt_an_existing_language() {
    let env = Env::new("failed-adoption");
    let defs = [definition("language")];
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    env.route(
        Method::Get,
        "supported-languages/games/100/automatic-translation-status",
        200,
        json!({"data":[{"languageCode":"es","isAutomaticTranslationEnabled":false}]}),
    );
    env.route(
        Method::Get,
        "supported-languages/games/100",
        200,
        json!({"data":[{"languageCode":"es","languageCodeType":"Language","name":"Spanish"}]}),
    );
    env.route(
        Method::Patch,
        "languages/es/automatic-translation-status",
        403,
        json!({"message":"denied"}),
    );
    let mut state = State::new();
    let first = env
        .apply(
            &defs,
            json!({"languages":{"es":{"automaticTranslation":true}}}),
            &mut state,
        )
        .await;
    assert_eq!(first.resources[0].outcome, Outcome::Failed);
    assert!(state.resource("languages.es").is_none());
    env.assert_writes_are_among(&[(Method::Patch, "languages/es/automatic-translation-status")]);
}

#[tokio::test]
async fn a_create_whose_only_write_is_skipped_records_nothing() {
    let env = Env::new("empty-create");
    let mut d = definition("translation");
    d.update
        .iter_mut()
        .find(|(n, _)| n == "description")
        .unwrap()
        .1
        .costs_robux = true;
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    env.route(
        Method::Get,
        "name-description/games/100",
        200,
        json!({"data":[]}),
    );
    let mut state = State::new();
    let report = env
        .apply(
            &[d],
            json!({"translations":{"es":{"description":"Hola"}}}),
            &mut state,
        )
        .await;
    assert!(env.writes().is_empty());
    assert_eq!(report.resources[0].outcome, Outcome::Skipped);
    assert!(
        report.resources[0]
            .skipped
            .iter()
            .any(|s| s.name == "description")
    );
    assert!(state.resource("translations.es").is_none());
    env.assert_writes_are_among(&[]);
}

#[tokio::test]
async fn a_create_whose_only_write_fails_records_nothing() {
    let env = Env::new("empty-create-fails");
    let d = definition("translation");
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    env.route(
        Method::Get,
        "name-description/games/100",
        200,
        json!({"data":[]}),
    );
    env.route(
        Method::Patch,
        "name-description/games/100",
        403,
        json!({"message":"denied"}),
    );
    let mut state = State::new();
    let report = env
        .apply(
            &[d],
            json!({"translations":{"es":{"description":"Hola"}}}),
            &mut state,
        )
        .await;
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
    assert!(state.resource("translations.es").is_none());
    env.assert_writes_are_among(&[(Method::Patch, "name-description/games/100")]);
}

// Finding 10: a soft removal that could not be confirmed is not forgotten.

#[tokio::test]
async fn an_unconfirmed_soft_removal_stays_in_state_and_is_offered_again() {
    let env = Env::new("soft-remove");
    let defs = [definition("pass")];
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"isForSale":true}),
    );
    let mut state = bound("passes.vip", "10");
    let report = env.apply(&defs, json!({}), &mut state).await;
    assert_ne!(report.resources[0].outcome, Outcome::Removed);
    assert_eq!(report.resources[0].unconfirmed[0].name, "forSale");
    assert!(state.resource("passes.vip").is_some());
    let again = env.plan(&defs, json!({}), &state).await;
    assert!(again.has_changes());
    assert_eq!(again.resources[0].action, Action::Remove);
    env.assert_writes_are_among(&[(Method::Patch, "game-passes/10")]);
}

#[tokio::test]
async fn a_confirmed_soft_removal_is_forgotten() {
    let env = Env::new("soft-remove-confirmed");
    let defs = [definition("pass")];
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"isForSale":false}),
    );
    let mut state = bound("passes.vip", "10");
    let report = env.apply(&defs, json!({}), &mut state).await;
    assert_eq!(report.resources[0].outcome, Outcome::Removed);
    assert!(state.resource("passes.vip").is_none());
    env.assert_writes_are_among(&[(Method::Patch, "game-passes/10")]);
}

// Finding 11: an item named by the project has its label for an ID when its kind is ordered.

#[tokio::test]
async fn named_ordered_items_are_ordered_without_state() {
    let env = Env::new("named-order");
    let original = include_str!("../../../resources/badge.yml");
    let text = original
        .replace("kind: badge", "kind: badge\nid: label")
        .replace("  id: /id\n  costs-robux:", "  costs-robux:");
    let mut d = Definition::from_yaml_str(&text).unwrap();
    let mut order = definition("thumbnail").order.unwrap();
    order
        .params
        .iter_mut()
        .find(|(n, _)| n == "languageCode")
        .unwrap()
        .1 = rollout_resources::ParamValue::Literal(json!("en"));
    d.order = Some(order);
    env.route(
        Method::Get,
        "badges.roblox.com/v1/universes/100/badges",
        200,
        json!({"data":[{"id":10,"name":"Ten"},{"id":20,"name":"Twenty"}]}),
    );
    env.route(
        Method::Get,
        "badges.roblox.com/v1/badges/10",
        200,
        json!({"name":"Ten"}),
    );
    env.route(
        Method::Get,
        "badges.roblox.com/v1/badges/20",
        200,
        json!({"name":"Twenty"}),
    );
    env.route(
        Method::Post,
        "language-codes/en/images/order",
        200,
        json!({}),
    );
    let project = json!({"badges":{"20":{"name":"Twenty"},"10":{"name":"Ten"}}});
    let planned = env
        .plan(std::slice::from_ref(&d), project.clone(), &State::new())
        .await;
    assert!(
        planned
            .resources
            .iter()
            .all(|r| r.action == Action::None && r.id.is_some())
    );
    assert_eq!(planned.orders[0].from, ["10", "20"]);
    assert_eq!(planned.orders[0].to, ["20", "10"]);
    let report = env.apply(&[d], project, &mut State::new()).await;
    let order = &report.orders[0];
    assert!(
        !matches!(&order.outcome, OrderOutcome::Skipped(reason) if reason.contains("no ID")),
        "{:?}",
        order.outcome
    );
    let writes = env.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(body(&writes[0])["mediaAssetIds"], json!([20, 10]));
    env.assert_writes_are_among(&[(Method::Post, "language-codes/en/images/order")]);
}

// Finding 12: a property that can only be set at creation is a skip in the plan.

#[tokio::test]
async fn a_create_only_property_is_a_skip_in_the_plan_not_a_change() {
    let env = Env::new("create-only-type");
    let defs = [definition("asset")];
    let mut state = bound("assets.model", "555");
    env.route(
        Method::Get,
        "assets/v1/assets/555",
        200,
        json!({"assetType":"Decal"}),
    );
    let project = json!({"assets":{"model":{"type":"Model"}}});
    let planned = env.plan(&defs, project.clone(), &state).await;
    assert!(!planned.has_changes());
    assert_eq!(planned.resources[0].action, Action::None);
    let skip = planned.resources[0]
        .skipped
        .iter()
        .find(|s| s.name == "type")
        .unwrap();
    assert_eq!(skip.reason, "type can only be set when the item is created");
    let report = env.apply(&defs, project, &mut state).await;
    assert!(env.writes().is_empty());
    assert_eq!(report.resources[0].outcome, Outcome::Unchanged);
    env.assert_writes_are_among(&[]);
}

// The second half of the review. Findings 2, 3, 5, 6, 8, 9 and the two items the first half left.

use rollout_resources::RemoveDef;
use rollout_state::FileBinding;

use crate::companions::sent_along;
use crate::plan::file_sha256;

// Finding 2: the properties that are written together go in every call, whoever added a property.

#[tokio::test]
async fn an_overwrite_after_a_create_carries_everything_the_create_carried() {
    let env = Env::new("create-whole");
    let mut d = definition("config");
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "conditionalRules.rulesOrder")
        .unwrap()
        .1
        .write
        .retain(|r| r.target != "create");
    let root = "repositories/InExperienceConfig";
    // The plan's read, the create's own read just before the call (round 52) and the guard's read all answer 404; what is
    // read after the writes shows the config.
    // The revision list of the repository, asked after each 404 (round 53), answers 404 too: nothing was ever published.
    env.route(
        Method::Get,
        "/revisions",
        404,
        json!({"message":"not published"}),
    );
    for _ in 0..3 {
        env.once(Method::Get, root, 404, json!({"message":"not published"}));
    }
    env.route(
        Method::Get,
        root,
        200,
        json!({"metadata":{"configVersion":1},"entries":{"keep":{"value":1}},"conditionalRules":{"rules":{},"rulesOrder":[]}}),
    );
    env.route(
        Method::Put,
        "draft:overwrite",
        200,
        json!({"draftHash":"h"}),
    );
    env.route(Method::Post, "/publish", 200, json!({}));
    let project = json!({"configs":{"InExperienceConfig":{
        "entries":{"keep":{"value":1}},
        "conditionalRules":{"rules":{},"rulesOrder":[]}}}});
    let mut state = State::new();
    let report = env.apply(&[d], project, &mut state).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 4, "{report:?}");
    let whole =
        json!({"entries":{"keep":{"value":1}},"conditionalRules":{"rules":{},"rulesOrder":[]}});
    assert_eq!(
        body(&writes[0]),
        json!({"entries":{"keep":{"value":1}},"conditionalRules":{"rules":{}}})
    );
    assert_eq!(body(&writes[2]), whole);
    env.assert_writes_are_among(&[(Method::Put, "draft:overwrite"), (Method::Post, "/publish")]);
}

#[tokio::test]
async fn a_property_sent_with_another_brings_its_own_companions() {
    let env = Env::new("transitive-companion");
    let mut d = definition("experience");
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "voiceChat")
        .unwrap()
        .1
        .sent_with
        .push("socialLinks.twitch.title".to_owned());
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"voiceChatEnabled":false,"twitchSocialLink":{"title":"T","uri":"https://example.com"}}),
    );
    env.route(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    let project = json!({"experience":{"voiceChat":true,"socialLinks":{"twitch":{"title":"T","uri":"https://example.com"}}}});
    let report = env.apply(&[d], project, &mut State::new()).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{report:?}");
    assert_eq!(
        body(&writes[0]),
        json!({"voiceChatEnabled":true,"twitchSocialLink":{"title":"T","uri":"https://example.com"}})
    );
    assert!(
        report.resources[0]
            .written
            .contains(&"socialLinks.twitch.uri".to_owned())
    );
    assert!(writes[0].url.contains("twitchSocialLink"));
    env.assert_writes_are_among(&[(Method::Patch, "cloud/v2/universes/100")]);
}

// Finding 3: what Roblox reports for a file is an identity, never a path.

#[tokio::test]
async fn a_file_sent_with_a_change_comes_only_from_the_project() {
    let env = Env::new("file-companion");
    let mut d = definition("pass");
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "name")
        .unwrap()
        .1
        .sent_with
        .push("icon".to_owned());
    // A local file that happens to carry the name of the live identity.
    env.file("777", b"unrelated local bytes");
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"name":"Old","iconAssetId":777}),
    );
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    let defs = [d];
    let project = json!({"passes":{"vip":{"name":"New"}}});
    let mut state = bound("passes.vip", "10");
    let planned = env.plan(&defs, project.clone(), &state).await;
    let skip = planned.resources[0]
        .skipped
        .iter()
        .find(|s| s.name == "name")
        .unwrap();
    assert!(skip.reason.contains("icon"), "{}", skip.reason);
    assert!(skip.reason.contains("project"), "{}", skip.reason);
    assert!(planned.resources[0].live.iter().all(|(n, _)| n != "icon"));
    let report = env.apply(&defs, project, &mut state).await;
    assert!(env.writes().is_empty());
    assert!(report.resources[0].written.is_empty());
    assert!(report.resources[0].skipped.iter().any(|s| s.name == "name"));
    env.assert_writes_are_among(&[]);
}

// Finding 5: a context value read before the writes is the one every later call uses.

#[tokio::test]
async fn a_source_language_changed_by_the_apply_does_not_redirect_later_calls() {
    let env = Env::new("context-drift");
    let defs = [definition("experience"), definition("thumbnail")];
    env.file("hero.png", b"hero");
    env.transport.route_json_times(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
        2,
    );
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"fr"}),
    );
    env.route(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data":[
            {"languageCode":"en","mediaAssets":[{"mediaAssetId":20,"mediaAssetAltText":"","state":"Approved"}]},
            {"languageCode":"fr","mediaAssets":[]}
        ]}),
    );
    env.route(Method::Patch, "source-language/games/100", 200, json!({}));
    env.route(
        Method::Post,
        "language-codes/en/images/order",
        200,
        json!({}),
    );
    env.route(
        Method::Post,
        "language-codes/en/image",
        200,
        json!({"mediaAssetId":20}),
    );
    let project =
        json!({"experience":{"sourceLanguage":"fr"},"thumbnails":{"hero":{"image":"hero.png"}}});
    let mut state = State::new();
    let report = env.apply(&defs, project.clone(), &mut state).await;
    assert_eq!(report.resources[1].outcome, Outcome::Created, "{report:?}");
    let writes = env.writes();
    assert!(
        writes
            .iter()
            .any(|r| r.url.contains("language-codes/en/image"))
    );
    assert!(
        writes
            .iter()
            .any(|r| r.url.contains("language-codes/en/images/order"))
    );
    assert!(!writes.iter().any(|r| r.url.contains("language-codes/fr/")));
    env.assert_writes_are_among(&[
        (Method::Patch, "source-language/games/100"),
        (Method::Post, "language-codes/en/"),
    ]);
    // The next plan reads the language again, and now it is French: the thumbnail that was put
    // in English is not in the list it reads, so its image is skipped as unreadable and nothing
    // is rewritten. The experience itself is settled.
    let next = env.plan(&defs, project, &state).await;
    assert_eq!(next.resources[0].action, Action::None);
    assert!(next.resources[0].skipped.is_empty());
    let hero = &next.resources[1];
    assert_eq!(hero.action, Action::None);
    let image = hero.skipped.iter().find(|s| s.name == "image").unwrap();
    assert!(
        image.reason.contains("no longer has it"),
        "{}",
        image.reason
    );
}

#[tokio::test]
async fn a_context_the_plan_did_not_read_is_read_before_the_first_write() {
    let env = Env::new("context-prefetch");
    let mut thumbnail = definition("thumbnail");
    // Without an order the plan of a create reads nothing of the language.
    thumbnail.order = None;
    let defs = [definition("experience"), thumbnail];
    env.file("hero.png", b"hero");
    env.transport.route_json_times(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
        2,
    );
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"fr"}),
    );
    env.route(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data":[{"languageCode":"en","mediaAssets":[{"mediaAssetId":20,"mediaAssetAltText":"","state":"Approved"}]}]}),
    );
    env.route(Method::Patch, "source-language/games/100", 200, json!({}));
    env.route(
        Method::Post,
        "language-codes/en/image",
        200,
        json!({"mediaAssetId":20}),
    );
    let project =
        json!({"experience":{"sourceLanguage":"fr"},"thumbnails":{"hero":{"image":"hero.png"}}});
    let report = env.apply(&defs, project, &mut State::new()).await;
    assert_eq!(report.resources[1].outcome, Outcome::Created, "{report:?}");
    let writes = env.writes();
    assert!(
        writes
            .iter()
            .any(|r| r.url.contains("language-codes/en/image"))
    );
    assert!(!writes.iter().any(|r| r.url.contains("language-codes/fr/")));
    env.assert_writes_are_among(&[
        (Method::Patch, "source-language/games/100"),
        (Method::Post, "language-codes/en/image"),
    ]);
}

// Finding 6: the plan and the apply agree on a property that is sent with another.

const PRICE_READ: &str = "develop.roblox.com/v1/universes/100/configuration";
const PRICE_WRITE: &str = "develop.roblox.com/v2/universes/100/configuration";

#[tokio::test]
async fn an_unreadable_property_that_must_be_sent_with_a_change_skips_the_change_in_the_plan() {
    let env = Env::new("unreadable-price");
    let defs = [definition("experience")];
    let project = json!({"experience":{"paidAccess":{"enabled":true,"price":50}}});
    env.route(Method::Get, PRICE_READ, 200, json!({"isForSale":false}));
    env.route(Method::Patch, PRICE_WRITE, 200, json!({}));
    let state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let resource = &planned.resources[0];
    assert!(resource.changes.is_empty(), "{:?}", resource.changes);
    assert!(!planned.has_changes());
    let price = resource
        .skipped
        .iter()
        .find(|s| s.name == "paidAccess.price")
        .unwrap();
    assert!(
        price.reason.contains("could not be read"),
        "{}",
        price.reason
    );
    let enabled = resource
        .skipped
        .iter()
        .find(|s| s.name == "paidAccess.enabled")
        .unwrap();
    assert_eq!(
        enabled.reason,
        "paidAccess.price must be sent with it, and its live value could not be read"
    );
    let report = env.apply(&defs, project, &mut State::new()).await;
    assert!(env.writes().is_empty());
    let result = &report.resources[0];
    assert!(result.written.is_empty());
    assert_eq!(result.outcome, Outcome::Unchanged);
    env.assert_writes_are_among(&[]);
}

#[tokio::test]
async fn a_readable_property_sent_with_a_change_is_shown_in_the_plan_and_sent() {
    let env = Env::new("readable-price");
    let defs = [definition("experience")];
    let project = json!({"experience":{"paidAccess":{"enabled":true}}});
    env.route(
        Method::Get,
        PRICE_READ,
        200,
        json!({"isForSale":false,"price":50}),
    );
    env.route(Method::Patch, PRICE_WRITE, 200, json!({}));
    let planned = env.plan(&defs, project.clone(), &State::new()).await;
    let resource = &planned.resources[0];
    assert_eq!(resource.changes.len(), 1);
    assert_eq!(
        sent_along(&defs[0], resource),
        [(0, vec!["paidAccess.price".to_owned()])]
    );
    let report = env.apply(&defs, project, &mut State::new()).await;
    assert_eq!(body(&env.writes()[0]), json!({"isForSale":true,"price":50}));
    let result = &report.resources[0];
    assert!(result.written.contains(&"paidAccess.price".to_owned()));
    assert!(result.skipped.is_empty());
    env.assert_writes_are_among(&[(Method::Patch, PRICE_WRITE)]);
}

// Finding 8: a stored identity follows a response only when the plan found it current.

#[tokio::test]
async fn a_metadata_only_write_leaves_a_file_identity_the_plan_could_not_check() {
    let env = Env::new("identity-drift");
    let defs = [definition("asset")];
    env.file("model.rbxm", b"local-original");
    let hash = file_sha256(&env.dir.join("model.rbxm")).unwrap();
    let mut state = bound("assets.model", "555");
    state.bind_file("assets.model", "file", FileBinding::new(&hash, "1", false));
    // The plan's read has no revision field at all, so the file's identity is unknown to it.
    env.once(
        Method::Get,
        "assets/v1/assets/555",
        200,
        json!({"assetId":"555","displayName":"Old"}),
    );
    env.route(
        Method::Get,
        "assets/v1/assets/555",
        200,
        json!({"assetId":"555","displayName":"New","revisionId":"3"}),
    );
    env.route(
        Method::Patch,
        "assets/v1/assets/555",
        200,
        json!({"done":true,"response":{"assetId":"555","revisionId":"3"}}),
    );
    let project = json!({"assets":{"model":{"name":"New","file":"model.rbxm"}}});
    let report = env.apply(&defs, project.clone(), &mut state).await;
    assert!(report.resources[0].skipped.iter().any(|s| s.name == "file"));
    assert_eq!(
        state.resource("assets.model").unwrap().files["file"].remote_id,
        "1"
    );
    // The next plan still sees what it would have seen: Roblox's file is not the recorded one.
    let next = env.plan(&defs, project, &state).await;
    assert!(next.has_changes());
    assert!(next.resources[0].changes.iter().any(|c| c.name == "file"));
    env.assert_writes_are_among(&[(Method::Patch, "assets/v1/assets/555")]);
}

#[tokio::test]
async fn a_metadata_only_write_brings_an_identity_up_to_date_when_the_plan_found_it_current() {
    let env = Env::new("identity-current");
    let defs = [definition("asset")];
    env.file("model.rbxm", b"local-original");
    let hash = file_sha256(&env.dir.join("model.rbxm")).unwrap();
    let mut state = bound("assets.model", "555");
    state.bind_file("assets.model", "file", FileBinding::new(&hash, "1", false));
    env.once(
        Method::Get,
        "assets/v1/assets/555",
        200,
        json!({"assetId":"555","displayName":"Old","revisionId":"1"}),
    );
    env.route(
        Method::Get,
        "assets/v1/assets/555",
        200,
        json!({"assetId":"555","displayName":"New","revisionId":"3"}),
    );
    env.route(
        Method::Patch,
        "assets/v1/assets/555",
        200,
        json!({"done":true,"response":{"assetId":"555","revisionId":"3"}}),
    );
    let project = json!({"assets":{"model":{"name":"New","file":"model.rbxm"}}});
    let report = env.apply(&defs, project.clone(), &mut state).await;
    assert!(report.resources[0].skipped.is_empty(), "{report:?}");
    assert_eq!(
        state.resource("assets.model").unwrap().files["file"].remote_id,
        "3"
    );
    assert!(!env.plan(&defs, project, &state).await.has_changes());
    env.assert_writes_are_among(&[(Method::Patch, "assets/v1/assets/555")]);
}

// Finding 9: an unchanged identity is not evidence of an upload.

#[tokio::test]
async fn a_read_back_that_still_shows_the_old_icon_does_not_confirm_the_upload() {
    let env = Env::new("stale-file-confirm");
    let defs = [definition("pass")];
    env.file("icon.png", b"old");
    let old_hash = file_sha256(&env.dir.join("icon.png")).unwrap();
    let mut state = bound("passes.vip", "10");
    state.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new(&old_hash, "777", false),
    );
    env.file("icon.png", b"new");
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"iconAssetId":777}),
    );
    let project = json!({"passes":{"vip":{"icon":"icon.png"}}});
    let report = env.apply(&defs, project.clone(), &mut state).await;
    let unconfirmed = &report.resources[0].unconfirmed;
    assert_eq!(unconfirmed.len(), 1, "{unconfirmed:?}");
    assert_eq!(unconfirmed[0].name, "icon");
    assert!(
        unconfirmed[0]
            .reason
            .contains("still reports the previous file")
    );
    let binding = &state.resource("passes.vip").unwrap().files["icon"];
    assert_eq!(binding.remote_id, "777");
    assert_eq!(binding.sha256, old_hash);
    assert!(env.plan(&defs, project, &state).await.has_changes());
    env.assert_writes_are_among(&[(Method::Patch, "game-passes/10")]);
}

#[tokio::test]
async fn a_read_back_with_a_new_icon_identity_confirms_the_upload() {
    let env = Env::new("fresh-file-confirm");
    let defs = [definition("pass")];
    env.file("icon.png", b"old");
    let old_hash = file_sha256(&env.dir.join("icon.png")).unwrap();
    let mut state = bound("passes.vip", "10");
    state.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new(&old_hash, "777", false),
    );
    env.file("icon.png", b"new");
    let new_hash = file_sha256(&env.dir.join("icon.png")).unwrap();
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    // The plan reads the icon Roblox has now; the read after the upload gives another one.
    env.once(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"iconAssetId":777}),
    );
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"iconAssetId":888}),
    );
    let project = json!({"passes":{"vip":{"icon":"icon.png"}}});
    let report = env.apply(&defs, project, &mut state).await;
    assert!(report.resources[0].unconfirmed.is_empty());
    let binding = &state.resource("passes.vip").unwrap().files["icon"];
    assert_eq!(binding.remote_id, "888");
    assert_eq!(binding.sha256, new_hash);
    env.assert_writes_are_among(&[(Method::Patch, "game-passes/10")]);
}

// Item 13: a replacement's old item, removed by setting values, stays until they read back as set.

fn thumbnail_removed_by_setting_alt_text() -> Definition {
    let mut d = definition("thumbnail");
    d.order = None;
    d.remove = RemoveDef::Set(vec![("altText".to_owned(), json!("removed"))]);
    d
}

fn replacement_routes(env: &Env, old_alt_text: &str) {
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    env.once(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data":[{"languageCode":"en","mediaAssets":[{"mediaAssetId":10,"mediaAssetAltText":"Hero"}]}]}),
    );
    env.route(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data":[{"languageCode":"en","mediaAssets":[
            {"mediaAssetId":20,"mediaAssetAltText":""},
            {"mediaAssetId":10,"mediaAssetAltText":old_alt_text}
        ]}]}),
    );
    env.route(
        Method::Post,
        "language-codes/en/image",
        200,
        json!({"mediaAssetId":20}),
    );
    env.route(Method::Post, "language-codes/en/alt-text", 200, json!({}));
}

#[tokio::test]
async fn a_replacement_fails_when_its_old_item_was_not_seen_removed_by_setting_values() {
    let env = Env::new("replace-set-unconfirmed");
    env.file("hero.png", b"new-image");
    let mut state = bound("thumbnails.hero", "10");
    replacement_routes(&env, "Hero");
    let report = env
        .apply(
            &[thumbnail_removed_by_setting_alt_text()],
            json!({"thumbnails":{"hero":{"image":"hero.png"}}}),
            &mut state,
        )
        .await;
    let result = &report.resources[0];
    assert_eq!(result.outcome, Outcome::Failed, "{result:?}");
    let error = result.error.clone().unwrap();
    assert!(error.contains("20") && error.contains("10"), "{error}");
    assert_eq!(state.resource("thumbnails.hero").unwrap().id, "20");
    env.assert_writes_are_among(&[
        (Method::Post, "language-codes/en/image"),
        (Method::Post, "language-codes/en/alt-text"),
    ]);
}

#[tokio::test]
async fn a_replacement_is_complete_when_its_old_item_reads_back_as_removed() {
    let env = Env::new("replace-set-confirmed");
    env.file("hero.png", b"new-image");
    let mut state = bound("thumbnails.hero", "10");
    replacement_routes(&env, "removed");
    let report = env
        .apply(
            &[thumbnail_removed_by_setting_alt_text()],
            json!({"thumbnails":{"hero":{"image":"hero.png"}}}),
            &mut state,
        )
        .await;
    let result = &report.resources[0];
    assert_eq!(result.outcome, Outcome::Replaced, "{result:?}");
    assert_eq!(state.resource("thumbnails.hero").unwrap().id, "20");
    env.assert_writes_are_among(&[
        (Method::Post, "language-codes/en/image"),
        (Method::Post, "language-codes/en/alt-text"),
    ]);
}

// Item 14: a property the project sets that nothing can write is a skip in the plan.

#[tokio::test]
async fn a_property_that_nothing_can_write_is_a_skip_in_the_plan() {
    let env = Env::new("no-write");
    let mut d = definition("pass");
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "description")
        .unwrap()
        .1
        .write
        .clear();
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"description":"Old"}),
    );
    let defs = [d];
    let project = json!({"passes":{"vip":{"description":"New"}}});
    let mut state = bound("passes.vip", "10");
    let planned = env.plan(&defs, project.clone(), &state).await;
    assert!(!planned.has_changes());
    assert_eq!(planned.resources[0].action, Action::None);
    let skip = planned.resources[0]
        .skipped
        .iter()
        .find(|s| s.name == "description")
        .unwrap();
    assert_eq!(skip.reason, "rollout cannot write description");
    let report = env.apply(&defs, project, &mut state).await;
    assert!(env.writes().is_empty());
    assert_eq!(report.resources[0].outcome, Outcome::Unchanged);
    env.assert_writes_are_among(&[]);
}

// ---------------------------------------------------------------------------------------------
// The third round: the nine findings of the second review.
// ---------------------------------------------------------------------------------------------

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

const PASS_CREATE: &str = "game-passes/v1/universes/100/game-passes";

/// A store that can be made to misbehave at a chosen state write or state read, to see what a run
/// does when the lock runs out, or when it is cut off.
struct ClockStore {
    inner: MemoryStore,
    /// The clock the client runs on, which the lease is measured on.
    clock: FakeClock,
    writes: AtomicUsize,
    /// The next state read moves the clock on by this many seconds and gives the lock to another
    /// owner.
    steal_on_read: AtomicU64,
    /// The next state read sets the wall clock to this Unix second (not zero), without moving the
    /// client's monotonic clock.
    wall_on_read: AtomicU64,
    /// The expiry (Unix seconds) of the last renewal of the lock.
    renewed_to: AtomicU64,
    /// This state write (counting from 1) never returns.
    hang_on_write: usize,
    reached: tokio::sync::Notify,
}

impl ClockStore {
    fn new() -> Self {
        Self::on(FakeClock::new())
    }

    fn on(clock: FakeClock) -> Self {
        Self {
            inner: MemoryStore::new(),
            clock,
            writes: AtomicUsize::new(0),
            steal_on_read: AtomicU64::new(0),
            wall_on_read: AtomicU64::new(0),
            renewed_to: AtomicU64::new(0),
            hang_on_write: 0,
            reached: tokio::sync::Notify::new(),
        }
    }
}

impl StateStore for ClockStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        let wall = self.wall_on_read.swap(0, Ordering::SeqCst);
        if wall != 0 {
            self.clock.set_wall(wall);
        }
        let steal = self.steal_on_read.swap(0, Ordering::SeqCst);
        if steal != 0 {
            self.clock.advance(Duration::from_secs(steal));
            let now = 1000 + self.clock.now().as_secs();
            rollout_state::acquire_lock(&self.inner, "other", now, 600, None).await?;
        }
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let nth = self.writes.fetch_add(1, Ordering::SeqCst) + 1;
        if nth == self.hang_on_write {
            self.reached.notify_one();
            std::future::pending::<()>().await;
        }
        self.inner.write(state, expected).await
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.renewed_to.store(lock.expires_at, Ordering::SeqCst);
        self.inner.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

fn input<'a>(env: &'a Env, defs: &'a [Definition], project: &'a Value) -> ApplyInput<'a> {
    ApplyInput {
        definitions: defs,
        sections: project.as_object().unwrap(),
        universe: "100",
        project_dir: &env.dir,
        other_tables: &[],
        unknown_tables: &[],
        options: options(),
    }
}

// Finding 1 (second review): no write once the lease has run out by the clock.

#[tokio::test]
async fn a_state_read_that_outlasts_the_lease_is_not_followed_by_a_write() {
    let env = Env::new("lease-state-read");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.route(Method::Post, PASS_CREATE, 200, json!({"gamePassId":11}));
    env.route(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name":"VIP"}),
    );
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let clock = FakeClock::new();
    let client = timing_client(env.transport.clone(), clock.clone());
    let store = ClockStore::on(clock);
    // The read that checks the state stalls past the lease, and another run takes the lock.
    store.steal_on_read.store(1000, Ordering::SeqCst);
    let report = apply_plan(
        &client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
    assert!(
        report.resources[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("lock was lost"))
    );
    assert_eq!(store.read_lock().await.unwrap().unwrap().owner, "other");
    env.assert_writes_are_among(&[]);
}

#[tokio::test]
async fn a_state_save_after_the_lease_ran_out_is_not_made() {
    let env = Env::new("lease-state-save");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.route(Method::Post, PASS_CREATE, 200, json!({"gamePassId":11}));
    env.route(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name":"VIP"}),
    );
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    // The lease runs out while the create is on its way: the clock is 700 seconds on once it was
    // sent.
    let clock = FakeClock::new();
    let late = PostTakes {
        inner: env.transport.clone(),
        clock: clock.clone(),
        by: Duration::from_secs(700),
    };
    let client = timing_client(late, clock.clone());
    let store = ClockStore::on(clock);
    let report = apply_plan(
        &client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    // Round 8: a call that returns after the lease ended is not trusted, so it is not a success
    // and its ID is not taken from the response. The create's pending entry, saved before it was
    // sent, is what says the item may exist.
    assert!(!report.succeeded(), "{report:?}");
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
    let text = report.resources[0].error.clone().unwrap_or_default();
    assert!(
        text.contains("the lease ended while this call was in flight"),
        "{text}"
    );
    assert_eq!(env.writes().len(), 1);
    let stored = store.inner.read().await.unwrap().unwrap().value;
    assert!(stored.resource("passes.vip").is_none());
    assert!(stored.is_pending("passes.vip"), "{:?}", stored.pending);
    env.assert_writes_are_among(&[(Method::Post, PASS_CREATE)]);
}

/// A transport over routes whose every POST takes `by` on the shared clock.
#[derive(Clone)]
struct PostTakes {
    inner: RoutedTransport,
    clock: FakeClock,
    by: Duration,
}

impl Transport for PostTakes {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let response = self.inner.send(request).await;
        if request.method == Method::Post {
            self.clock.advance(self.by);
        }
        response
    }
}

// Finding 2 (second review): a run cut off between a create and the save of its ID.

#[tokio::test]
async fn a_run_cut_off_after_a_create_does_not_create_again() {
    let env = Env::new("cut-off");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.once(Method::Post, PASS_CREATE, 200, json!({"gamePassId":11}));
    env.route(Method::Post, PASS_CREATE, 200, json!({"gamePassId":22}));
    env.route(
        Method::Get,
        "game-passes/22/creator",
        200,
        json!({"name":"VIP"}),
    );
    let mut store = ClockStore::new();
    // The second state write is the save that records the new ID: the run dies there.
    store.hang_on_write = 2;
    let mut first_state = State::new();
    let mut version = None;
    let cut_input = input(&env, &defs, &project);
    tokio::select! {
        _ = apply(
            &env.client,
            &cut_input,
            &mut first_state,
            &mut version,
            &store,
        ) => panic!("the run must be cut off at the save"),
        () = store.reached.notified() => {}
    }
    assert_eq!(env.writes().len(), 1);
    // What is on disk: no ID, and the create written down as started.
    let stored = store.inner.read().await.unwrap().unwrap();
    assert!(stored.value.resource("passes.vip").is_none());
    assert!(stored.value.is_pending("passes.vip"));

    // The next run, after the lock ran out, plans from that state.
    let mut restarted = stored.value.clone();
    let mut again = options();
    again.now = 2000;
    again.lock_owner = "retry";
    let planned = env.plan(&defs, project.clone(), &restarted).await;
    assert!(!planned.has_changes());
    assert_eq!(planned.resources[0].action, Action::None);
    let skip = &planned.resources[0].skipped[0];
    assert!(
        skip.reason.starts_with(
            "a previous run started creating passes.vip and did not record the outcome. If it exists on Roblox, adopt it with rollout state bind passes.vip <id>; if it does not, clear this with rollout state unbind passes.vip."
        ),
        "{}",
        skip.reason
    );
    // An entry that a rollback brought back is named as a possibility, and nothing is said of a
    // binding that is not there.
    assert!(skip.reason.contains("rollout state rollback"));
    assert!(!skip.reason.contains("bound to another item"));
    let retry_input = ApplyInput {
        options: again,
        ..input(&env, &defs, &project)
    };
    let mut retry_version = Some(stored.version.clone());
    let report = apply_plan(
        &env.client,
        &retry_input,
        &planned,
        &mut restarted,
        &mut retry_version,
        &store.inner,
    )
    .await
    .unwrap();
    assert_eq!(report.state_saves, 0);
    assert_eq!(env.writes().len(), 1, "a second create was sent");
    env.assert_writes_are_among(&[(Method::Post, PASS_CREATE)]);
}

#[tokio::test]
async fn the_pending_list_is_saved_before_the_first_create_and_cleared_by_the_save_that_binds() {
    let env = Env::new("pending-saves");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"},"plus":{"name":"Plus"}}});
    env.once(Method::Post, PASS_CREATE, 200, json!({"gamePassId":11}));
    env.route(Method::Post, PASS_CREATE, 200, json!({"gamePassId":12}));
    env.route(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name":"VIP"}),
    );
    env.route(
        Method::Get,
        "game-passes/12/creator",
        200,
        json!({"name":"Plus"}),
    );
    let store = MemoryStore::new();
    let mut state = State::new();
    let report = apply(
        &env.client,
        &input(&env, &defs, &project),
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert!(report.succeeded(), "{report:?}");
    // One save for the pending list, then one for each create.
    assert_eq!(report.state_saves, 3);
    let history = store.history().await.unwrap();
    assert_eq!(history.len(), 3);
    let mut saved = Vec::new();
    for revision in &history {
        saved.push(
            store
                .read_version(&revision.version)
                .await
                .unwrap()
                .unwrap(),
        );
    }
    saved.sort_by_key(|s| s.serial);
    assert!(saved[0].is_pending("passes.vip") && saved[0].is_pending("passes.plus"));
    assert!(
        saved[0].resources.is_empty(),
        "no ID is saved by the first save"
    );
    assert!(saved[2].pending.is_empty());
    assert_eq!(saved[2].resources.len(), 2);
    assert!(state.pending.is_empty());
    env.assert_writes_are_among(&[(Method::Post, PASS_CREATE)]);
}

#[tokio::test]
async fn a_create_refused_with_a_4xx_leaves_no_pending_entry() {
    let env = Env::new("pending-4xx");
    let defs = [definition("pass")];
    env.route(
        Method::Post,
        PASS_CREATE,
        400,
        json!({"message":"bad request"}),
    );
    let mut state = State::new();
    let report = env
        .apply(&defs, json!({"passes":{"vip":{"name":"VIP"}}}), &mut state)
        .await;
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
    assert!(state.pending.is_empty(), "{:?}", state.pending);
    env.assert_writes_are_among(&[(Method::Post, PASS_CREATE)]);
}

#[tokio::test]
async fn a_create_whose_outcome_is_unknown_stays_pending_and_is_not_created_again() {
    let env = Env::new("pending-5xx");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.route(Method::Post, PASS_CREATE, 500, json!({"message":"oops"}));
    let mut state = State::new();
    let report = env.apply(&defs, project.clone(), &mut state).await;
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
    assert!(state.is_pending("passes.vip"));
    // The next plan does not offer to create it.
    let again = env.plan(&defs, project, &state).await;
    assert!(!again.has_changes());
    assert!(
        again.resources[0].skipped[0]
            .reason
            .contains("rollout state bind passes.vip <id>")
    );
    env.assert_writes_are_among(&[(Method::Post, PASS_CREATE)]);
}

#[tokio::test]
async fn a_create_that_was_not_sent_leaves_no_pending_entry() {
    // A badge can cost Robux: without --allow-purchases the create is not made.
    let env = Env::new("pending-skipped");
    let defs = [definition("badge")];
    env.route(
        Method::Get,
        "badges.roblox.com/v1/universes/100/badges",
        200,
        json!({"data":[]}),
    );
    let mut state = State::new();
    let project = json!({"badges":{"first":{"name":"First","description":"d"}}});
    let report = env.apply(&defs, project, &mut state).await;
    assert!(env.writes().is_empty());
    assert_eq!(report.resources[0].outcome, Outcome::Skipped, "{report:?}");
    assert!(state.pending.is_empty(), "{:?}", state.pending);
    env.assert_writes_are_among(&[]);
}

#[tokio::test]
async fn a_plan_does_not_replace_an_item_whose_replacement_was_started() {
    let env = Env::new("pending-replace");
    env.file("hero.png", b"new-image");
    let mut state = bound("thumbnails.hero", "10");
    state.add_pending("thumbnails.hero", "2026-12-01T10:00:00Z");
    replacement_routes(&env, "Hero");
    let planned = env
        .plan(
            &[thumbnail_removed_by_setting_alt_text()],
            json!({"thumbnails":{"hero":{"image":"hero.png"}}}),
            &state,
        )
        .await;
    assert!(!planned.has_changes());
    assert_eq!(planned.resources[0].action, Action::None);
    assert!(
        planned.resources[0]
            .skipped
            .iter()
            .any(|s| s.reason.contains("a previous run started creating"))
    );
    // The address is bound (to the item being replaced): the skip says what adopting the new item
    // costs, which way keeps the old binding, and what unbinding forgets (round 11, fix 2).
    assert!(planned.resources[0].skipped.iter().any(|s| {
        s.reason
            .contains("thumbnails.hero is bound to 10, the item being replaced")
            && s.reason
                .contains("rollout state bind thumbnails.hero <id> --force")
            && s.reason.contains("10 stays on Roblox, unmanaged")
            && s.reason
                .contains("rollout state bind thumbnails.hero 10, which keeps the binding")
            && s.reason
                .contains("rollout state unbind thumbnails.hero would forget 10 too")
    }));
}

// Finding 3 (second review): the bytes published are the bytes the plan showed.

#[tokio::test]
async fn a_place_file_changed_after_the_plan_is_not_published() {
    let env = Env::new("plan-bytes-place");
    let defs = [definition("place")];
    env.file("place.rbxl", b"approved release");
    let mut state = bound("places.start", "5");
    let project = json!({"places":{"start":{"file":"place.rbxl"}}});
    let planned = env.plan(&defs, project.clone(), &state).await;
    assert_eq!(planned.resources[0].action, Action::Update);
    env.file("place.rbxl", b"different unreviewed release");
    env.route(
        Method::Post,
        "places/5/versions",
        200,
        json!({"versionNumber":2}),
    );
    let mut apply_input = input(&env, &defs, &project);
    apply_input.options.publish = true;
    let report = apply_plan(
        &env.client,
        &apply_input,
        &planned,
        &mut state,
        &mut None,
        &MemoryStore::new(),
    )
    .await
    .unwrap();
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
    assert!(
        report.resources[0]
            .error
            .as_deref()
            .is_some_and(|e| e
                .contains("place.rbxl changed after the plan was made; run rollout plan again")),
        "{:?}",
        report.resources[0].error
    );
    assert!(state.resource("places.start").unwrap().files.is_empty());
    env.assert_writes_are_among(&[]);
}

#[tokio::test]
async fn an_icon_changed_after_the_plan_is_not_uploaded() {
    let env = Env::new("plan-bytes-icon");
    let defs = [definition("pass")];
    env.file("icon.png", b"approved");
    let mut state = bound("passes.vip", "10");
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"iconAssetId":null}),
    );
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    let project = json!({"passes":{"vip":{"icon":"icon.png"}}});
    let planned = env.plan(&defs, project.clone(), &state).await;
    assert_eq!(planned.resources[0].action, Action::Update);
    env.file("icon.png", b"swapped");
    let report = apply_plan(
        &env.client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &MemoryStore::new(),
    )
    .await
    .unwrap();
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
    assert!(
        report.resources[0].error.as_deref().is_some_and(
            |e| e.contains("icon.png changed after the plan was made; run rollout plan again")
        ),
        "{:?}",
        report.resources[0].error
    );
    env.assert_writes_are_among(&[]);
}

// Finding 4 (second review): an upload is confirmed by a change from what the plan read live.

#[tokio::test]
async fn an_icon_still_showing_the_live_identity_the_plan_read_is_not_confirmed() {
    let env = Env::new("confirm-live-icon");
    let defs = [definition("pass")];
    env.file("icon.png", b"original imported local icon");
    let hash = file_sha256(&env.dir.join("icon.png")).unwrap();
    let mut state = bound("passes.vip", "10");
    state.bind_file("passes.vip", "icon", FileBinding::new(&hash, "777", true));
    // Roblox's icon was changed outside rollout, and the read after the upload is stale too.
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"iconAssetId":888}),
    );
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    let project = json!({"passes":{"vip":{"icon":"icon.png"}}});
    let planned = env.plan(&defs, project.clone(), &state).await;
    assert_eq!(planned.resources[0].changes[0].from, Some(json!("888")));
    let report = env.apply(&defs, project.clone(), &mut state).await;
    assert_eq!(report.resources[0].unconfirmed.len(), 1, "{report:?}");
    assert_eq!(
        state.resource("passes.vip").unwrap().files["icon"].remote_id,
        "777"
    );
    assert!(env.plan(&defs, project, &state).await.has_changes());
    env.assert_writes_are_among(&[(Method::Patch, "game-passes/10")]);
}

#[tokio::test]
async fn a_first_upload_that_reads_back_the_identity_the_plan_saw_is_not_confirmed() {
    let env = Env::new("confirm-first-icon");
    let defs = [definition("pass")];
    env.file("icon.png", b"new local bytes");
    let mut state = bound("passes.vip", "10");
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"iconAssetId":777}),
    );
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    let project = json!({"passes":{"vip":{"icon":"icon.png"}}});
    let report = env.apply(&defs, project.clone(), &mut state).await;
    assert_eq!(report.resources[0].unconfirmed.len(), 1, "{report:?}");
    assert!(state.resource("passes.vip").unwrap().files.is_empty());
    assert!(env.plan(&defs, project, &state).await.has_changes());
    env.assert_writes_are_among(&[(Method::Patch, "game-passes/10")]);
}

#[tokio::test]
async fn an_upload_is_not_confirmed_when_the_plan_could_not_read_the_identity() {
    let env = Env::new("confirm-unread-icon");
    let defs = [definition("pass")];
    env.file("icon.png", b"new local bytes");
    let mut state = bound("passes.vip", "10");
    // The plan's read has no icon field at all; the read after the upload does.
    env.once(Method::Get, "game-passes/10/creator", 200, json!({}));
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"iconAssetId":999}),
    );
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    let project = json!({"passes":{"vip":{"icon":"icon.png"}}});
    let report = env.apply(&defs, project, &mut state).await;
    assert_eq!(report.resources[0].unconfirmed.len(), 1, "{report:?}");
    assert!(
        report.resources[0].unconfirmed[0]
            .reason
            .contains("could not read the file's identity before the upload"),
        "{report:?}"
    );
    assert!(state.resource("passes.vip").unwrap().files.is_empty());
    env.assert_writes_are_among(&[(Method::Patch, "game-passes/10")]);
}

// Finding 5 (second review): a file the plan skipped as unreadable is not sent as a companion.

#[tokio::test]
async fn a_file_the_plan_could_not_read_is_not_sent_along_with_another_property() {
    let env = Env::new("file-companion-unread");
    env.file("icon.png", b"local");
    let mut d = definition("pass");
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "name")
        .unwrap()
        .1
        .sent_with
        .push("icon".into());
    let hash = file_sha256(&env.dir.join("icon.png")).unwrap();
    let mut state = bound("passes.vip", "10");
    state.bind_file("passes.vip", "icon", FileBinding::new(&hash, "777", false));
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"name":"Old"}),
    );
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    let project = json!({"passes":{"vip":{"name":"New","icon":"icon.png"}}});
    let planned = env
        .plan(std::slice::from_ref(&d), project.clone(), &state)
        .await;
    assert!(
        planned.resources[0]
            .skipped
            .iter()
            .any(|s| s.name == "icon")
    );
    // The dependent change is skipped, with the reason a scalar companion gets.
    assert!(planned.resources[0].changes.is_empty(), "{planned:?}");
    let name_skip = planned.resources[0]
        .skipped
        .iter()
        .find(|s| s.name == "name")
        .unwrap();
    assert_eq!(
        name_skip.reason,
        "icon must be sent with it, and its live value could not be read"
    );
    let report = env.apply(&[d], project, &mut state).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(report.resources[0].written.is_empty());
    env.assert_writes_are_among(&[]);
}

// Finding 6 (second review): each context value is kept or lost on its own.

#[tokio::test]
async fn one_context_value_that_failed_does_not_discard_the_ones_that_were_read() {
    let env = Env::new("partial-context");
    let mut d = definition("thumbnail");
    d.order = None;
    d.context.push((
        "other".into(),
        rollout_resources::ReadRef {
            source: "language".into(),
            pointer: "/name".into(),
        },
    ));
    env.once(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    // The source language changes before the apply.
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"fr"}),
    );
    env.route(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data":[
            {"languageCode":"en","mediaAssets":[{"mediaAssetId":10,"mediaAssetAltText":"Old"}]},
            {"languageCode":"fr","mediaAssets":[{"mediaAssetId":10,"mediaAssetAltText":"New"}]}
        ]}),
    );
    env.route(Method::Post, "language-codes/en/alt-text", 200, json!({}));
    let defs = [d];
    let project = json!({"thumbnails":{"hero":{"altText":"New"}}});
    let mut state = bound("thumbnails.hero", "10");
    let planned = env.plan(&defs, project.clone(), &state).await;
    assert_eq!(planned.resources[0].changes[0].from, Some(json!("Old")));
    // The value that was read is kept, though the other one was not.
    assert_eq!(planned.contexts.len(), 1);
    assert!(
        planned.contexts[0]
            .1
            .iter()
            .any(|(name, value)| name == "language" && value.as_deref() == Ok("en"))
    );
    let report = apply_plan(
        &env.client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &MemoryStore::new(),
    )
    .await
    .unwrap();
    assert_eq!(report.resources[0].outcome, Outcome::Updated, "{report:?}");
    assert_eq!(env.writes().len(), 1);
    assert!(env.writes()[0].url.contains("language-codes/en/alt-text"));
    env.assert_writes_are_among(&[(Method::Post, "language-codes/en/alt-text")]);
}

// Finding 7 (second review): a removal by setting values sees its own values.

fn pass_removed_by_setting_a_price(d: &mut Definition) {
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "forSale")
        .unwrap()
        .1
        .sent_with
        .push("price".into());
    d.remove = RemoveDef::Set(vec![
        ("forSale".to_owned(), json!(false)),
        ("price".to_owned(), json!(0)),
    ]);
}

#[tokio::test]
async fn a_removal_by_setting_values_sends_the_values_that_go_together_in_one_call() {
    let env = Env::new("remove-companions");
    let mut d = definition("pass");
    pass_removed_by_setting_a_price(&mut d);
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"isForSale":false,"priceInformation":{"defaultPriceInRobux":0}}),
    );
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    let mut state = bound("passes.vip", "10");
    let report = env.apply(&[d], json!({}), &mut state).await;
    assert_eq!(env.writes().len(), 1);
    let sent = body(&env.writes()[0]).as_str().unwrap().to_owned();
    assert!(
        sent.contains("isForSale") && sent.contains("price"),
        "{sent}"
    );
    assert!(report.resources[0].skipped.is_empty(), "{report:?}");
    assert_eq!(report.resources[0].outcome, Outcome::Removed, "{report:?}");
    assert!(state.resource("passes.vip").is_none());
    env.assert_writes_are_among(&[(Method::Patch, "game-passes/10")]);
}

#[tokio::test]
async fn the_removal_of_a_replaced_item_by_setting_values_sends_them_together_too() {
    let env = Env::new("replace-remove-companions");
    let mut d = definition("pass");
    pass_removed_by_setting_a_price(&mut d);
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "name")
        .unwrap()
        .1
        .recreate = true;
    env.route(Method::Post, PASS_CREATE, 200, json!({"gamePassId":11}));
    env.route(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name":"New"}),
    );
    env.once(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"name":"Old"}),
    );
    env.route(
        Method::Get,
        "game-passes/10/creator",
        200,
        json!({"isForSale":false,"priceInformation":{"defaultPriceInRobux":0}}),
    );
    env.route(Method::Patch, "game-passes/10", 200, json!({}));
    let mut state = bound("passes.vip", "10");
    let report = env
        .apply(&[d], json!({"passes":{"vip":{"name":"New"}}}), &mut state)
        .await;
    let old_writes: Vec<_> = env
        .writes()
        .into_iter()
        .filter(|r| r.url.contains("game-passes/10"))
        .collect();
    assert_eq!(old_writes.len(), 1, "{report:?}");
    let sent = body(&old_writes[0]).as_str().unwrap().to_owned();
    assert!(
        sent.contains("isForSale") && sent.contains("price"),
        "{sent}"
    );
    assert_eq!(report.resources[0].outcome, Outcome::Replaced, "{report:?}");
    env.assert_writes_are_among(&[
        (Method::Post, PASS_CREATE),
        (Method::Patch, "game-passes/10"),
    ]);
}

// Finding 8 (second review): an order names only items that exist.

fn named_pass_with_order() -> Definition {
    let original = include_str!("../../../resources/pass.yml");
    let text = original
        .replace("kind: pass", "kind: pass\nid: label")
        .replace("  id: /gamePassId\n\nupdate:", "\nupdate:");
    let mut d = Definition::from_yaml_str(&text).unwrap();
    let mut order = definition("thumbnail").order.unwrap();
    order
        .params
        .iter_mut()
        .find(|(n, _)| n == "languageCode")
        .unwrap()
        .1 = rollout_resources::ParamValue::Literal(json!("en"));
    d.order = Some(order);
    d
}

#[tokio::test]
async fn an_order_does_not_name_an_item_whose_creation_was_skipped() {
    let env = Env::new("order-skipped-create");
    let d = named_pass_with_order();
    env.route(
        Method::Get,
        "game-passes/creator",
        200,
        json!({"gamePasses":[{"gamePassId":10,"name":"Ten"}]}),
    );
    env.route(
        Method::Post,
        "language-codes/en/images/order",
        200,
        json!({}),
    );
    let project = json!({"passes":{"20":{}}});
    let planned = env
        .plan(std::slice::from_ref(&d), project.clone(), &State::new())
        .await;
    assert_eq!(planned.resources[0].action, Action::None);
    assert!(
        planned.resources[0]
            .skipped
            .iter()
            .any(|s| s.reason.contains("Roblox requires name")),
        "{planned:?}"
    );
    let report = env.apply(&[d], project, &mut State::new()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(!report.orders.is_empty());
    assert!(
        report
            .orders
            .iter()
            .all(|o| matches!(&o.outcome, OrderOutcome::Skipped(reason) if reason.contains("20"))),
        "{:?}",
        report.orders
    );
    env.assert_writes_are_among(&[]);
}

// Finding 9 (second review): a change apply always skips is a skip in the plan.

#[tokio::test]
async fn a_change_that_needs_an_unreadable_companion_the_project_does_not_set_is_a_skip() {
    let env = Env::new("unset-unreadable-companion");
    let defs = [definition("experience")];
    env.route(
        Method::Get,
        "develop.roblox.com/v1/universes/100/configuration",
        200,
        json!({"isForSale":false}),
    );
    let project = json!({"experience":{"paidAccess":{"enabled":true}}});
    let planned = env.plan(&defs, project.clone(), &State::new()).await;
    assert!(!planned.has_changes(), "{planned:?}");
    assert_eq!(planned.resources[0].action, Action::None);
    assert!(planned.resources[0].changes.is_empty());
    let skip = planned.resources[0]
        .skipped
        .iter()
        .find(|s| s.name == "paidAccess.enabled")
        .unwrap();
    assert_eq!(
        skip.reason,
        "paidAccess.price must be sent with it, and its live value could not be read"
    );
    let report = env.apply(&defs, project, &mut State::new()).await;
    assert!(env.writes().is_empty());
    assert_eq!(report.resources[0].outcome, Outcome::Unchanged);
    env.assert_writes_are_among(&[]);
}

#[tokio::test]
async fn an_order_names_an_item_the_run_created() {
    let env = Env::new("order-created-item");
    let d = named_pass_with_order();
    env.once(
        Method::Get,
        "game-passes/creator",
        200,
        json!({"gamePasses":[{"gamePassId":10,"name":"Ten"}]}),
    );
    env.route(
        Method::Get,
        "game-passes/creator",
        200,
        json!({"gamePasses":[{"gamePassId":20,"name":"Twenty"},{"gamePassId":10,"name":"Ten"}]}),
    );
    env.route(
        Method::Get,
        "game-passes/20/creator",
        200,
        json!({"name":"Twenty"}),
    );
    env.route(Method::Post, PASS_CREATE, 200, json!({}));
    env.route(
        Method::Post,
        "language-codes/en/images/order",
        200,
        json!({}),
    );
    let project = json!({"passes":{"20":{"name":"Twenty"}}});
    let report = env.apply(&[d], project, &mut State::new()).await;
    assert_eq!(report.resources[0].outcome, Outcome::Created, "{report:?}");
    let order = env
        .writes()
        .into_iter()
        .find(|r| r.url.contains("images/order"))
        .unwrap();
    assert_eq!(body(&order)["mediaAssetIds"], json!([20, 10]));
    env.assert_writes_are_among(&[
        (Method::Post, PASS_CREATE),
        (Method::Post, "language-codes/en/images/order"),
    ]);
}

#[tokio::test]
async fn only_the_context_values_that_failed_are_read_again() {
    use crate::reader::{ContextCache, ReadContext};
    let env = Env::new("context-retry");
    let mut d = definition("thumbnail");
    d.context.push((
        "other".into(),
        rollout_resources::ReadRef {
            source: "language".into(),
            pointer: "/name".into(),
        },
    ));
    // The source language now reads "fr" and has a name; "en" was read first and is kept.
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"fr","name":"French"}),
    );
    let mut cache = ContextCache::seeded(vec![
        ("language".to_owned(), Ok("en".to_owned())),
        ("other".to_owned(), Err("not there".to_owned())),
    ]);
    let context = ReadContext {
        experience_id: "100",
        parent_id: Some("100"),
    };
    let mut warnings = rbx_web::lenient::Warnings::new();
    cache
        .retry_failed(&env.client, &d, None, &context, &mut warnings)
        .await;
    let values = cache.values().unwrap();
    assert_eq!(values[0], ("language".to_owned(), Ok("en".to_owned())));
    assert_eq!(values[1], ("other".to_owned(), Ok("French".to_owned())));
    // Once: a second call reads nothing.
    let before = env.transport.requests().len();
    cache
        .retry_failed(&env.client, &d, None, &context, &mut warnings)
        .await;
    assert_eq!(env.transport.requests().len(), before);
}

// ---------------------------------------------------------------------------------------------
// The fourth round: the findings of the third review.
// ---------------------------------------------------------------------------------------------

use std::sync::Mutex;
use std::time::Duration;

use rbx_web::http::testing::FakeClock;
use rbx_web::http::{Clock, HttpResponse, Transport, TransportError};

/// A request, the seconds on the clock when it was dispatched, and the end of the lease the store
/// held then.
type Dispatched = (Method, String, u64, Option<u64>);

/// A transport over routes that adds `retry-after: 120` to every 429, records the time on the
/// shared clock at which each request was dispatched, and can move that clock at chosen reads.
#[derive(Clone)]
struct TimingTransport {
    inner: RoutedTransport,
    clock: FakeClock,
    /// Every request: its method, its URL, the seconds on the clock when it was dispatched, and
    /// the end of the lease the store held then (in the engine's time: 1000 plus the clock).
    dispatched: Arc<Mutex<Vec<Dispatched>>>,
    /// A read of a dashboard while a lock is held moves the clock on by this many seconds, once.
    dashboard_read_advance: Arc<AtomicU64>,
    store: Arc<MemoryStore>,
}

impl TimingTransport {
    fn new(inner: RoutedTransport, clock: FakeClock, store: Arc<MemoryStore>) -> Self {
        Self {
            inner,
            clock,
            dispatched: Arc::default(),
            dashboard_read_advance: Arc::new(AtomicU64::new(0)),
            store,
        }
    }

    /// The seconds on the clock at which each dispatched request that is not a GET was sent.
    fn writes_at(&self) -> Vec<u64> {
        self.dispatched
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, ..)| *method != Method::Get)
            .map(|(_, _, at, _)| *at)
            .collect()
    }

    /// Every write, and every progress call of an operation, that was dispatched when the lock the
    /// store held had run out: its URL and the seconds past the end of the lease.
    fn sent_after_the_lease(&self) -> Vec<(String, u64)> {
        self.dispatched
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, url, ..)| *method != Method::Get || url.contains("operations/"))
            .filter_map(|(_, url, at, lease_end)| {
                let now = 1000 + at;
                lease_end
                    .filter(|end| now >= *end)
                    .map(|end| (url.clone(), now - end))
            })
            .collect()
    }

    fn requests_to(&self, method: Method, fragment: &str) -> Vec<u64> {
        self.dispatched
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, url, ..)| *m == method && url.contains(fragment))
            .map(|(_, _, at, _)| *at)
            .collect()
    }
}

impl Transport for TimingTransport {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.method == Method::Get
            && request.url.contains("dashboards/")
            && self.store.read_lock().await.unwrap().is_some()
        {
            let by = self.dashboard_read_advance.swap(0, Ordering::SeqCst);
            self.clock.advance(Duration::from_secs(by));
        }
        let lease_end = self
            .store
            .read_lock()
            .await
            .unwrap()
            .map(|lock| lock.expires_at);
        self.dispatched.lock().unwrap().push((
            request.method,
            request.url.clone(),
            self.clock.now().as_secs(),
            lease_end,
        ));
        let mut response = self.inner.send(request).await?;
        if response.status == 429 {
            response
                .headers
                .push(("retry-after".to_owned(), "120".to_owned()));
        }
        Ok(response)
    }
}

/// A client with the default retry policy, so it waits and retries as it does for real, on a fake
/// clock that the store shares: the lease is measured on it.
fn timing_client<T: Transport>(
    transport: T,
    clock: FakeClock,
) -> rbx_web::client::Client<T, FakeClock> {
    let spec = Arc::new(rbx_web::spec::Spec::embedded().unwrap());
    rbx_web::client::Client::new(
        spec,
        rbx_web::http::Sender::new(transport, clock, rbx_web::http::RetryPolicy::default()),
        rbx_web::client::Credentials {
            api_key: Some(rbx_web::client::Secret::new(crate::testing::KEY)),
            cookie: Some(rbx_web::client::Secret::new(crate::testing::COOKIE)),
            ..rollout_web::no_credentials()
        },
    )
}

/// A store over a memory store, on the same fake clock: a state read moves the clock on once, and
/// a renewal takes time and can be followed by another run taking the lock.
struct LeaseStore {
    inner: Arc<MemoryStore>,
    clock: FakeClock,
    read_advance: AtomicU64,
    /// As `read_advance`, in milliseconds.
    read_advance_millis: AtomicU64,
    renew_advance: u64,
    steal_on_renew: bool,
}

impl LeaseStore {
    fn new(inner: Arc<MemoryStore>, clock: FakeClock) -> Self {
        Self {
            inner,
            clock,
            read_advance: AtomicU64::new(0),
            read_advance_millis: AtomicU64::new(0),
            renew_advance: 0,
            steal_on_renew: false,
        }
    }
}

impl StateStore for LeaseStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.clock.advance(Duration::from_secs(
            self.read_advance.swap(0, Ordering::SeqCst),
        ));
        self.clock.advance(Duration::from_millis(
            self.read_advance_millis.swap(0, Ordering::SeqCst),
        ));
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        self.inner.write(state, expected).await
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        let result = self.inner.replace_lock(lock, expected).await?;
        if self.renew_advance > 0 {
            self.clock.advance(Duration::from_secs(self.renew_advance));
            if self.steal_on_renew {
                // The renewal took so long that the new lease ran out before it returned, and
                // another run took the lock.
                rollout_state::acquire_lock(
                    &*self.inner,
                    "other",
                    1000 + self.clock.now().as_secs(),
                    600,
                    None,
                )
                .await?;
            }
        }
        Ok(result)
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

fn lease_ends_at() -> u64 {
    // `options()`: the lock is taken at 1000 for 600 seconds, and the fake clock starts at 0.
    600
}

// Finding A (third review): a write leaves only while the lease holds, down to the request.

#[tokio::test]
async fn a_renewal_that_returns_after_the_new_lease_ran_out_is_not_followed_by_a_write() {
    let env = Env::new("lease-late-renewal");
    let defs = [definition("dashboard")];
    let project = json!({"dashboards":{"metrics":{"name":"New"}}});
    let mut state = bound("dashboards.metrics", "dash1");
    let clock = FakeClock::new();
    let memory = Arc::new(MemoryStore::new());
    let transport = TimingTransport::new(env.transport.clone(), clock.clone(), memory.clone());
    let client = timing_client(transport.clone(), clock.clone());
    env.route(
        Method::Get,
        "dashboards/dash1",
        200,
        json!({"dashboard":{"metadata":{"name":"Old","headEtag":"e1"}}}),
    );
    env.route(Method::Patch, "dashboards/dash1", 200, json!({}));
    let planned = plan(
        &client,
        &PlanInput {
            definitions: &defs,
            sections: project.as_object().unwrap(),
            state: &state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    assert!(planned.has_changes(), "{planned:?}");
    // The fresh read of the dashboard's version takes 310 seconds: less than half the lease is
    // left, so the next write renews, and the renewal takes 700 seconds more.
    transport
        .dashboard_read_advance
        .store(310, Ordering::SeqCst);
    let mut store = LeaseStore::new(memory.clone(), clock.clone());
    store.renew_advance = 700;
    store.steal_on_renew = true;
    let report = apply_plan(
        &client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert!(
        transport.writes_at().is_empty(),
        "a write was sent after the lease ran out: {:?}",
        transport.writes_at()
    );
    assert_eq!(transport.sent_after_the_lease(), Vec::new());
    assert_eq!(report.resources[0].outcome, Outcome::Failed, "{report:?}");
    // Round 9: the renewal returned after the lease it renewed had ended (it took 700 seconds, and
    // that lease ran to 600), so it is reported as a renewal that landed late.
    assert!(
        report.resources[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("the lease ended while the lock was being renewed")),
        "{report:?}"
    );
    // The lock is the other run's, and this run left it alone: the release is conditional on the
    // record this run wrote, and that is no longer there.
    assert_eq!(memory.read_lock().await.unwrap().unwrap().owner, "other");
}

#[tokio::test]
async fn a_create_whose_retries_would_pass_the_lease_is_not_sent_again() {
    let env = Env::new("lease-retries");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    let mut state = State::new();
    let clock = FakeClock::new();
    let memory = Arc::new(MemoryStore::new());
    let transport = TimingTransport::new(env.transport.clone(), clock.clone(), memory.clone());
    let client = timing_client(transport.clone(), clock.clone());
    let planned = plan(
        &client,
        &PlanInput {
            definitions: &defs,
            sections: project.as_object().unwrap(),
            state: &state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    // The check of the state takes 299 seconds, so 301 of the lease are left when the create is
    // sent. Roblox answers 429 and asks for 120 seconds each time: the second wait ends at 539,
    // the third would end at 659, after the lease.
    let mut store = LeaseStore::new(memory.clone(), clock.clone());
    store.read_advance = AtomicU64::new(299);
    env.transport
        .route_json_times(Method::Post, PASS_CREATE, 429, json!({}), 3);
    env.route(Method::Post, PASS_CREATE, 200, json!({"gamePassId":11}));
    let report = apply_plan(
        &client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    let sent = transport.requests_to(Method::Post, PASS_CREATE);
    assert!(
        sent.iter().all(|at| *at < lease_ends_at()),
        "a request was dispatched after the lease ran out: {sent:?}"
    );
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert_eq!(transport.sent_after_the_lease(), Vec::new());
    assert_eq!(report.resources[0].outcome, Outcome::Failed, "{report:?}");
    let error = report.resources[0].error.as_deref().unwrap_or_default();
    assert!(
        error.contains("time allowed ran out before the request could be sent"),
        "{error}"
    );
    // Nothing was made by those requests (429 refuses), and the run stops sending writes. The
    // lease itself still holds, so it is not a lost lock (finding 5 of the fourth review): the
    // cleared pending entry is saved, and the lock is released.
    assert!(
        !state.is_pending("passes.vip"),
        "a create that was never made is not pending"
    );
    assert!(state.resource("passes.vip").is_none());
    assert!(
        error.contains("the time allowed for the call ran out") && !error.contains("lock was lost"),
        "{error}"
    );
    assert!(
        report
            .warnings
            .iter()
            .all(|w| !w.found.contains("the lock was lost")),
        "{:?}",
        report.warnings
    );
    assert!(memory.read_lock().await.unwrap().is_none());
}

#[tokio::test]
async fn a_progress_call_of_a_wait_is_held_to_the_lease_too() {
    let env = Env::new("lease-wait");
    let defs = [definition("asset")];
    env.file("model.rbxm", b"model");
    let project = json!({"assets":{"model":{"name":"Model","description":"d","type":"Model","creator":{"user":"1"},"file":"model.rbxm"}}});
    let mut state = State::new();
    let clock = FakeClock::new();
    let memory = Arc::new(MemoryStore::new());
    let transport = TimingTransport::new(env.transport.clone(), clock.clone(), memory.clone());
    let client = timing_client(transport.clone(), clock.clone());
    let planned = plan(
        &client,
        &PlanInput {
            definitions: &defs,
            sections: project.as_object().unwrap(),
            state: &state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    env.route(
        Method::Post,
        "assets/v1/assets",
        200,
        json!({"operationId":"abc","done":false}),
    );
    // Every progress call is refused with a request to wait 120 seconds. Each one is held to the
    // lease: the time left is at most 600 seconds, and a call that would start after it is not
    // sent.
    env.route(Method::Get, "operations/abc", 429, json!({}));
    let store = LeaseStore::new(memory.clone(), clock.clone());
    let mut options = options();
    options.allow_purchases = true;
    // A short lease: a progress call can be sent with less time left than its retries take.
    options.lock_seconds = 200;
    let report = apply_plan(
        &client,
        &ApplyInput {
            definitions: &defs,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options,
        },
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    // The lock was renewed as the wait went on, so the lease that counts is the renewed one, and
    // no progress call is dispatched after the lease the store held when it was sent.
    let polls = transport.requests_to(Method::Get, "operations/abc");
    assert!(!polls.is_empty());
    assert_eq!(transport.sent_after_the_lease(), Vec::new(), "{polls:?}");
    // The wait ended, with the lease lost or the five minutes up, and the creation did not
    // finish: the item may exist, so the address stays pending.
    assert_eq!(report.resources[0].outcome, Outcome::Failed, "{report:?}");
    assert!(state.is_pending("assets.model"));
}

// Finding B (third review): seeing the old item again says nothing of the replacement.

#[tokio::test]
async fn an_import_that_sees_only_the_old_item_leaves_the_pending_replacement_alone() {
    let env = Env::new("import-pending-replacement");
    let mut d = definition("thumbnail");
    d.order = None;
    let defs = [d];
    env.file("hero.png", b"replacement");
    let project = json!({"thumbnails":{"hero":{"image":"hero.png"}}});
    let mut state = bound("thumbnails.hero", "10");
    state.add_pending("thumbnails.hero", "t");
    // The previous run's POST may have made item 20 and lost its response. This list shows only
    // the old item 10, and says nothing about 20.
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    env.route(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data":[{"languageCode":"en","mediaAssets":[{"mediaAssetId":10,"mediaAssetAltText":"Hero"}]}]}),
    );
    assert!(!env.plan(&defs, project.clone(), &state).await.has_changes());
    let imported = crate::import(
        &env.client,
        &crate::ImportInput {
            definitions: &defs,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state: &state,
            options: crate::ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap();
    assert!(
        imported
            .bindings
            .iter()
            .any(|b| b.address == "thumbnails.hero" && b.id == "10")
    );
    // Import says the entry is still there, and how to settle it.
    let said = imported
        .warnings
        .iter()
        .find(|w| w.context == "thumbnails.hero" && w.found.contains("pending"))
        .unwrap_or_else(|| panic!("no word of the pending create: {:?}", imported.warnings));
    assert!(said.found.contains("still pending"), "{said:?}");
    assert!(said.found.contains("rollout state bind thumbnails.hero"));
    assert!(said.found.contains("rollout state unbind thumbnails.hero"));
    crate::apply_to_state(&mut state, &imported);
    assert!(state.is_pending("thumbnails.hero"));
    assert_eq!(state.resource("thumbnails.hero").unwrap().id, "10");
    // So the next plan does not offer another replacement.
    let next = env.plan(&defs, project, &state).await;
    assert!(!next.has_changes(), "{next:?}");
    assert_ne!(next.resources[0].action, Action::Replace);
}

// Finding D (third review): a label that is empty cannot reach a request.

#[tokio::test]
async fn a_plan_with_an_empty_label_fails_before_any_request() {
    let env = Env::new("empty-label");
    let defs = [definition("pass")];
    for label in ["", "  "] {
        let project = json!({"passes":{label:{"name":"VIP"}}});
        let error = plan(
            &env.client,
            &PlanInput {
                definitions: &defs,
                sections: project.as_object().unwrap(),
                state: &State::new(),
                universe: "100",
                project_dir: &env.dir,
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await
        .unwrap_err();
        match error {
            EngineError::Invalid { location, message } => {
                assert_eq!(location, format!("passes.{label:?}"));
                assert_eq!(message, "a label cannot be empty");
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(env.transport.requests().is_empty());
}

#[tokio::test]
async fn a_project_with_an_empty_label_is_refused_where_it_is_read() {
    let text = "environments:\n  test:\n    universe: '100'\npasses:\n  '':\n    name: VIP\n";
    let error = crate::Project::from_yaml_str(text).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("passes.\"\": a label cannot be empty"),
        "{error}"
    );
}

// The known gap: a change the plan offers and apply always skips is a skip in the plan.

#[tokio::test]
async fn a_property_written_with_one_the_project_does_not_set_is_a_skip_in_the_plan() {
    let env = Env::new("together-skip");
    let defs = [definition("experience")];
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"twitchSocialLink":{"title":"Old"}}),
    );
    let project = json!({"experience":{"socialLinks":{"twitch":{"title":"New"}}}});
    let planned = env.plan(&defs, project.clone(), &State::new()).await;
    // The live address cannot be read, and the project sets none: the title cannot be written
    // alone, and the plan says so instead of offering it.
    assert!(!planned.has_changes(), "{planned:?}");
    assert_eq!(planned.resources[0].action, Action::None);
    assert!(planned.resources[0].changes.is_empty());
    let skip = planned.resources[0]
        .skipped
        .iter()
        .find(|s| s.name == "socialLinks.twitch.title")
        .unwrap_or_else(|| panic!("{:?}", planned.resources[0]));
    assert!(
        skip.reason.contains("socialLinks.twitch.uri"),
        "the reason names the missing companion: {}",
        skip.reason
    );
    // Apply agrees: nothing is sent, and it has no change to skip.
    let report = env.apply(&defs, project, &mut State::new()).await;
    assert!(env.writes().is_empty());
    assert_eq!(report.resources[0].outcome, Outcome::Unchanged);
    assert!(
        report.resources[0]
            .skipped
            .iter()
            .any(|s| s.name == "socialLinks.twitch.title")
    );
    env.assert_writes_are_among(&[]);
}

#[tokio::test]
async fn a_skip_for_a_missing_companion_is_carried_to_every_change_that_depends_on_it() {
    let env = Env::new("together-chain");
    // p and q are written into the discord link, q and r into the twitch link: p, q and r go
    // together. s is written on its own.
    let d = Definition::from_yaml_str(
        r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  cloud:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
properties:
  p:
    type: string
    read: cloud:/discordSocialLink/title
    write: cloud:/discordSocialLink/title
  q:
    type: string
    read: cloud:/discordSocialLink/uri
    write: [cloud:/discordSocialLink/uri, cloud:/twitchSocialLink/title]
  r:
    type: string
    read: cloud:/twitchSocialLink/uri
    write: cloud:/twitchSocialLink/uri
  s:
    type: string
    read: cloud:/visibility
    write: cloud:/visibility
"#,
    )
    .unwrap();
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"discordSocialLink":{"title":"old","uri":"old"},"twitchSocialLink":{"title":"old","uri":"old"},"visibility":"PRIVATE"}),
    );
    let defs = [d];
    // p changes and q is set; r is not set, and r is written with q.
    let project = json!({"experience":{"p":"new","q":"old","s":"PUBLIC"}});
    let planned = env.plan(&defs, project.clone(), &State::new()).await;
    let resource = &planned.resources[0];
    let skipped: Vec<&str> = resource.skipped.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(skipped, ["p"], "{resource:?}");
    assert!(resource.skipped[0].reason.contains("`r`"), "{resource:?}");
    let changed: Vec<&str> = resource.changes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(changed, ["s"]);
    env.route(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    let report = env.apply(&defs, project, &mut State::new()).await;
    assert_eq!(env.writes().len(), 1);
    assert_eq!(body(&env.writes()[0]), json!({"visibility":"PUBLIC"}));
    assert_eq!(report.resources[0].outcome, Outcome::Updated, "{report:?}");
}

// ---------------------------------------------------------------------------------------------
// The fifth round: the findings of the fourth review.
// ---------------------------------------------------------------------------------------------

/// A write: when it was dispatched, and the expiry of the lock the store held then.
type DispatchedWrite = (Duration, Option<u64>);

/// A transport over routes that records the time on the shared clock at which each write was
/// dispatched, and the end of the lease the store held then, and makes every 429 take `takes` on
/// that clock and ask for `retry_after` seconds.
#[derive(Clone)]
struct Refusing {
    inner: RoutedTransport,
    clock: FakeClock,
    takes: Duration,
    retry_after: &'static str,
    /// The store the run keeps its lock in.
    locks: Arc<MemoryStore>,
    /// Each write: when it was dispatched, and the expiry of the lock the store held then.
    writes: Arc<Mutex<Vec<DispatchedWrite>>>,
}

impl Refusing {
    fn new(
        inner: RoutedTransport,
        clock: FakeClock,
        takes: Duration,
        retry_after: &'static str,
        locks: Arc<MemoryStore>,
    ) -> Self {
        Self {
            inner,
            clock,
            takes,
            retry_after,
            locks,
            writes: Arc::default(),
        }
    }

    fn writes_at(&self) -> Vec<Duration> {
        self.writes.lock().unwrap().iter().map(|w| w.0).collect()
    }

    /// The writes dispatched when the lease the store held had ended, taking the wall clock to
    /// have read 1000 exactly when the clock read 0 (the case most favourable to a late write).
    fn writes_after_the_lease(&self) -> Vec<Duration> {
        self.writes
            .lock()
            .unwrap()
            .iter()
            .filter(|(at, end)| {
                end.is_some_and(|end| Duration::from_secs(end) <= *at + Duration::from_secs(1000))
            })
            .map(|(at, _)| *at)
            .collect()
    }
}

impl Transport for Refusing {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.method != Method::Get {
            let end = self
                .locks
                .read_lock()
                .await
                .unwrap()
                .map(|lock| lock.expires_at);
            self.writes.lock().unwrap().push((self.clock.now(), end));
        }
        let mut response = self.inner.send(request).await?;
        if response.status == 429 {
            self.clock.advance(self.takes);
            response
                .headers
                .push(("retry-after".to_owned(), self.retry_after.to_owned()));
        }
        Ok(response)
    }
}

// Finding 2 (fourth review): the lease's end on the client's clock is never later than its real end.

#[tokio::test]
async fn no_request_is_dispatched_after_the_end_of_a_lease_counted_in_fractions_of_a_second() {
    let env = Env::new("lease-fractions");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    let clock = FakeClock::new();
    let memory = Arc::new(MemoryStore::new());
    let transport = Refusing::new(
        env.transport.clone(),
        clock.clone(),
        Duration::from_millis(133),
        "100",
        memory.clone(),
    );
    let client = timing_client(transport.clone(), clock.clone());
    // The check of the state ends at 299.900 seconds into a lease of 600 (whole seconds said 299,
    // so 301 left, and no renewal). Roblox refuses every create, each answer taking 133 ms and
    // asking for 100 seconds, so the fourth request would be dispatched at 600.299: after the
    // lease's end at 600.000 if the lease was not renewed.
    let store = LeaseStore::new(memory.clone(), clock.clone());
    store.read_advance_millis.store(299_900, Ordering::SeqCst);
    env.route(Method::Post, PASS_CREATE, 429, json!({}));
    let mut state = State::new();
    apply(
        &client,
        &input(&env, &defs, &project),
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    let sent = transport.writes_at();
    assert!(
        transport.writes_after_the_lease().is_empty(),
        "a request was dispatched after the lease ended: {:?} (all: {sent:?})",
        transport.writes_after_the_lease()
    );
    // The first request is the one at 299.900; precision was kept.
    assert_eq!(sent[0], Duration::from_millis(299_900));
}

#[test]
fn the_lease_on_the_clients_clock_is_never_later_than_its_real_end() {
    use crate::apply::lease_end;
    // The run began 0.5 seconds into the client's clock, at wall time 1000.xxx cut to 1000, and
    // holds a lock that expires at Unix second 1600. The real wall time at the start was anywhere
    // in [1000, 1001), so the real end is at most 600 seconds on, and at least 599.
    let end = lease_end(Duration::from_millis(500), 1000, 1600);
    assert_eq!(end, Duration::from_millis(599_500));
    for start_millis in [0u64, 1, 500, 999] {
        let real_end = Duration::from_millis(500) + Duration::from_millis(600_000 - start_millis);
        assert!(end <= real_end, "{end:?} is after {real_end:?}");
    }
    // A lease already over, or shorter than the rounding, is never in the future.
    assert_eq!(
        lease_end(Duration::from_secs(5), 1000, 1000),
        Duration::from_secs(4)
    );
    assert_eq!(lease_end(Duration::ZERO, 1000, 900), Duration::ZERO);
}

// Finding 5 (fourth review): a call that ran out of time is not a lost lock.

#[tokio::test]
async fn a_create_refused_until_the_time_ran_out_is_cleared_and_the_clearing_is_saved() {
    let env = Env::new("out-of-time-saved");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"},"plus":{"name":"Plus"}}});
    let clock = FakeClock::new();
    let memory = Arc::new(MemoryStore::new());
    let transport = Refusing::new(
        env.transport.clone(),
        clock.clone(),
        Duration::ZERO,
        "120",
        memory.clone(),
    );
    let client = timing_client(transport.clone(), clock.clone());
    // Requests at 299, 419 and 539 are refused; the next would be at 659, after the lease.
    let store = LeaseStore::new(memory.clone(), clock.clone());
    store.read_advance.store(299, Ordering::SeqCst);
    env.route(Method::Post, PASS_CREATE, 429, json!({}));
    let mut state = State::new();
    let report = apply(
        &client,
        &input(&env, &defs, &project),
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(clock.now(), Duration::from_secs(539));
    assert_eq!(
        transport.writes_at().len(),
        3,
        "{:?}",
        transport.writes_at()
    );
    assert!(transport.writes_after_the_lease().is_empty());
    // What was stored, not what is in memory: nothing is pending, and nothing was bound.
    let stored = memory.read().await.unwrap().unwrap().value;
    assert!(stored.pending.is_empty(), "{:?}", stored.pending);
    assert!(stored.resources.is_empty());
    assert!(state.pending.is_empty());
    // The run says what happened: the time ran out, not that the lock was lost.
    let first = &report.resources[0];
    assert_eq!(first.outcome, Outcome::Failed);
    let error = first.error.as_deref().unwrap_or_default();
    assert!(
        error.contains("the time allowed for the call ran out"),
        "{error}"
    );
    assert!(!error.contains("lock was lost"), "{error}");
    // The next resource is not attempted: the run stops, as it does for a lost lock.
    assert_eq!(report.resources[1].outcome, Outcome::Failed);
    assert!(
        report.resources[1]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("the time allowed for the call ran out")),
        "{:?}",
        report.resources[1]
    );
    assert_eq!(transport.writes_at().len(), 3);
    assert!(
        report
            .warnings
            .iter()
            .all(|w| !w.found.contains("could not save") && !w.found.contains("the lock was lost")),
        "{:?}",
        report.warnings
    );
    // The lock was held to the end, so it is released.
    assert!(memory.read_lock().await.unwrap().is_none());
}

#[tokio::test]
async fn a_create_that_ran_out_of_time_after_the_lease_ended_saves_nothing() {
    let env = Env::new("out-of-time-lost");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    let clock = FakeClock::new();
    let memory = Arc::new(MemoryStore::new());
    // The one refusal takes 301 seconds to come back, so the lease has run out when the sender
    // decides there is no time for another attempt.
    let transport = Refusing::new(
        env.transport.clone(),
        clock.clone(),
        Duration::from_secs(301),
        "1",
        memory.clone(),
    );
    let client = timing_client(transport.clone(), clock.clone());
    let store = LeaseStore::new(memory.clone(), clock.clone());
    store.read_advance.store(299, Ordering::SeqCst);
    env.route(Method::Post, PASS_CREATE, 429, json!({}));
    let mut state = State::new();
    let report = apply(
        &client,
        &input(&env, &defs, &project),
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(transport.writes_at().len(), 1);
    let error = report.resources[0].error.as_deref().unwrap_or_default();
    assert!(error.contains("lock was lost"), "{error}");
    // Nothing was saved after the lease ended: the pending entry from before is what is stored.
    let stored = memory.read().await.unwrap().unwrap().value;
    assert!(stored.is_pending("passes.vip"));
    // The lock is left as it is, for whoever has it now.
    assert_eq!(memory.read_lock().await.unwrap().unwrap().owner, "review");
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.found.contains("the lock was lost"))
    );
}

// What the first live writes showed (2026-12-01).

fn twitch(title: Value, uri: Value) -> Value {
    json!({"experience":{"socialLinks":{"twitch":{"title":title,"uri":uri}}}})
}

#[tokio::test]
async fn unsetting_both_parts_of_a_social_link_sends_the_link_as_null() {
    let env = Env::new("unset-link");
    env.once(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"twitchSocialLink":{"title":"T","uri":"https://twitch.tv/roblox"}}),
    );
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"twitchSocialLink":null}),
    );
    env.route(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    let report = env
        .apply(
            &[definition("experience")],
            twitch(Value::Null, Value::Null),
            &mut State::new(),
        )
        .await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{report:?}");
    assert_eq!(body(&writes[0]), json!({"twitchSocialLink": null}));
    assert!(
        writes[0].url.contains("updateMask=twitchSocialLink"),
        "{}",
        writes[0].url
    );
    let result = &report.resources[0];
    assert!(result.unconfirmed.is_empty(), "{:?}", result.unconfirmed);
    assert_eq!(result.written.len(), 2, "{:?}", result.written);
    env.assert_writes_are_among(&[(Method::Patch, "cloud/v2/universes/100")]);
}

#[tokio::test]
async fn unsetting_one_part_of_a_social_link_still_sends_an_object() {
    let env = Env::new("unset-half-link");
    env.once(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"twitchSocialLink":{"title":"T","uri":"https://twitch.tv/old"}}),
    );
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"twitchSocialLink":{"title":null,"uri":"https://twitch.tv/new"}}),
    );
    env.route(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    let report = env
        .apply(
            &[definition("experience")],
            twitch(Value::Null, json!("https://twitch.tv/new")),
            &mut State::new(),
        )
        .await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{report:?}");
    assert_eq!(
        body(&writes[0]),
        json!({"twitchSocialLink": {"title": null, "uri": "https://twitch.tv/new"}})
    );
    assert!(writes[0].url.contains("updateMask=twitchSocialLink"));
    env.assert_writes_are_among(&[(Method::Patch, "cloud/v2/universes/100")]);
}

#[tokio::test]
async fn a_value_roblox_stored_in_another_form_is_said_so() {
    let env = Env::new("stored-differently");
    env.once(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"twitchSocialLink":{"title":"T","uri":"https://twitch.tv/old"}}),
    );
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"twitchSocialLink":{"title":"T","uri":"https://twitch.tv/roblox"}}),
    );
    env.route(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    let report = env
        .apply(
            &[definition("experience")],
            twitch(json!("T"), json!("https://www.twitch.tv/roblox")),
            &mut State::new(),
        )
        .await;
    let result = &report.resources[0];
    assert_eq!(result.unconfirmed.len(), 1, "{:?}", result.unconfirmed);
    assert_eq!(result.unconfirmed[0].name, "socialLinks.twitch.uri");
    assert_eq!(
        result.unconfirmed[0].reason,
        "Roblox stored \"https://twitch.tv/roblox\", not what was written; put that in rollout.yml to settle it"
    );
    env.assert_writes_are_among(&[(Method::Patch, "cloud/v2/universes/100")]);
}

#[tokio::test]
async fn a_value_that_did_not_change_keeps_the_old_wording() {
    let env = Env::new("not-stored");
    // Roblox answers the same before and after the write.
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"twitchSocialLink":{"title":"T","uri":"https://twitch.tv/old"}}),
    );
    env.route(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    let report = env
        .apply(
            &[definition("experience")],
            twitch(json!("T"), json!("https://twitch.tv/roblox")),
            &mut State::new(),
        )
        .await;
    let result = &report.resources[0];
    assert_eq!(result.unconfirmed.len(), 1, "{:?}", result.unconfirmed);
    assert_eq!(
        result.unconfirmed[0].reason,
        "written, but the live value did not change"
    );
    env.assert_writes_are_among(&[(Method::Patch, "cloud/v2/universes/100")]);
}

fn event_project(start: &str, end: &str) -> Value {
    json!({"events":{"launch":{"title":"Launch","startTime":start,"endTime":end}}})
}

#[tokio::test]
async fn an_event_whose_times_read_back_in_another_form_plans_no_change() {
    let env = Env::new("event-times");
    env.route(
        Method::Get,
        "virtual-events/v3/game-events/evt1",
        200,
        json!({
            "title": "Launch",
            "startTime": "2026-12-20T18:00:00+00:00",
            "endTime": "2026-12-20T13:30:00.000-05:00"
        }),
    );
    let defs = [definition("event")];
    let state = bound("events.launch", "evt1");
    let project = event_project("2026-12-20T18:00:00Z", "2026-12-20T18:30:00Z");
    let planned = env.plan(&defs, project, &state).await;
    let resource = &planned.resources[0];
    assert_eq!(resource.action, Action::None, "{resource:?}");
    assert!(resource.changes.is_empty(), "{:?}", resource.changes);
    // A different instant is still a change.
    let project = event_project("2026-12-20T19:00:00Z", "2026-12-20T18:30:00Z");
    let planned = env.plan(&defs, project, &state).await;
    let names: Vec<&str> = planned.resources[0]
        .changes
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(names, ["startTime"]);
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn an_event_time_that_is_not_a_time_is_refused_before_any_request() {
    let env = Env::new("event-bad-time");
    let defs = [definition("event")];
    let project = event_project("next friday", "2026-12-20T18:30:00Z");
    let sections = project.as_object().unwrap().clone();
    let refused = plan(
        &env.client,
        &PlanInput {
            definitions: &defs,
            sections: &sections,
            state: &State::new(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await;
    match refused {
        Err(EngineError::Invalid { location, message }) => {
            assert_eq!(location, "events.launch.startTime");
            assert!(message.contains("RFC 3339"), "{message}");
        }
        other => panic!("expected the project to be refused, found {other:?}"),
    }
    assert!(env.transport.requests().is_empty());
}

// ---------------------------------------------------------------------------------------------
// The sixth round.
// ---------------------------------------------------------------------------------------------

/// A run over a pass to create, on a clock whose wall time starts at the run's `now`, with the
/// plan made and nothing yet sent. `adjust` sets what the store does on its first state read.
async fn run_on_wall(name: &str, adjust: impl Fn(&ClockStore)) -> (Env, ApplyReport, ClockStore) {
    let env = Env::new(name);
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.route(Method::Post, PASS_CREATE, 200, json!({"gamePassId":11}));
    env.route(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name":"VIP"}),
    );
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let clock = FakeClock::new();
    clock.set_wall(1000);
    let client = timing_client(env.transport.clone(), clock.clone());
    let store = ClockStore::on(clock.clone());
    adjust(&store);
    let report = apply_plan(
        &client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    (env, report, store)
}

#[tokio::test]
async fn a_run_suspended_past_its_lease_writes_nothing() {
    // The wall clock reaches 2000 while the monotonic clock stands still: the lease (to 1600) is
    // long over, as the machine was asleep.
    let (env, report, store) = run_on_wall("lease-wall-suspended", |store| {
        store.wall_on_read.store(2000, Ordering::SeqCst);
    })
    .await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
    assert!(
        report.resources[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("lock was lost")),
        "{report:?}"
    );
    assert!(!report.succeeded());
    // The lock was not this run's to release any more, so it is left as it is.
    assert_eq!(store.read_lock().await.unwrap().unwrap().owner, "review");
    env.assert_writes_are_among(&[]);
}

#[tokio::test]
async fn a_lease_the_monotonic_clock_ended_ends_with_the_wall_clock_standing_still() {
    let (env, report, _store) = run_on_wall("lease-wall-still", |store| {
        store.steal_on_read.store(1000, Ordering::SeqCst);
    })
    .await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
}

#[tokio::test]
async fn a_wall_clock_set_back_does_not_extend_the_lease() {
    // The monotonic clock says the lease is over; the wall clock was set back to 500 meanwhile.
    let (env, report, _store) = run_on_wall("lease-wall-back", |store| {
        store.steal_on_read.store(1000, Ordering::SeqCst);
        store.wall_on_read.store(500, Ordering::SeqCst);
    })
    .await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(report.resources[0].outcome, Outcome::Failed);
}

#[tokio::test]
async fn a_renewal_after_a_wall_clock_jump_inside_the_lease_still_works() {
    // The wall clock jumps to 1400, inside the lease (to 1600): less than half of it is left by
    // that clock, so the lock is renewed from the wall time, and the run goes on.
    let (env, report, store) = run_on_wall("lease-wall-renew", |store| {
        store.wall_on_read.store(1400, Ordering::SeqCst);
    })
    .await;
    assert_eq!(report.resources[0].outcome, Outcome::Created, "{report:?}");
    assert_eq!(env.writes().len(), 1);
    assert_eq!(store.renewed_to.load(Ordering::SeqCst), 2000);
}

// Finding 4 (fifth review): a run that writes anything moves the state's version first.

/// A memory store that notes, at each state save, how many requests that are not GETs had been
/// sent by then.
struct SaveLog {
    inner: MemoryStore,
    transport: RoutedTransport,
    at: std::sync::Mutex<Vec<usize>>,
}

impl SaveLog {
    fn new(env: &Env) -> Self {
        Self {
            inner: MemoryStore::new(),
            transport: env.transport.clone(),
            at: std::sync::Mutex::new(Vec::new()),
        }
    }
}

impl StateStore for SaveLog {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let sent = self
            .transport
            .requests()
            .iter()
            .filter(|r| r.method != Method::Get)
            .count();
        self.at.lock().unwrap().push(sent);
        self.inner.write(state, expected).await
    }

    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }

    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.inner.create_lock(lock).await
    }

    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.inner.replace_lock(lock, expected).await
    }

    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }

    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.inner.delete_lock().await
    }

    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }

    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

fn settings_live(env: &Env) {
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"privateServerPriceRobux":10,"voiceChatEnabled":false}),
    );
    env.route(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
}

#[tokio::test]
async fn a_settings_only_apply_leaves_another_jobs_older_plan_stale() {
    let env = Env::new("stale-settings-plan");
    let defs = [definition("experience")];
    settings_live(&env);
    let a = json!({"experience":{"privateServers":{"price":20},"voiceChat":false}});
    let b = json!({"experience":{"privateServers":{"price":10},"voiceChat":true}});
    let (mut state_a, mut state_b) = (State::new(), State::new());
    let plan_a = env.plan(&defs, a.clone(), &state_a).await;
    let plan_b = env.plan(&defs, b.clone(), &state_b).await;
    let store = MemoryStore::new();
    let done = apply_plan(
        &env.client,
        &input(&env, &defs, &a),
        &plan_a,
        &mut state_a,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert!(done.succeeded(), "{done:?}");
    assert_eq!(env.writes().len(), 1);
    let error = apply_plan(
        &env.client,
        &input(&env, &defs, &b),
        &plan_b,
        &mut state_b,
        &mut None,
        &store,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, EngineError::State { message } if message == STALE_PLAN_MESSAGE),
        "{error}"
    );
    // B sent nothing: only A's write went out.
    assert_eq!(env.writes().len(), 1);
}

#[tokio::test]
async fn a_settings_only_apply_saves_once_before_its_first_write() {
    let env = Env::new("settings-save-first");
    let defs = [definition("experience")];
    settings_live(&env);
    let project = json!({"experience":{"privateServers":{"price":20},"voiceChat":false}});
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let store = SaveLog::new(&env);
    let report = apply_plan(
        &env.client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(report.state_saves, 1, "{report:?}");
    assert_eq!(*store.at.lock().unwrap(), vec![0]);
    assert_eq!(env.writes().len(), 1);
    assert_eq!(store.read().await.unwrap().unwrap().value.serial, 1);
}

#[tokio::test]
async fn an_apply_with_nothing_to_write_saves_nothing() {
    let env = Env::new("nothing-saves-nothing");
    let defs = [definition("experience")];
    settings_live(&env);
    let project = json!({"experience":{"privateServers":{"price":10},"voiceChat":false}});
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let store = SaveLog::new(&env);
    let report = apply_plan(
        &env.client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(report.state_saves, 0);
    assert!(store.at.lock().unwrap().is_empty());
    assert!(env.writes().is_empty());
    assert!(store.read().await.unwrap().is_none());
}

// ---------------------------------------------------------------------------------------------
// A target marked `whole` sends everything the item has (the eighth fix).
// ---------------------------------------------------------------------------------------------

const SCORING_ONE: &str = "matchmaking/scoring-configuration/SC1";
const SCORING_LIST: &str = "matchmaking/scoring-configurations/100";
const PLAYER_LIST: &str = "matchmaking/player-attributes/100";
const PLAYER_ONE: &str = "matchmaking/player-attribute/PA1";

fn scoring_live(weights: Value) -> Value {
    json!({"scoringConfiguration": {
        "id": "SC1",
        "name": "rolloutTest",
        "signalWeights": weights,
        "customSignals": {}
    }})
}

fn scoring_env(name: &str, weights: Value) -> Env {
    let env = Env::new(name);
    env.route(
        Method::Get,
        SCORING_LIST,
        200,
        json!({"scoringConfigurations": [{"id": "SC1"}]}),
    );
    env.route(Method::Get, SCORING_ONE, 200, scoring_live(weights));
    env.route(Method::Patch, SCORING_ONE, 200, json!({}));
    env
}

#[tokio::test]
async fn a_whole_target_sends_the_live_weights_and_the_empty_custom_signals() {
    let env = scoring_env(
        "whole-scoring",
        json!({"Occupancy": {"weight": 2}, "Latency": {"weight": 3}}),
    );
    let defs = [definition("scoringConfiguration")];
    let state = bound("scoringConfigurations.rolloutTest", "SC1");
    let project = json!({"scoringConfigurations": {"rolloutTest": {
        "name": "rolloutTest",
        "weights": {"occupancy": 2, "latency": 5}
    }}});
    let planned = env.plan(&defs, project.clone(), &state).await;
    let found = &planned.resources[0];
    assert_eq!(found.action, Action::Update, "{found:?}");
    assert!(found.skipped.is_empty(), "{:?}", found.skipped);
    assert_eq!(found.changes.len(), 1);
    assert_eq!(found.changes[0].name, "weights.latency");
    // The write carries the unchanged ones and the empty map the update refuses to go without.
    let along = sent_along(&defs[0], found);
    assert_eq!(along.len(), 1);
    assert!(along[0].1.contains(&"customSignalWeights".to_owned()));
    assert!(along[0].1.contains(&"weights.occupancy".to_owned()));
    let report = env.apply(&defs, project, &mut state.clone()).await;
    assert!(report.resources[0].skipped.is_empty(), "{report:?}");
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{report:?}");
    assert_eq!(
        body(&writes[0]),
        json!({
            "scoringConfigurationId": "SC1",
            "name": "rolloutTest",
            "matchmakingSignalWeights": {"Occupancy": 2, "Latency": 5},
            "customSignalWeights": {}
        })
    );
}

#[tokio::test]
async fn a_whole_target_sends_a_live_weight_the_project_does_not_set() {
    let env = scoring_env(
        "whole-scoring-live-age",
        json!({"Occupancy": {"weight": 2}, "Latency": {"weight": 3}, "Age": {"weight": 4}}),
    );
    let defs = [definition("scoringConfiguration")];
    let state = bound("scoringConfigurations.rolloutTest", "SC1");
    let project = json!({"scoringConfigurations": {"rolloutTest": {
        "name": "rolloutTest",
        "weights": {"occupancy": 2, "latency": 5}
    }}});
    let planned = env.plan(&defs, project.clone(), &state).await;
    let along = sent_along(&defs[0], &planned.resources[0]);
    assert!(
        along
            .iter()
            .any(|(_, names)| names.contains(&"weights.age".to_owned())),
        "{along:?}"
    );
    let _ = env.apply(&defs, project, &mut state.clone()).await;
    let writes = env.writes();
    assert_eq!(
        body(&writes[0])["matchmakingSignalWeights"],
        json!({"Occupancy": 2, "Latency": 5, "Age": 4})
    );
}

#[tokio::test]
async fn a_whole_target_whose_companion_could_not_be_read_is_skipped_and_sends_nothing() {
    let env = scoring_env(
        "whole-scoring-unread",
        json!({"Occupancy": {"weight": 2}, "Latency": {"weight": 3}, "Age": {"weight": "heavy"}}),
    );
    let defs = [definition("scoringConfiguration")];
    let state = bound("scoringConfigurations.rolloutTest", "SC1");
    let project = json!({"scoringConfigurations": {"rolloutTest": {
        "name": "rolloutTest",
        "weights": {"occupancy": 2, "latency": 5}
    }}});
    let planned = env.plan(&defs, project.clone(), &state).await;
    let found = &planned.resources[0];
    assert!(found.changes.is_empty(), "{found:?}");
    assert!(
        found.skipped.iter().any(|s| s
            .reason
            .contains("written with it, and its live value could not be read")),
        "{:?}",
        found.skipped
    );
    let _ = env.apply(&defs, project, &mut state.clone()).await;
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_whole_player_attribute_update_sends_the_whole_value_and_location_and_no_other_alternative()
 {
    let env = Env::new("whole-player-attribute");
    env.route(
        Method::Get,
        PLAYER_LIST,
        200,
        json!({"playerAttributeSchema": [{
            "id": "PA1",
            "name": "rolloutTest",
            "dataType": "Number",
            "defaultValue": {"boolValue": null, "numericValue": 1, "stringValue": null, "type": "Number"},
            "attributeValueLocation": {
                "locationCase": "DataStoreLocation",
                "dataStoreLocation": {
                    "dataStoreName": "d", "scope": "s", "keyTemplate": "k", "valuePath": "v"
                }
            }
        }]}),
    );
    env.route(Method::Patch, PLAYER_ONE, 200, json!({}));
    let defs = [definition("playerAttribute")];
    let state = bound("playerAttributes.rolloutTest", "PA1");
    let project =
        json!({"playerAttributes": {"rolloutTest": {"defaultValue": {"numericValue": 5}}}});
    let planned = env.plan(&defs, project.clone(), &state).await;
    let found = &planned.resources[0];
    assert!(found.skipped.is_empty(), "{:?}", found.skipped);
    assert_eq!(found.changes[0].name, "defaultValue.numericValue");
    let _ = env.apply(&defs, project, &mut state.clone()).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        body(&writes[0]),
        json!({
            "attributeId": "PA1",
            "defaultValue": {"numericValue": 5, "type": "Number"},
            "attributeValueLocation": {
                "locationCase": "DataStoreLocation",
                "dataStoreLocation": {
                    "dataStoreName": "d", "scope": "s", "keyTemplate": "k", "valuePath": "v"
                }
            }
        })
    );
}

// ---------------------------------------------------------------------------------------------
// Round 7, fix 1: a `whole` update does not erase what it could not read.
// ---------------------------------------------------------------------------------------------

fn scoring_project() -> Value {
    json!({"scoringConfigurations": {"rolloutTest": {
        "name": "rolloutTest",
        "weights": {"occupancy": 2, "latency": 5}
    }}})
}

#[tokio::test]
async fn a_renamed_inner_field_of_a_carried_weight_skips_the_change_with_a_warning() {
    // The reviewer's first scenario: `Age` carries `value`, not `weight`.
    let env = scoring_env(
        "whole-renamed-inner",
        json!({"Occupancy": {"weight": 2}, "Latency": {"weight": 3}, "Age": {"value": 4}}),
    );
    let defs = [definition("scoringConfiguration")];
    let state = bound("scoringConfigurations.rolloutTest", "SC1");
    let planned = env.plan(&defs, scoring_project(), &state).await;
    let found = &planned.resources[0];
    assert!(found.changes.is_empty(), "{found:?}");
    assert!(
        found.skipped.iter().any(|s| s
            .reason
            .contains("written with it, and its live value could not be read")),
        "{:?}",
        found.skipped
    );
    assert!(
        planned
            .warnings
            .iter()
            .any(|w| w.pointer.contains("signalWeights/Age/weight")),
        "{:?}",
        planned.warnings
    );
    let _ = env
        .apply(&defs, scoring_project(), &mut state.clone())
        .await;
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn renamed_custom_signals_skip_the_change_and_send_nothing() {
    // The reviewer's second scenario: `customSignals` is now `customSignalsV2`.
    let env = Env::new("whole-renamed-custom");
    env.route(
        Method::Get,
        SCORING_LIST,
        200,
        json!({"scoringConfigurations": [{"id": "SC1"}]}),
    );
    env.route(
        Method::Get,
        SCORING_ONE,
        200,
        json!({"scoringConfiguration": {
            "id": "SC1", "name": "rolloutTest",
            "signalWeights": {"Occupancy": {"weight": 2}, "Latency": {"weight": 3}},
            "customSignalsV2": {}
        }}),
    );
    env.route(Method::Patch, SCORING_ONE, 200, json!({}));
    let defs = [definition("scoringConfiguration")];
    let state = bound("scoringConfigurations.rolloutTest", "SC1");
    let planned = env.plan(&defs, scoring_project(), &state).await;
    let found = &planned.resources[0];
    assert!(found.changes.is_empty(), "{found:?}");
    assert!(
        found
            .skipped
            .iter()
            .any(|s| s.reason.contains("customSignalWeights")),
        "{:?}",
        found.skipped
    );
    assert!(
        planned
            .warnings
            .iter()
            .any(|w| w.pointer.contains("customSignals")),
        "{:?}",
        planned.warnings
    );
    let _ = env
        .apply(&defs, scoring_project(), &mut state.clone())
        .await;
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_weight_missing_from_an_intact_signal_weights_is_absent_and_left_out() {
    let env = scoring_env(
        "whole-absent-weight",
        json!({"Occupancy": {"weight": 2}, "Latency": {"weight": 3}}),
    );
    let defs = [definition("scoringConfiguration")];
    let state = bound("scoringConfigurations.rolloutTest", "SC1");
    let planned = env.plan(&defs, scoring_project(), &state).await;
    assert!(planned.resources[0].skipped.is_empty());
    assert!(planned.warnings.is_empty(), "{:?}", planned.warnings);
    let _ = env
        .apply(&defs, scoring_project(), &mut state.clone())
        .await;
    assert_eq!(
        body(&env.writes()[0])["matchmakingSignalWeights"],
        json!({"Occupancy": 2, "Latency": 5})
    );
}

#[tokio::test]
async fn signal_weights_itself_missing_makes_every_weight_unknown() {
    let env = Env::new("whole-no-signal-weights");
    env.route(
        Method::Get,
        SCORING_LIST,
        200,
        json!({"scoringConfigurations": [{"id": "SC1"}]}),
    );
    env.route(
        Method::Get,
        SCORING_ONE,
        200,
        json!({"scoringConfiguration": {
            "id": "SC1", "name": "rolloutTest", "signalWeightsRenamed": {}, "customSignals": {}
        }}),
    );
    env.route(Method::Patch, SCORING_ONE, 200, json!({}));
    let defs = [definition("scoringConfiguration")];
    let state = bound("scoringConfigurations.rolloutTest", "SC1");
    let planned = env.plan(&defs, scoring_project(), &state).await;
    assert!(planned.resources[0].changes.is_empty());
    assert!(!planned.warnings.is_empty());
    let _ = env
        .apply(&defs, scoring_project(), &mut state.clone())
        .await;
    assert!(env.writes().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Round 7, fix 3: the lease on both clocks, inside the sender too.
// ---------------------------------------------------------------------------------------------

/// A clock that, when it sleeps, moves the monotonic clock only as far as asked and the wall clock
/// to a second of its choice: a machine suspended during the wait.
#[derive(Clone)]
struct SuspendDuringWait {
    inner: FakeClock,
    wall_after_sleep: u64,
}

impl rbx_web::http::Clock for SuspendDuringWait {
    fn now(&self) -> Duration {
        self.inner.now()
    }

    async fn sleep(&self, duration: Duration) {
        self.inner.sleep(duration).await;
        self.inner.set_wall(self.wall_after_sleep);
    }

    fn wall_secs(&self) -> Option<u64> {
        rbx_web::http::Clock::wall_secs(&self.inner)
    }
}

async fn create_over_a_suspending_clock(
    name: &str,
    first_answer: u16,
) -> (Env, ApplyReport, State, FakeClock) {
    create_over_a_clock_that_wakes_at(name, first_answer, 2000, 0).await
}

/// As `create_over_a_suspending_clock`: the wall clock reads `wake_wall` after the first wait (the
/// lease runs to 1600), and a request can last `request_limit` seconds.
async fn create_over_a_clock_that_wakes_at(
    name: &str,
    first_answer: u16,
    wake_wall: u64,
    request_limit: u64,
) -> (Env, ApplyReport, State, FakeClock) {
    let env = Env::new(name);
    env.transport
        .set_request_limit(Duration::from_secs(request_limit));
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    let inner = FakeClock::new();
    inner.set_wall(1000);
    let clock = SuspendDuringWait {
        inner: inner.clone(),
        wall_after_sleep: wake_wall,
    };
    let client = rbx_web::client::Client::new(
        Arc::new(rbx_web::spec::Spec::embedded().unwrap()),
        rbx_web::http::Sender::new(
            env.transport.clone(),
            clock,
            rbx_web::http::RetryPolicy::default(),
        ),
        rbx_web::client::Credentials {
            api_key: Some(rbx_web::client::Secret::new(crate::testing::KEY)),
            cookie: Some(rbx_web::client::Secret::new(crate::testing::COOKIE)),
            ..rollout_web::no_credentials()
        },
    );
    env.once(Method::Post, PASS_CREATE, first_answer, json!({}));
    env.route(Method::Post, PASS_CREATE, 200, json!({"gamePassId":11}));
    env.route(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name":"VIP"}),
    );
    let mut state = State::new();
    let planned = plan(
        &client,
        &PlanInput {
            definitions: &defs,
            sections: project.as_object().unwrap(),
            state: &state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    let store = MemoryStore::new();
    let report = apply_plan(
        &client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    (env, report, state, inner)
}

#[tokio::test]
async fn a_429_retry_after_the_wall_clock_passed_the_lease_is_not_dispatched() {
    let (env, report, state, clock) = create_over_a_suspending_clock("wall-429", 429).await;
    // One POST reached the transport (the 429); the retry after the wait did not.
    let posts = env
        .writes()
        .into_iter()
        .filter(|r| r.method == Method::Post)
        .count();
    assert_eq!(posts, 1, "{:?}", env.writes());
    // The monotonic clock moved only by the wait (5 s for a 429 with no Retry-After), so only the wall clock can have stopped it.
    assert!(clock.now() <= Duration::from_secs(5), "{:?}", clock.now());
    assert_ne!(report.resources[0].outcome, Outcome::Created, "{report:?}");
    assert_eq!(report.resources[0].outcome, Outcome::Failed, "{report:?}");
    assert!(state.resource("passes.vip").is_none());
    assert!(!state.is_pending("passes.vip"), "nothing was made");
}

#[tokio::test]
async fn a_retry_that_the_wall_clock_places_inside_the_margin_is_not_sent() {
    // Round 9, fix 7. Every dispatch and retry is held back by one request's time limit on both
    // clocks. Here the lease runs to wall 1600 and a request can last 60 seconds. The machine wakes
    // from the wait before the retry at wall 1570 (30 seconds before the lease ends) and the
    // monotonic clock has hardly moved: a retry sent then could still be in flight when the lease
    // ends, so it is not sent. Only the wall clock's half of the margin can say so.
    let (env, report, state, clock) =
        create_over_a_clock_that_wakes_at("wall-margin", 429, 1570, 60).await;
    let posts = env
        .writes()
        .into_iter()
        .filter(|r| r.method == Method::Post)
        .count();
    assert_eq!(posts, 1, "the retry was sent: {:?}", env.writes());
    assert!(clock.now() <= Duration::from_secs(5), "{:?}", clock.now());
    assert_eq!(report.resources[0].outcome, Outcome::Failed, "{report:?}");
    assert!(state.resource("passes.vip").is_none());
    assert!(!state.is_pending("passes.vip"), "nothing was made");
    // With the same wake-up and no request in flight to wait for (a limit of zero) the retry is
    // inside the lease and is sent: the margin is what stops the one above.
    let (env, report, _, _) =
        create_over_a_clock_that_wakes_at("wall-no-margin", 429, 1570, 0).await;
    let posts = env
        .writes()
        .into_iter()
        .filter(|r| r.method == Method::Post)
        .count();
    assert_eq!(posts, 2, "{:?}", env.writes());
    assert_eq!(report.resources[0].outcome, Outcome::Created, "{report:?}");
}

#[tokio::test]
async fn an_unreadable_wall_clock_sends_no_write() {
    let env = Env::new("wall-unreadable");
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.route(Method::Post, PASS_CREATE, 200, json!({"gamePassId":11}));
    env.route(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name":"VIP"}),
    );
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let clock = FakeClock::new();
    clock.set_wall_unreadable();
    let client = timing_client(env.transport.clone(), clock);
    let store = MemoryStore::new();
    let result = apply_plan(
        &client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    match result {
        Ok(report) => assert_ne!(report.resources[0].outcome, Outcome::Created),
        Err(error) => assert!(error.to_string().contains("clock"), "{error}"),
    }
    assert!(store.read_lock().await.unwrap().is_none() || state.resource("passes.vip").is_none());
}

// ---------------------------------------------------------------------------------------------
// Round 7, fix 4: a removal is confirmed only by a complete list.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_filtered_renamed_or_unreadable_list_does_not_confirm_a_removal() {
    for (name, source, response) in [
        // The still-present row is excluded by `except` (it is the source language).
        (
            "filtered",
            "es",
            json!({"data":[{"languageCode":"es","name":"Still here","description":"Still here"}]}),
        ),
        // The list field was renamed: reading it as empty proves nothing.
        (
            "missing-list",
            "en",
            json!({"renamedData":[{"languageCode":"es","name":"Still here"}]}),
        ),
        // A row whose ID has an unreadable shape might be the item.
        (
            "unreadable-id",
            "en",
            json!({"data":[{"languageCode":{"code":"es"},"name":"Still here"}]}),
        ),
    ] {
        let env = Env::new(&format!("remove-not-proved-{name}"));
        let defs = [definition("translation")];
        env.route(
            Method::Get,
            "source-language/games/100",
            200,
            json!({"languageCode":source}),
        );
        env.route(Method::Get, "name-description/games/100", 200, response);
        env.route(
            Method::Patch,
            "name-description/games/100",
            200,
            json!({"failedOperations":[]}),
        );
        let mut state = bound("translations.es", "es");
        let report = env.apply(&defs, json!({}), &mut state).await;
        assert_ne!(
            report.resources[0].outcome,
            Outcome::Removed,
            "{name}: {report:?}"
        );
        assert!(state.resource("translations.es").is_some(), "{name}");
        assert!(
            report.resources[0].unconfirmed.iter().any(|u| u.reason
                == "the list could not be read in full, so the removal is not confirmed"),
            "{name}: {report:?}"
        );
    }
}

#[tokio::test]
async fn a_complete_list_without_the_item_confirms_a_removal() {
    let env = Env::new("remove-proved");
    let defs = [definition("translation")];
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    // The list is whole and has another language, and not this one.
    env.route(
        Method::Get,
        "name-description/games/100",
        200,
        json!({"data":[{"languageCode":"fr","name":"Autre","description":"Autre"}]}),
    );
    env.route(
        Method::Patch,
        "name-description/games/100",
        200,
        json!({"failedOperations":[]}),
    );
    let mut state = bound("translations.es", "es");
    let report = env.apply(&defs, json!({}), &mut state).await;
    assert_eq!(report.resources[0].outcome, Outcome::Removed, "{report:?}");
    assert!(state.resource("translations.es").is_none());
}

// ---------------------------------------------------------------------------------------------
// Round 7, fix 5: a map of custom signals is read from each entry's weight.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn custom_signals_are_sent_as_a_map_of_numbers_not_as_the_objects_that_were_read() {
    let env = Env::new("whole-custom-signals");
    env.route(
        Method::Get,
        SCORING_LIST,
        200,
        json!({"scoringConfigurations": [{"id": "SC1"}]}),
    );
    env.route(
        Method::Get,
        SCORING_ONE,
        200,
        json!({"scoringConfiguration": {
            "id": "SC1", "name": "Score",
            "signalWeights": {"Latency": {"weight": 3}},
            "customSignals": {"skill": {"name": "skill", "weight": 8}}
        }}),
    );
    env.route(Method::Patch, SCORING_ONE, 200, json!({}));
    let defs = [definition("scoringConfiguration")];
    let mut state = bound("scoringConfigurations.score", "SC1");
    let project = json!({"scoringConfigurations": {"score": {
        "name": "Score", "weights": {"latency": 5}
    }}});
    let _ = env.apply(&defs, project, &mut state).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(body(&writes[0])["customSignalWeights"], json!({"skill": 8}));
}

#[tokio::test]
async fn a_custom_signal_without_a_weight_skips_the_change_and_sends_nothing() {
    let env = Env::new("whole-custom-signals-unread");
    env.route(
        Method::Get,
        SCORING_LIST,
        200,
        json!({"scoringConfigurations": [{"id": "SC1"}]}),
    );
    env.route(
        Method::Get,
        SCORING_ONE,
        200,
        json!({"scoringConfiguration": {
            "id": "SC1", "name": "Score",
            "signalWeights": {"Latency": {"weight": 3}},
            "customSignals": {"skill": {"name": "skill"}}
        }}),
    );
    env.route(Method::Patch, SCORING_ONE, 200, json!({}));
    let defs = [definition("scoringConfiguration")];
    let mut state = bound("scoringConfigurations.score", "SC1");
    let project = json!({"scoringConfigurations": {"score": {
        "name": "Score", "weights": {"latency": 5}
    }}});
    let planned = env.plan(&defs, project.clone(), &state).await;
    assert!(planned.resources[0].changes.is_empty());
    assert!(
        planned
            .warnings
            .iter()
            .any(|w| w.to_string().contains("skill")),
        "{:?}",
        planned.warnings
    );
    let _ = env.apply(&defs, project, &mut state).await;
    assert!(env.writes().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Round 7, fix 12: writes Roblox is known to refuse are not offered.
// ---------------------------------------------------------------------------------------------

fn builtin_thumbnail() -> Definition {
    rollout_resources::builtin()
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "thumbnail")
        .unwrap()
}

fn thumbnail_env(name: &str) -> Env {
    let env = Env::new(name);
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    env.route(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data":[{"languageCode":"en","mediaAssets":[
            {"mediaAssetId":"7","mediaAssetAltText":"Old","state":"Approved","mediaAssetUrl":"https://example.invalid/t.png"}
        ]}]}),
    );
    env
}

#[tokio::test]
async fn a_thumbnail_the_project_names_that_is_not_bound_is_a_skip_not_a_create_that_fails() {
    let env = thumbnail_env("thumbnail-create");
    let defs = [builtin_thumbnail()];
    let project = json!({"thumbnails":{"hero":{}}});
    let planned = env.plan(&defs, project.clone(), &State::new()).await;
    let found = &planned.resources[0];
    assert_ne!(found.action, Action::Create, "{found:?}");
    assert!(found.changes.is_empty(), "{found:?}");
    let reasons: Vec<&str> = found.skipped.iter().map(|s| s.reason.as_str()).collect();
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("rollout cannot create a thumbnail")),
        "{reasons:?}"
    );
    let _ = env.apply(&defs, project, &mut State::new()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

#[tokio::test]
async fn a_project_that_sets_a_read_only_thumbnail_property_is_told_rollout_cannot_write_it() {
    let env = thumbnail_env("thumbnail-update");
    let defs = [builtin_thumbnail()];
    let state = bound("thumbnails.hero", "7");
    let refused = plan(
        &env.client,
        &PlanInput {
            definitions: &defs,
            sections: json!({"thumbnails":{"hero":{"altText":"New"}}})
                .as_object()
                .unwrap(),
            state: &state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await;
    match refused {
        Err(EngineError::Invalid { location, message }) => {
            assert_eq!(location, "thumbnails.hero.altText");
            assert!(
                message.starts_with("rollout cannot write this property"),
                "{message}"
            );
        }
        other => panic!("expected the project to be refused, found {other:?}"),
    }
    assert!(env.transport.requests().is_empty());
}

#[tokio::test]
async fn the_icon_is_refused_in_the_same_words() {
    let env = Env::new("icon-read-only");
    env.file("icon.png", b"png");
    let defs = [definition_without_patches("experience")];
    let refused = plan(
        &env.client,
        &PlanInput {
            definitions: &defs,
            sections: json!({"experience":{"icon":"icon.png"}})
                .as_object()
                .unwrap(),
            state: &State::new(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await;
    match refused {
        Err(EngineError::Invalid { location, message }) => {
            assert_eq!(location, "experience.icon");
            assert!(
                message.starts_with("rollout cannot write this property"),
                "{message}"
            );
        }
        other => panic!("expected the project to be refused, found {other:?}"),
    }
}

fn definition_without_patches(kind: &str) -> Definition {
    rollout_resources::builtin()
        .unwrap()
        .into_iter()
        .find(|d| d.kind == kind)
        .unwrap()
}

#[tokio::test]
async fn removing_a_bound_thumbnail_from_the_project_forgets_it_and_says_roblox_still_has_it() {
    let env = thumbnail_env("thumbnail-remove");
    let defs = [builtin_thumbnail()];
    let mut state = bound("thumbnails.hero", "7");
    let report = env.apply(&defs, json!({}), &mut state).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(state.resource("thumbnails.hero").is_none(), "{report:?}");
    assert_eq!(report.resources[0].outcome, Outcome::Removed);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.to_string().contains("Roblox still has it")),
        "{report:?}"
    );
}

#[test]
fn the_built_in_thumbnail_and_icon_offer_no_write() {
    let thumbnail = builtin_thumbnail();
    assert!(thumbnail.create.is_none());
    assert!(thumbnail.update.is_empty());
    assert!(thumbnail.order.is_none());
    assert!(matches!(
        thumbnail.remove,
        rollout_resources::RemoveDef::None
    ));
    for (name, property) in &thumbnail.properties {
        assert!(property.read_only, "{name}");
        assert!(property.write.is_empty() && !property.recreate && property.doubt.is_none());
    }
    let experience = rollout_resources::builtin()
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "experience")
        .unwrap();
    let icon = experience.property("icon").unwrap();
    assert!(icon.read_only && icon.write.is_empty() && icon.doubt.is_none());
    assert!(experience.update.iter().all(|(name, _)| name != "icon"));
}

// ---------------------------------------------------------------------------------------------
// Round 8, fix 3: a page cursor that cannot be read makes the list unreadable, so a removal is
// not confirmed by it.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_list_whose_cursor_cannot_be_read_does_not_confirm_a_removal() {
    let env = Env::new("remove-bad-cursor");
    let mut translation = definition("translation");
    if let Some(list) = translation.list.as_mut() {
        list.page = Some(rollout_resources::PageDef {
            param: "pageToken".to_owned(),
            next: "/nextPageToken".to_owned(),
        });
    }
    let defs = [translation];
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    // The first page does not have the language, and says there is more, in a form that cannot be
    // followed. The language may be on the next page.
    env.route(
        Method::Get,
        "name-description/games/100",
        200,
        json!({"data":[{"languageCode":"fr","name":"Autre","description":"Autre"}],
               "nextPageToken": {"token": "page2"}}),
    );
    env.route(
        Method::Patch,
        "name-description/games/100",
        200,
        json!({"failedOperations":[]}),
    );
    let mut state = bound("translations.es", "es");
    let report = env.apply_unchecked(&defs, json!({}), &mut state).await;
    assert_ne!(report.resources[0].outcome, Outcome::Removed, "{report:?}");
    assert!(state.resource("translations.es").is_some(), "{report:?}");
}

// ---------------------------------------------------------------------------------------------
// Round 8, fix 5: "sent with it" says where a carried value comes from, and Plan::to_json has it.
// ---------------------------------------------------------------------------------------------

/// A config whose `conditionalRules` Roblox returns as null, planned through the real planner.
async fn config_plan_with_null_rules(name: &str) -> (Vec<Definition>, Plan) {
    let env = Env::new(name);
    let defs = vec![definition("config")];
    env.route(
        Method::Get,
        "repositories/InExperienceConfig",
        200,
        json!({"metadata": {"configVersion": 1}, "entries": {}, "conditionalRules": null}),
    );
    let plan = env
        .plan(
            &defs,
            json!({"configs": {"InExperienceConfig": {"entries": {"enabled": true}}}}),
            &State::new(),
        )
        .await;
    (defs, plan)
}

#[tokio::test]
async fn values_the_definition_supplied_are_not_labelled_as_read_from_roblox() {
    let (defs, plan) = config_plan_with_null_rules("origin-default").await;
    let sent = crate::sent_values(&defs[0], &plan.resources[0]);
    assert_eq!(sent[0].1.len(), 2, "{sent:?}");
    assert!(
        sent[0].1.iter().all(|v| v.from == crate::Origin::Default),
        "{sent:?}"
    );
}

#[tokio::test]
async fn plan_to_json_carries_sent_with_and_says_default_for_a_default() {
    let (_, plan) = config_plan_with_null_rules("origin-json").await;
    let value = plan.to_json();
    let sent = &value["resources"][0]["changes"][0]["sentWith"];
    let sent = sent
        .as_array()
        .unwrap_or_else(|| panic!("no sentWith: {value}"));
    assert_eq!(sent.len(), 2, "{value}");
    assert!(
        sent.iter().all(|entry| entry["from"] == "default"),
        "{value}"
    );
    assert!(
        sent.iter().any(|entry| entry["value"] == json!({})),
        "{value}"
    );
    assert!(
        sent.iter().any(|entry| entry["value"] == json!([])),
        "{value}"
    );
}

#[tokio::test]
async fn a_value_roblox_returned_is_still_labelled_roblox() {
    let env = Env::new("origin-roblox");
    let defs = vec![definition("config")];
    env.route(
        Method::Get,
        "repositories/InExperienceConfig",
        200,
        json!({"metadata": {"configVersion": 1}, "entries": {}, "conditionalRules": {"rules": {"r1": {"a": 1}}, "rulesOrder": ["r1"]}}),
    );
    let plan = env
        .plan(
            &defs,
            json!({"configs": {"InExperienceConfig": {"entries": {"enabled": true}}}}),
            &State::new(),
        )
        .await;
    let sent = crate::sent_values(&defs[0], &plan.resources[0]);
    assert!(
        sent[0].1.iter().any(|v| v.from == crate::Origin::Roblox),
        "{sent:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// Round 9, fix 4: a list that answers with the first page again is not a list read whole, so it
// does not confirm a removal.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_list_that_answers_with_the_first_page_again_does_not_confirm_a_removal() {
    let env = Env::new("remove-first-page-again");
    let mut translation = definition("translation");
    if let Some(list) = translation.list.as_mut() {
        list.page = Some(rollout_resources::PageDef {
            param: "pageToken".to_owned(),
            next: "/nextPageToken".to_owned(),
        });
    }
    let defs = [translation];
    env.route(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode":"en"}),
    );
    // Page one has French only. Spanish may be on the next page, which the server never gives: it
    // answers every request with page one and the same cursor.
    env.route(
        Method::Get,
        "name-description/games/100",
        200,
        json!({"data":[{"languageCode":"fr","name":"Autre","description":"Autre"}],
               "nextPageToken": "c1"}),
    );
    env.route(
        Method::Patch,
        "name-description/games/100",
        200,
        json!({"failedOperations":[]}),
    );
    let mut state = bound("translations.es", "es");
    let report = env.apply_unchecked(&defs, json!({}), &mut state).await;
    assert_ne!(report.resources[0].outcome, Outcome::Removed, "{report:?}");
    assert!(state.resource("translations.es").is_some(), "{report:?}");
}

// ---------------------------------------------------------------------------------------------
// Round 9, fix 6: a create that returns after the lease ended keeps the ID it was answered with.
// ---------------------------------------------------------------------------------------------

const IN_FLIGHT: &str = "the lease ended while this call was in flight; another run may have planned without seeing it. Run rollout plan.";

/// A create of one pass, whose POST takes 700 seconds on the shared clock (the lease is 600) and is
/// answered with `answer`. The plan is made, and the apply is run over a memory store.
async fn a_pass_create_that_returns_late(
    name: &str,
    answer: Value,
) -> (Env, ApplyReport, State, ClockStore) {
    let env = Env::new(name);
    let defs = [definition("pass")];
    let project = json!({"passes":{"vip":{"name":"VIP"}}});
    env.route(Method::Post, PASS_CREATE, 200, answer);
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let clock = FakeClock::new();
    let late = PostTakes {
        inner: env.transport.clone(),
        clock: clock.clone(),
        by: Duration::from_secs(700),
    };
    let client = timing_client(late, clock.clone());
    let store = ClockStore::on(clock);
    let report = apply_plan(
        &client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    (env, report, state, store)
}

#[tokio::test]
async fn a_create_that_returns_late_says_the_id_it_was_answered_with_and_how_to_adopt_it() {
    let (env, report, state, store) =
        a_pass_create_that_returns_late("late-create-id", json!({"gamePassId":11})).await;
    assert_eq!(report.resources[0].outcome, Outcome::Failed, "{report:?}");
    assert_eq!(
        report.resources[0].error.as_deref(),
        Some(format!(
            "{IN_FLIGHT} Roblox answered with the ID 11; if the item is there, adopt it with rollout state bind passes.vip 11."
        ).as_str())
    );
    // The ID is still not trusted: nothing is bound, nothing is counted as created, and the
    // pending entry says the item may exist.
    assert!(state.resource("passes.vip").is_none());
    assert_eq!(
        report
            .resources
            .iter()
            .filter(|r| r.outcome == Outcome::Created)
            .count(),
        0
    );
    let stored = store.inner.read().await.unwrap().unwrap().value;
    assert!(stored.resource("passes.vip").is_none());
    assert!(stored.is_pending("passes.vip"), "{:?}", stored.pending);
    assert_eq!(env.writes().len(), 1);
}

#[tokio::test]
async fn a_create_that_returns_late_with_no_id_in_its_answer_says_what_it_always_said() {
    let (_, report, state, store) =
        a_pass_create_that_returns_late("late-create-no-id", json!({})).await;
    assert_eq!(
        report.resources[0].error.as_deref(),
        Some(IN_FLIGHT),
        "{report:?}"
    );
    assert!(state.resource("passes.vip").is_none());
    let stored = store.inner.read().await.unwrap().unwrap().value;
    assert!(stored.is_pending("passes.vip"));
}

/// A create whose answer does not name the new item (a custom signal's create answers with the whole
/// configuration) and that returns after the lease ended: the ID the item would have is made of the
/// project's values, and the message gives it, as what the item would have and not as what Roblox
/// answered.
#[tokio::test]
async fn a_create_that_makes_its_own_id_and_returns_late_says_what_the_item_would_have() {
    let env = Env::new("late-create-made-id");
    let defs = [definition("customSignal")];
    let project = json!({"customSignals": {"skill": {
        "name": "skill",
        "scoringConfiguration": "cfg-0",
        "description": "Ours"
    }}});
    // The plan looks the new ID up (`cfg-0/skill`) before it plans the create: Roblox's list has the
    // configuration and not the signal.
    env.route(
        Method::Get,
        "scoring-configurations/100",
        200,
        json!({"scoringConfigurations": [{
            "id": "cfg-0", "name": "cfg-0", "signalWeights": {}, "customSignals": {},
            "createdTime": "2026-12-01T00:00:00Z", "updatedTime": "2026-12-01T00:00:00Z"
        }]}),
    );
    env.route(
        Method::Post,
        "scoring-configuration/cfg-0/signals",
        200,
        json!({"scoringConfiguration": {"id": "cfg-0"}}),
    );
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let clock = FakeClock::new();
    let late = PostTakes {
        inner: env.transport.clone(),
        clock: clock.clone(),
        by: Duration::from_secs(700),
    };
    let client = timing_client(late, clock.clone());
    let store = ClockStore::on(clock);
    let report = apply_plan(
        &client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(report.resources[0].outcome, Outcome::Failed, "{report:?}");
    assert_eq!(
        report.resources[0].error.as_deref(),
        Some(format!(
            "{IN_FLIGHT} The item would have the ID cfg-0/skill; if the item is there, adopt it with rollout state bind customSignals.skill cfg-0/skill."
        ).as_str())
    );
    // Not trusted, as any create that returns late: nothing is bound, and the entry stays.
    assert!(state.resource("customSignals.skill").is_none());
    let stored = store.inner.read().await.unwrap().unwrap().value;
    assert!(stored.resource("customSignals.skill").is_none());
    assert!(
        stored.is_pending("customSignals.skill"),
        "{:?}",
        stored.pending
    );
}

/// A transport over routes whose every GET of an operation takes `by` on the shared clock.
#[derive(Clone)]
struct OperationTakes {
    inner: RoutedTransport,
    clock: FakeClock,
    by: Duration,
}

impl Transport for OperationTakes {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let response = self.inner.send(request).await;
        if request.method == Method::Get && request.url.contains("operations/") {
            self.clock.advance(self.by);
        }
        response
    }
}

#[tokio::test]
async fn a_create_whose_operation_finishes_late_says_the_id_the_finished_operation_gave() {
    // An upload answers with an operation, and the asset's ID is in the answer of the finished
    // operation: after its `wait`. That answer comes back after the lease ended.
    let env = Env::new("late-create-wait");
    let defs = [definition("asset")];
    env.file("model.rbxm", b"model");
    let project = json!({"assets":{"model":{"name":"Model","description":"d","type":"Model","creator":{"user":"1"},"file":"model.rbxm"}}});
    env.route(
        Method::Post,
        "assets/v1/assets",
        200,
        json!({"operationId":"abc","done":false}),
    );
    env.route(
        Method::Get,
        "operations/abc",
        200,
        json!({"done":true,"response":{"assetId":"999"}}),
    );
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let clock = FakeClock::new();
    let late = OperationTakes {
        inner: env.transport.clone(),
        clock: clock.clone(),
        by: Duration::from_secs(700),
    };
    let client = timing_client(late, clock.clone());
    let store = ClockStore::on(clock);
    let mut options = options();
    options.allow_purchases = true;
    let report = apply_plan(
        &client,
        &ApplyInput {
            definitions: &defs,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options,
        },
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(report.resources[0].outcome, Outcome::Failed, "{report:?}");
    assert_eq!(
        report.resources[0].error.as_deref(),
        Some(format!(
            "{IN_FLIGHT} Roblox answered with the ID 999; if the item is there, adopt it with rollout state bind assets.model 999."
        ).as_str())
    );
    assert!(state.resource("assets.model").is_none());
    let stored = store.inner.read().await.unwrap().unwrap().value;
    assert!(stored.is_pending("assets.model"), "{:?}", stored.pending);
}

// ---------------------------------------------------------------------------------------------
// Round 9, fix 1: a create in flight when a renewal lands late keeps its pending entry.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_create_waiting_for_its_operation_when_a_renewal_lands_late_stays_pending() {
    // An upload's operation is polled, and each poll renews the lock when less than half of a lease
    // of 200 seconds is left. The renewal that comes then takes 300 seconds: it lands after the
    // lease it renews (and after the new one) has ended. The run stops, says why, releases the
    // record it renewed, and the create, which may have been made, stays pending.
    let env = Env::new("late-renewal-in-a-wait");
    let defs = [definition("asset")];
    env.file("model.rbxm", b"model");
    let project = json!({"assets":{"model":{"name":"Model","description":"d","type":"Model","creator":{"user":"1"},"file":"model.rbxm"}}});
    env.route(
        Method::Post,
        "assets/v1/assets",
        200,
        json!({"operationId":"abc","done":false}),
    );
    env.route(
        Method::Get,
        "operations/abc",
        200,
        json!({"operationId":"abc","done":false}),
    );
    let mut state = State::new();
    let planned = env.plan(&defs, project.clone(), &state).await;
    let clock = FakeClock::new();
    let memory = Arc::new(MemoryStore::new());
    let client = timing_client(env.transport.clone(), clock.clone());
    let mut store = LeaseStore::new(memory.clone(), clock.clone());
    store.renew_advance = 300;
    let mut options = options();
    options.allow_purchases = true;
    options.lock_seconds = 200;
    let report = apply_plan(
        &client,
        &ApplyInput {
            definitions: &defs,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options,
        },
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(report.resources[0].outcome, Outcome::Failed, "{report:?}");
    // Round 10: the upload was sent and its operation was being waited for, so the message says
    // that and names the operation, instead of "Nothing was sent".
    assert_eq!(
        report.resources[0].error.as_deref(),
        Some(
            "the lease ended while the lock was being renewed, after POST apis/assets/v1/assets was sent; whether it was carried out is not known, operation abc. It is kept as a create that was started: check on Roblox, then rollout state bind assets.model <id> if it is there, or rollout state unbind assets.model if it is not. Run rollout plan."
        ),
        "{report:?}"
    );
    // Nothing is bound, and the create may have been made, so it stays pending: what was saved
    // before the create is what is stored, and the run saved nothing after the late renewal.
    assert!(state.resource("assets.model").is_none());
    assert!(state.is_pending("assets.model"));
    let stored = memory.read().await.unwrap().unwrap().value;
    assert!(stored.is_pending("assets.model"), "{:?}", stored.pending);
    // The renewal replaced this run's own record, so the run released it.
    assert_eq!(memory.read_lock().await.unwrap(), None);
    assert_eq!(env.writes().len(), 1, "{:?}", env.writes());
}
