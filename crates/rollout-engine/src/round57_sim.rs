//! A small stateful model of Roblox for round 57's tests: one config (`InExperienceConfig`) with its published state,
//! its draft and its revisions, and several experiments that each use `KEY`. It keeps what a run changes, so a test can play
//! several runs of the example job, and it lets a test change Roblox (as a person in the Creator Hub would) or answer
//! wrongly at the Nth read of the config or of the experiment list. It refuses what Roblox was seen to refuse: an overwrite
//! or a change to `KEY` while an experiment runs, and a publish with nothing to publish.
//!
//! The client is over this transport with a `FakeClock`, and nothing here opens a connection.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rbx_web::client::{Client, CookiePolicy, Credentials, Secret};
use rbx_web::http::testing::FakeClock;
use rbx_web::http::{
    Body, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rbx_web::spec::Spec;
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, apply_plan};
use crate::plan::{Plan, PlanInput};

pub(crate) const RUNNING: &str = "EXPERIMENT_STATE_RUNNING";
pub(crate) const COMPLETED: &str = "EXPERIMENT_STATE_COMPLETED";
pub(crate) const DRAFT: &str = "EXPERIMENT_STATE_DRAFT";
pub(crate) const KEY: &str = "rolloutTest";
pub(crate) const IEC: &str = "InExperienceConfig";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cfg {
    pub(crate) entries: Map<String, Value>,
    pub(crate) rules: Map<String, Value>,
    pub(crate) order: Vec<Value>,
    pub(crate) version: u64,
}

impl Cfg {
    fn same(&self, other: &Cfg) -> bool {
        self.entries == other.entries && self.rules == other.rules && self.order == other.order
    }
}

#[derive(Clone, Debug)]
enum Draft {
    Whole(Cfg),
    Patch(Map<String, Value>),
}

#[derive(Clone, Debug, Default)]
struct Repo {
    published: Option<Cfg>,
    draft: Option<(Draft, String)>,
    revisions: u64,
}

/// One experiment: its variants are (label, baseline, value at `KEY`).
#[derive(Clone, Debug)]
pub(crate) struct Exp {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) state: String,
    variants: Vec<(String, bool, Option<Value>)>,
}

impl Exp {
    pub(crate) fn new(id: &str, name: &str, state: &str, treatment: &str) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            state: state.to_owned(),
            variants: vec![
                ("control".to_owned(), true, None),
                ("other".to_owned(), false, Some(json!(treatment))),
            ],
        }
    }

    fn variant_id(&self, index: usize) -> String {
        format!("{}-v{index}", self.id)
    }

    fn variants_json(&self, with_ids: bool) -> Value {
        Value::Array(
            self.variants
                .iter()
                .enumerate()
                .map(|(i, (label, baseline, value))| {
                    let mut meta = json!({"label": label, "isBaseline": baseline, "weight": 50});
                    if with_ids {
                        meta["variantId"] = json!(self.variant_id(i));
                    }
                    let mut entry = json!({"key": KEY});
                    if let Some(v) = value {
                        entry["entryValue"] = v.clone();
                    }
                    json!({"variantMeta": meta, "configEntry": entry})
                })
                .collect(),
        )
    }

    fn body(&self) -> Value {
        json!({"experiment": {
            "id": self.id, "name": self.name, "state": self.state, "exposurePercent": 20,
            "durationSeconds": 1_209_600, "operationalStatus": "OPERATIONAL_STATUS_READY",
            "experimentConfiguration": {
                "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS",
                "inGameConfigExperimentConfiguration": {"variants": self.variants_json(true)}
            },
            "universeMetricConfiguration": {"goalMetric": "UNIVERSE_EXPERIMENT_METRIC_DAY_1_RETENTION"}
        }})
    }

    fn row(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "state": self.state, "createdTime": "2026-12-04T10:00:00Z",
            "durationSeconds": 1_209_600, "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS"
        })
    }

    /// The experiment as a project names it.
    pub(crate) fn project(&self, state: &str, complete_with: Option<&str>) -> Value {
        let mut p = json!({
            "name": self.name, "exposurePercent": 20, "durationSeconds": 1_209_600,
            "productType": "inGameConfigs", "universeGoalMetric": "day1Retention",
            "inGameConfigVariants": self.variants_json(false), "state": state,
        });
        if let Some(c) = complete_with {
            p["completeWith"] = json!(c);
        }
        p
    }
}

/// A function the model calls before it answers a read: it may change Roblox, and may answer instead.
pub(crate) type Hook = fn(&mut SimState, usize) -> Option<HttpResponse>;

/// What sees each request (its method and path) before the model answers it.
pub(crate) type Interceptor =
    Box<dyn FnMut(&Method, &str, &mut SimState) -> Option<HttpResponse> + Send>;

#[derive(Default)]
pub(crate) struct SimState {
    repos: BTreeMap<String, Repo>,
    pub(crate) exps: Vec<Exp>,
    pub(crate) writes: Vec<(Method, String, Option<Value>)>,
    hash_n: u64,
    pub(crate) unmatched: Vec<String>,
    /// The reads of the published config and of the experiment list so far (from 1), and the hooks that see each.
    pub(crate) cfg_reads: usize,
    pub(crate) on_cfg_read: Option<Hook>,
    pub(crate) list_reads: usize,
    pub(crate) on_list_read: Option<Hook>,
    /// A function that sees every request before the model does (round 58): it may change Roblox, and may answer instead.
    pub(crate) on_request: Option<Interceptor>,
}

impl SimState {
    /// A person publishes `value` at `key` in the Creator Hub.
    pub(crate) fn publish_entry(&mut self, key: &str, value: Value) {
        let r = self.repos.entry(IEC.to_owned()).or_default();
        if let Some(c) = r.published.as_mut() {
            c.entries.insert(key.to_owned(), value);
            c.version += 1;
            r.revisions += 1;
        }
    }

    /// Start counting reads and writes from now, with no hooks.
    pub(crate) fn reset(&mut self) {
        self.cfg_reads = 0;
        self.list_reads = 0;
        self.on_cfg_read = None;
        self.on_list_read = None;
        self.on_request = None;
        self.writes.clear();
    }

    fn running(&self) -> bool {
        self.exps.iter().any(|e| e.state == RUNNING)
    }

    /// The requests that wrote the config's draft whole (`draft:overwrite`).
    pub(crate) fn overwrites(&self) -> usize {
        self.writes
            .iter()
            .filter(|(m, p, _)| *m == Method::Put && p.ends_with("draft:overwrite"))
            .count()
    }

    fn handle(&mut self, request: &HttpRequest) -> HttpResponse {
        let body = match &request.body {
            Some(Body::Json(v)) => Some(v.clone()),
            _ => None,
        };
        let Some(after) = request.url.split("/universes/100/").nth(1) else {
            self.unmatched.push(request.url.clone());
            return respond(404, &json!({"message": "no route"}));
        };
        let path = after.split('?').next().unwrap_or(after).to_owned();
        if let Some(mut seen) = self.on_request.take() {
            let answer = seen(&request.method, &path, self);
            self.on_request = Some(seen);
            if let Some(answer) = answer {
                return answer;
            }
        }
        if request.method != Method::Get {
            self.writes
                .push((request.method, path.clone(), body.clone()));
        }
        let parts: Vec<&str> = path.split('/').collect();
        match (request.method, parts.as_slice()) {
            (Method::Get, ["repositories", repo]) => {
                self.cfg_reads += 1;
                if let Some(hook) = self.on_cfg_read {
                    let n = self.cfg_reads;
                    if let Some(answer) = hook(self, n) {
                        return answer;
                    }
                }
                match self.repos.get(*repo).and_then(|r| r.published.as_ref()) {
                    Some(c) => respond(200, &published_body(c)),
                    None => respond(404, &json!({"title": "Not Found", "status": 404})),
                }
            }
            (Method::Get, ["repositories", repo, "revisions"]) => {
                let r = self.repos.get(*repo).cloned().unwrap_or_default();
                if r.revisions > 0 {
                    respond(
                        200,
                        &json!({"revisions": [{"repository": repo, "revisionId": "77", "version": r.revisions, "time": "2026-12-04T10:00:00Z"}]}),
                    )
                } else {
                    respond(404, &json!({"title": "Not Found", "status": 404}))
                }
            }
            (Method::Get, ["repositories", repo, "draft"]) => {
                match self.repos.get(*repo).and_then(|r| r.draft.clone()) {
                    None => respond(
                        404,
                        &json!({"title": "Not Found", "status": 404, "detail": "No draft exists"}),
                    ),
                    Some((Draft::Whole(c), hash)) => respond(
                        200,
                        &json!({"entries": wrapped(&c.entries), "conditionalRules": {"rules": c.rules, "rulesOrder": c.order}, "draftHash": hash}),
                    ),
                    Some((Draft::Patch(m), hash)) => respond(
                        200,
                        &json!({"entries": wrapped(&m), "conditionalRules": null, "draftHash": hash}),
                    ),
                }
            }
            (Method::Delete, ["repositories", repo, "draft"]) => {
                if let Some(r) = self.repos.get_mut(*repo) {
                    r.draft = None;
                }
                respond(200, &json!({}))
            }
            (Method::Put, ["repositories", repo, "draft:overwrite"]) => {
                if self.running() {
                    return respond(
                        400,
                        &json!({"message": "Configuration is used by active experiment."}),
                    );
                }
                let b = body.unwrap_or(Value::Null);
                let cfg = Cfg {
                    entries: b
                        .get("entries")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default(),
                    rules: b
                        .pointer("/conditionalRules/rules")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default(),
                    order: b
                        .pointer("/conditionalRules/rulesOrder")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                    version: 0,
                };
                self.hash_n += 1;
                let hash = format!("h{}", self.hash_n);
                self.repos.entry((*repo).to_owned()).or_default().draft =
                    Some((Draft::Whole(cfg), hash.clone()));
                respond(200, &json!({"draftHash": hash}))
            }
            (Method::Patch, ["repositories", repo, "draft"]) => {
                let b = body.unwrap_or(Value::Null);
                let patch = b
                    .get("entries")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                if self.running() && patch.contains_key(KEY) {
                    return respond(
                        400,
                        &json!({"message": "Configuration is used by active experiment."}),
                    );
                }
                self.hash_n += 1;
                let hash = format!("h{}", self.hash_n);
                let r = self.repos.entry((*repo).to_owned()).or_default();
                let draft = match r.draft.take() {
                    None => Draft::Patch(patch),
                    Some((Draft::Patch(mut m), _)) => {
                        m.extend(patch);
                        Draft::Patch(m)
                    }
                    Some((Draft::Whole(mut c), _)) => {
                        merge_patch(&mut c.entries, &patch);
                        Draft::Whole(c)
                    }
                };
                r.draft = Some((draft, hash.clone()));
                respond(200, &json!({"draftHash": hash}))
            }
            (Method::Post, ["repositories", repo, "publish"]) => {
                let r = self.repos.entry((*repo).to_owned()).or_default();
                let Some((draft, _)) = r.draft.clone() else {
                    return respond(400, &json!({"message": "no draft"}));
                };
                let base = r.published.clone().unwrap_or(Cfg {
                    entries: Map::new(),
                    rules: Map::new(),
                    order: Vec::new(),
                    version: 0,
                });
                let mut next = match draft {
                    Draft::Whole(c) => c,
                    Draft::Patch(m) => {
                        let mut c = base.clone();
                        merge_patch(&mut c.entries, &m);
                        c
                    }
                };
                if r.published.as_ref().is_some_and(|p| p.same(&next)) {
                    return respond(
                        400,
                        &json!({"validationErrors": [{"key": "", "code": "EmptyDraft", "message": "The draft contains no changes from the current published configuration and cannot be published."}]}),
                    );
                }
                next.version = base.version + 1;
                r.published = Some(next.clone());
                r.revisions += 1;
                r.draft = None;
                respond(200, &json!({"configVersion": next.version}))
            }
            (Method::Get, ["experiments"]) => {
                self.list_reads += 1;
                if let Some(hook) = self.on_list_read {
                    let n = self.list_reads;
                    if let Some(answer) = hook(self, n) {
                        return answer;
                    }
                }
                let rows: Vec<Value> = self.exps.iter().map(Exp::row).collect();
                let n = rows.len();
                respond(200, &json!({"experiments": rows, "total": n}))
            }
            (Method::Get, ["experiments", id]) => match self.exps.iter().find(|e| e.id == *id) {
                Some(e) => respond(200, &e.body()),
                None => respond(404, &json!({"message": "not found"})),
            },
            (Method::Post, ["experiments", action]) if action.contains(':') => {
                let (id, verb) = action.split_once(':').unwrap_or((*action, ""));
                let Some(index) = self.exps.iter().position(|e| e.id == id) else {
                    return respond(404, &json!({"message": "not found"}));
                };
                match verb {
                    "complete" => {
                        let chosen = body
                            .as_ref()
                            .and_then(|b| b.get("variantId"))
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                        let e = &mut self.exps[index];
                        e.state = COMPLETED.to_owned();
                        let value = chosen.and_then(|vid| {
                            e.variants
                                .iter()
                                .enumerate()
                                .find(|(i, _)| e.variant_id(*i) == vid)
                                .and_then(|(_, (_, _, v))| v.clone())
                        });
                        if let Some(v) = value {
                            self.publish_entry(KEY, v);
                        }
                    }
                    "start" => self.exps[index].state = RUNNING.to_owned(),
                    _ => {}
                }
                respond(
                    200,
                    &json!({"operation": {"operationId": "op-c", "done": false}}),
                )
            }
            (Method::Get, ["operations", op]) => respond(
                200,
                &json!({"operation": {"operationId": op, "done": true}}),
            ),
            _ => {
                self.unmatched
                    .push(format!("{} {}", request.method, request.url));
                respond(404, &json!({"message": "no route"}))
            }
        }
    }
}

pub(crate) fn respond(status: u16, body: &Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: serde_json::to_vec(body).unwrap_or_default(),
    }
}

fn published_body(c: &Cfg) -> Value {
    let rules = if c.rules.is_empty() && c.order.is_empty() {
        Value::Null
    } else {
        json!({"rules": c.rules, "rulesOrder": c.order})
    };
    json!({"metadata": {"configVersion": c.version}, "entries": c.entries, "conditionalRules": rules})
}

fn wrapped(entries: &Map<String, Value>) -> Value {
    Value::Object(
        entries
            .iter()
            .map(|(k, v)| (k.clone(), json!({"value": v, "description": ""})))
            .collect(),
    )
}

fn merge_patch(entries: &mut Map<String, Value>, patch: &Map<String, Value>) {
    for (k, v) in patch {
        if v.is_null() {
            entries.remove(k);
        } else {
            entries.insert(k.clone(), v.clone());
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Sim(pub(crate) Arc<Mutex<SimState>>);

impl Sim {
    /// Change the model: what a person does in the Creator Hub between two requests.
    pub(crate) fn with<R>(&self, change: impl FnOnce(&mut SimState) -> R) -> R {
        change(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub(crate) fn entries(&self) -> Map<String, Value> {
        self.with(|s| {
            s.repos
                .get(IEC)
                .and_then(|r| r.published.as_ref())
                .map(|c| c.entries.clone())
                .unwrap_or_default()
        })
    }

    /// The whole writes of the config's draft made since the last `reset`.
    pub(crate) fn overwrites(&self) -> usize {
        self.with(|s| s.overwrites())
    }

    pub(crate) fn key(&self) -> Option<Value> {
        self.entries().get(KEY).cloned()
    }

    pub(crate) fn rules(&self) -> Map<String, Value> {
        self.with(|s| {
            s.repos
                .get(IEC)
                .and_then(|r| r.published.as_ref())
                .map(|c| c.rules.clone())
                .unwrap_or_default()
        })
    }
}

impl Transport for Sim {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Ok(state.handle(request))
    }
}

pub(crate) type SimClient = Client<Sim, FakeClock>;

fn spec() -> Arc<Spec> {
    static SPEC: OnceLock<Arc<Spec>> = OnceLock::new();
    SPEC.get_or_init(|| Arc::new(Spec::embedded().expect("embedded spec")))
        .clone()
}

fn defs() -> Vec<Definition> {
    static DEFS: OnceLock<Vec<Definition>> = OnceLock::new();
    DEFS.get_or_init(crate::round43_tests::defs).clone()
}

fn credentials() -> Credentials {
    Credentials {
        api_key: Some(Secret::new("sk-test-key-123456")),
        cookie: None,
        ..rollout_web::no_credentials()
    }
}

/// A client that does not retry: every answer is the one the model gave.
pub(crate) fn client(sim: &Sim) -> SimClient {
    let policy = RetryPolicy {
        max_attempts: 1,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        max_retry_after: Duration::ZERO,
    };
    let sender = Sender::new(sim.clone(), FakeClock::new(), policy);
    Client::new(spec(), sender, credentials()).with_cookie_policy(CookiePolicy::Allow)
}

/// A client with the CLI's retry policy: a 429 waits on the fake clock and is tried again.
pub(crate) fn retrying_client(sim: &Sim) -> SimClient {
    let sender = Sender::new(sim.clone(), FakeClock::new(), RetryPolicy::default());
    Client::new(spec(), sender, credentials()).with_cookie_policy(CookiePolicy::Allow)
}

fn project_dir() -> std::path::PathBuf {
    static DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
    DIR.get_or_init(|| crate::round43_tests::dir("r57")).clone()
}

pub(crate) async fn plan_of(client: &SimClient, project: &Value, st: &State) -> Plan {
    let defs = defs();
    let sections = project.as_object().cloned().unwrap_or_default();
    let dir = project_dir();
    let input = PlanInput {
        definitions: &defs,
        sections: &sections,
        state: st,
        universe: "100",
        project_dir: &dir,
        other_tables: &[],
        unknown_tables: &[],
    };
    match crate::testing::plan(client, &input).await {
        Ok(plan) => plan,
        Err(e) => panic!("the plan failed: {e}"),
    }
}

pub(crate) async fn apply_of(
    client: &SimClient,
    project: &Value,
    planned: &Plan,
    st: &mut State,
) -> ApplyReport {
    let defs = defs();
    let sections = project.as_object().cloned().unwrap_or_default();
    let dir = project_dir();
    let input = ApplyInput {
        definitions: &defs,
        sections: &sections,
        universe: "100",
        project_dir: &dir,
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
    let mut version = None;
    match apply_plan(client, &input, planned, st, &mut version, &store).await {
        Ok(report) => report,
        Err(e) => panic!("the apply failed: {e}"),
    }
}

/// A config with the rule `r1`, holding `entries`.
pub(crate) fn iec(entries: Value) -> Cfg {
    Cfg {
        entries: entries.as_object().cloned().unwrap_or_default(),
        rules: json!({"r1": {"tokens": [{"operand": "x"}]}})
            .as_object()
            .cloned()
            .unwrap_or_default(),
        order: vec![json!("r1")],
        version: 30,
    }
}

pub(crate) fn sim_with(cfg: Cfg, exps: Vec<Exp>) -> Sim {
    let mut s = SimState::default();
    s.repos.insert(
        IEC.to_owned(),
        Repo {
            published: Some(cfg),
            draft: None,
            revisions: 4,
        },
    );
    s.exps = exps;
    Sim(Arc::new(Mutex::new(s)))
}

/// A state that has bound the config and each experiment (label, ID).
pub(crate) fn bound(experiments: &[(&str, &str)]) -> State {
    let mut st = State::new();
    st.bind("configs.InExperienceConfig", IEC);
    for (label, id) in experiments {
        st.bind(&format!("experiments.{label}"), id);
    }
    st
}

/// What the plan says, for a failed assertion.
pub(crate) fn describe(plan: &Plan) -> String {
    plan.resources
        .iter()
        .map(|r| {
            format!(
                "{} {:?} changes {:?} notes {:?}",
                r.address,
                r.action,
                r.changes.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
                r.notes
                    .iter()
                    .map(|n| format!("{}: {}", n.name, n.text))
                    .collect::<Vec<_>>()
            )
        })
        .collect::<Vec<_>>()
        .join("\n    ")
}

/// What an apply did, for a failed assertion.
pub(crate) fn report_of(report: &ApplyReport) -> String {
    format!(
        "succeeded {}: {:?}",
        report.succeeded(),
        report
            .resources
            .iter()
            .map(|r| (
                r.address.clone(),
                r.outcome,
                r.written.clone(),
                r.skipped
                    .iter()
                    .map(|k| format!("{}: {}", k.name, k.reason))
                    .collect::<Vec<_>>(),
            ))
            .collect::<Vec<_>>()
    )
}
