//! Tests for a secret's value through the engine: the value is named by an environment variable,
//! sealed to the experience's public key when its call is built, sent when the secret is created
//! and afterwards only on `--rewrite`, and shown nowhere.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock` and every store is a memory store:
//! nothing here can open a connection. Each test asserts every request that is not a GET, and that
//! no request fell outside the routes. Each test uses a directory of its own.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use crypto_box::SecretKey;
use crypto_box::aead::OsRng;
use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{MemoryStore, State};
use serde_json::{Map, Value, json};

use crate::apply::{
    ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply_plan_with, apply_with,
};
use crate::import::{ImportInput, ImportOptions, ImportResult, import};
use crate::plan::{Action, Plan, PlanInput};
use crate::reader::EngineError;
use crate::seal::Sealing;
use crate::testing::{RoutedClient, definition, plan_with, routed_client};

/// What the variable holds in these tests: distinctive, so a leak is easy to see.
const PLAINTEXT: &str = "https://discord.example/api/webhooks/distinctive-plaintext-4217";
const ADDRESS: &str = "secrets.DISCORD_WEBHOOK";

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-secret-tests")
        .join(unique);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
    dir: PathBuf,
    /// The experience's key pair: the test opens what was sealed with it.
    secret_key: SecretKey,
    secret: Definition,
}

impl Env {
    fn new(name: &str) -> Self {
        let (client, transport) = routed_client();
        let secret_key = SecretKey::generate(&mut OsRng);
        let env = Self {
            client,
            transport,
            dir: dir(name),
            secret_key,
            secret: definition("secret"),
        };
        // The more specific route first: the first route that matches answers.
        let public = STANDARD.encode(env.secret_key.public_key().as_bytes());
        env.route(
            Method::Get,
            "/secrets/public-key",
            200,
            json!({"secret": public, "key_id": "key-1"}),
        );
        env
    }

    fn route(&self, method: Method, fragment: &str, status: u16, body: Value) {
        self.transport.route_json(method, fragment, status, body);
    }

    fn route_times(&self, method: Method, fragment: &str, status: u16, body: Value, times: usize) {
        self.transport
            .route_json_times(method, fragment, status, body, times);
    }

    /// Roblox lists these secrets (an ID and a domain each).
    fn list(&self, secrets: &[(&str, &str)], times: usize) {
        let items: Vec<Value> = secrets
            .iter()
            .map(|(id, domain)| json!({"id": id, "domain": domain, "key_id": "key-0"}))
            .collect();
        self.route_times(
            Method::Get,
            "/secrets",
            200,
            json!({"secrets": items, "nextPageCursor": null}),
            times,
        );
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

    fn key_reads(&self) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.method == Method::Get && r.url.contains("/secrets/public-key"))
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

    /// What the secret key opens from a sealed value.
    fn open(&self, sealed: &Value) -> String {
        let bytes = STANDARD.decode(sealed.as_str().unwrap()).unwrap();
        String::from_utf8(self.secret_key.unseal(&bytes).unwrap()).unwrap()
    }
}

fn body_of(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

/// The names in a JSON object, sorted.
fn keys_of(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

fn project(domain: Option<&str>) -> Map<String, Value> {
    let mut properties = json!({"value": {"env": "DISCORD"}});
    if let Some(domain) = domain {
        properties["domain"] = json!(domain);
    }
    json!({"secrets": {"DISCORD_WEBHOOK": properties}})
        .as_object()
        .cloned()
        .unwrap()
}

/// A lookup that knows the given variables.
fn variables(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |name| map.get(name).cloned()
}

async fn run_plan(
    env: &Env,
    sections: &Map<String, Value>,
    lookup: &dyn Fn(&str) -> Option<String>,
    rewrite: &[&str],
) -> Result<Plan, EngineError> {
    let rewrite: Vec<String> = rewrite.iter().map(|r| (*r).to_owned()).collect();
    plan_with(
        &env.client,
        &PlanInput {
            definitions: std::slice::from_ref(&env.secret),
            sections,
            state: &State::new(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
        &Sealing {
            env: lookup,
            rewrite: &rewrite,
        },
    )
    .await
}

struct Applied {
    report: ApplyReport,
    state: State,
}

fn apply_input<'a>(env: &'a Env, sections: &'a Map<String, Value>) -> ApplyInput<'a> {
    ApplyInput {
        definitions: std::slice::from_ref(&env.secret),
        sections,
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
    }
}

async fn run_apply(
    env: &Env,
    sections: &Map<String, Value>,
    lookup: &dyn Fn(&str) -> Option<String>,
    rewrite: &[&str],
) -> Applied {
    let rewrite: Vec<String> = rewrite.iter().map(|r| (*r).to_owned()).collect();
    let mut state = State::new();
    let mut version = None;
    let report = apply_with(
        &env.client,
        &apply_input(env, sections),
        &mut state,
        &mut version,
        &MemoryStore::new(),
        &Sealing {
            env: lookup,
            rewrite: &rewrite,
        },
    )
    .await
    .unwrap();
    Applied { report, state }
}

fn result(applied: &Applied) -> &ResourceResult {
    applied
        .report
        .resources
        .iter()
        .find(|r| r.address == ADDRESS)
        .unwrap()
}

/// Neither the plaintext nor its base64 is in any of these.
fn assert_no_leak(what: &str, texts: &[String]) {
    let encoded = STANDARD.encode(PLAINTEXT);
    for text in texts {
        assert!(
            !text.contains(PLAINTEXT) && !text.contains(&encoded),
            "{what} holds the value: {text}"
        );
    }
}

fn plan_texts(plan: &Plan) -> Vec<String> {
    vec![
        format!("{plan:?}"),
        plan.to_json().to_string(),
        serde_json::to_string_pretty(&plan.to_json()).unwrap(),
    ]
}

fn applied_texts(applied: &Applied) -> Vec<String> {
    vec![
        format!("{:?}", applied.report),
        applied.report.to_json().to_string(),
        format!("{:?}", applied.state),
        applied.state.to_json_string(),
    ]
}

// ------------------------------------------------------------------------------ creating

#[tokio::test]
async fn a_new_secret_is_created_with_a_sealed_value_and_the_key_id() {
    let env = Env::new("create");
    env.list(&[], 1);
    env.list(&[("DISCORD_WEBHOOK", "discord.com")], 1);
    env.route(
        Method::Post,
        "/secrets",
        200,
        json!({"id": "DISCORD_WEBHOOK", "domain": "discord.com", "key_id": "key-1"}),
    );
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);

    let applied = run_apply(&env, &project(Some("discord.com")), &lookup, &[]).await;

    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].method, Method::Post);
    assert!(
        writes[0].url.ends_with("/universes/100/secrets"),
        "{}",
        writes[0].url
    );
    let body = body_of(&writes[0]);
    assert_eq!(keys_of(body), ["domain", "id", "key_id", "secret"]);
    assert_eq!(body["id"], "DISCORD_WEBHOOK");
    assert_eq!(body["domain"], "discord.com");
    assert_eq!(body["key_id"], "key-1");
    assert_eq!(env.open(&body["secret"]), PLAINTEXT);
    assert_eq!(env.key_reads(), 1);
    env.assert_matched();

    let created = result(&applied);
    assert_eq!(created.outcome, Outcome::Created);
    assert_eq!(created.id.as_deref(), Some("DISCORD_WEBHOOK"));
    // Written, and never unconfirmed: there is nothing to read the value back with.
    assert!(created.written.contains(&"value".to_owned()), "{created:?}");
    assert!(created.unconfirmed.is_empty(), "{created:?}");
    assert!(created.skipped.is_empty(), "{created:?}");
    assert!(applied.state.resource(ADDRESS).is_some());
    assert_no_leak("the apply", &applied_texts(&applied));
}

#[tokio::test]
async fn the_plan_of_a_create_names_the_variable_and_holds_no_value() {
    let env = Env::new("create-plan");
    env.list(&[], 1);
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);

    let planned = run_plan(&env, &project(Some("discord.com")), &lookup, &[])
        .await
        .unwrap();

    let secret = &planned.resources[0];
    assert_eq!(secret.address, ADDRESS);
    assert_eq!(secret.action, Action::Create);
    let value = secret.changes.iter().find(|c| c.name == "value").unwrap();
    assert_eq!(value.to, json!({"env": "DISCORD"}));
    assert_eq!(value.from, None);
    assert!(env.writes().is_empty());
    assert_no_leak("the plan", &plan_texts(&planned));
    let json = planned.to_json().to_string();
    assert!(json.contains("DISCORD"), "{json}");
}

#[tokio::test]
async fn a_create_whose_variable_is_not_set_is_skipped_and_sends_nothing() {
    for lookup in [variables(&[]), variables(&[("DISCORD", "")])] {
        let env = Env::new("create-unset");
        env.list(&[], 1);

        let applied = run_apply(&env, &project(Some("discord.com")), &lookup, &[]).await;

        let secret = result(&applied);
        assert_eq!(secret.outcome, Outcome::Unchanged);
        assert_eq!(secret.skipped.len(), 1, "{secret:?}");
        assert_eq!(secret.skipped[0].name, "value");
        assert_eq!(
            secret.skipped[0].reason,
            "the environment variable DISCORD is not set"
        );
        assert!(env.writes().is_empty());
        assert_eq!(env.key_reads(), 0);
        env.assert_matched();
    }
}

#[tokio::test]
async fn a_secret_cannot_be_created_without_a_value_in_the_project() {
    let env = Env::new("create-novalue");
    env.list(&[], 1);
    let sections = json!({"secrets": {"DISCORD_WEBHOOK": {"domain": "discord.com"}}})
        .as_object()
        .cloned()
        .unwrap();

    let planned = run_plan(&env, &sections, &variables(&[]), &[])
        .await
        .unwrap();

    let secret = &planned.resources[0];
    assert_eq!(secret.action, Action::None);
    assert_eq!(secret.skipped.len(), 1);
    assert_eq!(secret.skipped[0].name, "value");
    assert_eq!(
        secret.skipped[0].reason,
        "a secret cannot be created without it: set secrets.DISCORD_WEBHOOK.value"
    );
}

#[tokio::test]
async fn the_variable_is_read_when_the_call_is_built_and_not_before() {
    // The plan saw the variable; by the time apply builds the call it is gone, so nothing is sent.
    let env = Env::new("create-late");
    env.list(&[], 2);
    let sections = project(Some("discord.com"));
    let set = variables(&[("DISCORD", PLAINTEXT)]);
    let planned = run_plan(&env, &sections, &set, &[]).await.unwrap();
    assert_eq!(planned.resources[0].action, Action::Create);

    let mut state = State::new();
    let mut version = None;
    let report = apply_plan_with(
        &env.client,
        &apply_input(&env, &sections),
        &planned,
        &mut state,
        &mut version,
        &MemoryStore::new(),
        &Sealing {
            env: &variables(&[]),
            rewrite: &[],
        },
    )
    .await
    .unwrap();

    assert!(env.writes().is_empty());
    let secret = &report.resources[0];
    assert_eq!(secret.outcome, Outcome::Skipped);
    assert_eq!(
        secret.skipped[0].reason,
        "the environment variable DISCORD is not set"
    );
    env.assert_matched();
}

// ------------------------------------------------------------------------------ updating

#[tokio::test]
async fn a_changed_domain_is_one_patch_that_carries_the_value_and_the_key_id() {
    let env = Env::new("domain");
    env.list(&[("DISCORD_WEBHOOK", "old.example")], 2);
    env.list(&[("DISCORD_WEBHOOK", "discord.com")], 1);
    env.route(
        Method::Patch,
        "/secrets/DISCORD_WEBHOOK",
        200,
        json!({"id": "DISCORD_WEBHOOK", "domain": "discord.com"}),
    );
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);
    let sections = project(Some("discord.com"));

    // The plan lists the value under the change, as its variable and never as its content.
    let planned = run_plan(&env, &sections, &lookup, &[]).await.unwrap();
    let found = &planned.resources[0];
    assert_eq!(found.changes.len(), 1, "{found:?}");
    assert_eq!(found.changes[0].name, "domain");
    let along = crate::sent_values(&env.secret, found);
    assert_eq!(along.len(), 1);
    assert_eq!(along[0].1.len(), 1);
    assert_eq!(along[0].1[0].name, "value");
    assert_eq!(along[0].1[0].value, json!({"env": "DISCORD"}));
    assert_eq!(along[0].1[0].from, crate::Origin::Environment);
    assert_no_leak("the plan", &plan_texts(&planned));
    // The plan has not asked for the key: it is read before the first write.
    assert_eq!(env.key_reads(), 0);

    let applied = run_apply(&env, &sections, &lookup, &[]).await;

    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].method, Method::Patch);
    let body = body_of(&writes[0]);
    assert_eq!(keys_of(body), ["domain", "key_id", "secret"]);
    assert_eq!(body["domain"], "discord.com");
    assert_eq!(body["key_id"], "key-1");
    assert_eq!(env.open(&body["secret"]), PLAINTEXT);
    assert_eq!(env.key_reads(), 1);
    env.assert_matched();
    let updated = result(&applied);
    assert_eq!(updated.outcome, Outcome::Updated);
    assert_no_leak("the apply", &applied_texts(&applied));
}

#[tokio::test]
async fn a_changed_domain_with_its_variable_unset_is_skipped_and_sends_nothing() {
    let env = Env::new("domain-unset");
    env.list(&[("DISCORD_WEBHOOK", "old.example")], 2);
    let sections = project(Some("discord.com"));
    let planned = run_plan(&env, &sections, &variables(&[]), &[])
        .await
        .unwrap();
    let found = &planned.resources[0];
    assert!(found.changes.is_empty(), "{found:?}");
    assert_eq!(found.skipped.len(), 1, "{found:?}");
    assert_eq!(
        found.skipped[0].reason,
        "value must be sent with it, and the environment variable DISCORD is not set"
    );
    let _ = run_apply(&env, &sections, &variables(&[]), &[]).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert_eq!(
        env.key_reads(),
        0,
        "no public key is read for a change that is skipped"
    );
    env.assert_matched();
}

#[tokio::test]
async fn a_changed_domain_when_the_project_does_not_set_the_value_is_skipped() {
    let env = Env::new("domain-no-value");
    env.list(&[("DISCORD_WEBHOOK", "old.example")], 2);
    let sections = json!({"secrets": {"DISCORD_WEBHOOK": {"domain": "discord.com"}}})
        .as_object()
        .cloned()
        .unwrap();
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);
    let planned = run_plan(&env, &sections, &lookup, &[]).await.unwrap();
    let found = &planned.resources[0];
    assert!(found.changes.is_empty(), "{found:?}");
    assert_eq!(
        found.skipped[0].reason,
        "value must be sent with it: set secrets.DISCORD_WEBHOOK.value"
    );
    let _ = run_apply(&env, &sections, &lookup, &[]).await;
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

#[tokio::test]
async fn an_existing_value_is_never_shown_as_a_change_or_sent_without_rewrite() {
    let env = Env::new("quiet");
    env.list(&[("DISCORD_WEBHOOK", "discord.com")], 1);
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);

    let planned = run_plan(&env, &project(Some("discord.com")), &lookup, &[])
        .await
        .unwrap();

    let secret = &planned.resources[0];
    assert_eq!(secret.action, Action::None);
    assert!(secret.changes.is_empty());
    assert!(secret.skipped.is_empty());
    assert!(!planned.has_changes());
    assert_eq!(env.key_reads(), 0);
}

#[tokio::test]
async fn a_rewrite_sends_the_value_and_the_key_id_in_one_patch() {
    let env = Env::new("rewrite");
    env.list(&[("DISCORD_WEBHOOK", "discord.com")], 2);
    env.route(
        Method::Patch,
        "/secrets/DISCORD_WEBHOOK",
        200,
        json!({"id": "DISCORD_WEBHOOK", "domain": "discord.com"}),
    );
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);
    let sections = project(Some("discord.com"));

    let planned = run_plan(&env, &sections, &lookup, &["secrets.DISCORD_WEBHOOK.value"])
        .await
        .unwrap();
    let secret = &planned.resources[0];
    assert_eq!(secret.action, Action::Update);
    assert_eq!(secret.changes.len(), 1);
    assert_eq!(secret.changes[0].name, "value");
    assert_eq!(secret.changes[0].to, json!({"env": "DISCORD"}));
    assert_eq!(
        secret.changes[0].note.as_deref(),
        Some("sent again because of --rewrite")
    );
    assert_no_leak("the plan", &plan_texts(&planned));

    let applied = run_apply(&env, &sections, &lookup, &["secrets.DISCORD_WEBHOOK.value"]).await;

    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].method, Method::Patch);
    let body = body_of(&writes[0]);
    assert_eq!(keys_of(body), ["key_id", "secret"]);
    assert_eq!(body["key_id"], "key-1");
    assert_eq!(env.open(&body["secret"]), PLAINTEXT);
    env.assert_matched();
    let updated = result(&applied);
    assert_eq!(updated.outcome, Outcome::Updated);
    assert_eq!(updated.written, ["value"]);
    assert!(updated.unconfirmed.is_empty(), "{updated:?}");
    assert_no_leak("the apply", &applied_texts(&applied));
}

#[tokio::test]
async fn a_rewrite_and_a_changed_domain_are_one_patch() {
    let env = Env::new("both");
    env.list(&[("DISCORD_WEBHOOK", "old.example")], 2);
    env.route(
        Method::Patch,
        "/secrets/DISCORD_WEBHOOK",
        200,
        json!({"id": "DISCORD_WEBHOOK"}),
    );
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);

    let applied = run_apply(
        &env,
        &project(Some("discord.com")),
        &lookup,
        &["secrets.DISCORD_WEBHOOK.value"],
    )
    .await;

    let writes = env.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(keys_of(body_of(&writes[0])), ["domain", "key_id", "secret"]);
    assert_eq!(result(&applied).outcome, Outcome::Updated);
    assert_no_leak("the apply", &applied_texts(&applied));
}

#[tokio::test]
async fn a_rewrite_without_its_variable_is_skipped_and_sends_nothing() {
    let env = Env::new("rewrite-unset");
    env.list(&[("DISCORD_WEBHOOK", "discord.com")], 1);

    let applied = run_apply(
        &env,
        &project(Some("discord.com")),
        &variables(&[]),
        &["secrets.DISCORD_WEBHOOK.value"],
    )
    .await;

    let secret = result(&applied);
    assert_eq!(secret.outcome, Outcome::Unchanged);
    assert_eq!(secret.skipped.len(), 1, "{secret:?}");
    assert_eq!(secret.skipped[0].name, "value");
    assert_eq!(
        secret.skipped[0].reason,
        "the environment variable DISCORD is not set"
    );
    assert!(env.writes().is_empty());
    env.assert_matched();
}

// ------------------------------------------------------------------------------ misuse

fn usage(error: EngineError) -> String {
    match error {
        EngineError::Usage { message } => message,
        other => panic!("expected a usage error, found {other:?}"),
    }
}

#[tokio::test]
async fn a_rewrite_that_names_nothing_real_is_a_usage_error_that_says_which() {
    let sections = project(Some("discord.com"));
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);
    for (argument, expected) in [
        (
            "secrets.OTHER.value",
            "--rewrite secrets.OTHER.value: no item of that name is in rollout.yml",
        ),
        (
            "tokens.DISCORD_WEBHOOK.value",
            "--rewrite tokens.DISCORD_WEBHOOK.value: write <section>.<label>.<property>",
        ),
        (
            "secrets.DISCORD_WEBHOOK.nothing",
            "--rewrite secrets.DISCORD_WEBHOOK.nothing: a secret has no property `nothing`",
        ),
        (
            "secrets.DISCORD_WEBHOOK.domain",
            "--rewrite secrets.DISCORD_WEBHOOK.domain: `domain` is not a sealed property",
        ),
    ] {
        let env = Env::new("misuse");
        env.list(&[("DISCORD_WEBHOOK", "discord.com")], 1);
        let message = usage(
            run_plan(&env, &sections, &lookup, &[argument])
                .await
                .unwrap_err(),
        );
        assert!(message.starts_with(expected), "{message}");
        assert!(env.writes().is_empty());
    }
}

#[tokio::test]
async fn a_rewrite_of_a_value_the_project_does_not_set_is_a_usage_error() {
    let env = Env::new("misuse-unset");
    let sections = json!({"secrets": {"DISCORD_WEBHOOK": {"domain": "discord.com"}}})
        .as_object()
        .cloned()
        .unwrap();
    let message = usage(
        run_plan(
            &env,
            &sections,
            &variables(&[]),
            &["secrets.DISCORD_WEBHOOK.value"],
        )
        .await
        .unwrap_err(),
    );
    assert!(
        message.contains("rollout.yml does not set secrets.DISCORD_WEBHOOK.value"),
        "{message}"
    );
}

#[tokio::test]
async fn a_rewrite_of_a_secret_that_does_not_exist_yet_is_a_usage_error() {
    let env = Env::new("misuse-new");
    env.list(&[], 1);
    let message = usage(
        run_plan(
            &env,
            &project(Some("discord.com")),
            &variables(&[("DISCORD", PLAINTEXT)]),
            &["secrets.DISCORD_WEBHOOK.value"],
        )
        .await
        .unwrap_err(),
    );
    assert!(
        message.contains("secrets.DISCORD_WEBHOOK does not exist on Roblox yet"),
        "{message}"
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn a_literal_value_is_an_error_at_its_location_before_anything_is_read() {
    let env = Env::new("literal");
    let sections = json!({"secrets": {"DISCORD_WEBHOOK": {"value": PLAINTEXT}}})
        .as_object()
        .cloned()
        .unwrap();

    let error = run_plan(&env, &sections, &variables(&[]), &[])
        .await
        .unwrap_err();

    let EngineError::Invalid { location, message } = &error else {
        panic!("expected an invalid project, found {error:?}");
    };
    assert_eq!(location, "secrets.DISCORD_WEBHOOK.value");
    assert_eq!(
        message,
        "a secret's value is not written in rollout.yml; name an environment variable: value: { env: NAME }"
    );
    assert!(env.requests().is_empty());
    assert_no_leak("the error", &[format!("{error:?}"), error.to_string()]);
}

// ------------------------------------------------------------------------------ failures

#[tokio::test]
async fn a_key_roblox_refuses_fails_the_create_with_its_message_and_says_to_plan_again() {
    let env = Env::new("rotated");
    env.list(&[], 1);
    env.route(
        Method::Post,
        "/secrets",
        400,
        json!({"message": "the key_id is no longer valid"}),
    );
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);

    let applied = run_apply(&env, &project(Some("discord.com")), &lookup, &[]).await;

    let secret = result(&applied);
    assert_eq!(secret.outcome, Outcome::Failed);
    let error = secret.error.as_deref().unwrap();
    assert!(error.contains("the key_id is no longer valid"), "{error}");
    assert!(error.contains("run rollout plan again"), "{error}");
    assert_eq!(env.writes().len(), 1);
    assert_no_leak("the apply", &applied_texts(&applied));
}

#[tokio::test]
async fn a_public_key_that_is_not_thirty_two_bytes_fails_the_call_without_echoing_it() {
    let (client, transport) = routed_client();
    let short = STANDARD.encode([9u8; 31]);
    transport.route_json(
        Method::Get,
        "/secrets/public-key",
        200,
        json!({"secret": short, "key_id": "key-1"}),
    );
    let env = Env {
        client,
        transport,
        dir: dir("shortkey"),
        secret_key: SecretKey::generate(&mut OsRng),
        secret: definition("secret"),
    };
    env.list(&[], 1);
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);

    let applied = run_apply(&env, &project(Some("discord.com")), &lookup, &[]).await;

    let secret = result(&applied);
    assert_eq!(secret.outcome, Outcome::Failed);
    let error = secret.error.as_deref().unwrap();
    assert!(
        error.contains("the public key Roblox returned is not a 32-byte key"),
        "{error}"
    );
    assert!(!error.contains(&short), "{error}");
    assert!(env.writes().is_empty());
    assert_no_leak("the apply", &applied_texts(&applied));
}

// ------------------------------------------------------------------------------ import

async fn import_secrets(env: &Env) -> ImportResult {
    import(
        &env.client,
        &ImportInput {
            definitions: std::slice::from_ref(&env.secret),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            state: &State::new(),
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn import_brings_the_domain_and_never_a_value_and_says_so() {
    let env = Env::new("import");
    env.list(&[("DISCORD_WEBHOOK", "discord.com")], 1);

    let imported = import_secrets(&env).await;

    assert_eq!(
        imported.sections["secrets"],
        json!({"DISCORD_WEBHOOK": {"domain": "discord.com"}})
    );
    let notes: Vec<_> = imported
        .skipped
        .iter()
        .filter(|s| s.address == "secrets" && s.property.is_none())
        .collect();
    assert_eq!(notes.len(), 1, "{:?}", imported.skipped);
    assert_eq!(
        notes[0].reason,
        "values cannot be read; add value: { env: NAME } to create or rewrite one"
    );
    // The value is not a skipped property of the secret either: there is nothing to say of it.
    assert!(
        imported
            .skipped
            .iter()
            .all(|s| s.property.as_deref() != Some("value")),
        "{:?}",
        imported.skipped
    );
    assert_eq!(env.key_reads(), 0);
    assert!(env.writes().is_empty());
    env.assert_matched();
}

// ------------------------------------------------------------------ round 8: lists read whole

#[tokio::test]
async fn a_secret_on_a_page_after_an_empty_page_is_found_and_no_create_is_planned() {
    let env = Env::new("later-page");
    let secret = |id: &str| json!({"id": id, "domain": "discord.com", "key_id": "key-1"});
    env.route(
        Method::Get,
        "cursor=c2",
        200,
        json!({"secrets": [secret("DISCORD_WEBHOOK")], "nextPageCursor": null}),
    );
    env.route(
        Method::Get,
        "cursor=c1",
        200,
        json!({"secrets": [], "nextPageCursor": "c2"}),
    );
    env.route(
        Method::Get,
        "/secrets",
        200,
        json!({"secrets": [], "nextPageCursor": "c1"}),
    );
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);
    let planned = run_plan(&env, &project(Some("discord.com")), &lookup, &[])
        .await
        .unwrap();
    assert_ne!(planned.resources[0].action, Action::Create, "{planned:?}");
    let pages = env
        .requests()
        .iter()
        .filter(|r| r.method == Method::Get && !r.url.contains("public-key"))
        .count();
    assert_eq!(pages, 3);
}

#[tokio::test]
async fn a_list_with_an_unreadable_cursor_plans_no_create_for_a_named_secret() {
    let env = Env::new("bad-cursor");
    env.route(
        Method::Get,
        "/secrets",
        200,
        json!({"secrets": [{"id": "OTHER", "domain": "x.com"}], "nextPageCursor": {"token": "page2"}}),
    );
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);
    let planned = run_plan(&env, &project(Some("discord.com")), &lookup, &[])
        .await
        .unwrap();
    assert_ne!(planned.resources[0].action, Action::Create, "{planned:?}");
    assert!(
        planned.resources[0]
            .skipped
            .iter()
            .any(|s| s.reason.contains("next-page cursor")),
        "{planned:?}"
    );
}

#[tokio::test]
async fn a_list_read_only_in_part_is_not_proof_that_a_named_secret_is_absent() {
    for (name, page) in [
        // A row whose ID cannot be read might be the secret.
        (
            "unreadable-id",
            json!({"secrets": [{"id": {"x": 1}, "domain": "discord.com"}], "nextPageCursor": null}),
        ),
    ] {
        let env = Env::new(&format!("partial-{name}"));
        env.route(Method::Get, "/secrets", 200, page);
        let lookup = variables(&[("DISCORD", PLAINTEXT)]);
        let planned = run_plan(&env, &project(Some("discord.com")), &lookup, &[])
            .await
            .unwrap();
        assert_ne!(
            planned.resources[0].action,
            Action::Create,
            "{name}: {planned:?}"
        );
    }
}

// ------------------------------------------------------------------ round 9: a list that never ends

/// Ten secrets that are not the project's, with a cursor: the spec's default page size.
fn first_page(next: Value) -> Value {
    let rows: Vec<Value> = (1..=10)
        .map(|n| json!({"id": format!("OTHER{n}"), "domain": "x.example", "key_id": "key-0"}))
        .collect();
    json!({"secrets": rows, "nextPageCursor": next})
}

#[tokio::test]
async fn a_cursor_answered_with_the_first_page_again_plans_no_create_for_a_named_secret() {
    // The server ignores the cursor (a renamed parameter, say): every request gets page one and the
    // same next cursor, and the project's secret is on a page it never gives. That is not a list
    // read whole, so the secret is not taken to be absent, and nothing is created.
    let env = Env::new("first-page-again");
    env.route(Method::Get, "/secrets", 200, first_page(json!("c1")));
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);
    let planned = run_plan(&env, &project(Some("discord.com")), &lookup, &[])
        .await
        .unwrap();
    assert_ne!(planned.resources[0].action, Action::Create, "{planned:?}");
    assert!(
        planned.resources[0]
            .skipped
            .iter()
            .any(|s| s.reason.contains("never reached an empty page")),
        "{planned:?}"
    );
    assert!(env.writes().is_empty());
}

#[tokio::test]
async fn an_import_reports_a_list_that_never_ends_as_one_it_could_not_read() {
    let env = Env::new("import-first-page-again");
    env.route(Method::Get, "/secrets", 200, first_page(json!("c1")));
    let imported = import_secrets(&env).await;
    assert!(
        imported.sections.get("secrets").is_none(),
        "{:?}",
        imported.sections
    );
    let skipped: Vec<_> = imported
        .skipped
        .iter()
        .filter(|s| s.address == "secrets" && s.property.is_none())
        .collect();
    assert_eq!(skipped.len(), 1, "{:?}", imported.skipped);
    assert_eq!(
        skipped[0].reason,
        "could not be listed: the page cursor came back with nothing new and the list never reached an empty page; it does not end"
    );
}

#[tokio::test]
async fn the_live_sequences_still_plan_normally() {
    // With one secret: the secret and a cursor; an empty page and another cursor; the first page
    // again. With none: every page is empty and has the same cursor. Both end at the first cursor
    // that comes back, through an empty page, and the secret that is listed is found.
    let secret = |id: &str| json!({"id": id, "domain": "discord.com", "key_id": "key-1"});
    let env = Env::new("live-one");
    env.route(
        Method::Get,
        "cursor=c3",
        200,
        json!({"secrets": [secret("DISCORD_WEBHOOK")], "nextPageCursor": "c1"}),
    );
    env.route(
        Method::Get,
        "cursor=c1",
        200,
        json!({"secrets": [], "nextPageCursor": "c3"}),
    );
    env.route(
        Method::Get,
        "/secrets",
        200,
        json!({"secrets": [secret("DISCORD_WEBHOOK")], "nextPageCursor": "c1"}),
    );
    let lookup = variables(&[("DISCORD", PLAINTEXT)]);
    let planned = run_plan(&env, &project(Some("discord.com")), &lookup, &[])
        .await
        .unwrap();
    assert_eq!(planned.resources[0].action, Action::None, "{planned:?}");

    let env = Env::new("live-none");
    env.route(
        Method::Get,
        "/secrets",
        200,
        json!({"secrets": [], "nextPageCursor": "C"}),
    );
    let planned = run_plan(&env, &project(Some("discord.com")), &lookup, &[])
        .await
        .unwrap();
    assert_eq!(planned.resources[0].action, Action::Create, "{planned:?}");
}
