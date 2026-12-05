//! Shared helpers for the reader and plan tests: a client over a scripted fake transport.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rollout_client::{Client, CookiePolicy, Credentials, Secret};
use rollout_http::testing::{FakeClock, FakeTransport, RoutedTransport};
use rollout_http::{HttpRequest, RetryPolicy, Sender};
use rollout_resources::{Definition, builtin};
use rollout_spec::Spec;

pub type TestClient = Client<FakeTransport, FakeClock>;
pub type RoutedClient = Client<RoutedTransport, FakeClock>;

pub const KEY: &str = "sk-test-key-123456";
pub const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE|_cookievalue987";

fn spec() -> Arc<Spec> {
    static SPEC: OnceLock<Arc<Spec>> = OnceLock::new();
    SPEC.get_or_init(|| Arc::new(Spec::embedded().expect("embedded spec")))
        .clone()
}

fn test_client_with<T: rollout_http::Transport>(
    transport: T,
    credentials: Credentials,
    policy: CookiePolicy,
) -> Client<T, FakeClock> {
    let sender = Sender::new(
        transport,
        FakeClock::new(),
        RetryPolicy {
            max_attempts: 1,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
            max_retry_after: Duration::ZERO,
        },
    );
    Client::new(spec(), sender, credentials).with_cookie_policy(policy)
}

fn both_credentials() -> Credentials {
    Credentials {
        api_key: Some(Secret::new(KEY)),
        cookie: Some(Secret::new(COOKIE)),
    }
}

fn test_client<T: rollout_http::Transport>(transport: T) -> Client<T, FakeClock> {
    test_client_with(transport, both_credentials(), CookiePolicy::Allow)
}

pub fn client() -> (TestClient, FakeTransport) {
    let transport = FakeTransport::new();
    (test_client(transport.clone()), transport)
}

/// A client over a [`RoutedTransport`]: responses depend on the request, not on its position in a queue.
pub fn routed_client() -> (RoutedClient, RoutedTransport) {
    let transport = RoutedTransport::new();
    (test_client(transport.clone()), transport)
}

/// Like [`routed_client`], and the clock the client waits and retries through, so a test can see
/// how long it waited without really waiting.
pub fn routed_client_with_clock() -> (RoutedClient, RoutedTransport, FakeClock) {
    let transport = RoutedTransport::new();
    let clock = FakeClock::new();
    let sender = Sender::new(
        transport.clone(),
        clock.clone(),
        RetryPolicy {
            max_attempts: 1,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
            max_retry_after: Duration::ZERO,
        },
    );
    let client =
        Client::new(spec(), sender, both_credentials()).with_cookie_policy(CookiePolicy::Allow);
    (client, transport, clock)
}

/// Like [`routed_client_with_clock`], with the CLI's retry policy: a read answered 429 with no `Retry-After` waits, on the
/// fake clock, and is tried again.
pub fn routed_client_retrying() -> (RoutedClient, RoutedTransport, FakeClock) {
    let transport = RoutedTransport::new();
    let clock = FakeClock::new();
    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let client =
        Client::new(spec(), sender, both_credentials()).with_cookie_policy(CookiePolicy::Allow);
    (client, transport, clock)
}

/// Like [`routed_client`], with a key and no cookie, or a key and a cookie the policy forbids.
pub fn routed_client_without_cookie(
    with_cookie_but_key_only: bool,
) -> (RoutedClient, RoutedTransport) {
    let transport = RoutedTransport::new();
    let client = if with_cookie_but_key_only {
        test_client_with(transport.clone(), both_credentials(), CookiePolicy::KeyOnly)
    } else {
        let credentials = Credentials {
            api_key: Some(Secret::new(KEY)),
            cookie: None,
        };
        test_client_with(transport.clone(), credentials, CookiePolicy::Allow)
    };
    (client, transport)
}

/// The built-in definition of `kind`, except where Roblox is known to refuse the writes the
/// built-in one used to offer (`resources/thumbnail.yml`, the experience's icon): the thumbnail is
/// then the fixture that still creates, replaces, orders and removes, and the experience has the
/// icon upload put back with the patch a project would use. The tests that exercise those features
/// go on exercising them through these.
pub fn definition(kind: &str) -> Definition {
    match kind {
        "thumbnail" => writable_thumbnail(),
        "experience" => experience_with_icon_upload(),
        _ => builtin_definition_of(kind),
    }
}

fn builtin_definition_of(kind: &str) -> Definition {
    builtin()
        .expect("builtin definitions")
        .into_iter()
        .find(|d| d.kind == kind)
        .expect("definition kind")
}

/// The thumbnail definition as it was before its writes were taken out: create, alt text, order,
/// remove and replace.
pub fn writable_thumbnail() -> Definition {
    Definition::from_yaml_str(include_str!(
        "../../rollout-resources/fixtures/writable-thumbnail.yml"
    ))
    .expect("thumbnail fixture")
}

/// The built-in experience with the icon upload a project can put back with a patch.
pub fn experience_with_icon_upload() -> Definition {
    let patch = serde_json::json!({
        "update": {"icon": {
            "op": "POST gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}",
            "params": {"gameId": "$id", "languageCode": "$context.language"},
            "body": "multipart"
        }},
        "properties": {"icon": {"read-only": null, "write": "icon:/Files"}}
    });
    rollout_resources::builtin_with_patches(&[("experience", &patch)])
        .expect("icon patch")
        .into_iter()
        .find(|d| d.kind == "experience")
        .expect("experience")
}

pub fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// The embedded spec with the built-in `localization-reads-cookie` patch's effect: the three
/// reads it names accept the cookie too. (The engine cannot load the overlay crate; the binary's
/// tests run the real patch.)
fn spec_with_cookie_reads() -> Arc<Spec> {
    let mut document: serde_json::Value =
        serde_json::from_str(include_str!("../../../spec/openapi.json")).expect("spec JSON");
    for path in [
        "/v1/source-language/games/{gameId}",
        "/v1/name-description/games/{gameId}",
        "/v1/game-thumbnails/games/{gameId}/images",
    ] {
        let security = document["paths"][path]["get"]["security"]
            .as_array_mut()
            .expect("security list");
        security.push(serde_json::json!({"roblox-legacy-cookie": []}));
    }
    Arc::new(Spec::from_value(document).expect("patched spec"))
}

/// A client over `transport` with a key and a cookie, and `policy` for the cookie, over the spec
/// with the localization reads open to the cookie.
pub fn client_over<T: rollout_http::Transport>(
    transport: T,
    policy: CookiePolicy,
) -> Client<T, FakeClock> {
    let sender = Sender::new(
        transport,
        FakeClock::new(),
        RetryPolicy {
            max_attempts: 1,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
            max_retry_after: Duration::ZERO,
        },
    );
    Client::new(spec_with_cookie_reads(), sender, both_credentials()).with_cookie_policy(policy)
}

/// A [`RoutedTransport`] for a key that lacks a scope: a GET that carries the API key and whose
/// URL contains one of the fragments is answered 403 with a Roblox-style message, without
/// reaching the routes. Every request is recorded, those too.
#[derive(Debug, Clone)]
pub struct KeyRefusingTransport {
    pub routes: RoutedTransport,
    refused: Arc<Vec<String>>,
    seen: Arc<std::sync::Mutex<Vec<HttpRequest>>>,
}

impl KeyRefusingTransport {
    pub fn new(fragments: &[&str]) -> Self {
        Self {
            routes: RoutedTransport::new(),
            refused: Arc::new(fragments.iter().map(|f| (*f).to_owned()).collect()),
            seen: Arc::default(),
        }
    }

    /// Every request, in order.
    pub fn requests(&self) -> Vec<HttpRequest> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The GETs whose URL contains `fragment`, each as (carried the key, carried the cookie).
    pub fn credentials_at(&self, fragment: &str) -> Vec<(bool, bool)> {
        self.requests()
            .iter()
            .filter(|r| r.url.contains(fragment))
            .map(|r| {
                (
                    header(r, "x-api-key").is_some(),
                    header(r, "cookie").is_some(),
                )
            })
            .collect()
    }
}

impl rollout_http::Transport for KeyRefusingTransport {
    async fn send(
        &self,
        request: &HttpRequest,
    ) -> Result<rollout_http::HttpResponse, rollout_http::TransportError> {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(request.clone());
        let refuse = request.method == rollout_http::Method::Get
            && header(request, "x-api-key").is_some()
            && self
                .refused
                .iter()
                .any(|f| request.url.contains(f.as_str()));
        if refuse {
            return Ok(rollout_http::HttpResponse {
                status: 403,
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: br#"{"errors":[{"code":0,"message":"Insufficient scope"}]}"#.to_vec(),
            });
        }
        self.routes.send(request).await
    }
}

/// A plan as `rollout apply` makes it, over a store with no lock: what the plan saw of the lock is
/// recorded as free, so `apply_plan` takes it. Tests that plan and then apply use this.
pub async fn plan<T: rollout_http::Transport, C: rollout_http::Clock>(
    client: &Client<T, C>,
    input: &crate::PlanInput<'_>,
) -> Result<crate::Plan, crate::EngineError> {
    plan_with(client, input, &crate::Sealing::none()).await
}

/// As [`plan`], with the environment sealed values are taken from.
pub async fn plan_with<T: rollout_http::Transport, C: rollout_http::Clock>(
    client: &Client<T, C>,
    input: &crate::PlanInput<'_>,
    sealing: &crate::Sealing<'_>,
) -> Result<crate::Plan, crate::EngineError> {
    crate::plan_guarded(client, input, &rollout_state::MemoryStore::new(), sealing).await
}
