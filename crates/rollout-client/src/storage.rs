//! The one request rollout sends to a URL that is not Roblox's API: the `PUT` of one chunk of a file to the
//! pre-signed storage URL Roblox's start call named.
//!
//! This module is kept apart from the rest of the client on purpose. It is given a [`Sender`] and nothing that
//! identifies the caller to Roblox: the request it builds has no header at all, because the URL itself is what
//! allows the upload, and anything else sent to a storage host is sent to a party that is not Roblox's API.
//! `lib.rs` hands it the sender and the lease limits and no more. A test (`storage_tests` in `tests.rs`) reads
//! this file and fails if a name that belongs to the other path appears in it, so that a later change cannot mix
//! the two without that test saying so.
//!
//! The request is `https` only, `PUT` only, and follows no redirect. A URL is never put in a message, and no part of
//! one: it carries a signature, so a message names the host. The host named is the one the URL parser reports, which
//! is the host the request goes to; [`upload_host`] is the one judge of a URL, and it refuses a user name or password,
//! a backslash, whitespace and a control character.
//!
//! The request has no header of its own. The HTTP library adds its own (`host`, `content-length`, `accept`,
//! `accept-encoding` and `user-agent: rollout/<version>`), and none of them identifies the caller to Roblox.
//!
//! One limit: there is no list of hosts. Roblox documents none, so the bytes of a chunk go, with no credential, to
//! whatever `https` host the start call's answer names.

use rollout_http::{Body, Clock, HttpRequest, Method, SendError, SendOptions, Sender, Transport};

use crate::ClientError;

/// What the storage answered a chunk with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageAnswer {
    pub status: u16,
    /// The `ETag` response header as received, quotes included; `None` when the answer has none.
    pub etag: Option<String>,
}

impl StorageAnswer {
    /// Whether the status is a 2xx.
    pub fn is_success(&self) -> bool {
        (200..=299).contains(&self.status)
    }
}

/// Why a URL is not one a chunk is sent to, and, for an `https` URL, the host the parser read from it, if it read one.
/// The reason is never a part of the URL. The host of a URL with another scheme is not given: it can be any text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlRefusal {
    pub reason: String,
    pub host: Option<String>,
}

/// The host a request to `url` goes to, or why it is refused. The URL is read by the `url` crate, which is the parser
/// the HTTP library uses, so the host named is the host the request goes to. Refused: a scheme other than `https`, no
/// host, a user name or a password (they would be sent as a header), and a backslash, whitespace or a control character
/// anywhere in the URL as given (the parser rewrites them, and a backslash before an `@` changes the host).
pub fn upload_host(url: &str) -> Result<String, UrlRefusal> {
    let read = url::Url::parse(url);
    let parsed = read.as_ref().ok();
    // Only an `https` URL's host is kept for a message: it is a domain or an address. The "host" the parser reads from
    // a URL with another scheme can be any text, a signature included.
    let host = parsed
        .filter(|parsed| parsed.scheme() == "https")
        .and_then(|parsed| parsed.host_str())
        .filter(|host| !host.is_empty())
        .map(str::to_owned);
    let refuse = |reason: &str| UrlRefusal {
        reason: reason.to_owned(),
        host: host.clone(),
    };
    let Some(parsed) = parsed else {
        // A URL with no scheme is relative: it is not an `https://` URL either.
        return Err(refuse(match read {
            Err(url::ParseError::RelativeUrlWithoutBase) => "only https:// URLs are accepted",
            _ => "the URL cannot be read",
        }));
    };
    if parsed.scheme() != "https" {
        return Err(refuse("only https:// URLs are accepted"));
    }
    if url
        .chars()
        .any(|c| c == '\\' || c.is_whitespace() || c.is_control())
    {
        return Err(refuse(
            "the URL holds a backslash, whitespace or a control character",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(refuse("the URL carries a user name or a password"));
    }
    host.clone().ok_or_else(|| refuse("the URL has no host"))
}

/// Send `data` to `url` with the verb Roblox named. Refuses, with no request made, a URL [`upload_host`] refuses and
/// any verb but `PUT`.
pub(crate) async fn put_chunk<T: Transport, C: Clock>(
    sender: &Sender<T, C>,
    url: &str,
    verb: &str,
    data: Vec<u8>,
    limits: SendOptions,
) -> Result<StorageAnswer, ClientError> {
    let host = match upload_host(url) {
        Ok(host) => host,
        Err(refusal) => {
            return Err(ClientError::Storage {
                url_host: refusal
                    .host
                    .unwrap_or_else(|| crate::UNKNOWN_HOST.to_owned()),
                message: refusal.reason,
            });
        }
    };
    let refuse = |message: String| ClientError::Storage {
        url_host: host.clone(),
        message,
    };
    if !verb.eq_ignore_ascii_case("PUT") {
        // The verb is Roblox's answer's, and is not quoted: a field of that answer can hold anything.
        return Err(refuse("only PUT is accepted".to_owned()));
    }
    let mut request = HttpRequest::new(Method::Put, url);
    request.body = Some(Body::Bytes {
        content_type: String::new(),
        data,
    });
    request.idempotent = true;
    request.no_redirects = true;
    request.hide_url = true;
    // The lease's limits and no token exchange: nothing else is asked of the sender.
    let options = SendOptions {
        csrf: false,
        dispatch_by: limits.dispatch_by,
        dispatch_by_wall: limits.dispatch_by_wall,
    };
    match sender.send(request, options).await {
        Ok(response) => Ok(StorageAnswer {
            status: response.status,
            etag: response.header("etag").map(str::to_owned),
        }),
        Err(source @ SendError::TooLate { .. }) => Err(ClientError::Transport {
            operation: format!("PUT to {host}"),
            source,
        }),
        Err(error) => Err(refuse(scrub_urls(&error.to_string()))),
    }
}

/// `message` cut off at the first URL in it: everything from the start of that URL's scheme to the end of the message
/// is replaced by a sentence that says a URL was left out. A transport error can quote the URL it was sent to, and this
/// one carries a signature; a URL can hold any character that would end it, so nothing after it is kept.
pub(crate) fn scrub_urls(message: &str) -> String {
    let Some(at) = message.find("://") else {
        return message.to_owned();
    };
    let start = message[..at]
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
        .map_or(0, |(i, c)| i + c.len_utf8());
    format!(
        "{}(a URL was left out, and everything after it)",
        &message[..start]
    )
}
