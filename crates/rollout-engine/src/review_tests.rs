//! Tests that came from an independent review of the write engine: each is a case the review
//! reproduced, and each asserts the behaviour the engine must have. Every client is over a
//! `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection. Every test that applies checks that each request that is not a GET is one it
//! expected. Each test uses a directory of its own, cleared before use.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rollout_http::testing::RoutedTransport;
use rollout_http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{LockRecord, MemoryStore, Revision, State, StateStore, StoreError, Versioned};
use serde_json::{Value, json};

use crate::apply::{
    ApplyInput, ApplyOptions, ApplyReport, OrderOutcome, Outcome, STALE_PLAN_MESSAGE, apply,
    apply_plan,
};
use crate::plan::{Action, Plan, PlanInput, plan};
use crate::reader::EngineError;
use crate::testing::{RoutedClient, definition, routed_client};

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
        let store = MemoryStore::new();
        let report = apply(
            &self.client,
            &ApplyInput {
                definitions: defs,
                sections: project.as_object().unwrap(),
                universe: "100",
                project_dir: &self.dir,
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

/// A store that can be told to refuse every state write, to see what a run says then.
struct RefusingStore {
    inner: MemoryStore,
    refuse: AtomicBool,
}

impl RefusingStore {
    fn new() -> Self {
        Self {
            inner: MemoryStore::new(),
            refuse: AtomicBool::new(true),
        }
    }
}

impl StateStore for RefusingStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }

    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        if self.refuse.load(Ordering::Relaxed) {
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
        expected_owner: &str,
    ) -> Result<bool, StoreError> {
        self.inner.replace_lock(lock, expected_owner).await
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
