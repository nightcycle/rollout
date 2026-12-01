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

pub fn definition(kind: &str) -> Definition {
    builtin()
        .expect("builtin definitions")
        .into_iter()
        .find(|d| d.kind == kind)
        .expect("definition kind")
}

pub fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}
