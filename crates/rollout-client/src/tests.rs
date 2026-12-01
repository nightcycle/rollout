#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use rollout_http::testing::{FakeClock, FakeTransport};
use rollout_http::{Body, RetryPolicy, Sender, TransportError};
use serde_json::{Map, Value, json};

use super::*;

const KEY: &str = "sk-test-key-123456";
const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE|_cookievalue987";

type TestClient = Client<FakeTransport, FakeClock>;

fn policy() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 1,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        max_retry_after: Duration::ZERO,
    }
}

fn creds(key: bool, cookie: bool) -> Credentials {
    Credentials {
        api_key: key.then(|| Secret::new(KEY)),
        cookie: cookie.then(|| Secret::new(COOKIE)),
    }
}

fn client_for(spec: Spec, credentials: Credentials) -> (TestClient, FakeTransport, FakeClock) {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    let sender = Sender::new(transport.clone(), clock.clone(), policy());
    let client = Client::new(Arc::new(spec), sender, credentials);
    (client, transport, clock)
}

fn spec_from(paths: Value) -> Spec {
    Spec::from_value(json!({"servers": [{"url": "https://svc.roblox.com"}], "paths": paths}))
        .unwrap()
}

fn params(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

fn plan_with(client: &TestClient, op: &str, p: Value) -> Result<PlannedRequest, ClientError> {
    client.plan(op, &params(p), CallBody::None, &CallOptions::default())
}

fn header<'a>(req: &'a PlannedRequest, name: &str) -> Option<&'a str> {
    req.request
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn run<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(f)
}

/// One operation with a twin: key host and cookie host.
fn twin_spec() -> Spec {
    Spec::from_json_str(
        r#"{"servers":[{"url":"https://svc.roblox.com"}],"paths":{
        "/legacy-svc/v1/things/{thingId}":{"get":{"servers":[{"url":"https://apis.roblox.com"}],
            "security":[{"roblox-api-key":[]}],
            "x-roblox-scopes":[{"name":"thing:read"},{"name":"a:read"}]}},
        "/v1/things/{thingId}":{"get":{"security":[{"roblox-legacy-cookie":[]}]}},
        "/v1/public/{x}":{"get":{}},
        "/v1/cookie/{x}":{"get":{"security":[{"roblox-legacy-cookie":[]}]}},
        "/v1/both/{x}":{"get":{"security":[{"roblox-api-key":[]},{"roblox-legacy-cookie":[]}]}}
        }}"#,
    )
    .unwrap()
}

const TWIN: &str = "GET svc/v1/things/{thingId}";
const PUBLIC: &str = "GET svc/v1/public/{x}";
const COOKIE_ONLY: &str = "GET svc/v1/cookie/{x}";
const BOTH: &str = "GET svc/v1/both/{x}";

// ---------- credentials ----------

#[test]
fn from_lookup_both_neither_empty_whitespace_quoted() {
    let both = Credentials::from_lookup(|n| match n {
        "ROLLOUT_API_KEY" => Some("k1".into()),
        "ROBLOSECURITY" => Some("c1".into()),
        _ => None,
    });
    assert_eq!(both.api_key.unwrap().expose(), "k1");
    assert_eq!(both.cookie.unwrap().expose(), "c1");

    let neither = Credentials::from_lookup(|_| None);
    assert!(neither.api_key.is_none() && neither.cookie.is_none());

    let empty = Credentials::from_lookup(|_| Some(String::new()));
    assert!(empty.api_key.is_none() && empty.cookie.is_none());

    let blank = Credentials::from_lookup(|_| Some("  \t ".into()));
    assert!(blank.api_key.is_none() && blank.cookie.is_none());

    let quoted = Credentials::from_lookup(|n| match n {
        "ROLLOUT_API_KEY" => Some("  \"abc\"  ".into()),
        _ => Some("'xyz'".into()),
    });
    assert_eq!(quoted.api_key.unwrap().expose(), "abc");
    assert_eq!(quoted.cookie.unwrap().expose(), "xyz");

    let empty_quotes = Credentials::from_lookup(|_| Some("\"\"".into()));
    assert!(empty_quotes.api_key.is_none());

    assert!(Credentials::none().api_key.is_none());
}

// ---------- transport choice ----------

#[test]
fn twin_with_key_uses_api_key_host() {
    let (client, _, _) = client_for(twin_spec(), creds(true, true));
    let plan = plan_with(&client, TWIN, json!({"thingId": 5})).unwrap();
    assert_eq!(plan.auth, AuthUsed::ApiKey);
    assert_eq!(plan.transport_index, 0);
    assert!(!plan.csrf);
    assert_eq!(
        plan.request.url,
        "https://apis.roblox.com/legacy-svc/v1/things/5"
    );
    assert_eq!(header(&plan, "x-api-key"), Some(KEY));
    assert_eq!(header(&plan, "cookie"), None);
}

#[test]
fn twin_with_only_cookie_uses_cookie_host_with_csrf() {
    let (client, _, _) = client_for(twin_spec(), creds(false, true));
    let plan = plan_with(&client, TWIN, json!({"thingId": 5})).unwrap();
    assert_eq!(plan.auth, AuthUsed::Cookie);
    assert!(plan.csrf);
    assert_eq!(plan.request.url, "https://svc.roblox.com/v1/things/5");
    let expected = format!(".ROBLOSECURITY={COOKIE}");
    assert_eq!(header(&plan, "cookie"), Some(expected.as_str()));
    assert_eq!(header(&plan, "x-api-key"), None);
}

#[test]
fn public_operation_sends_nothing() {
    let (client, _, _) = client_for(twin_spec(), creds(true, true));
    let plan = plan_with(&client, PUBLIC, json!({"x": 1})).unwrap();
    assert_eq!(plan.auth, AuthUsed::None);
    assert!(!plan.csrf);
    assert_eq!(header(&plan, "x-api-key"), None);
    assert_eq!(header(&plan, "cookie"), None);
}

#[test]
fn cookie_only_without_cookie_needs_credential() {
    let (client, _, _) = client_for(twin_spec(), creds(true, false));
    let err = plan_with(&client, COOKIE_ONLY, json!({"x": 1})).unwrap_err();
    match err {
        ClientError::NeedsCredential { reason, .. } => {
            assert!(reason.contains("ROBLOSECURITY"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn cookie_only_with_key_only_policy_has_different_reason() {
    let (client, _, _) = client_for(twin_spec(), creds(false, true));
    let client = client.with_cookie_policy(CookiePolicy::KeyOnly);
    let err = plan_with(&client, COOKIE_ONLY, json!({"x": 1})).unwrap_err();
    match err {
        ClientError::NeedsCredential { reason, .. } => {
            assert!(reason.contains("key-only"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn key_operation_without_key_says_set_api_key() {
    let (client, _, _) = client_for(twin_spec(), creds(false, false));
    let err = plan_with(&client, "GET svc/v1/both/{x}", json!({"x": 1})).unwrap_err();
    assert!(err.to_string().contains("ROLLOUT_API_KEY"), "{err}");
}

#[test]
fn transport_accepting_both_prefers_key() {
    let (client, _, _) = client_for(twin_spec(), creds(true, true));
    let plan = plan_with(&client, BOTH, json!({"x": 1})).unwrap();
    assert_eq!(plan.auth, AuthUsed::ApiKey);
    assert_eq!(header(&plan, "cookie"), None);

    let (client, _, _) = client_for(twin_spec(), creds(false, true));
    let plan = plan_with(&client, BOTH, json!({"x": 1})).unwrap();
    assert_eq!(plan.auth, AuthUsed::Cookie);
    assert!(plan.csrf);
}

#[test]
fn anonymous_sends_no_credential() {
    let (client, _, _) = client_for(twin_spec(), creds(true, true));
    let options = CallOptions {
        auth: AuthOverride::Anonymous,
    };
    for op in [TWIN, COOKIE_ONLY, BOTH, PUBLIC] {
        let plan = client
            .plan(
                op,
                &params(json!({"thingId": 1, "x": 1})),
                CallBody::None,
                &options,
            )
            .unwrap();
        assert_eq!(plan.auth, AuthUsed::None, "{op}");
        assert!(!plan.csrf);
        assert_eq!(header(&plan, "x-api-key"), None);
        assert_eq!(header(&plan, "cookie"), None);
    }
}

#[test]
fn unknown_operation() {
    let (client, _, _) = client_for(twin_spec(), Credentials::none());
    let err = plan_with(&client, "GET nope/v1/x", json!({})).unwrap_err();
    assert!(matches!(err, ClientError::UnknownOperation { .. }));
}

// ---------- URL ----------

fn simple() -> (TestClient, FakeTransport, FakeClock) {
    client_for(
        spec_from(json!({
            "/v1/items/{itemId}/sub/{sub_id}": {"get": {"parameters": [
                {"name": "itemId", "in": "path", "required": true},
                {"name": "sub_id", "in": "path", "required": true},
                {"name": "limit", "in": "query"},
                {"name": "ids", "in": "query"},
                {"name": "filter", "in": "query"},
                {"name": "flag", "in": "query"},
                {"name": "maybe", "in": "query"},
                {"name": "X-Custom", "in": "header"}
            ]}},
            "/v1/things/{id}": {
                "patch": {}, "post": {},
                "get": {"x-roblox-rate-limits": {"perApiKeyOwner": {"maxInPeriod": 1, "period": "MINUTE"}},
                        "security": [{"roblox-api-key": []}]}
            }
        })),
        Credentials::none(),
    )
}

const ITEM: &str = "GET svc/v1/items/{itemId}/sub/{sub_id}";

#[test]
fn path_values_are_percent_encoded() {
    let (client, _, _) = simple();
    let plan = plan_with(&client, ITEM, json!({"itemId": "a b/c?d#e", "sub_id": "é"})).unwrap();
    assert_eq!(
        plan.request.url,
        "https://svc.roblox.com/v1/items/a%20b%2Fc%3Fd%23e/sub/%C3%A9"
    );
}

#[test]
fn name_matching_rules() {
    let (client, _, _) = simple();
    // exact
    let a = plan_with(&client, ITEM, json!({"itemId": 1, "sub_id": 2})).unwrap();
    assert_eq!(a.request.url, "https://svc.roblox.com/v1/items/1/sub/2");
    // case-insensitive
    let b = plan_with(&client, ITEM, json!({"ITEMID": 1, "SUB_ID": 2})).unwrap();
    assert_eq!(b.request.url, "https://svc.roblox.com/v1/items/1/sub/2");
    assert!(b.warnings.is_empty());
    // ignoring underscores and case
    let c = plan_with(&client, ITEM, json!({"item_id": 1, "subId": 2})).unwrap();
    assert_eq!(c.request.url, "https://svc.roblox.com/v1/items/1/sub/2");
    assert!(c.warnings.is_empty());
}

#[test]
fn missing_path_parameter() {
    let (client, _, _) = simple();
    let err = plan_with(&client, ITEM, json!({"itemId": 1})).unwrap_err();
    match err {
        ClientError::MissingParameter { name, .. } => assert_eq!(name, "sub_id"),
        other => panic!("{other:?}"),
    }
    let err = plan_with(&client, ITEM, json!({"itemId": null, "sub_id": 1})).unwrap_err();
    assert!(matches!(err, ClientError::MissingParameter { .. }));
}

// ---------- query and headers ----------

#[test]
fn query_scalars_arrays_objects_null() {
    let (client, _, _) = simple();
    let plan = plan_with(
        &client,
        ITEM,
        json!({
            "itemId": 1, "sub_id": 2,
            "limit": 25, "flag": true, "maybe": null,
            "ids": [1, "b", 2.5],
            "filter": {"a": 1}
        }),
    )
    .unwrap();
    assert_eq!(
        plan.request.url,
        "https://svc.roblox.com/v1/items/1/sub/2?limit=25&ids=1&ids=b&ids=2.5\
         &filter=%7B%22a%22%3A1%7D&flag=true"
    );
    assert!(plan.warnings.is_empty());
}

#[test]
fn query_encoding() {
    let (client, _, _) = simple();
    let plan = plan_with(
        &client,
        ITEM,
        json!({"itemId": 1, "sub_id": 2, "filter": "a&b=c d é", "flag": "x"}),
    )
    .unwrap();
    assert!(
        plan.request
            .url
            .ends_with("?filter=a%26b%3Dc%20d%20%C3%A9&flag=x"),
        "{}",
        plan.request.url
    );
}

#[test]
fn header_parameters_and_accept() {
    let (client, _, _) = simple();
    let plan = plan_with(
        &client,
        ITEM,
        json!({"itemId": 1, "sub_id": 2, "x-custom": "v"}),
    )
    .unwrap();
    assert_eq!(header(&plan, "X-Custom"), Some("v"));
    assert_eq!(header(&plan, "accept"), Some("application/json"));
    assert!(!plan.request.url.contains('?'));

    let spec = spec_from(json!({"/v1/a": {"get": {"parameters": [
        {"name": "Accept", "in": "header"}]}}}));
    let (client, _, _) = client_for(spec, Credentials::none());
    let plan = plan_with(&client, "GET svc/v1/a", json!({"accept": "image/png"})).unwrap();
    let accepts: Vec<_> = plan
        .request
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("accept"))
        .collect();
    assert_eq!(accepts.len(), 1);
    assert_eq!(accepts[0].1, "image/png");
}

#[test]
fn unknown_parameters_go_to_query_with_warning() {
    let (client, _, _) = simple();
    let plan = plan_with(
        &client,
        ITEM,
        json!({"itemId": 1, "sub_id": 2, "extra": "z z"}),
    )
    .unwrap();
    assert!(plan.request.url.ends_with("?extra=z%20z"));
    assert_eq!(plan.warnings.len(), 1);
    let w = plan.warnings.iter().next().unwrap();
    assert_eq!(w.context, ITEM);
    assert_eq!(w.pointer, "extra");
    assert_eq!(w.expected, "a parameter the spec lists");
    assert_eq!(w.found, "unknown parameter, sent as query");
}

#[test]
fn body_passthrough() {
    let (client, _, _) = simple();
    let p = params(json!({"itemId": 1, "sub_id": 2}));
    let plan = client
        .plan(
            ITEM,
            &p,
            CallBody::Json(json!({"a": 1})),
            &CallOptions::default(),
        )
        .unwrap();
    assert_eq!(plan.request.body, Some(Body::Json(json!({"a": 1}))));
    let plan = client
        .plan(
            ITEM,
            &p,
            CallBody::Bytes {
                content_type: "image/png".into(),
                data: vec![1, 2],
            },
            &CallOptions::default(),
        )
        .unwrap();
    assert_eq!(
        plan.request.body,
        Some(Body::Bytes {
            content_type: "image/png".into(),
            data: vec![1, 2]
        })
    );
    assert!(header(&plan, "content-type").is_none());
}

// ---------- method flags and rate limit ----------

#[test]
fn patch_repeatable_post_not() {
    let (client, _, _) = simple();
    let patch = plan_with(&client, "PATCH svc/v1/things/{id}", json!({"id": 1})).unwrap();
    assert!(patch.request.idempotent);
    let post = plan_with(&client, "POST svc/v1/things/{id}", json!({"id": 1})).unwrap();
    assert!(!post.request.idempotent);
    assert!(post.request.rate_limit_key.is_none());
}

#[test]
fn rate_limit_key_set_and_limiter_configured() {
    let (client, transport, clock) = {
        let (_, t, c) = simple();
        let spec = spec_from(json!({"/v1/things/{id}": {
            "get": {"x-roblox-rate-limits": {"perApiKeyOwner": {"maxInPeriod": 1, "period": "MINUTE"}},
                    "security": [{"roblox-api-key": []}]}}}));
        let sender = Sender::new(t.clone(), c.clone(), policy());
        (
            Client::new(Arc::new(spec), sender, creds(true, false)),
            t,
            c,
        )
    };
    let plan = plan_with(&client, "GET svc/v1/things/{id}", json!({"id": 1})).unwrap();
    assert_eq!(
        plan.request.rate_limit_key.as_deref(),
        Some("GET svc/v1/things/{id}")
    );
    transport.push_json(200, json!({}));
    transport.push_json(200, json!({}));
    run(async {
        let p = params(json!({"id": 1}));
        let o = CallOptions::default();
        client
            .call("GET svc/v1/things/{id}", &p, CallBody::None, &o)
            .await
            .unwrap();
        assert!(clock.sleeps().is_empty());
        client
            .call("GET svc/v1/things/{id}", &p, CallBody::None, &o)
            .await
            .unwrap();
    });
    assert_eq!(clock.sleeps(), vec![Duration::from_secs(60)]);
}

// ---------- call ----------

fn call_client() -> (TestClient, FakeTransport) {
    let (client, transport, _) = client_for(twin_spec(), creds(true, false));
    (client, transport)
}

fn do_call(client: &TestClient) -> Result<CallOutcome, ClientError> {
    run(client.call(
        TWIN,
        &params(json!({"thingId": 7})),
        CallBody::None,
        &CallOptions::default(),
    ))
}

#[test]
fn call_200_json() {
    let (client, transport) = call_client();
    transport.push_json(200, json!({"id": 7}));
    let out = do_call(&client).unwrap();
    assert_eq!(out.status, 200);
    assert_eq!(out.json, Some(json!({"id": 7})));
    assert_eq!(out.auth, AuthUsed::ApiKey);
    assert!(out.warnings.is_empty());
    assert_eq!(transport.requests().len(), 1);
    assert_eq!(out.operation_id, TWIN);
}

#[test]
fn call_200_empty_body() {
    let (client, transport) = call_client();
    transport.push_response(
        200,
        vec![("content-type".into(), "application/json".into())],
        "",
    );
    let out = do_call(&client).unwrap();
    assert_eq!(out.json, None);
    assert!(out.body.is_empty());
    assert!(out.warnings.is_empty());
}

#[test]
fn call_200_html_where_json_promised() {
    let (client, transport) = call_client();
    transport.push_response(
        200,
        vec![("content-type".into(), "text/html".into())],
        "<html><title>Maintenance</title></html>",
    );
    let out = do_call(&client).unwrap();
    assert_eq!(out.json, None);
    assert_eq!(out.warnings.len(), 1);
    assert!(out.warnings.iter().next().unwrap().found.contains("HTML"));
}

#[test]
fn call_200_binary_records_nothing() {
    let (client, transport) = call_client();
    transport.push_response(
        200,
        vec![("content-type".into(), "image/png".into())],
        vec![0x89, b'P', b'N', b'G', 0, 1, 2],
    );
    let out = do_call(&client).unwrap();
    assert_eq!(out.json, None);
    assert_eq!(out.body.len(), 7);
    assert!(out.warnings.is_empty());
}

#[test]
fn call_404_json_error() {
    let (client, transport) = call_client();
    transport.push_json(404, json!({"message": "Not found", "code": "NOT_FOUND"}));
    match do_call(&client).unwrap_err() {
        ClientError::Http {
            status,
            message,
            code,
            operation,
            ..
        } => {
            assert_eq!(status, 404);
            assert_eq!(message, "Not found");
            assert_eq!(code.as_deref(), Some("NOT_FOUND"));
            assert_eq!(operation, TWIN);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn call_500_html_page() {
    let (client, transport) = call_client();
    transport.push_response(
        500,
        vec![("content-type".into(), "text/html".into())],
        "<html><head><title>Server Error</title></head><body>oops</body></html>",
    );
    match do_call(&client).unwrap_err() {
        ClientError::Http {
            status, message, ..
        } => {
            assert_eq!(status, 500);
            assert_eq!(message, "Server Error");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn call_network_failure() {
    let (client, transport) = call_client();
    transport.push_error(TransportError::Connect("refused".into()));
    assert!(matches!(
        do_call(&client).unwrap_err(),
        ClientError::Transport { .. }
    ));
}

// ---------- embedded spec ----------

#[test]
fn embedded_universe_with_key() {
    let spec = Spec::embedded().unwrap();
    let (client, _, _) = client_for(spec, creds(true, false));
    let plan = plan_with(
        &client,
        "GET apis/cloud/v2/universes/{universeId}",
        json!({"universeId": 123}),
    )
    .unwrap();
    assert_eq!(
        plan.request.url,
        "https://apis.roblox.com/cloud/v2/universes/123"
    );
    assert_eq!(header(&plan, "x-api-key"), Some(KEY));
    assert_eq!(plan.request.method, rollout_http::Method::Get);
}

#[test]
fn embedded_badge_create_with_cookie_only() {
    let spec = Spec::embedded().unwrap();
    let (client, _, _) = client_for(spec, creds(false, true));
    let plan = plan_with(
        &client,
        "POST badges/v1/universes/{universeId}/badges",
        json!({"universeId": 9}),
    )
    .unwrap();
    assert!(plan.request.url.starts_with("https://badges.roblox.com/"));
    assert_eq!(plan.auth, AuthUsed::Cookie);
    assert!(plan.csrf);
    assert!(!plan.request.idempotent);
}

// ---------- scopes ----------

#[test]
fn required_scopes_mixed() {
    let (client, _, _) = client_for(twin_spec(), Credentials::none());
    let scopes = client.required_scopes(&[TWIN, TWIN, "GET nope/x", COOKIE_ONLY, PUBLIC]);
    assert_eq!(scopes, vec!["a:read".to_owned(), "thing:read".to_owned()]);
    assert!(client.required_scopes(&[COOKIE_ONLY]).is_empty());
    assert!(client.required_scopes(&[]).is_empty());
}

// ---------- redaction ----------

#[test]
fn server_echo_of_secrets_never_surfaces() {
    let (client, transport, _) = client_for(twin_spec(), creds(true, true));
    transport.push_json(
        403,
        json!({"message": format!("bad key {KEY} and cookie {COOKIE}"), "code": KEY}),
    );
    let err = do_call(&client).unwrap_err();
    for text in [err.to_string(), format!("{err:?}")] {
        assert!(!text.contains(KEY), "{text}");
        assert!(!text.contains(COOKIE), "{text}");
        assert!(text.contains("[redacted]"), "{text}");
    }
}

#[test]
fn echo_in_html_warning_is_redacted() {
    let (client, transport) = call_client();
    transport.push_response(
        200,
        vec![("content-type".into(), "text/html".into())],
        format!("<html><title>{KEY}</title></html>"),
    );
    let out = do_call(&client).unwrap();
    assert!(!format!("{:?}", out.warnings).contains(KEY));
}

#[test]
fn planned_request_debug_hides_credentials() {
    for (key, cookie) in [(true, false), (false, true)] {
        let (client, _, _) = client_for(twin_spec(), creds(key, cookie));
        let plan = plan_with(&client, TWIN, json!({"thingId": 1})).unwrap();
        let text = format!("{plan:?}");
        assert!(!text.contains(KEY), "{text}");
        assert!(!text.contains(COOKIE), "{text}");
        assert!(text.contains("[redacted]"));
    }
    let both = creds(true, true);
    assert!(!format!("{both:?}").contains(KEY));
}

// ---------------------------------------------------------------- fetch_url

const CDN: &str = "https://c0.example-cdn.com/path/to/file.png?sig=SECRETSIG&exp=9";

fn fetch(client: &TestClient, url: &str) -> Result<Vec<u8>, ClientError> {
    run(client.fetch_url(url))
}

#[test]
fn fetch_url_returns_the_body() {
    let (client, transport, _) = client_for(twin_spec(), creds(true, true));
    transport.push_response(200, vec![], b"PNGDATA".to_vec());
    assert_eq!(fetch(&client, CDN).unwrap(), b"PNGDATA".to_vec());
    let requests = transport.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url, CDN);
    assert_eq!(requests[0].method, rollout_http::Method::Get);
}

#[test]
fn fetch_url_sends_no_credentials() {
    let (client, transport, _) = client_for(twin_spec(), creds(true, true));
    transport.push_response(200, vec![], b"x".to_vec());
    fetch(&client, CDN).unwrap();
    let request = &transport.requests()[0];
    assert!(request.headers.is_empty(), "{:?}", request.headers);
    let text = format!("{request:?}");
    assert!(!text.contains(KEY) && !text.contains(COOKIE));
}

#[test]
fn fetch_url_404_is_a_download_error_with_status() {
    let (client, transport, _) = client_for(twin_spec(), creds(true, true));
    transport.push_response(404, vec![], b"nope".to_vec());
    let error = fetch(&client, CDN).unwrap_err();
    assert!(
        matches!(&error, ClientError::Download { message, .. } if message.contains("404")),
        "{error:?}"
    );
}

#[test]
fn fetch_url_network_failure_is_a_download_error() {
    let (client, transport, _) = client_for(twin_spec(), creds(false, false));
    transport.push_error(TransportError::Other(format!("connect failed for {CDN}")));
    let error = fetch(&client, CDN).unwrap_err();
    assert!(matches!(error, ClientError::Download { .. }), "{error:?}");
    let text = error.to_string();
    assert!(
        !text.contains("SECRETSIG") && !text.contains("/path/to"),
        "{text}"
    );
}

#[test]
fn fetch_url_refuses_http_without_a_request() {
    let (client, transport, _) = client_for(twin_spec(), creds(true, true));
    for url in [
        "http://c0.example-cdn.com/a.png",
        "ftp://x/y",
        "nothing",
        "",
    ] {
        let error = fetch(&client, url).unwrap_err();
        assert!(matches!(error, ClientError::Download { .. }), "{url}");
    }
    assert!(transport.requests().is_empty());
}

#[test]
fn fetch_url_error_holds_the_host_only() {
    let (client, transport, _) = client_for(twin_spec(), creds(true, true));
    transport.push_response(500, vec![], b"".to_vec());
    let error = fetch(&client, CDN).unwrap_err();
    let text = error.to_string();
    assert!(text.contains("c0.example-cdn.com"), "{text}");
    for leaked in ["SECRETSIG", "/path/to", "file.png", "sig=", "https://"] {
        assert!(!text.contains(leaked), "{text}");
    }
    assert!(!format!("{error:?}").contains("SECRETSIG"));
}

#[test]
fn url_host_strips_credentials_port_and_path() {
    assert_eq!(
        url_host("https://user:pw@h.example.com:8443/a?b=c"),
        "h.example.com"
    );
    assert_eq!(url_host("https://h.example.com#frag"), "h.example.com");
    assert_eq!(url_host("https://"), UNKNOWN_HOST);
}
