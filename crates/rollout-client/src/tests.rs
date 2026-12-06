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
        ..CallOptions::default()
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
fn a_path_parameter_that_is_a_dot_segment_is_refused_and_one_that_only_holds_dots_is_not() {
    let (client, _, _) = simple();
    for dots in [".", ".."] {
        let err = plan_with(&client, ITEM, json!({"itemId": dots, "sub_id": 1})).unwrap_err();
        match &err {
            ClientError::DotSegment { name, value, .. } => {
                assert_eq!(name, "itemId");
                assert_eq!(value, dots);
            }
            other => panic!("{other:?}"),
        }
        let text = err.to_string();
        assert!(
            text.contains("`itemId`") && text.contains(&format!("`{dots}`")),
            "{text}"
        );
        assert!(!err.may_have_been_carried_out());
    }
    // The second parameter is checked too.
    let err = plan_with(&client, ITEM, json!({"itemId": 1, "sub_id": ".."})).unwrap_err();
    assert!(matches!(err, ClientError::DotSegment { .. }));
    // Text that is more than a dot segment is encoded as before: nothing resolves it.
    let ok = plan_with(&client, ITEM, json!({"itemId": "...", "sub_id": "a.b"})).unwrap();
    assert_eq!(
        ok.request.url,
        "https://svc.roblox.com/v1/items/.../sub/a.b"
    );
    let ok = plan_with(&client, ITEM, json!({"itemId": "%2e%2e", "sub_id": 1})).unwrap();
    assert_eq!(
        ok.request.url,
        "https://svc.roblox.com/v1/items/%252e%252e/sub/1"
    );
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
fn a_call_past_the_time_it_is_allowed_sends_nothing() {
    let (client, transport, clock) = client_for(twin_spec(), creds(true, false));
    transport.push_json(200, json!({"id": 7}));
    clock.advance(Duration::from_secs(5));
    let call = |by: Duration| {
        run(client.call(
            TWIN,
            &params(json!({"thingId": 7})),
            CallBody::None,
            &CallOptions {
                dispatch_by: Some(by),
                ..CallOptions::default()
            },
        ))
    };
    // The client's clock is the one the time is on.
    assert_eq!(client.clock_now(), Duration::from_secs(5));
    let error = call(Duration::from_secs(5)).unwrap_err();
    assert_eq!(error.ran_out_of_time(), Some(false), "{error:?}");
    assert!(
        error
            .to_string()
            .contains("the time allowed ran out before the request could be sent"),
        "{error}"
    );
    assert!(transport.requests().is_empty());
    // In time: sent as usual.
    assert_eq!(call(Duration::from_secs(6)).unwrap().status, 200);
    assert_eq!(transport.requests().len(), 1);
    // Other errors are not that.
    assert_eq!(
        ClientError::UnknownOperation { id: "x".into() }.ran_out_of_time(),
        None
    );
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

// ---------- a refused key, then another way in ----------

fn fallback_spec() -> Spec {
    Spec::from_json_str(
        r#"{"servers":[{"url":"https://svc.roblox.com"}],"paths":{
        "/v1/both/{x}":{"get":{"security":[{"roblox-api-key":[]},{"roblox-legacy-cookie":[]}]}},
        "/v1/keyonly/{x}":{"get":{"security":[{"roblox-api-key":[]}]}},
        "/legacy-svc/v1/pubs/{x}":{"get":{"servers":[{"url":"https://apis.roblox.com"}],
            "security":[{"roblox-api-key":[]}]}},
        "/v1/pubs/{x}":{"get":{}},
        "/legacy-svc/v1/pubc/{x}":{"get":{"servers":[{"url":"https://apis.roblox.com"}],
            "security":[{"roblox-api-key":[]}]}},
        "/v1/pubc/{x}":{"get":{"security":[{"roblox-legacy-cookie":[]}]}},
        "/v1/w/{x}":{
            "post":{"security":[{"roblox-api-key":[]},{"roblox-legacy-cookie":[]}]},
            "patch":{"security":[{"roblox-api-key":[]},{"roblox-legacy-cookie":[]}]},
            "put":{"security":[{"roblox-api-key":[]},{"roblox-legacy-cookie":[]}]},
            "delete":{"security":[{"roblox-api-key":[]},{"roblox-legacy-cookie":[]}]}}
        }}"#,
    )
    .unwrap()
}

const F_BOTH: &str = "GET svc/v1/both/{x}";
const F_KEY: &str = "GET svc/v1/keyonly/{x}";
const F_PUBLIC: &str = "GET svc/v1/pubs/{x}";
const F_PUB_COOKIE: &str = "GET svc/v1/pubc/{x}";

fn fb_call(
    client: &TestClient,
    op: &str,
    options: &CallOptions,
) -> Result<CallOutcome, ClientError> {
    run(client.call(op, &params(json!({"x": 1})), CallBody::None, options))
}

/// What each request carried: (api key, cookie).
fn carried(transport: &FakeTransport) -> Vec<(bool, bool)> {
    transport
        .requests()
        .iter()
        .map(|request| {
            let has = |name: &str| {
                request
                    .headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case(name))
            };
            (has("x-api-key"), has("cookie"))
        })
        .collect()
}

fn assert_no_secret_in(text: &str) {
    assert!(!text.contains(KEY), "{text}");
    assert!(!text.contains(COOKIE), "{text}");
}

#[test]
fn a_get_the_key_is_refused_for_is_made_again_with_the_cookie() {
    for status in [403, 401] {
        let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
        transport.push_json(status, json!({"message": "Insufficient scope"}));
        transport.push_json(200, json!({"ok": true}));
        let out = fb_call(&client, F_BOTH, &CallOptions::default()).unwrap();
        assert_eq!(out.status, 200);
        assert_eq!(out.auth, AuthUsed::Cookie);
        assert_eq!(out.refused, Some(AuthUsed::ApiKey));
        assert_eq!(out.json, Some(json!({"ok": true})));
        // Two requests: the key alone, then the cookie alone. None carried both.
        assert_eq!(carried(&transport), vec![(true, false), (false, true)]);
        let found = &out.warnings.iter().next().unwrap().found;
        assert_eq!(
            found,
            &format!(
                "the API key was refused for {F_BOTH} (Insufficient scope); read with the cookie instead"
            )
        );
        assert_no_secret_in(found);
    }
}

#[test]
fn a_refused_key_is_replaced_by_no_credential_when_a_transport_is_public() {
    let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
    transport.push_json(403, json!({"message": "no scope"}));
    transport.push_json(200, json!({"ok": true}));
    let out = fb_call(&client, F_PUBLIC, &CallOptions::default()).unwrap();
    assert_eq!(out.auth, AuthUsed::None);
    assert_eq!(out.refused, Some(AuthUsed::ApiKey));
    assert_eq!(carried(&transport), vec![(true, false), (false, false)]);
    let requests = transport.requests();
    assert_eq!(
        requests[0].url,
        "https://apis.roblox.com/legacy-svc/v1/pubs/1"
    );
    assert_eq!(requests[1].url, "https://svc.roblox.com/v1/pubs/1");
    assert!(
        out.warnings
            .iter()
            .next()
            .unwrap()
            .found
            .ends_with("read with no credential instead")
    );
}

#[test]
fn the_public_way_in_is_tried_before_the_cookie() {
    // A key transport, a public transport and (by the key's own) a cookie: the public one is
    // tried first, and the cookie is not sent when it answers.
    let spec = Spec::from_json_str(
        r#"{"servers":[{"url":"https://svc.roblox.com"}],"paths":{
        "/legacy-svc/v1/all/{x}":{"get":{"servers":[{"url":"https://apis.roblox.com"}],
            "security":[{"roblox-api-key":[]},{"roblox-legacy-cookie":[]}]}},
        "/v1/all/{x}":{"get":{}}
        }}"#,
    )
    .unwrap();
    let (client, transport, _) = client_for(spec, creds(true, true));
    transport.push_json(403, json!({"message": "a"}));
    transport.push_json(200, json!({}));
    let out = fb_call(&client, "GET svc/v1/all/{x}", &CallOptions::default()).unwrap();
    assert_eq!(out.auth, AuthUsed::None);
    assert_eq!(carried(&transport), vec![(true, false), (false, false)]);
}

#[test]
fn when_the_second_way_fails_too_the_error_is_the_keys_and_names_the_attempt() {
    let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
    transport.push_json(403, json!({"message": "Insufficient scope"}));
    transport.push_json(401, json!({"message": "Cookie rejected"}));
    let error = fb_call(&client, F_BOTH, &CallOptions::default()).unwrap_err();
    match &error {
        ClientError::Http {
            status, message, ..
        } => {
            assert_eq!(*status, 403);
            assert!(message.starts_with("Insufficient scope"), "{message}");
            assert!(
                message.contains("also tried with the cookie: HTTP 401: Cookie rejected"),
                "{message}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_no_secret_in(&error.to_string());
    assert_eq!(carried(&transport), vec![(true, false), (false, true)]);
}

#[test]
fn every_other_way_is_tried_once_in_order_when_each_fails() {
    // Key, then no credential, then the cookie.
    let spec = Spec::from_json_str(
        r#"{"servers":[{"url":"https://svc.roblox.com"}],"paths":{
        "/legacy-svc/v1/all/{x}":{"get":{"servers":[{"url":"https://apis.roblox.com"}],
            "security":[{"roblox-api-key":[]},{"roblox-legacy-cookie":[]}]}},
        "/v1/all/{x}":{"get":{}}
        }}"#,
    )
    .unwrap();
    let (client, transport, _) = client_for(spec, creds(true, true));
    transport.push_json(403, json!({"message": "first"}));
    transport.push_json(403, json!({"message": "second"}));
    transport.push_json(403, json!({"message": "third"}));
    let error = fb_call(&client, "GET svc/v1/all/{x}", &CallOptions::default()).unwrap_err();
    let text = error.to_string();
    assert!(text.contains("first"), "{text}");
    assert!(
        text.contains("with no credential: HTTP 403: second"),
        "{text}"
    );
    assert!(text.contains("with the cookie: HTTP 403: third"), "{text}");
    assert_eq!(
        carried(&transport),
        vec![(true, false), (false, false), (false, true)]
    );
}

#[test]
fn a_get_the_key_succeeds_for_is_one_request() {
    let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
    transport.push_json(200, json!({"ok": true}));
    let out = fb_call(&client, F_BOTH, &CallOptions::default()).unwrap();
    assert_eq!(out.auth, AuthUsed::ApiKey);
    assert_eq!(out.refused, None);
    assert!(out.warnings.is_empty());
    assert_eq!(carried(&transport), vec![(true, false)]);
}

#[test]
fn a_get_the_key_gets_404_or_500_for_is_not_made_again() {
    for status in [404, 500, 429] {
        let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
        transport.push_json(status, json!({"message": "nope"}));
        let error = fb_call(&client, F_BOTH, &CallOptions::default()).unwrap_err();
        assert!(
            matches!(&error, ClientError::Http { status: s, message, .. } if *s == status && message == "nope"),
            "{error:?}"
        );
        assert_eq!(carried(&transport), vec![(true, false)], "{status}");
    }
}

#[test]
fn a_write_the_key_is_refused_for_stays_refused() {
    for op in [
        "POST svc/v1/w/{x}",
        "PATCH svc/v1/w/{x}",
        "PUT svc/v1/w/{x}",
        "DELETE svc/v1/w/{x}",
    ] {
        let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
        transport.push_json(403, json!({"message": "Insufficient scope"}));
        transport.push_json(200, json!({}));
        let error = fb_call(&client, op, &CallOptions::default()).unwrap_err();
        match &error {
            ClientError::Http {
                status, message, ..
            } => {
                assert_eq!(*status, 403, "{op}");
                assert_eq!(message, "Insufficient scope", "{op}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(carried(&transport), vec![(true, false)], "{op}");
        assert_eq!(transport.remaining(), 1, "{op}");
    }
}

#[test]
fn key_only_never_sends_the_cookie() {
    let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
    let client = client.with_cookie_policy(CookiePolicy::KeyOnly);
    transport.push_json(403, json!({"message": "Insufficient scope"}));
    let error = fb_call(&client, F_BOTH, &CallOptions::default()).unwrap_err();
    assert!(
        matches!(&error, ClientError::Http { status: 403, message, .. } if message == "Insufficient scope"),
        "{error:?}"
    );
    assert_eq!(carried(&transport), vec![(true, false)]);
}

#[test]
fn key_only_still_tries_a_public_transport() {
    let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
    let client = client.with_cookie_policy(CookiePolicy::KeyOnly);
    transport.push_json(403, json!({"message": "x"}));
    transport.push_json(200, json!({}));
    let out = fb_call(&client, F_PUBLIC, &CallOptions::default()).unwrap();
    assert_eq!(out.auth, AuthUsed::None);
    assert_eq!(carried(&transport), vec![(true, false), (false, false)]);
}

#[test]
fn no_cookie_set_means_no_second_attempt() {
    let (client, transport, _) = client_for(fallback_spec(), creds(true, false));
    transport.push_json(403, json!({"message": "Insufficient scope"}));
    let error = fb_call(&client, F_BOTH, &CallOptions::default()).unwrap_err();
    assert!(
        matches!(&error, ClientError::Http { status: 403, message, .. } if message == "Insufficient scope"),
        "{error:?}"
    );
    assert_eq!(carried(&transport), vec![(true, false)]);
}

#[test]
fn an_operation_with_no_other_way_in_is_not_made_again() {
    let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
    transport.push_json(403, json!({"message": "Insufficient scope"}));
    let error = fb_call(&client, F_KEY, &CallOptions::default()).unwrap_err();
    assert!(matches!(error, ClientError::Http { status: 403, .. }));
    assert_eq!(carried(&transport), vec![(true, false)]);
}

#[test]
fn an_explicit_override_is_unchanged() {
    let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
    transport.push_json(403, json!({"message": "anon"}));
    let options = CallOptions {
        auth: AuthOverride::Anonymous,
        ..CallOptions::default()
    };
    let error = fb_call(&client, F_BOTH, &options).unwrap_err();
    assert!(matches!(error, ClientError::Http { status: 403, .. }));
    assert_eq!(carried(&transport), vec![(false, false)]);

    // `no_fallback` keeps the first answer too.
    let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
    transport.push_json(403, json!({"message": "key"}));
    let options = CallOptions {
        no_fallback: true,
        ..CallOptions::default()
    };
    let error = fb_call(&client, F_BOTH, &options).unwrap_err();
    assert!(matches!(error, ClientError::Http { status: 403, .. }));
    assert_eq!(carried(&transport), vec![(true, false)]);
}

#[test]
fn a_call_that_started_with_the_cookie_is_not_made_again() {
    let (client, transport, _) = client_for(fallback_spec(), creds(false, true));
    transport.push_json(403, json!({"message": "no"}));
    let error = fb_call(&client, F_PUB_COOKIE, &CallOptions::default()).unwrap_err();
    assert!(matches!(error, ClientError::Http { status: 403, .. }));
    assert_eq!(carried(&transport), vec![(false, true)]);
}

#[test]
fn the_warning_is_recorded_once_for_an_operation_called_three_times() {
    let (client, transport, _) = client_for(fallback_spec(), creds(true, true));
    for _ in 0..3 {
        transport.push_json(403, json!({"message": "Insufficient scope"}));
        transport.push_json(200, json!({}));
    }
    let mut recorded = 0;
    for _ in 0..3 {
        let out = fb_call(&client, F_BOTH, &CallOptions::default()).unwrap();
        assert_eq!(out.refused, Some(AuthUsed::ApiKey));
        recorded += out.warnings.len();
    }
    assert_eq!(recorded, 1);
    assert_eq!(transport.requests().len(), 6);
    assert!(
        carried(&transport)
            .iter()
            .all(|(key, cookie)| !(*key && *cookie))
    );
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

// ---------------------------------------------------------------- multipart

fn split_bytes<'a>(mut haystack: &'a [u8], needle: &[u8]) -> Vec<&'a [u8]> {
    let mut parts = Vec::new();
    while let Some(pos) = haystack.windows(needle.len()).position(|w| w == needle) {
        parts.push(&haystack[..pos]);
        haystack = &haystack[pos + needle.len()..];
    }
    parts.push(haystack);
    parts
}

#[test]
fn encode_multipart_one_field_and_one_file_exact_bytes() {
    let fields = vec![("name".to_owned(), "Super Pass".to_owned())];
    let files = vec![FormFile {
        field: "imageFile".to_owned(),
        file_name: "icon.png".to_owned(),
        content_type: "image/png".to_owned(),
        data: b"PNG!".to_vec(),
    }];
    let (content_type, bytes) = encode_multipart(&fields, &files, "test-boundary_1").unwrap();
    assert_eq!(
        content_type,
        "multipart/form-data; boundary=test-boundary_1"
    );
    let expected = concat!(
        "--test-boundary_1\r\n",
        "Content-Disposition: form-data; name=\"name\"\r\n",
        "\r\n",
        "Super Pass\r\n",
        "--test-boundary_1\r\n",
        "Content-Disposition: form-data; name=\"imageFile\"; filename=\"icon.png\"\r\n",
        "Content-Type: image/png\r\n",
        "\r\n",
        "PNG!\r\n",
        "--test-boundary_1--\r\n",
    )
    .as_bytes();
    assert_eq!(bytes, expected);
}

#[test]
fn encode_multipart_several_fields_and_files_in_order() {
    let fields = vec![
        ("first".to_owned(), "1".to_owned()),
        ("second".to_owned(), "2".to_owned()),
    ];
    let files = vec![
        FormFile {
            field: "f1".to_owned(),
            file_name: "one.txt".to_owned(),
            content_type: "text/plain".to_owned(),
            data: b"alpha".to_vec(),
        },
        FormFile {
            field: "f2".to_owned(),
            file_name: "two.bin".to_owned(),
            content_type: "application/octet-stream".to_owned(),
            data: b"beta".to_vec(),
        },
    ];
    let (content_type, bytes) = encode_multipart(&fields, &files, "B").unwrap();
    assert_eq!(content_type, "multipart/form-data; boundary=B");
    let expected = concat!(
        "--B\r\n",
        "Content-Disposition: form-data; name=\"first\"\r\n",
        "\r\n",
        "1\r\n",
        "--B\r\n",
        "Content-Disposition: form-data; name=\"second\"\r\n",
        "\r\n",
        "2\r\n",
        "--B\r\n",
        "Content-Disposition: form-data; name=\"f1\"; filename=\"one.txt\"\r\n",
        "Content-Type: text/plain\r\n",
        "\r\n",
        "alpha\r\n",
        "--B\r\n",
        "Content-Disposition: form-data; name=\"f2\"; filename=\"two.bin\"\r\n",
        "Content-Type: application/octet-stream\r\n",
        "\r\n",
        "beta\r\n",
        "--B--\r\n",
    )
    .as_bytes();
    assert_eq!(bytes, expected);
}

#[test]
fn encode_multipart_empty_form() {
    let (content_type, bytes) = encode_multipart(&[], &[], "empty").unwrap();
    assert_eq!(content_type, "multipart/form-data; boundary=empty");
    assert_eq!(bytes, b"--empty--\r\n");
}

#[test]
fn encode_multipart_non_ascii_field_value() {
    let fields = vec![("title".to_owned(), "Épée ⚔️ 日本語".to_owned())];
    let (_, bytes) = encode_multipart(&fields, &[], "utf8").unwrap();
    let expected = concat!(
        "--utf8\r\n",
        "Content-Disposition: form-data; name=\"title\"\r\n",
        "\r\n",
        "Épée ⚔️ 日本語\r\n",
        "--utf8--\r\n",
    );
    assert_eq!(bytes, expected.as_bytes());
}

#[test]
fn encode_multipart_non_utf8_file_bytes() {
    let raw = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF, 0xFE, 0x80,
    ];
    assert!(std::str::from_utf8(&raw).is_err());
    let files = vec![FormFile {
        field: "imageFile".to_owned(),
        file_name: "icon.png".to_owned(),
        content_type: "image/png".to_owned(),
        data: raw.clone(),
    }];
    let (_, bytes) = encode_multipart(&[], &files, "bin").unwrap();
    let mut expected = Vec::new();
    expected.extend_from_slice(b"--bin\r\n");
    expected.extend_from_slice(
        b"Content-Disposition: form-data; name=\"imageFile\"; filename=\"icon.png\"\r\n",
    );
    expected.extend_from_slice(b"Content-Type: image/png\r\n\r\n");
    expected.extend_from_slice(&raw);
    expected.extend_from_slice(b"\r\n--bin--\r\n");
    assert_eq!(bytes, expected);
}

#[test]
fn encode_multipart_escapes_header_parameters() {
    let fields = vec![("a\"b\rc\nd".to_owned(), "v".to_owned())];
    let files = vec![FormFile {
        field: "f\"1\r\n".to_owned(),
        file_name: "n\"2\r\n.png".to_owned(),
        content_type: "image/png".to_owned(),
        data: vec![1],
    }];
    let (_, bytes) = encode_multipart(&fields, &files, "esc").unwrap();
    let expected = concat!(
        "--esc\r\n",
        "Content-Disposition: form-data; name=\"a%22b%0Dc%0Ad\"\r\n",
        "\r\n",
        "v\r\n",
        "--esc\r\n",
        "Content-Disposition: form-data; name=\"f%221%0D%0A\"; filename=\"n%222%0D%0A.png\"\r\n",
        "Content-Type: image/png\r\n",
        "\r\n",
        "\x01\r\n",
        "--esc--\r\n",
    )
    .as_bytes();
    assert_eq!(bytes, expected);
}

#[test]
fn encode_multipart_boundary_validation() {
    assert!(encode_multipart(&[], &[], "").is_err());
    assert!(encode_multipart(&[], &[], &"a".repeat(71)).is_err());
    assert!(encode_multipart(&[], &[], "has space").is_err());
    assert!(encode_multipart(&[], &[], "bad;char").is_err());
    assert!(encode_multipart(&[], &[], "é").is_err());

    assert!(encode_multipart(&[], &[], "a").is_ok());
    assert!(encode_multipart(&[], &[], &"a".repeat(70)).is_ok());
    assert!(encode_multipart(&[], &[], "Az09-_").is_ok());
}

#[test]
fn encode_multipart_rejects_content_type_line_break() {
    for bad in ["image/png\r\nX-Extra: 1", "image/png\n", "image/png\r"] {
        let files = vec![FormFile {
            field: "file".to_owned(),
            file_name: "icon.png".to_owned(),
            content_type: bad.to_owned(),
            data: vec![1],
        }];
        assert!(encode_multipart(&[], &files, "b").is_err(), "{bad:?}");
    }
}

#[test]
fn content_type_for_extensions() {
    let cases = [
        ("ICON.PNG", "image/png"),
        ("Photo.JpG", "image/jpeg"),
        ("photo.JPEG", "image/jpeg"),
        ("anim.Gif", "image/gif"),
        ("pic.BMP", "image/bmp"),
        ("tex.TgA", "image/x-tga"),
        ("img.WebP", "image/webp"),
        ("track.Mp3", "audio/mpeg"),
        ("sfx.OGG", "audio/ogg"),
        ("clip.Wav", "audio/wav"),
        ("lossless.FLAC", "audio/flac"),
        ("mesh.FbX", "model/fbx"),
        ("model.RBXM", "application/octet-stream"),
        ("place.Rbxl", "application/octet-stream"),
        ("model.RbxmX", "application/xml"),
        ("place.RBXLX", "application/xml"),
        ("vid.Mp4", "video/mp4"),
        ("vid.MOV", "video/quicktime"),
        ("cfg.JsOn", "application/json"),
        ("README", "application/octet-stream"),
        ("notes.xyz", "application/octet-stream"),
        ("my.cool.badge.v2.Png", "image/png"),
        ("archive.tar.gz", "application/octet-stream"),
    ];
    for (name, expected) in cases {
        assert_eq!(content_type_for(name), expected, "{name}");
    }
}

#[test]
fn plan_multipart_skips_colliding_boundary() {
    let spec = spec_from(json!({"/v1/upload/{id}": {"post": {}}}));
    let (client, _, _) = client_for(spec, Credentials::none());
    let op = "POST svc/v1/upload/{id}";
    let p = params(json!({"id": 1}));

    let plan = client
        .plan(
            op,
            &p,
            CallBody::Multipart {
                fields: vec![("name".to_owned(), "Pass".to_owned())],
                files: vec![FormFile {
                    field: "imageFile".to_owned(),
                    file_name: "icon.png".to_owned(),
                    content_type: "image/png".to_owned(),
                    data: b"prefix rollout-form-0 suffix".to_vec(),
                }],
            },
            &CallOptions::default(),
        )
        .unwrap();
    match plan.request.body.unwrap() {
        Body::Bytes { content_type, data } => {
            assert_eq!(content_type, "multipart/form-data; boundary=rollout-form-1");
            assert!(data.starts_with(b"--rollout-form-1\r\n"));
        }
        other => panic!("{other:?}"),
    }

    let plan = client
        .plan(
            op,
            &p,
            CallBody::Multipart {
                fields: vec![("desc".to_owned(), "has rollout-form-0".to_owned())],
                files: vec![FormFile {
                    field: "imageFile".to_owned(),
                    file_name: "icon.png".to_owned(),
                    content_type: "image/png".to_owned(),
                    data: b"has rollout-form-1".to_vec(),
                }],
            },
            &CallOptions::default(),
        )
        .unwrap();
    match plan.request.body.unwrap() {
        Body::Bytes { content_type, .. } => {
            assert_eq!(content_type, "multipart/form-data; boundary=rollout-form-2");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn plan_multipart_decodes_fields_and_file() {
    let spec = spec_from(json!({"/v1/badges/{universeId}": {"post": {}}}));
    let (client, _, _) = client_for(spec, Credentials::none());
    let icon = vec![0x89, b'P', b'N', b'G', 0xFF];
    let plan = client
        .plan(
            "POST svc/v1/badges/{universeId}",
            &params(json!({"universeId": 7})),
            CallBody::Multipart {
                fields: vec![
                    ("name".to_owned(), "Gold Medal".to_owned()),
                    ("description".to_owned(), "Awarded for winning".to_owned()),
                ],
                files: vec![FormFile {
                    field: "files".to_owned(),
                    file_name: "icon.png".to_owned(),
                    content_type: content_type_for("icon.png").to_owned(),
                    data: icon.clone(),
                }],
            },
            &CallOptions::default(),
        )
        .unwrap();

    assert!(header(&plan, "content-type").is_none());
    let (content_type, data) = match plan.request.body.unwrap() {
        Body::Bytes { content_type, data } => (content_type, data),
        other => panic!("{other:?}"),
    };
    let boundary = content_type
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap();
    let delim = format!("--{boundary}").into_bytes();
    let sections = split_bytes(&data, &delim);
    assert_eq!(sections.len(), 5);
    assert!(sections[0].is_empty());
    assert_eq!(sections[4], b"--\r\n");

    let mut decoded: Vec<(&str, &[u8])> = Vec::new();
    for section in &sections[1..4] {
        let part = section
            .strip_prefix(b"\r\n")
            .unwrap()
            .strip_suffix(b"\r\n")
            .unwrap();
        let sep = part.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = std::str::from_utf8(&part[..sep]).unwrap();
        decoded.push((headers, &part[sep + 4..]));
    }
    assert_eq!(
        decoded[0],
        (
            "Content-Disposition: form-data; name=\"name\"",
            b"Gold Medal".as_slice()
        )
    );
    assert_eq!(
        decoded[1],
        (
            "Content-Disposition: form-data; name=\"description\"",
            b"Awarded for winning".as_slice()
        )
    );
    assert_eq!(
        decoded[2],
        (
            concat!(
                "Content-Disposition: form-data; name=\"files\"; filename=\"icon.png\"\r\n",
                "Content-Type: image/png",
            ),
            icon.as_slice()
        )
    );
}

#[test]
fn plan_multipart_preserves_path_query_and_credentials() {
    let spec = spec_from(json!({
        "/v1/universes/{universeId}/passes": {
            "post": {
                "security": [{"roblox-api-key": []}],
                "parameters": [
                    {"name": "universeId", "in": "path", "required": true},
                    {"name": "dryRun", "in": "query"}
                ]
            }
        }
    }));
    let (client, _, _) = client_for(spec, creds(true, true));
    let op = "POST svc/v1/universes/{universeId}/passes";
    let p = params(json!({"universeId": 42, "dryRun": true}));

    let json_plan = client
        .plan(
            op,
            &p,
            CallBody::Json(json!({"name": "VIP"})),
            &CallOptions::default(),
        )
        .unwrap();
    let form_plan = client
        .plan(
            op,
            &p,
            CallBody::Multipart {
                fields: vec![("name".to_owned(), "VIP".to_owned())],
                files: vec![],
            },
            &CallOptions::default(),
        )
        .unwrap();

    assert_eq!(
        form_plan.request.url,
        "https://svc.roblox.com/v1/universes/42/passes?dryRun=true"
    );
    assert_eq!(form_plan.request.url, json_plan.request.url);
    assert_eq!(form_plan.request.headers, json_plan.request.headers);
    assert_eq!(header(&form_plan, "x-api-key"), Some(KEY));
    assert_eq!(form_plan.auth, AuthUsed::ApiKey);
    assert_eq!(form_plan.csrf, json_plan.csrf);
}

#[test]
fn plan_multipart_body_error_reports_operation_and_reason() {
    let spec = spec_from(json!({"/v1/upload/{id}": {"post": {}}}));
    let (client, _, _) = client_for(spec, Credentials::none());
    let op = "POST svc/v1/upload/{id}";
    let p = params(json!({"id": 1}));

    let err = client
        .plan(
            op,
            &p,
            CallBody::Multipart {
                fields: vec![],
                files: vec![FormFile {
                    field: "imageFile".to_owned(),
                    file_name: "icon.png".to_owned(),
                    content_type: "image/png\r\nBad: 1".to_owned(),
                    data: vec![1],
                }],
            },
            &CallOptions::default(),
        )
        .unwrap_err();
    match &err {
        ClientError::Body { operation, message } => {
            assert_eq!(operation, op);
            assert_eq!(
                err.to_string(),
                format!("{op}: could not build the request body: {message}")
            );
        }
        other => panic!("{other:?}"),
    }

    let all_boundaries: String = (0..MAX_BOUNDARY_ATTEMPTS)
        .map(|n| format!("rollout-form-{n} "))
        .collect();
    let err = client
        .plan(
            op,
            &p,
            CallBody::Multipart {
                fields: vec![("blob".to_owned(), all_boundaries)],
                files: vec![],
            },
            &CallOptions::default(),
        )
        .unwrap_err();
    assert!(matches!(err, ClientError::Body { .. }), "{err:?}");
    assert!(
        err.to_string()
            .starts_with(&format!("{op}: could not build the request body: "))
    );
}

// ---------- a request sent again after an attempt that may have been carried out (round 15) ----------
//
// The state store classifies the answer to a save: 412 is a conflict, 429 is a rate limit. Both say
// "not done" when they answer the first attempt, and neither does when an earlier attempt of the
// same request may have been carried out. The client hands the sender's knowledge on with the error.

/// A client whose sender retries as it does in the binary: four attempts.
fn retrying_client() -> (TestClient, FakeTransport) {
    let transport = FakeTransport::new();
    let sender = Sender::new(transport.clone(), FakeClock::new(), RetryPolicy::default());
    let client = Client::new(Arc::new(fallback_spec()), sender, creds(true, false));
    (client, transport)
}

const PATCH_W: &str = "PATCH svc/v1/w/{x}";
const POST_W: &str = "POST svc/v1/w/{x}";

fn patch_error(client: &TestClient) -> ClientError {
    run(client.call(
        PATCH_W,
        &params(json!({"x": 1})),
        CallBody::Json(json!({"value": 1})),
        &CallOptions::default(),
    ))
    .unwrap_err()
}

#[test]
fn a_refusal_that_follows_a_server_error_says_an_earlier_attempt_may_have_been_carried_out() {
    let (client, transport) = retrying_client();
    transport.push_json(503, json!({"message": "unavailable"}));
    transport.push_json(412, json!({"message": "etag mismatch"}));
    let error = patch_error(&client);
    match &error {
        ClientError::Http {
            status,
            earlier_attempt_may_have_been_carried_out,
            ..
        } => {
            assert_eq!(*status, 412);
            assert!(*earlier_attempt_may_have_been_carried_out);
        }
        other => panic!("{other:?}"),
    }
    assert!(error.may_have_been_carried_out());
    assert_eq!(transport.requests().len(), 2);
}

#[test]
fn a_refusal_of_the_first_attempt_says_nothing_was_carried_out() {
    let (client, transport) = retrying_client();
    transport.push_json(412, json!({"message": "etag mismatch"}));
    let error = patch_error(&client);
    match &error {
        ClientError::Http {
            status,
            earlier_attempt_may_have_been_carried_out,
            ..
        } => {
            assert_eq!(*status, 412);
            assert!(!*earlier_attempt_may_have_been_carried_out);
        }
        other => panic!("{other:?}"),
    }
    assert!(!error.may_have_been_carried_out());
}

#[test]
fn a_refusal_that_follows_only_rate_limits_says_nothing_was_carried_out() {
    let (client, transport) = retrying_client();
    transport.push_json(429, json!({"message": "slow down"}));
    transport.push_json(412, json!({"message": "etag mismatch"}));
    let error = patch_error(&client);
    assert!(matches!(error, ClientError::Http { status: 412, .. }));
    assert!(!error.may_have_been_carried_out(), "{error:?}");
    assert_eq!(transport.requests().len(), 2);
}

#[test]
fn rate_limits_that_outlast_the_retries_after_a_server_error_say_so() {
    let (client, transport) = retrying_client();
    transport.push_json(503, json!({"message": "unavailable"}));
    for _ in 0..3 {
        transport.push_json(429, json!({"message": "slow down"}));
    }
    let error = patch_error(&client);
    assert!(matches!(error, ClientError::Http { status: 429, .. }));
    assert!(error.may_have_been_carried_out(), "{error:?}");
    assert_eq!(transport.requests().len(), 4);
}

#[test]
fn a_transport_error_after_retries_is_a_request_that_may_have_been_carried_out() {
    let (client, transport) = retrying_client();
    for _ in 0..4 {
        transport.push_error(TransportError::Timeout);
    }
    let error = patch_error(&client);
    assert!(matches!(error, ClientError::Transport { .. }), "{error:?}");
    assert!(error.may_have_been_carried_out());
}

#[test]
fn a_request_that_ran_out_of_time_may_have_been_carried_out_only_after_an_attempt_that_may() {
    let (client, transport) = retrying_client();
    transport.push_json(503, json!({"message": "unavailable"}));
    transport.push_json(200, json!({}));
    // The 503 is answered at once, and its retry would wait 500 ms: past 400 ms.
    let after_a_5xx = run(client.call(
        PATCH_W,
        &params(json!({"x": 1})),
        CallBody::Json(json!({})),
        &CallOptions {
            dispatch_by: Some(Duration::from_millis(400)),
            ..CallOptions::default()
        },
    ))
    .unwrap_err();
    assert_eq!(after_a_5xx.ran_out_of_time(), Some(true));
    assert!(after_a_5xx.may_have_been_carried_out(), "{after_a_5xx:?}");
    // Past the time before anything was sent: nothing could have been carried out.
    let (client, _) = retrying_client();
    let before = run(client.call(
        PATCH_W,
        &params(json!({"x": 1})),
        CallBody::Json(json!({})),
        &CallOptions {
            dispatch_by: Some(Duration::ZERO),
            ..CallOptions::default()
        },
    ))
    .unwrap_err();
    assert_eq!(before.ran_out_of_time(), Some(false));
    assert!(!before.may_have_been_carried_out(), "{before:?}");
}

#[test]
fn an_answer_says_by_its_status_what_it_leaves_open() {
    let http = |status: u16, earlier: bool| ClientError::Http {
        operation: "PATCH svc/v1/w/{x}".to_owned(),
        status,
        message: String::new(),
        code: None,
        excerpt: String::new(),
        earlier_attempt_may_have_been_carried_out: earlier,
    };
    // Roblox refusing the request, with nothing before it: not done.
    for status in [400, 401, 403, 404, 409, 412, 422, 429, 499] {
        assert!(!http(status, false).may_have_been_carried_out(), "{status}");
    }
    // A request that timed out, and a server that failed: nobody can say what became of it.
    for status in [408, 500, 501, 502, 503, 504, 599] {
        assert!(http(status, false).may_have_been_carried_out(), "{status}");
    }
    // Anything that is not an answer to a request ("not done") is not taken for a refusal.
    for status in [301, 302, 307] {
        assert!(http(status, false).may_have_been_carried_out(), "{status}");
    }
    // An earlier attempt that may have been carried out makes every answer open.
    for status in [400, 404, 412, 429] {
        assert!(http(status, true).may_have_been_carried_out(), "{status}");
    }
}

#[test]
fn an_error_for_a_request_that_was_never_sent_was_not_carried_out() {
    for error in [
        ClientError::UnknownOperation { id: "x".into() },
        ClientError::MissingParameter {
            operation: "op".into(),
            name: "x".into(),
        },
        ClientError::NeedsCredential {
            operation: "op".into(),
            reason: "set ROLLOUT_API_KEY".into(),
        },
        ClientError::Body {
            operation: "op".into(),
            message: "bad".into(),
        },
    ] {
        assert!(!error.may_have_been_carried_out(), "{error:?}");
    }
}

#[test]
fn a_post_that_was_answered_by_a_server_error_is_open_by_its_status_alone() {
    // A create is never sent again, so the answer has no earlier attempt, and a 503 says what it is.
    let (client, transport) = retrying_client();
    transport.push_json(503, json!({"message": "unavailable"}));
    let error = run(client.call(
        POST_W,
        &params(json!({"x": 1})),
        CallBody::Json(json!({})),
        &CallOptions::default(),
    ))
    .unwrap_err();
    match &error {
        ClientError::Http {
            earlier_attempt_may_have_been_carried_out,
            ..
        } => assert!(!*earlier_attempt_may_have_been_carried_out),
        other => panic!("{other:?}"),
    }
    assert!(error.may_have_been_carried_out());
    assert_eq!(transport.requests().len(), 1);
}
