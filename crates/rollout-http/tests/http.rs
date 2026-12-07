use std::str::FromStr;
use std::time::Duration;

use rollout_http::testing::{FakeClock, FakeTransport};
use rollout_http::{
    Body, Clock, HttpRequest, HttpResponse, Method, RateLimit, RateLimiter, Redirects,
    ReqwestTransport, RetryPolicy, Secret, SendError, SendOptions, Sender, SystemClock, Transport,
    TransportError, redact,
};
use serde_json::json;

fn get_request(url: &str) -> HttpRequest {
    HttpRequest::new(Method::Get, url)
}

fn post_request(url: &str) -> HttpRequest {
    HttpRequest::new(Method::Post, url)
}

#[test]
fn secret_debug_display_and_redact() {
    let api_key = Secret::new("super-secret-api-key");
    let cookie = Secret::new("_|WARNING:-DO-NOT-SHARE-THIS|--cookie-value");
    let empty = Secret::new("");

    assert_eq!(api_key.expose(), "super-secret-api-key");
    assert!(!api_key.is_empty());
    assert!(empty.is_empty());

    assert_eq!(format!("{api_key}"), "[redacted]");
    assert_eq!(format!("{api_key:?}"), "[redacted]");
    assert!(!format!("{cookie}").contains("cookie-value"));
    assert!(!format!("{cookie:?}").contains("cookie-value"));

    let text = "key=super-secret-api-key cookie=_|WARNING:-DO-NOT-SHARE-THIS|--cookie-value again=super-secret-api-key";
    let redacted = redact(text, &[&api_key, &empty, &cookie]);
    assert_eq!(
        redacted,
        "key=[redacted] cookie=[redacted] again=[redacted]"
    );

    // Empty secrets alone leave text unchanged.
    assert_eq!(redact("unchanged", &[&empty]), "unchanged");

    // Overlapping secrets redact the longer match first and never re-redact "[redacted]".
    let short = Secret::new("abc");
    let long = Secret::new("abcdef");
    let word = Secret::new("redacted");
    assert_eq!(
        redact("value=abcdef and redacted", &[&short, &long, &word]),
        "value=[redacted] and [redacted]"
    );
}

#[test]
fn method_formatting_and_case_insensitive_parsing() {
    let cases = [
        (Method::Get, "GET"),
        (Method::Post, "POST"),
        (Method::Put, "PUT"),
        (Method::Patch, "PATCH"),
        (Method::Delete, "DELETE"),
    ];

    for (method, expected) in cases {
        assert_eq!(method.as_str(), expected);
        assert_eq!(method.to_string(), expected);
        assert_eq!(Method::from_str(expected).unwrap(), method);
        assert_eq!(Method::from_str(&expected.to_lowercase()).unwrap(), method);
    }
    assert_eq!(Method::from_str("PaTcH").unwrap(), Method::Patch);
    assert!(Method::from_str("OPTIONS").is_err());
    assert!(Method::from_str("").is_err());
}

#[test]
fn http_response_helpers() {
    let response = HttpResponse {
        status: 201,
        headers: vec![
            ("Content-Type".to_owned(), "application/json".to_owned()),
            ("X-Custom-Header".to_owned(), "hello".to_owned()),
        ],
        body: br#"{"id":42,"name":"place"}"#.to_vec(),
    };

    assert!(response.is_success());
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(response.header("X-CUSTOM-HEADER"), Some("hello"));
    assert_eq!(response.header("missing"), None);
    assert_eq!(response.text(), r#"{"id":42,"name":"place"}"#);
    assert_eq!(response.json().unwrap(), json!({"id": 42, "name": "place"}));

    let non_utf8 = HttpResponse {
        status: 404,
        headers: vec![],
        body: vec![0xff, b'o', b'k'],
    };
    assert!(!non_utf8.is_success());
    assert_eq!(non_utf8.text(), "\u{fffd}ok");
    assert!(non_utf8.json().is_err());
}

#[tokio::test]
async fn returns_200_after_one_attempt_with_no_sleep() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_json(200, json!({"ok": true}));

    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let resp = sender
        .send(
            get_request("https://example.test/v1"),
            SendOptions::default(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status, 200);
    assert_eq!(resp.json().unwrap(), json!({"ok": true}));
    assert_eq!(transport.requests().len(), 1);
    assert_eq!(transport.remaining(), 0);
    assert!(clock.sleeps().is_empty());
}

#[tokio::test]
async fn get_retried_on_503_with_exact_backoff_until_success() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(503, vec![], "unavailable 1");
    transport.push_response(503, vec![], "unavailable 2");
    transport.push_response(503, vec![], "unavailable 3");
    transport.push_response(200, vec![], "recovered");

    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let resp = sender
        .send(
            get_request("https://example.test/item"),
            SendOptions::default(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status, 200);
    assert_eq!(resp.text(), "recovered");
    assert_eq!(transport.requests().len(), 4);
    assert_eq!(
        clock.sleeps(),
        vec![
            Duration::from_millis(500),
            Duration::from_millis(1000),
            Duration::from_millis(2000),
        ]
    );
}

#[tokio::test]
async fn get_retried_on_500_502_504_and_stops_at_max_attempts() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(500, vec![], "err 1");
    transport.push_response(502, vec![], "err 2");
    transport.push_response(504, vec![], "err 3");
    transport.push_response(503, vec![], "final 503");
    // Extra response that must not be consumed.
    transport.push_response(200, vec![], "unreachable");

    let policy = RetryPolicy {
        max_attempts: 4,
        ..RetryPolicy::default()
    };
    let sender = Sender::new(transport.clone(), clock.clone(), policy);
    let resp = sender
        .send(
            get_request("https://example.test/flaky"),
            SendOptions::default(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status, 503);
    assert_eq!(resp.text(), "final 503");
    assert_eq!(transport.requests().len(), 4);
    assert_eq!(transport.remaining(), 1);
    assert_eq!(
        clock.sleeps(),
        vec![
            Duration::from_millis(500),
            Duration::from_millis(1000),
            Duration::from_millis(2000),
        ]
    );
}

#[tokio::test]
async fn post_not_retried_on_503_unless_idempotent() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(503, vec![], "busy");
    transport.push_response(200, vec![], "later");

    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let resp = sender
        .send(
            post_request("https://example.test/create"),
            SendOptions::default(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status, 503);
    assert_eq!(transport.requests().len(), 1);
    assert_eq!(transport.remaining(), 1);
    assert!(clock.sleeps().is_empty());

    // Now mark POST as idempotent: it retries on 503.
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(503, vec![], "busy");
    transport.push_response(200, vec![], "created");

    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let mut req = post_request("https://example.test/idempotent");
    req.idempotent = true;

    let resp = sender.send(req, SendOptions::default()).await.unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(transport.requests().len(), 2);
    assert_eq!(clock.sleeps(), vec![Duration::from_millis(500)]);
}

#[tokio::test]
async fn put_and_delete_are_always_repeatable() {
    for method in [Method::Put, Method::Delete] {
        let transport = FakeTransport::new();
        let clock = FakeClock::new();
        transport.push_response(503, vec![], "retry");
        transport.push_response(204, vec![], vec![]);

        let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
        let resp = sender
            .send(
                HttpRequest::new(method, "https://example.test/resource"),
                SendOptions::default(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status, 204);
        assert_eq!(transport.requests().len(), 2);
        assert_eq!(clock.sleeps(), vec![Duration::from_millis(500)]);
    }
}

#[tokio::test]
async fn post_retried_on_429_honouring_retry_after_and_cap() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(
        429,
        vec![("Retry-After".to_owned(), "7".to_owned())],
        "slow down",
    );
    transport.push_response(
        429,
        vec![("retry-after".to_owned(), "999".to_owned())],
        "way too fast",
    );
    transport.push_response(
        429,
        vec![("retry-after".to_owned(), "not-a-number".to_owned())],
        "fallback to backoff",
    );
    transport.push_response(201, vec![], "accepted");

    let policy = RetryPolicy {
        max_attempts: 4,
        base_delay: Duration::from_millis(500),
        max_delay: Duration::from_secs(30),
        max_retry_after: Duration::from_secs(60),
    };
    let sender = Sender::new(transport.clone(), clock.clone(), policy);

    let resp = sender
        .send(
            post_request("https://example.test/write"),
            SendOptions::default(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status, 201);
    assert_eq!(transport.requests().len(), 4);
    assert_eq!(
        clock.sleeps(),
        vec![
            Duration::from_secs(7),
            Duration::from_secs(60), // capped at max_retry_after
            Duration::from_secs(2), // a write after a 429 with no usable Retry-After: the short backoff, 500 ms * 2^2
        ]
    );
}

#[tokio::test]
async fn a_429_with_no_retry_after_waits_5_10_and_20_seconds() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    for _ in 0..3 {
        transport.push_response(429, vec![], "{\"errors\":[{\"code\":0,\"message\":\"\"}]}");
    }
    transport.push_response(200, vec![], "ok");
    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let resp = sender
        .send(
            HttpRequest::new(Method::Get, "https://example.test/read"),
            SendOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(
        clock.sleeps(),
        vec![
            Duration::from_secs(5),
            Duration::from_secs(10),
            Duration::from_secs(20)
        ]
    );
}

/// Round 52: the long waits after a 429 with no `Retry-After` are for a read. A write is retried with the short backoff,
/// so it is not sent long after the reads that shaped it (a write retried 35 seconds after the guard's read was seen).
#[tokio::test]
async fn a_write_after_a_429_with_no_retry_after_keeps_the_short_backoff() {
    for method in [Method::Post, Method::Put, Method::Patch, Method::Delete] {
        let transport = FakeTransport::new();
        let clock = FakeClock::new();
        for _ in 0..3 {
            transport.push_response(429, vec![], "{\"errors\":[{\"code\":0,\"message\":\"\"}]}");
        }
        transport.push_response(200, vec![], "ok");
        let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
        let mut request = HttpRequest::new(method, "https://example.test/write");
        request.idempotent = true;
        let resp = sender.send(request, SendOptions::default()).await.unwrap();
        assert_eq!(resp.status, 200, "{method}");
        assert_eq!(
            clock.sleeps(),
            vec![
                Duration::from_millis(500),
                Duration::from_secs(1),
                Duration::from_secs(2)
            ],
            "{method}"
        );
    }
}

/// A `Retry-After` the answer gives is waited for by a write too, up to the cap: it is Roblox's own word.
#[tokio::test]
async fn a_write_after_a_429_with_a_retry_after_waits_for_it() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(429, vec![("retry-after".to_owned(), "7".to_owned())], "");
    transport.push_response(200, vec![], "ok");
    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let resp = sender
        .send(
            post_request("https://example.test/write"),
            SendOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(clock.sleeps(), vec![Duration::from_secs(7)]);
}

#[tokio::test]
async fn a_429_wait_follows_the_policys_base_so_a_zero_base_never_sleeps_and_a_5xx_keeps_its_backoff()
 {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(429, vec![], "slow");
    transport.push_response(429, vec![], "slow");
    transport.push_response(200, vec![], "ok");
    let policy = RetryPolicy {
        base_delay: Duration::ZERO,
        ..RetryPolicy::default()
    };
    let sender = Sender::new(transport.clone(), clock.clone(), policy);
    let resp = sender
        .send(
            HttpRequest::new(Method::Get, "https://example.test/read"),
            SendOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(clock.sleeps(), vec![Duration::ZERO, Duration::ZERO]);

    // A 503 keeps the backoff it had.
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(503, vec![], "busy");
    transport.push_response(200, vec![], "ok");
    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    sender
        .send(
            HttpRequest::new(Method::Get, "https://example.test/read"),
            SendOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(clock.sleeps(), vec![Duration::from_millis(500)]);
}

#[tokio::test]
async fn returns_429_when_attempts_exhausted() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(429, vec![("retry-after".to_owned(), "1".to_owned())], "1");
    transport.push_response(429, vec![("retry-after".to_owned(), "1".to_owned())], "2");

    let policy = RetryPolicy {
        max_attempts: 2,
        ..RetryPolicy::default()
    };
    let sender = Sender::new(transport.clone(), clock.clone(), policy);

    let resp = sender
        .send(
            post_request("https://example.test/write"),
            SendOptions::default(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status, 429);
    assert_eq!(resp.text(), "2");
    assert_eq!(transport.requests().len(), 2);
    assert_eq!(clock.sleeps(), vec![Duration::from_secs(1)]);
}

#[tokio::test]
async fn network_failure_retried_for_get_and_not_for_post() {
    // GET retries until max_attempts and reports total attempts.
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_error(TransportError::Timeout);
    transport.push_error(TransportError::Connect("dns failed".to_owned()));
    transport.push_error(TransportError::Timeout);

    let policy = RetryPolicy {
        max_attempts: 3,
        ..RetryPolicy::default()
    };
    let sender = Sender::new(transport.clone(), clock.clone(), policy.clone());
    let err = sender
        .send(
            get_request("https://example.test/down"),
            SendOptions::default(),
        )
        .await
        .unwrap_err();

    assert_eq!(
        err,
        SendError::Transport {
            attempts: 3,
            source: TransportError::Timeout,
        }
    );
    assert_eq!(transport.requests().len(), 3);
    assert_eq!(
        clock.sleeps(),
        vec![Duration::from_millis(500), Duration::from_millis(1000)]
    );

    // Non-idempotent POST does not retry network failure and reports 1 attempt.
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_error(TransportError::Connect("reset".to_owned()));
    transport.push_response(200, vec![], "should not be sent");

    let sender = Sender::new(transport.clone(), clock.clone(), policy);
    let err = sender
        .send(
            post_request("https://example.test/mutate"),
            SendOptions::default(),
        )
        .await
        .unwrap_err();

    assert_eq!(
        err,
        SendError::Transport {
            attempts: 1,
            source: TransportError::Connect("reset".to_owned()),
        }
    );
    assert_eq!(transport.requests().len(), 1);
    assert_eq!(transport.remaining(), 1);
    assert!(clock.sleeps().is_empty());
}

#[tokio::test]
async fn csrf_handshake_reuses_token_and_avoids_infinite_loops() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();

    // First call: 403 with token, then immediate resend succeeds.
    transport.push_response(
        403,
        vec![("X-CSRF-Token".to_owned(), "tok-1".to_owned())],
        "csrf required",
    );
    transport.push_response(200, vec![], "first ok");
    // Second call: carries stored token immediately.
    transport.push_response(200, vec![], "second ok");

    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());

    let first = sender
        .send(
            post_request("https://example.test/a"),
            SendOptions {
                csrf: true,
                ..SendOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(first.status, 200);
    assert_eq!(first.text(), "first ok");

    let second = sender
        .send(
            post_request("https://example.test/b"),
            SendOptions {
                csrf: true,
                ..SendOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(second.status, 200);
    assert_eq!(second.text(), "second ok");

    // No sleeps during CSRF handshake.
    assert!(clock.sleeps().is_empty());

    let requests = transport.requests();
    assert_eq!(requests.len(), 3);
    assert!(
        !requests[0]
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("x-csrf-token"))
    );
    assert_eq!(
        requests[1].headers,
        vec![("x-csrf-token".to_owned(), "tok-1".to_owned())]
    );
    assert_eq!(
        requests[2].headers,
        vec![("x-csrf-token".to_owned(), "tok-1".to_owned())]
    );

    // No infinite loop if the server keeps returning 403 with a new token.
    transport.push_response(
        403,
        vec![("x-csrf-token".to_owned(), "tok-2".to_owned())],
        "still 403 #1",
    );
    transport.push_response(
        403,
        vec![("x-csrf-token".to_owned(), "tok-3".to_owned())],
        "still 403 #2",
    );
    transport.push_response(200, vec![], "must not reach");

    let third = sender
        .send(
            post_request("https://example.test/c"),
            SendOptions {
                csrf: true,
                ..SendOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(third.status, 403);
    assert_eq!(third.text(), "still 403 #2");
    assert_eq!(transport.remaining(), 1);
    assert_eq!(transport.requests().len(), 5);
    assert_eq!(
        transport.requests()[3].headers,
        vec![("x-csrf-token".to_owned(), "tok-1".to_owned())]
    );
    assert_eq!(
        transport.requests()[4].headers,
        vec![("x-csrf-token".to_owned(), "tok-2".to_owned())]
    );

    // Use up the response the loop guard left in the queue, so the next part starts clean.
    let drained = sender
        .send(
            post_request("https://example.test/drain"),
            SendOptions {
                csrf: false,
                ..SendOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(drained.text(), "must not reach");
    assert_eq!(transport.remaining(), 0);

    // If the server returns 403 with the exact same token we sent ("tok-3"), do not resend.
    transport.push_response(
        403,
        vec![("x-csrf-token".to_owned(), "tok-3".to_owned())],
        "forbidden even with tok-3",
    );
    let fourth = sender
        .send(
            post_request("https://example.test/d"),
            SendOptions {
                csrf: true,
                ..SendOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(fourth.status, 403);
    assert_eq!(fourth.text(), "forbidden even with tok-3");
    assert_eq!(transport.requests().len(), 7);
    assert_eq!(
        transport.requests()[6].headers,
        vec![("x-csrf-token".to_owned(), "tok-3".to_owned())]
    );
}

#[tokio::test]
async fn csrf_handshake_skipped_when_disabled_and_does_not_count_as_attempt() {
    // Disabled when options.csrf is false.
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(
        403,
        vec![("x-csrf-token".to_owned(), "ignored-token".to_owned())],
        "no csrf",
    );

    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let resp = sender
        .send(
            post_request("https://example.test/no-csrf"),
            SendOptions {
                csrf: false,
                ..SendOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(resp.status, 403);
    assert_eq!(transport.requests().len(), 1);
    assert!(clock.sleeps().is_empty());

    // CSRF resend does not count as an attempt against max_attempts.
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(
        403,
        vec![("x-csrf-token".to_owned(), "fresh".to_owned())],
        "need csrf",
    );
    transport.push_response(503, vec![], "attempt 1 fails");
    transport.push_response(200, vec![], "attempt 2 succeeds");

    let policy = RetryPolicy {
        max_attempts: 2,
        ..RetryPolicy::default()
    };
    let sender = Sender::new(transport.clone(), clock.clone(), policy);
    let resp = sender
        .send(
            get_request("https://example.test/csrf-then-503"),
            SendOptions {
                csrf: true,
                ..SendOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(transport.requests().len(), 3);
    assert_eq!(clock.sleeps(), vec![Duration::from_millis(500)]);
}

#[tokio::test]
async fn non_retryable_4xx_returned_immediately() {
    for status in [400, 401, 403, 404] {
        let transport = FakeTransport::new();
        let clock = FakeClock::new();
        transport.push_response(status, vec![], "client error");

        let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
        let resp = sender
            .send(
                get_request("https://example.test/err"),
                SendOptions {
                    csrf: true,
                    ..SendOptions::default()
                },
            )
            .await
            .unwrap();

        assert_eq!(resp.status, status);
        assert_eq!(transport.requests().len(), 1);
        assert!(clock.sleeps().is_empty());
    }
}

#[tokio::test]
async fn rate_limiter_bucket_behaviour() {
    let clock = FakeClock::new();
    let limiter = RateLimiter::new(clock.clone());

    // Unknown key never waits.
    limiter.acquire("unknown").await;
    limiter.acquire("unknown").await;
    assert!(clock.sleeps().is_empty());

    // Key "a": 2 tokens per 1 second -> 1 token every 500ms.
    limiter.set_limit(
        "a",
        RateLimit {
            max: 2,
            per: Duration::from_secs(1),
        },
    );
    // Independent key "b": 1 token per 2 seconds.
    limiter.set_limit(
        "b",
        RateLimit {
            max: 1,
            per: Duration::from_secs(2),
        },
    );

    // Under the limit: no wait.
    limiter.acquire("a").await;
    limiter.acquire("a").await;
    assert!(clock.sleeps().is_empty());

    // Bucket "a" empty: waits exactly 500ms.
    limiter.acquire("a").await;
    assert_eq!(clock.sleeps(), vec![Duration::from_millis(500)]);

    // Key "b" is independent and still has its initial token.
    limiter.acquire("b").await;
    assert_eq!(clock.sleeps(), vec![Duration::from_millis(500)]);

    // Partial refill over time for "a": advance 200ms -> needs 300ms more.
    clock.advance(Duration::from_millis(200));
    limiter.acquire("a").await;
    assert_eq!(
        clock.sleeps(),
        vec![Duration::from_millis(500), Duration::from_millis(300)]
    );

    // Full refill over time: advance 10s -> capped at max (2 tokens).
    clock.advance(Duration::from_secs(10));
    limiter.acquire("a").await;
    limiter.acquire("a").await;
    assert_eq!(clock.sleeps().len(), 2);
    limiter.acquire("a").await;
    assert_eq!(
        clock.sleeps(),
        vec![
            Duration::from_millis(500),
            Duration::from_millis(300),
            Duration::from_millis(500),
        ]
    );

    // Replacing a limit resets the bucket to full with the new rate.
    limiter.set_limit(
        "a",
        RateLimit {
            max: 1,
            per: Duration::from_millis(100),
        },
    );
    limiter.acquire("a").await;
    assert_eq!(clock.sleeps().len(), 3);
    limiter.acquire("a").await;
    assert_eq!(clock.sleeps().last(), Some(&Duration::from_millis(100)));
}

#[tokio::test]
async fn sender_applies_rate_limiter_before_every_attempt_including_retries() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(503, vec![], "fail");
    transport.push_response(200, vec![], "ok");

    let policy = RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::from_millis(100),
        max_delay: Duration::from_secs(1),
        max_retry_after: Duration::from_secs(10),
    };
    let sender = Sender::new(transport.clone(), clock.clone(), policy);
    sender.rate_limiter().set_limit(
        "op",
        RateLimit {
            max: 1,
            per: Duration::from_millis(400),
        },
    );

    let mut req = get_request("https://example.test/limited");
    req.rate_limit_key = Some("op".to_owned());

    let resp = sender.send(req, SendOptions::default()).await.unwrap();
    assert_eq!(resp.status, 200);
    // Attempt 1 takes the initial token (0ms wait), gets 503, sleeps backoff 100ms.
    // Attempt 2 acquires from "op": 100ms elapsed of 400ms needed -> waits 300ms more.
    assert_eq!(
        clock.sleeps(),
        vec![Duration::from_millis(100), Duration::from_millis(300)]
    );
}

#[tokio::test]
async fn backoff_is_capped_at_max_delay() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    for _ in 0..6 {
        transport.push_response(503, vec![], "busy");
    }

    let policy = RetryPolicy {
        max_attempts: 6,
        base_delay: Duration::from_secs(1),
        max_delay: Duration::from_secs(5),
        max_retry_after: Duration::from_secs(10),
    };
    let sender = Sender::new(transport.clone(), clock.clone(), policy);
    let resp = sender
        .send(
            get_request("https://example.test/cap"),
            SendOptions::default(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status, 503);
    assert_eq!(
        clock.sleeps(),
        vec![
            Duration::from_secs(1), // 1 * 2^0
            Duration::from_secs(2), // 1 * 2^1
            Duration::from_secs(4), // 1 * 2^2
            Duration::from_secs(5), // 1 * 2^3 = 8 -> capped at 5
            Duration::from_secs(5), // 1 * 2^4 = 16 -> capped at 5
        ]
    );
}

#[tokio::test]
async fn fake_transport_records_requests_and_errors_when_empty() {
    let transport = FakeTransport::new();
    transport.push_response(200, vec![], "done");
    assert_eq!(transport.remaining(), 1);

    let req = HttpRequest {
        method: Method::Patch,
        url: "https://example.test/universes/1".to_owned(),
        headers: vec![("x-custom".to_owned(), "val".to_owned())],
        body: Some(Body::Json(json!({"name": "My Game"}))),
        idempotent: true,
        rate_limit_key: Some("universes.patch".to_owned()),
        no_redirects: false,
        hide_url: false,
    };

    let resp = transport.send(&req).await.unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(transport.remaining(), 0);

    let err = transport.send(&req).await.unwrap_err();
    match err {
        TransportError::Other(msg) => assert!(msg.contains("empty"), "unexpected message: {msg}"),
        other => panic!("expected TransportError::Other, got {other:?}"),
    }

    let recorded = transport.requests();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0], req);
    assert_eq!(recorded[1], req);
}

#[tokio::test]
async fn sender_can_be_shared_across_concurrent_tasks() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    for i in 0..4 {
        transport.push_json(200, json!({"n": i}));
    }

    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let mut handles = Vec::new();
    for i in 0..4 {
        let sender = sender.clone();
        handles.push(tokio::spawn(async move {
            sender
                .send(
                    get_request(&format!("https://example.test/{i}")),
                    SendOptions::default(),
                )
                .await
        }));
    }

    for handle in handles {
        let resp = handle.await.unwrap().unwrap();
        assert_eq!(resp.status, 200);
    }
    assert_eq!(transport.requests().len(), 4);
    assert_eq!(transport.remaining(), 0);
}

#[test]
fn reqwest_transport_constructs_without_network() {
    let transport = ReqwestTransport::new("rollout-test/0.1", Duration::from_secs(10));
    assert!(transport.is_ok());

    let invalid = ReqwestTransport::new("bad\nuser-agent", Duration::from_secs(10));
    assert!(matches!(invalid, Err(TransportError::Other(_))));
}

// The redirect policy's effect on the wire is not tested here because that needs a server.
#[test]
fn reqwest_transport_default_redirects_is_same_host() {
    let transport = ReqwestTransport::new("rollout-test/0.1", Duration::from_secs(10)).unwrap();
    assert_eq!(transport.redirects(), Redirects::SameHost);
}

#[test]
fn reqwest_transport_with_redirects_reports_configured_policy() {
    let ua = "rollout-test/0.1";
    let timeout = Duration::from_secs(10);

    let none = ReqwestTransport::with_redirects(ua, timeout, Redirects::None).unwrap();
    assert_eq!(none.redirects(), Redirects::None);

    let same_host = ReqwestTransport::with_redirects(ua, timeout, Redirects::SameHost).unwrap();
    assert_eq!(same_host.redirects(), Redirects::SameHost);
}

#[test]
fn redirects_traits() {
    fn check<T: Copy + std::fmt::Debug + PartialEq + Eq>(value: T) -> (T, T, String) {
        let copy = value;
        assert_eq!(value, copy);
        (value, copy, format!("{value:?}"))
    }

    let (a1, a2, a_dbg) = check(Redirects::SameHost);
    let (b1, b2, b_dbg) = check(Redirects::None);

    assert_eq!(a1, a2);
    assert_eq!(b1, b2);
    assert_ne!(a1, b1);
    assert_eq!(a_dbg, "SameHost");
    assert_eq!(b_dbg, "None");
}

#[tokio::test]
async fn system_clock_basic() {
    let clock = SystemClock::new();
    let t0 = clock.now();
    clock.sleep(Duration::ZERO).await;
    let t1 = clock.now();
    assert!(t1 >= t0);
}

// `SendOptions::dispatch_by`: the time by which a request may still be dispatched.

fn by(seconds: u64) -> SendOptions {
    SendOptions {
        dispatch_by: Some(Duration::from_secs(seconds)),
        ..SendOptions::default()
    }
}

#[tokio::test]
async fn nothing_is_dispatched_at_or_after_the_time_allowed() {
    for (now, allowed) in [(10, 10), (11, 10)] {
        let transport = FakeTransport::new();
        let clock = FakeClock::new();
        clock.advance(Duration::from_secs(now));
        transport.push_response(200, vec![], "ok");
        let sender = Sender::new(transport.clone(), clock, RetryPolicy::default());
        let error = sender
            .send(post_request("https://example.test/w"), by(allowed))
            .await
            .unwrap_err();
        assert_eq!(
            error,
            SendError::TooLate {
                attempts: 0,
                outcome_unknown: false
            }
        );
        assert!(
            error
                .to_string()
                .contains("time allowed ran out before the request could be sent")
        );
        assert!(transport.requests().is_empty());
    }
}

#[tokio::test]
async fn a_request_in_time_is_sent_and_a_wait_that_would_end_late_is_not_slept() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    for _ in 0..3 {
        transport.push_response(
            429,
            vec![("retry-after".to_owned(), "120".to_owned())],
            "slow down",
        );
    }
    transport.push_response(200, vec![], "ok");
    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    // Attempts at 0 and 120 and 240 are in time; the wait after the third would end at 360, which
    // is not before 300, so it is not slept and the fourth request is not sent.
    let error = sender
        .send(post_request("https://example.test/w"), by(300))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        SendError::TooLate {
            attempts: 3,
            outcome_unknown: false
        }
    );
    assert_eq!(transport.requests().len(), 3);
    assert_eq!(
        clock.sleeps(),
        vec![Duration::from_secs(120), Duration::from_secs(120)]
    );
    assert_eq!(clock.now(), Duration::from_secs(240));
}

#[tokio::test]
async fn an_attempt_that_may_have_been_acted_on_is_reported_when_time_runs_out_after_it() {
    // (the answer, its Retry-After, whether the attempt may have been acted on)
    for (first, retry_after, expect_unknown) in [(503u16, None, true), (429, Some("50"), false)] {
        let transport = FakeTransport::new();
        let clock = FakeClock::new();
        let headers = retry_after
            .map(|seconds| vec![("retry-after".to_owned(), seconds.to_owned())])
            .unwrap_or_default();
        transport.push_response(first, headers, "no");
        transport.push_response(200, vec![], "ok");
        let sender = Sender::new(transport.clone(), clock, RetryPolicy::default());
        // The backoff is 500 ms and the Retry-After 50 s: both end after 400 ms.
        let options = SendOptions {
            dispatch_by: Some(Duration::from_millis(400)),
            ..SendOptions::default()
        };
        let error = sender
            .send(get_request("https://example.test/r"), options)
            .await
            .unwrap_err();
        assert_eq!(
            error,
            SendError::TooLate {
                attempts: 1,
                outcome_unknown: expect_unknown
            },
            "{first}"
        );
        assert_eq!(transport.requests().len(), 1);
    }
}

#[tokio::test]
async fn a_transport_error_is_reported_as_possibly_acted_on_when_time_runs_out() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_error(TransportError::Timeout);
    transport.push_response(200, vec![], "ok");
    let sender = Sender::new(transport.clone(), clock, RetryPolicy::default());
    let options = SendOptions {
        dispatch_by: Some(Duration::from_millis(400)),
        ..SendOptions::default()
    };
    let error = sender
        .send(get_request("https://example.test/r"), options)
        .await
        .unwrap_err();
    assert_eq!(
        error,
        SendError::TooLate {
            attempts: 1,
            outcome_unknown: true
        }
    );
}

#[tokio::test]
async fn a_rate_limit_wait_that_would_end_late_is_not_slept() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(200, vec![], "ok");
    transport.push_response(200, vec![], "ok");
    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    sender.rate_limiter().set_limit(
        "op",
        RateLimit {
            max: 1,
            per: Duration::from_secs(100),
        },
    );
    let mut first = get_request("https://example.test/a");
    first.rate_limit_key = Some("op".to_owned());
    let mut second = get_request("https://example.test/b");
    second.rate_limit_key = Some("op".to_owned());
    assert_eq!(sender.send(first, by(60)).await.unwrap().status, 200);
    // The next token is 100 seconds away, past the 60 allowed.
    let error = sender.send(second, by(60)).await.unwrap_err();
    assert_eq!(
        error,
        SendError::TooLate {
            attempts: 0,
            outcome_unknown: false
        }
    );
    assert_eq!(transport.requests().len(), 1);
    assert!(clock.sleeps().is_empty());
}

#[tokio::test]
async fn a_request_with_no_time_limit_waits_as_before() {
    let transport = FakeTransport::new();
    let clock = FakeClock::new();
    transport.push_response(429, vec![("retry-after".to_owned(), "120".to_owned())], "");
    transport.push_response(200, vec![], "ok");
    let sender = Sender::new(transport, clock.clone(), RetryPolicy::default());
    let resp = sender
        .send(
            post_request("https://example.test/w"),
            SendOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(clock.sleeps(), vec![Duration::from_secs(120)]);
}

// A wait that ends late is followed by a check, immediately before the request is dispatched.

/// A clock whose sleeps end `extra` late, as a real sleep can on a busy or suspended machine.
#[derive(Clone)]
struct Oversleeping {
    clock: FakeClock,
    extra: Duration,
}

impl Clock for Oversleeping {
    fn now(&self) -> Duration {
        self.clock.now()
    }

    async fn sleep(&self, duration: Duration) {
        self.clock.advance(duration + self.extra);
    }
}

#[tokio::test]
async fn a_rate_limit_wait_that_ends_late_is_followed_by_a_check_before_the_dispatch() {
    let transport = FakeTransport::new();
    let clock = Oversleeping {
        clock: FakeClock::new(),
        extra: Duration::from_secs(10),
    };
    transport.push_response(200, vec![], "ok");
    transport.push_response(200, vec![], "ok");
    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    sender.rate_limiter().set_limit(
        "op",
        RateLimit {
            max: 1,
            per: Duration::from_secs(1),
        },
    );
    let mut request = post_request("https://example.test/w");
    request.rate_limit_key = Some("op".to_owned());
    sender
        .send(request.clone(), SendOptions::default())
        .await
        .unwrap();
    // One second of waiting fits under the two seconds allowed; the sleep ends at eleven.
    let error = sender.send(request, by(2)).await.unwrap_err();
    assert_eq!(
        error,
        SendError::TooLate {
            attempts: 0,
            outcome_unknown: false
        }
    );
    assert_eq!(
        transport.requests().len(),
        1,
        "a request left after the deadline"
    );
}

#[tokio::test]
async fn a_retry_wait_that_ends_late_is_followed_by_a_check_before_the_dispatch() {
    let transport = FakeTransport::new();
    let clock = Oversleeping {
        clock: FakeClock::new(),
        extra: Duration::from_secs(10),
    };
    transport.push_response(429, vec![("retry-after".to_owned(), "1".to_owned())], "");
    transport.push_response(200, vec![], "ok");
    let sender = Sender::new(transport.clone(), clock, RetryPolicy::default());
    let error = sender
        .send(post_request("https://example.test/w"), by(2))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        SendError::TooLate {
            attempts: 1,
            outcome_unknown: false
        }
    );
    assert_eq!(
        transport.requests().len(),
        1,
        "a request left after the deadline"
    );
}

// `SendOptions::dispatch_by_wall`: the same promise on the wall clock (round 7, fix 3).

/// A clock whose sleeps move the monotonic clock a little and the wall clock to a given second, as
/// a machine that was suspended during the wait does.
#[derive(Clone)]
struct SuspendedDuringSleep {
    inner: FakeClock,
    wall_after_sleep: u64,
}

impl Clock for SuspendedDuringSleep {
    fn now(&self) -> Duration {
        self.inner.now()
    }

    async fn sleep(&self, duration: Duration) {
        self.inner.sleep(duration).await;
        self.inner.set_wall(self.wall_after_sleep);
    }

    fn wall_secs(&self) -> Option<u64> {
        self.inner.wall_secs()
    }
}

fn wall_by(second: u64) -> SendOptions {
    SendOptions {
        dispatch_by: Some(Duration::from_secs(600)),
        dispatch_by_wall: Some(second),
        ..SendOptions::default()
    }
}

#[tokio::test]
async fn a_retry_after_a_wait_that_moved_the_wall_clock_past_its_limit_is_not_sent() {
    // (the first answer, the request, whether it may have been acted on, the wait)
    for (first, request, unknown, waited) in [
        (
            429u16,
            post_request("https://example.test/w"),
            false,
            Duration::from_millis(500),
        ),
        (
            503,
            get_request("https://example.test/r"),
            true,
            Duration::from_millis(500),
        ),
    ] {
        let transport = FakeTransport::new();
        transport.push_response(first, vec![], "no");
        transport.push_response(200, vec![], "ok");
        let inner = FakeClock::new();
        inner.set_wall(1000);
        let clock = SuspendedDuringSleep {
            inner: inner.clone(),
            wall_after_sleep: 2000,
        };
        let sender = Sender::new(transport.clone(), clock, RetryPolicy::default());
        // The monotonic clock moves by the wait (500 ms for a write after a 429 with no Retry-After, as for a 5xx) and stays far from its
        // limit; the wall clock reaches
        // 2000 during the wait, past the limit of 1599.
        let error = sender.send(request, wall_by(1599)).await.unwrap_err();
        assert_eq!(
            error,
            SendError::TooLate {
                attempts: 1,
                outcome_unknown: unknown
            },
            "{first}"
        );
        assert_eq!(transport.requests().len(), 1, "{first}");
        assert_eq!(inner.now(), waited, "{first}");
    }
}

#[tokio::test]
async fn the_wall_limit_is_checked_before_the_first_dispatch_and_at_the_limit() {
    for wall in [1599u64, 1700] {
        let transport = FakeTransport::new();
        transport.push_response(200, vec![], "ok");
        let clock = FakeClock::new();
        clock.set_wall(wall);
        let sender = Sender::new(transport.clone(), clock, RetryPolicy::default());
        let error = sender
            .send(post_request("https://example.test/w"), wall_by(1599))
            .await
            .unwrap_err();
        assert_eq!(
            error,
            SendError::TooLate {
                attempts: 0,
                outcome_unknown: false
            }
        );
        assert!(transport.requests().is_empty());
    }
    // Before the limit, the request goes.
    let transport = FakeTransport::new();
    transport.push_response(200, vec![], "ok");
    let clock = FakeClock::new();
    clock.set_wall(1000);
    let sender = Sender::new(transport.clone(), clock, RetryPolicy::default());
    let response = sender
        .send(post_request("https://example.test/w"), wall_by(1599))
        .await
        .unwrap();
    assert_eq!(response.status, 200);
}

#[tokio::test]
async fn an_unreadable_wall_clock_sends_nothing_when_a_wall_limit_is_set() {
    let transport = FakeTransport::new();
    transport.push_response(200, vec![], "ok");
    let clock = FakeClock::new();
    clock.set_wall_unreadable();
    let sender = Sender::new(transport.clone(), clock.clone(), RetryPolicy::default());
    let error = sender
        .send(post_request("https://example.test/w"), wall_by(1599))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        SendError::TooLate {
            attempts: 0,
            outcome_unknown: false
        }
    );
    assert!(transport.requests().is_empty());
    // With no wall limit, an unreadable clock is nothing to the sender.
    let response = sender
        .send(post_request("https://example.test/w"), by(600))
        .await
        .unwrap();
    assert_eq!(response.status, 200);
}

// ---------- what the sender knows of the attempts before an answer (round 15) ----------
//
// A save of state is a PATCH the client treats as safe to repeat. When Roblox carries it out and
// answers 503, the sender sends it again, and the second attempt meets the version the first one
// made and is refused (412). That refusal is not a proof that the request was refused: an earlier
// attempt of it may have been carried out. The sender is the one that knows, so it says so with the
// answer.

const SAVE: &str = "https://example.test/entries/state";

/// A PATCH the caller has promised is safe to repeat, as the client makes an update of a data store
/// entry.
fn a_repeatable_patch() -> HttpRequest {
    let mut request = HttpRequest::new(Method::Patch, SAVE);
    request.idempotent = true;
    request
}

/// Send `request` over a transport that gives these outcomes in turn, with the default policy (four
/// attempts), and return the answer. A request that gets none fails the test that asked for it.
#[allow(clippy::unwrap_used)]
async fn answer_after(
    outcomes: Vec<Result<u16, TransportError>>,
    request: HttpRequest,
) -> (rollout_http::Answer, usize) {
    let transport = FakeTransport::new();
    for outcome in outcomes {
        match outcome {
            Ok(status) => transport.push_response(status, vec![], "answer"),
            Err(error) => transport.push_error(error),
        }
    }
    let sender = Sender::new(transport.clone(), FakeClock::new(), RetryPolicy::default());
    let answer = sender
        .send_answer(request, SendOptions::default())
        .await
        .unwrap();
    (answer, transport.requests().len())
}

#[tokio::test]
async fn an_answer_after_a_server_error_says_an_earlier_attempt_may_have_been_carried_out() {
    for first in [500u16, 502, 503, 504] {
        let (answer, attempts) = answer_after(vec![Ok(first), Ok(412)], a_repeatable_patch()).await;
        assert_eq!(answer.response.status, 412, "{first}");
        assert_eq!(attempts, 2, "{first}");
        assert!(
            answer.earlier_attempt_may_have_been_carried_out,
            "after a {first}"
        );
    }
}

#[tokio::test]
async fn an_answer_after_a_transport_error_says_so_too() {
    for error in [
        TransportError::Timeout,
        TransportError::Connect("reset".to_owned()),
        TransportError::Other("eof".to_owned()),
    ] {
        let (answer, attempts) =
            answer_after(vec![Err(error.clone()), Ok(412)], a_repeatable_patch()).await;
        assert_eq!(answer.response.status, 412, "{error:?}");
        assert_eq!(attempts, 2, "{error:?}");
        assert!(
            answer.earlier_attempt_may_have_been_carried_out,
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn a_server_error_and_then_rate_limits_that_outlast_the_retries_end_on_a_429_that_says_so() {
    // The first attempt may have been carried out; the three after it were refused for the rate. The
    // answer is a 429, which on its own says "not done".
    let (answer, attempts) = answer_after(
        vec![Ok(503), Ok(429), Ok(429), Ok(429)],
        a_repeatable_patch(),
    )
    .await;
    assert_eq!(answer.response.status, 429);
    assert_eq!(attempts, 4);
    assert!(answer.earlier_attempt_may_have_been_carried_out);
}

#[tokio::test]
async fn the_server_errors_before_a_final_server_error_are_the_earlier_attempts() {
    let (answer, attempts) = answer_after(
        vec![Ok(503), Ok(503), Ok(503), Ok(503)],
        a_repeatable_patch(),
    )
    .await;
    assert_eq!(answer.response.status, 503);
    assert_eq!(attempts, 4);
    assert!(answer.earlier_attempt_may_have_been_carried_out);
}

#[tokio::test]
async fn an_answer_to_the_first_attempt_says_nothing_of_an_earlier_one() {
    // Nothing came before it. A 5xx says what it is by its status; the flag is for the attempts
    // before the answer.
    for status in [200u16, 412, 409, 500, 503] {
        let (answer, attempts) = answer_after(vec![Ok(status)], post_request(SAVE)).await;
        assert_eq!(answer.response.status, status);
        assert_eq!(attempts, 1, "{status}");
        assert!(
            !answer.earlier_attempt_may_have_been_carried_out,
            "{status}"
        );
    }
}

#[tokio::test]
async fn a_rate_limit_is_not_an_attempt_that_may_have_been_carried_out() {
    // A 429 is Roblox saying it did not do it. A refusal that follows only rate limits is a refusal.
    let (answer, attempts) =
        answer_after(vec![Ok(429), Ok(429), Ok(412)], a_repeatable_patch()).await;
    assert_eq!(answer.response.status, 412);
    assert_eq!(attempts, 3);
    assert!(!answer.earlier_attempt_may_have_been_carried_out);
    // The same for a request that is not safe to repeat, which is sent again after a 429 all the same.
    let (answer, _) = answer_after(vec![Ok(429), Ok(503)], post_request(SAVE)).await;
    assert_eq!(answer.response.status, 503);
    assert!(!answer.earlier_attempt_may_have_been_carried_out);
}

#[tokio::test]
async fn an_answer_that_is_not_sent_again_after_a_server_error_has_no_earlier_attempt() {
    // A POST is not repeated after a 503: the 503 is the only attempt, and the answer.
    let (answer, attempts) = answer_after(vec![Ok(503), Ok(200)], post_request(SAVE)).await;
    assert_eq!(answer.response.status, 503);
    assert_eq!(attempts, 1);
    assert!(!answer.earlier_attempt_may_have_been_carried_out);
}

#[tokio::test]
async fn send_still_gives_the_plain_response() {
    let transport = FakeTransport::new();
    transport.push_response(503, vec![], "failed");
    transport.push_response(412, vec![], "stale");
    let sender = Sender::new(transport.clone(), FakeClock::new(), RetryPolicy::default());
    let response = sender
        .send(a_repeatable_patch(), SendOptions::default())
        .await
        .unwrap();
    assert_eq!(response.status, 412);
}

#[test]
fn an_error_of_the_sender_says_whether_the_request_may_have_been_carried_out() {
    // The last attempt ended in a transport error: nobody can say what became of it.
    for source in [
        TransportError::Timeout,
        TransportError::Connect("refused".to_owned()),
    ] {
        let error = SendError::Transport {
            attempts: 1,
            source,
        };
        assert!(error.may_have_been_carried_out(), "{error:?}");
    }
    // The time allowed ran out: after an attempt that may have been carried out, or after none.
    let after_one = SendError::TooLate {
        attempts: 2,
        outcome_unknown: true,
    };
    assert!(after_one.may_have_been_carried_out());
    for attempts in [0, 1, 3] {
        let none = SendError::TooLate {
            attempts,
            outcome_unknown: false,
        };
        assert!(!none.may_have_been_carried_out(), "{attempts}");
    }
}

#[tokio::test]
async fn an_error_the_sender_gives_after_retrying_a_transport_error_says_so() {
    // The same through the sender: four transport errors, and the request failed.
    let transport = FakeTransport::new();
    for _ in 0..4 {
        transport.push_error(TransportError::Timeout);
    }
    let sender = Sender::new(transport.clone(), FakeClock::new(), RetryPolicy::default());
    let error = sender
        .send_answer(a_repeatable_patch(), SendOptions::default())
        .await
        .unwrap_err();
    assert!(error.may_have_been_carried_out(), "{error:?}");
}
