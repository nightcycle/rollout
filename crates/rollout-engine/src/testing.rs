//! Shared helpers for the reader and plan tests: a client over a scripted fake transport.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rollout_client::{Client, Credentials, Secret};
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

fn test_client<T: rollout_http::Transport>(transport: T) -> Client<T, FakeClock> {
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
    let credentials = Credentials {
        api_key: Some(Secret::new(KEY)),
        cookie: Some(Secret::new(COOKIE)),
    };
    Client::new(spec(), sender, credentials)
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
