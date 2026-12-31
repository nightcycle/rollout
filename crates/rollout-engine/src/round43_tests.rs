//! Round 43: Roblox refuses a whole overwrite of a config repository while an in-game config experiment that uses one of
//! its keys runs, and accepts a partial update of the keys it does not use (seen live on 2026-12-04). Tests of the config
//! kind's `blocked-by` through the engine, over the built-in definitions of `config` and `experiment`
//! ("A write that is refused while another item runs" in `docs/13`).
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store: nothing here can open a
//! connection or sleep.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan};
use crate::testing::{RoutedClient, definition, plan, routed_client_with_clock};

pub(crate) const CONFIG: &str = "/configs/universes/100/repositories/InExperienceConfig";
pub(crate) const EXPERIMENTS: &str = "/experimentation/universes/100";
pub(crate) const LIST: &str = "/experimentation/universes/100/experiments?maxPageSize=100";
pub(crate) const RUNNING: &str = "EXPERIMENT_STATE_RUNNING";
pub(crate) const COMPLETED: &str = "EXPERIMENT_STATE_COMPLETED";
pub(crate) const DRAFT_STATE: &str = "EXPERIMENT_STATE_DRAFT";

pub(crate) fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-round43-tests")
        .join(unique);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub(crate) fn defs() -> Vec<Definition> {
    vec![definition("config"), definition("experiment")]
}

pub(crate) struct Env {
    pub(crate) client: RoutedClient,
    pub(crate) transport: RoutedTransport,
    #[allow(dead_code)]
    pub(crate) clock: FakeClock,
    pub(crate) dir: PathBuf,
}

impl Env {
    pub(crate) fn new(name: &str) -> Self {
        let (client, transport, clock) = routed_client_with_clock();
        Self {
            client,
            transport,
            clock,
            dir: dir(name),
        }
    }

    pub(crate) fn route(&self, method: Method, fragment: &str, status: u16, body: Value) {
        self.transport.route_json(method, fragment, status, body);
    }

    pub(crate) fn route_times(&self, method: Method, fragment: &str, body: Value, times: usize) {
        self.transport
            .route_json_times(method, fragment, 200, body, times);
    }

    /// The draft of the repository (before the published read, whose fragment it contains), the published config, and the
    /// two writes. The draft is given as Roblox answers it: the whole config after an overwrite (`whole_draft`), or only the entries
    /// a PATCH touched (`patch_draft`).
    pub(crate) fn config(&self, draft: Value, published_entries: Value) {
        self.route(Method::Get, &format!("{CONFIG}/draft"), 200, draft);
        self.route(
            Method::Get,
            CONFIG,
            200,
            json!({"entries": published_entries, "conditionalRules": {"rules": {}, "rulesOrder": []}, "metadata": {"configVersion": 3}}),
        );
        self.route(
            Method::Patch,
            &format!("{CONFIG}/draft"),
            200,
            json!({"draftHash": "h2"}),
        );
        self.route(
            Method::Put,
            &format!("{CONFIG}/draft:overwrite"),
            200,
            json!({"draftHash": "h3"}),
        );
        self.route(
            Method::Post,
            &format!("{CONFIG}/publish"),
            200,
            json!({"configVersion": 4}),
        );
    }

    /// As `config`, except that the published entries read as `before` for `n` reads and as `after` from then on (what the
    /// write left behind).
    pub(crate) fn config_then(&self, draft: Value, (before, after): (Value, Value), n: usize) {
        let body = |entries: Value| json!({"entries": entries, "conditionalRules": {"rules": {}, "rulesOrder": []}, "metadata": {"configVersion": 3}});
        // The draft reads as given for the plan's, apply's own plan's and the call's reads before it, and as the config the call left
        // behind for the read after it, before the publish.
        self.route_times(Method::Get, &format!("{CONFIG}/draft"), draft, 3);
        self.route(
            Method::Get,
            &format!("{CONFIG}/draft"),
            200,
            whole_draft("h2", &after),
        );
        self.route_times(Method::Get, CONFIG, body(before), n);
        self.route(Method::Get, CONFIG, 200, body(after));
        for (method, fragment, answer) in [
            (
                Method::Patch,
                format!("{CONFIG}/draft"),
                json!({"draftHash": "h2"}),
            ),
            (
                Method::Put,
                format!("{CONFIG}/draft:overwrite"),
                json!({"draftHash": "h3"}),
            ),
            (
                Method::Post,
                format!("{CONFIG}/publish"),
                json!({"configVersion": 4}),
            ),
        ] {
            self.route(method, &fragment, 200, answer);
        }
    }

    pub(crate) fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    /// `METHOD tail` of each request that changes something, in order.
    pub(crate) fn writes(&self) -> Vec<String> {
        self.requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .map(|r| {
                let tail = r.url.split("/universes/100").nth(1).unwrap_or(&r.url);
                format!("{} {tail}", r.method)
            })
            .collect()
    }

    pub(crate) fn body_of(&self, method: Method, containing: &str) -> Value {
        let request = self
            .requests()
            .into_iter()
            .find(|r| r.method == method && r.url.contains(containing))
            .unwrap_or_else(|| panic!("no {method} {containing}: {:?}", self.writes()));
        match request.body {
            Some(rbx_web::http::Body::Json(value)) => value,
            other => panic!("no JSON body: {other:?}"),
        }
    }

    pub(crate) fn gets(&self, containing: &str) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.method == Method::Get && r.url.contains(containing))
            .count()
    }
}

/// What `GET .../draft` answers when a draft exists: the whole config, every entry wrapped as `{"value": ...}`, the
/// rules and the hash (seen live on 2026-12-04).
pub(crate) fn whole_draft(hash: &str, entries: &Value) -> Value {
    let wrapped: Map<String, Value> = entries
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(key, value)| (key.clone(), json!({"value": value, "description": ""})))
                .collect()
        })
        .unwrap_or_default();
    json!({"entries": wrapped, "conditionalRules": {"rules": {}, "rulesOrder": []}, "draftHash": hash})
}

/// What `GET .../draft` answers when the draft was made by a PATCH: only the entries it touched, each wrapped as
/// `{"value": ..., "description": ""}`, a removal with a `null` value, and no rules (seen live on 2026-12-04).
pub(crate) fn patch_draft(hash: &str, touched: &Value) -> Value {
    let mut draft = whole_draft(hash, touched);
    draft["conditionalRules"] = Value::Null;
    draft
}

pub(crate) fn row(id: &str, state: &str) -> Value {
    json!({
        "id": id, "name": "RunningTest", "state": state, "createdTime": "2026-12-04T10:00:00Z",
        "durationSeconds": 1_209_600, "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS"
    })
}

/// What `GET .../experiments/{id}` answers for an in-game config experiment on `key`.
pub(crate) fn experiment_read(id: &str, state: &str, key: &str) -> Value {
    json!({"experiment": {
        "id": id, "name": "RunningTest", "state": state, "exposurePercent": 20,
        "durationSeconds": 1_209_600, "operationalStatus": "OPERATIONAL_STATUS_READY",
        "experimentConfiguration": {
            "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS",
            "inGameConfigExperimentConfiguration": {"variants": [
                {"variantMeta": {"label": "control", "isBaseline": true, "weight": 50, "variantId": "9001"},
                 "configEntry": {"key": key}},
                {"variantMeta": {"label": "other", "isBaseline": false, "weight": 50, "variantId": "9002"},
                 "configEntry": {"key": key, "entryValue": "2"}}
            ]}
        },
        "universeMetricConfiguration": {"goalMetric": "UNIVERSE_EXPERIMENT_METRIC_DAY_1_RETENTION"}
    }})
}

/// An experiment is running on `rolloutTest`, as Roblox lists and reads it.
pub(crate) fn running_experiment(env: &Env) {
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", RUNNING)], "total": 1}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", RUNNING, "rolloutTest"),
    );
}

pub(crate) fn no_experiment(env: &Env) {
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [], "total": 0}),
    );
}

pub(crate) fn project(entries: Value) -> Value {
    json!({"configs": {"InExperienceConfig": {"entries": entries}}})
}

pub(crate) fn state() -> State {
    let mut state = State::new();
    state.bind("configs.InExperienceConfig", "InExperienceConfig");
    state
}

pub(crate) fn sections(project: Value) -> Map<String, Value> {
    project.as_object().cloned().unwrap()
}

pub(crate) async fn run_plan(env: &Env, project: Value, state: &State) -> Plan {
    let defs = defs();
    let sections = sections(project);
    plan(
        &env.client,
        &PlanInput {
            definitions: &defs,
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

pub(crate) struct Applied {
    pub(crate) report: ApplyReport,
}

pub(crate) async fn run_apply(env: &Env, project: Value, state: State) -> Applied {
    let defs = defs();
    let sections = sections(project);
    let input = ApplyInput {
        definitions: &defs,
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
            written_at: "2026-12-04T00:00:00Z",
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
    Applied { report }
}

pub(crate) fn planned<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

pub(crate) fn result<'a>(applied: &'a Applied, address: &str) -> &'a ResourceResult {
    applied
        .report
        .resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

pub(crate) const ADDRESS: &str = "configs.InExperienceConfig";
pub(crate) const LIVE: fn() -> Value = || json!({"rolloutTest": "1", "probe": "a", "old": "x"});

// ---- decision 1: the update is the overwrite with no experiment running, and a partial one while one runs

#[tokio::test]
pub(crate) async fn with_no_experiment_running_the_update_is_the_overwrite_with_every_entry() {
    let env = Env::new("whole");
    env.config(whole_draft("h1", &LIVE()), LIVE());
    no_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert_eq!(
        config.changes[0].to, entries,
        "the plan shows the whole map"
    );
    assert!(
        config.skipped.is_empty() && config.notes.is_empty(),
        "{config:?}"
    );
    let applied = run_apply(&env, project(entries.clone()), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    assert_eq!(
        env.writes(),
        [
            "PUT /repositories/InExperienceConfig/draft:overwrite",
            "POST /repositories/InExperienceConfig/publish"
        ]
    );
    assert_eq!(
        env.body_of(Method::Put, "draft:overwrite")["entries"],
        entries
    );
    assert_eq!(
        env.gets("/draft"),
        0,
        "the draft is not read for a whole update"
    );
}

#[tokio::test]
pub(crate) async fn with_an_experiment_running_the_update_is_partial_with_only_the_changed_entries_and_the_draft_hash()
 {
    let env = Env::new("partial");
    let entries = json!({"rolloutTest": "1", "probe": "b", "fresh": 7});
    env.config_then(whole_draft("h1", &LIVE()), (LIVE(), entries.clone()), 6);
    running_experiment(&env);
    // `probe` changes, `old` is taken out of the project, `fresh` is new, `rolloutTest` (the experiment's key) is the same.
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert_eq!(
        config.changes[0].to,
        json!({"probe": "b", "fresh": 7, "old": null})
    );
    assert!(
        config.notes.iter().any(|n| n.text.contains("exp-1")),
        "{config:?}"
    );
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
    assert!(env.writes().is_empty());
    // The same case, applied: the plan's own request is what is sent.
    let applied = run_apply(&env, project(entries), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
    assert!(one.unconfirmed.is_empty(), "{:?}", one.unconfirmed);
    assert_eq!(
        env.writes(),
        [
            "PATCH /repositories/InExperienceConfig/draft",
            "POST /repositories/InExperienceConfig/publish"
        ]
    );
    assert_eq!(
        env.body_of(Method::Patch, "InExperienceConfig/draft"),
        json!({"entries": {"probe": "b", "fresh": 7, "old": null}, "draftHash": "h1"})
    );
    assert_eq!(
        env.body_of(Method::Post, "publish")["draftHash"],
        json!("h2"),
        "the publish quotes the hash the PATCH answered"
    );
}

#[tokio::test]
pub(crate) async fn a_change_to_a_key_a_running_experiment_uses_is_held_and_the_other_entries_go() {
    let env = Env::new("held");
    running_experiment(&env);
    let entries = json!({"rolloutTest": "9", "probe": "b", "old": "x"});
    // Once written, Roblox has the entry the experiment uses as it was, and the others as the project says.
    let after = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    env.config_then(whole_draft("h1", &LIVE()), (LIVE(), after), 6);
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.changes.len(), 1, "{config:?}");
    assert_eq!(config.changes[0].to, json!({"probe": "b"}));
    assert_eq!(config.skipped.len(), 1, "{:?}", config.skipped);
    let reason = &config.skipped[0].reason;
    for part in [
        "rolloutTest",
        "exp-1",
        "RunningTest",
        "until the experiment ends",
    ] {
        assert!(reason.contains(part), "{part}: {reason}");
    }
    assert!(
        config
            .notes
            .iter()
            .any(|n| n.name == "(held write)" && n.text == *reason),
        "{:?}",
        config.notes
    );
    let applied = run_apply(&env, project(entries), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Updated, "{one:?}");
    assert!(one.unconfirmed.is_empty(), "{:?}", one.unconfirmed);
    assert!(
        one.skipped.iter().any(|s| s.reason == *reason),
        "{:?}",
        one.skipped
    );
    assert_eq!(
        env.body_of(Method::Patch, "InExperienceConfig/draft")["entries"],
        json!({"probe": "b"})
    );
}

#[tokio::test]
pub(crate) async fn a_change_to_the_rules_is_held_while_an_experiment_runs() {
    let env = Env::new("rules");
    env.config(whole_draft("h1", &LIVE()), LIVE());
    running_experiment(&env);
    let project = json!({"configs": {"InExperienceConfig": {
        "entries": LIVE(),
        "conditionalRules": {"rules": {"r": {"tokens": [{"operand": "x"}]}}, "rulesOrder": ["r"]}
    }}});
    let one = run_plan(&env, project.clone(), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(config.changes.is_empty());
    assert!(
        config.skipped.iter().all(|s| s.reason.contains("exp-1")),
        "{:?}",
        config.skipped
    );
    assert!(!config.skipped.is_empty());
    let applied = run_apply(&env, project, state()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(!result(&applied, ADDRESS).skipped.is_empty());
}

#[tokio::test]
pub(crate) async fn an_experiment_the_project_does_not_manage_still_counts() {
    // The project has no `experiments` section and state binds none: the list still shows it running.
    let env = Env::new("unmanaged");
    env.config(whole_draft("h1", &LIVE()), LIVE());
    running_experiment(&env);
    let one = run_plan(
        &env,
        project(json!({"rolloutTest": "1", "probe": "b", "old": "x"})),
        &state(),
    )
    .await;
    assert_eq!(planned(&one, ADDRESS).changes[0].to, json!({"probe": "b"}));
}

// ---- decision 2: a partial update never publishes what the project did not ask for

#[tokio::test]
pub(crate) async fn a_draft_with_unpublished_changes_holds_the_update_in_the_plan_and_the_apply() {
    let env = Env::new("draft-held");
    env.config(patch_draft("h1", &json!({"colleague": "edit"})), LIVE());
    running_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::None, "{config:?}");
    assert!(
        config.skipped[0].reason.contains("not published"),
        "{:?}",
        config.skipped
    );
    assert!(config.notes.iter().any(|n| n.name == "(held write)"));
    let applied = run_apply(&env, project(entries), state()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(
        result(&applied, ADDRESS).skipped[0]
            .reason
            .contains("not published")
    );
}

#[tokio::test]
pub(crate) async fn a_draft_that_cannot_be_read_holds_the_update_too() {
    let env = Env::new("draft-unread");
    env.route(
        Method::Get,
        &format!("{CONFIG}/draft"),
        500,
        json!({"message": "down"}),
    );
    env.config(whole_draft("h1", &LIVE()), LIVE());
    running_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let one = run_plan(&env, project(entries.clone()), &state()).await;
    assert_eq!(planned(&one, ADDRESS).action, Action::None);
    run_apply(&env, project(entries), state()).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

#[tokio::test]
pub(crate) async fn a_draft_that_changed_since_the_read_is_refused_and_the_apply_says_so() {
    let env = Env::new("hash-refused");
    env.route(
        Method::Patch,
        &format!("{CONFIG}/draft"),
        409,
        json!({"message": "draft hash does not match"}),
    );
    env.config(whole_draft("h1", &LIVE()), LIVE());
    running_experiment(&env);
    let entries = json!({"rolloutTest": "1", "probe": "b", "old": "x"});
    let applied = run_apply(&env, project(entries), state()).await;
    let one = result(&applied, ADDRESS);
    assert_eq!(one.outcome, Outcome::Failed, "{one:?}");
    assert!(
        one.error.as_deref().unwrap().contains("409"),
        "{:?}",
        one.error
    );
    assert!(!applied.report.succeeded());
    assert_eq!(
        env.writes(),
        ["PATCH /repositories/InExperienceConfig/draft"],
        "no publish follows a refusal"
    );
}

// ---- decision 3: a completion goes before the config update it would collide with

pub(crate) fn greeting_variants() -> Value {
    json!([
        {"variantMeta": {"label": "control", "isBaseline": true, "weight": 50}, "configEntry": {"key": "rolloutTest"}},
        {"variantMeta": {"label": "other", "isBaseline": false, "weight": 50}, "configEntry": {"key": "rolloutTest", "entryValue": "2"}}
    ])
}

pub(crate) fn completing_project(config_value: &str) -> Value {
    json!({
        "configs": {"InExperienceConfig": {"entries": {"rolloutTest": config_value, "probe": "a", "old": "x"}}},
        "experiments": {"greeting": {
            "name": "RunningTest", "exposurePercent": 20, "durationSeconds": 1_209_600,
            "productType": "inGameConfigs", "universeGoalMetric": "day1Retention",
            "inGameConfigVariants": greeting_variants(),
            "state": "completed", "completeWith": "other"
        }}
    })
}

pub(crate) fn both_bound() -> State {
    let mut state = state();
    state.bind("experiments.greeting", "exp-1");
    state
}

/// The live run's case: the experiment completes, and the project's config holds the winner's value.
pub(crate) fn completion_routes(env: &Env) {
    // The experiment's own reads (the plan's, the guards', the winner's ID) answer running, and then, once the
    // completion is made, completed; the list says running for as long as the experiment runs.
    env.route_times(
        Method::Get,
        LIST,
        json!({"experiments": [row("exp-1", RUNNING)], "total": 1}),
        2,
    );
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", COMPLETED)], "total": 1}),
    );
    env.route_times(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        experiment_read("exp-1", RUNNING, "rolloutTest"),
        6,
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", COMPLETED, "rolloutTest"),
    );
    env.route(
        Method::Post,
        &format!("{EXPERIMENTS}/experiments/exp-1:complete"),
        200,
        json!({"operation": {"operationId": "op-c", "done": false}}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/operations/op-c"),
        200,
        json!({"operation": {"operationId": "op-c", "done": true}}),
    );
}

#[tokio::test]
pub(crate) async fn a_completion_goes_before_the_config_update_and_the_config_is_then_written_whole()
 {
    let env = Env::new("completion-first");
    // The config reads as it was for the plan's two reads, and as Roblox's own publish of the winner left it after the
    // completion (the guard before the write reads it and holds the write until it shows the winner).
    let body = |entries: Value| json!({"entries": entries, "conditionalRules": {"rules": {}, "rulesOrder": []}, "metadata": {"configVersion": 3}});
    env.route(
        Method::Get,
        &format!("{CONFIG}/draft"),
        200,
        whole_draft("h1", &LIVE()),
    );
    env.route_times(Method::Get, CONFIG, body(LIVE()), 2);
    env.route(
        Method::Get,
        CONFIG,
        200,
        body(json!({"rolloutTest": "2", "probe": "a", "old": "x"})),
    );
    env.route(
        Method::Put,
        &format!("{CONFIG}/draft:overwrite"),
        200,
        json!({"draftHash": "h3"}),
    );
    env.route(
        Method::Post,
        &format!("{CONFIG}/publish"),
        200,
        json!({"configVersion": 4}),
    );
    completion_routes(&env);
    // The project also changes `probe`, so the config is written; what Roblox published for the winner is already there.
    let mut project = completing_project("2");
    project["configs"]["InExperienceConfig"]["entries"]["probe"] = json!("b");
    let one = run_plan(&env, project.clone(), &both_bound()).await;
    let order: Vec<&str> = one.resources.iter().map(|r| r.address.as_str()).collect();
    assert_eq!(order, ["experiments.greeting", ADDRESS], "{order:?}");
    // The experiment the same plan completes is not counted: the config is planned whole, as with none running.
    let config = planned(&one, ADDRESS);
    assert_eq!(config.action, Action::Update, "{config:?}");
    assert_eq!(config.changes[0].to["rolloutTest"], json!("2"));
    assert_eq!(config.changes[0].to.as_object().unwrap().len(), 3);
    assert!(config.skipped.is_empty(), "{:?}", config.skipped);
    let applied = run_apply(&env, project, both_bound()).await;
    assert!(applied.report.succeeded(), "{:?}", applied.report.resources);
    let writes = env.writes();
    assert!(writes[0].contains("exp-1:complete"), "{writes:?}");
    assert!(
        writes[1].starts_with("PUT") && writes[1].contains("draft:overwrite"),
        "{writes:?}"
    );
    assert!(writes[2].contains("publish"), "{writes:?}");
    assert!(!writes.iter().any(|w| w.starts_with("PATCH")), "{writes:?}");
    assert_eq!(
        env.body_of(Method::Put, "draft:overwrite")["entries"],
        json!({"rolloutTest": "2", "probe": "b", "old": "x"})
    );
}

#[tokio::test]
pub(crate) async fn a_start_goes_after_the_config_update() {
    let env = Env::new("start-after");
    env.config(whole_draft("h1", &LIVE()), LIVE());
    env.route(
        Method::Get,
        LIST,
        200,
        json!({"experiments": [row("exp-1", DRAFT_STATE)], "total": 1}),
    );
    env.route(
        Method::Get,
        &format!("{EXPERIMENTS}/experiments/exp-1"),
        200,
        experiment_read("exp-1", DRAFT_STATE, "rolloutTest"),
    );
    let mut project = completing_project("2");
    project["experiments"]["greeting"]["state"] = json!("running");
    project["experiments"]["greeting"]["completeWith"] = Value::Null;
    project["experiments"]["greeting"]
        .as_object_mut()
        .unwrap()
        .remove("completeWith");
    let one = run_plan(&env, project, &both_bound()).await;
    let order: Vec<&str> = one.resources.iter().map(|r| r.address.as_str()).collect();
    assert_eq!(order, [ADDRESS, "experiments.greeting"], "{order:?}");
}
