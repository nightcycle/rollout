//! The chunk `PUT` to a pre-signed storage URL: no credential, `https` and `PUT` only, no redirect, no URL in a message.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use rollout_http::testing::{FakeClock, FakeTransport};
use rollout_http::{Body, Method, RetryPolicy, Sender, TransportError};
use rollout_spec::Spec;
use serde_json::json;

use super::*;

const KEY: &str = "sk-test-key-123456";
const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE|_cookievalue987";
const STORAGE_URL: &str = "https://storage.example.test/upload/abc?X-Signature=SECRETSIGNATURE";

fn client(key: bool, cookie: bool) -> (Client<FakeTransport, FakeClock>, FakeTransport) {
    let transport = FakeTransport::new();
    let sender = Sender::new(
        transport.clone(),
        FakeClock::new(),
        RetryPolicy {
            max_attempts: 1,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
            max_retry_after: Duration::ZERO,
        },
    );
    let spec =
        Spec::from_value(json!({"servers": [{"url": "https://svc.roblox.com"}], "paths": {}}))
            .unwrap();
    let credentials = Credentials {
        api_key: key.then(|| Secret::new(KEY)),
        cookie: cookie.then(|| Secret::new(COOKIE)),
    };
    (Client::new(Arc::new(spec), sender, credentials), transport)
}

fn run<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(f)
}

fn put(
    client: &Client<FakeTransport, FakeClock>,
    url: &str,
    verb: &str,
) -> Result<StorageAnswer, ClientError> {
    run(client.put_chunk(url, verb, b"bytes".to_vec(), &CallOptions::default()))
}

#[test]
fn a_chunk_put_carries_no_header_whatever_the_client_holds() {
    for (key, cookie) in [(true, false), (true, true), (false, true)] {
        let (client, transport) = client(key, cookie);
        transport.push_response(200, vec![("ETag".to_owned(), "\"abc\"".to_owned())], "");
        let answer = put(&client, STORAGE_URL, "PUT").unwrap();
        assert_eq!(answer.status, 200);
        assert!(answer.is_success());
        assert_eq!(answer.etag.as_deref(), Some("\"abc\""));
        let sent = transport.requests();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, Method::Put);
        assert_eq!(sent[0].url, STORAGE_URL);
        // No header at all: no key, no cookie, no token, no authorization, no content type.
        assert!(sent[0].headers.is_empty(), "{:?}", sent[0].headers);
        // No redirect is followed.
        assert!(sent[0].no_redirects);
        assert_eq!(
            sent[0].body,
            Some(Body::Bytes {
                content_type: String::new(),
                data: b"bytes".to_vec()
            })
        );
        assert!(sent[0].rate_limit_key.is_none());
    }
}

#[test]
fn a_chunk_put_to_a_url_that_is_not_https_is_refused_with_no_request() {
    for url in [
        "http://storage.example.test/x",
        "ftp://storage.example.test/x",
        "storage.example.test/x",
        "//storage.example.test/x",
    ] {
        let (client, transport) = client(true, true);
        let error = put(&client, url, "PUT").unwrap_err();
        assert!(
            error
                .to_string()
                .contains("only https:// URLs are accepted"),
            "{url}: {error}"
        );
        assert!(transport.requests().is_empty(), "{url}");
    }
}

#[test]
fn a_chunk_put_with_any_verb_but_put_is_refused_with_no_request() {
    // The last verb is a URL: the verb is a field of Roblox's answer, can hold anything, and is not quoted.
    for verb in [
        "POST",
        "GET",
        "PATCH",
        "DELETE",
        "",
        "PUTT",
        "https://storage.example.test/up?sig=SECRET",
    ] {
        let (client, transport) = client(true, true);
        let error = put(&client, STORAGE_URL, verb).unwrap_err();
        assert!(
            error.to_string().contains("only PUT is accepted"),
            "{verb}: {error}"
        );
        assert!(!error.to_string().contains("SECRET"), "{verb}: {error}");
        assert!(transport.requests().is_empty(), "{verb}");
    }
    // The verb is matched without regard to case.
    let (client, transport) = client(true, true);
    transport.push_response(200, vec![], "");
    put(&client, STORAGE_URL, "put").unwrap();
}

#[test]
fn a_redirect_answer_is_returned_as_it_is_and_never_followed() {
    let (client, transport) = client(true, true);
    transport.push_response(
        307,
        vec![(
            "Location".to_owned(),
            "https://elsewhere.example.test/x".to_owned(),
        )],
        "",
    );
    let answer = put(&client, STORAGE_URL, "PUT").unwrap();
    assert_eq!(answer.status, 307);
    assert!(!answer.is_success());
    assert_eq!(answer.etag, None);
    assert_eq!(transport.requests().len(), 1);
}

#[test]
fn a_chunk_put_error_never_quotes_the_signed_url() {
    let (client, transport) = client(true, true);
    transport.push_error(TransportError::Other(format!(
        "error sending request for url ({STORAGE_URL}): connection reset"
    )));
    let error = put(&client, STORAGE_URL, "PUT").unwrap_err();
    let text = error.to_string();
    assert!(!text.contains("SECRETSIGNATURE"), "{text}");
    assert!(!text.contains("X-Signature"), "{text}");
    assert!(!text.contains("/upload/abc"), "{text}");
    assert!(text.contains("storage.example.test"), "{text}");
    assert!(text.contains("a URL was left out"), "{text}");
}

#[test]
fn a_chunk_put_marks_its_request_as_one_whose_url_is_not_shown() {
    let (client, transport) = client(true, true);
    transport.push_response(200, vec![], "");
    put(&client, STORAGE_URL, "PUT").unwrap();
    assert!(transport.requests()[0].hide_url);
}

/// `scrub_urls` cuts the message at the first URL, whatever the URL holds.
#[test]
fn c56_scrub_cases() {
    use crate::storage::scrub_urls;
    let left_out = "(a URL was left out, and everything after it)";
    // A URL holding each character that used to end it, and a signature after it.
    for odd in ["(", ")", ",", "'", "\"", ">", " "] {
        let message = format!(
            "error sending request for url (https://h.test/p{odd}x?sig=SECRET1): reset SECRET2"
        );
        let out = scrub_urls(&message);
        assert_eq!(
            out,
            format!("error sending request for url ({left_out}"),
            "{odd}"
        );
        assert!(!out.contains("SECRET"), "{odd}: {out}");
        assert!(!out.contains("://"), "{odd}: {out}");
    }
    // Two URLs in one message: the second is after the first, so it goes with it.
    let out = scrub_urls("a https://one.test/x?sig=SECRET1 then http://two.test/y?sig=SECRET2 end");
    assert_eq!(out, format!("a {left_out}"));
    // The scheme goes with the URL, whatever it is.
    assert_eq!(scrub_urls("x wss://h.test/p"), format!("x {left_out}"));
    assert_eq!(scrub_urls("://h.test/p"), left_out);
    // No URL: the message is kept as it is.
    assert_eq!(scrub_urls("no url here"), "no url here");
    assert_eq!(scrub_urls(""), "");
}

#[test]
fn the_upload_host_judge_gives_the_parsed_host_or_the_reason() {
    const SPACE: &str = "the URL holds a backslash, whitespace or a control character";
    assert_eq!(upload_host(STORAGE_URL).unwrap(), "storage.example.test");
    assert_eq!(
        upload_host("HTTPS://STORAGE.example.test:8443/x?y=1#z").unwrap(),
        "storage.example.test"
    );
    assert_eq!(
        upload_host("https://[2001:db8::1]/up").unwrap(),
        "[2001:db8::1]"
    );
    let refused = |url: &str| upload_host(url).unwrap_err();
    for url in [
        "http://storage.example.test/x",
        "ftp://storage.example.test/x",
        "storage.example.test/x",
        "//storage.example.test/x",
        "",
    ] {
        assert_eq!(
            refused(url).reason,
            "only https:// URLs are accepted",
            "{url}"
        );
    }
    // The host of a URL with another scheme is not given: it can be any text.
    let other = refused("foo://sig=SECRET/x");
    assert_eq!(other.reason, "only https:// URLs are accepted");
    assert_eq!(other.host, None);
    assert_eq!(
        refused("http://storage.example.test/up?sig=SECRET").host,
        None
    );
    let no_host = refused("https://:443/up?sig=SECRET");
    assert_eq!(no_host.host, None);
    assert!(!no_host.reason.contains("SECRET"), "{no_host:?}");
    let user = refused("https://user:PASSWD@storage.example.test/up?sig=SECRET");
    assert_eq!(user.reason, "the URL carries a user name or a password");
    assert_eq!(user.host.as_deref(), Some("storage.example.test"));
    let user_only = refused("https://user@storage.example.test/up");
    assert_eq!(
        user_only.reason,
        "the URL carries a user name or a password"
    );
    // A backslash before an `@` changes the host: the one named is the one the parser reads.
    let backslash = refused("https://evil.example\\@storage.example.test/up?sig=SECRET");
    assert_eq!(backslash.reason, SPACE);
    assert_eq!(backslash.host.as_deref(), Some("evil.example"));
    for url in [
        "https://storage.example.test/a b?sig=SECRET",
        "https://storage.example.test/a\nb?sig=SECRET",
        "https://storage.example.test/a\tb",
        "https://storage.example.test/a\u{7f}b",
        " https://storage.example.test/a",
        "https://storage.example.test/a ",
    ] {
        assert_eq!(refused(url).reason, SPACE, "{url:?}");
    }
    // No refusal holds any part of the URL beyond the host.
    for url in [
        "https://user:PASSWD@storage.example.test/up?sig=SECRET",
        "https://storage.example.test/a b?sig=SECRET",
        "http://storage.example.test/up?sig=SECRET",
    ] {
        let text = format!("{:?}", refused(url));
        assert!(
            !text.contains("SECRET") && !text.contains("PASSWD") && !text.contains("/up"),
            "{text}"
        );
    }
}

#[test]
fn a_chunk_put_to_a_url_the_judge_refuses_is_refused_with_no_request() {
    for (url, reason) in [
        (
            "https://user:PASSWD@storage.example.test/up?sig=SECRET",
            "user name or a password",
        ),
        (
            "https://evil.example\\@storage.example.test/up?sig=SECRET",
            "backslash, whitespace or a control character",
        ),
        (
            "https://storage.example.test/a\nb?sig=SECRET",
            "backslash, whitespace or a control character",
        ),
    ] {
        let (client, transport) = client(true, true);
        let text = put(&client, url, "PUT").unwrap_err().to_string();
        assert!(text.contains(reason), "{text}");
        assert!(
            !text.contains("SECRET") && !text.contains("PASSWD"),
            "{text}"
        );
        assert!(transport.requests().is_empty(), "{url}");
    }
}

/// The module that sends to a storage URL does not name anything of the path that adds a credential. If this fails, a
/// change has put the two together: take the name out, or move the code.
#[test]
fn the_storage_module_names_nothing_of_the_path_that_adds_a_credential() {
    let code = include_str!("storage.rs").to_lowercase();
    for word in [
        "credentials",
        "api_key",
        "api-key",
        "cookie",
        "csrf-token",
        "authorization",
        "secret",
        "calloptions",
        "authoverride",
        "x-api",
    ] {
        assert!(!code.contains(word), "storage.rs names `{word}`");
    }
}
