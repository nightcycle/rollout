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
    env.once(Method::Get, root, 404, json!({"message":"not published"}));
    env.route(
        Method::Get,
        root,
        200,
        json!({"entries":{"keep":{"value":1}},"conditionalRules":{"rules":{},"rulesOrder":[]}}),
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
        .find(|(n, _)| n == "visibility")
        .unwrap()
        .1
        .sent_with
        .push("socialLinks.twitch.title".to_owned());
    env.route(
        Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"visibility":"PRIVATE","twitchSocialLink":{"title":"T","uri":"https://example.com"}}),
    );
    env.route(Method::Patch, "cloud/v2/universes/100", 200, json!({}));
    let project = json!({"experience":{"visibility":"public","socialLinks":{"twitch":{"title":"T","uri":"https://example.com"}}}});
    let report = env.apply(&[d], project, &mut State::new()).await;
    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{report:?}");
    assert_eq!(
        body(&writes[0]),
        json!({"visibility":"PUBLIC","twitchSocialLink":{"title":"T","uri":"https://example.com"}})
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

use crate::apply::apply_plan_timed;

const PASS_CREATE: &str = "game-passes/v1/universes/100/game-passes";

/// A store that can be made to misbehave at a chosen state write or state read, to see what a run
/// does when the lock runs out, or when it is cut off.
struct ClockStore {
    inner: MemoryStore,
    time: Arc<AtomicU64>,
    writes: AtomicUsize,
    /// The next state read moves the clock to this time and gives the lock to another owner.
    steal_on_read: AtomicU64,
    /// This state write (counting from 1) never returns.
    hang_on_write: usize,
    reached: tokio::sync::Notify,
}

impl ClockStore {
    fn new() -> Self {
        Self {
            inner: MemoryStore::new(),
            time: Arc::new(AtomicU64::new(1000)),
            writes: AtomicUsize::new(0),
            steal_on_read: AtomicU64::new(0),
            hang_on_write: 0,
            reached: tokio::sync::Notify::new(),
        }
    }
}

impl StateStore for ClockStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        let steal = self.steal_on_read.swap(0, Ordering::SeqCst);
        if steal != 0 {
            self.time.store(steal, Ordering::SeqCst);
            rollout_state::acquire_lock(&self.inner, "other", steal, 600, None).await?;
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

fn input<'a>(env: &'a Env, defs: &'a [Definition], project: &'a Value) -> ApplyInput<'a> {
    ApplyInput {
        definitions: defs,
        sections: project.as_object().unwrap(),
        universe: "100",
        project_dir: &env.dir,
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
    let store = ClockStore::new();
    // The read that checks the state stalls past the lease, and another run takes the lock.
    store.steal_on_read.store(2000, Ordering::SeqCst);
    let time = store.time.clone();
    let report = apply_plan_timed(
        &env.client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
        &move || time.load(Ordering::SeqCst),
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
    let store = ClockStore::new();
    // The lease runs out while the create is on its way: the clock is late once it was sent.
    let transport = env.transport.clone();
    let clock = move || {
        let sent = transport
            .requests()
            .iter()
            .any(|r| r.method == Method::Post && r.url.contains("game-passes/v1/universes"));
        if sent { 1700 } else { 1000 }
    };
    let error = apply_plan_timed(
        &env.client,
        &input(&env, &defs, &project),
        &planned,
        &mut state,
        &mut None,
        &store,
        &clock,
    )
    .await
    .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("lock was lost"), "{text}");
    // The create was made, and the message says how to adopt it.
    assert!(text.contains("rollout state bind passes.vip 11"), "{text}");
    assert_eq!(env.writes().len(), 1);
    let stored = store.inner.read().await.unwrap().unwrap().value;
    assert!(stored.resource("passes.vip").is_none());
    env.assert_writes_are_among(&[(Method::Post, PASS_CREATE)]);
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
    assert_eq!(
        skip.reason,
        "a previous run started creating passes.vip and did not record the outcome. If it exists on Roblox, adopt it with rollout state bind passes.vip <id>; if it does not, clear this with rollout state unbind passes.vip."
    );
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
    let mut warnings = rollout_lenient::Warnings::new();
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
