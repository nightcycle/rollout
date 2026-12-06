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
//! The request is `https` only, `PUT` only, and follows no redirect. A URL is never put in a message: it carries
//! a signature, so a message names the host.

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

/// Send `data` to `url` with the verb Roblox named. Refuses, with no request made, a URL that is not `https://` and
/// any verb but `PUT`.
pub(crate) async fn put_chunk<T: Transport, C: Clock>(
    sender: &Sender<T, C>,
    url: &str,
    verb: &str,
    data: Vec<u8>,
    limits: SendOptions,
) -> Result<StorageAnswer, ClientError> {
    let host = crate::url_host(url);
    let refuse = |message: String| ClientError::Storage {
        url_host: host.clone(),
        message,
    };
    if !url
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
    {
        return Err(refuse("only https:// URLs are accepted".to_owned()));
    }
    if host.is_empty() || host == crate::UNKNOWN_HOST {
        return Err(refuse("the URL has no host".to_owned()));
    }
    if !verb.eq_ignore_ascii_case("PUT") {
        return Err(refuse(format!("only PUT is accepted, not {verb}")));
    }
    let mut request = HttpRequest::new(Method::Put, url);
    request.body = Some(Body::Bytes {
        content_type: String::new(),
        data,
    });
    request.idempotent = true;
    request.no_redirects = true;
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
        Err(error) => Err(refuse(scrub_urls(&error.to_string(), &host))),
    }
}

/// `message` with every URL in it cut down to its scheme and host: a transport error can quote the URL it was
/// sent to, and this one carries a signature.
pub(crate) fn scrub_urls(message: &str, host: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(at) = rest.find("://") {
        let after = at + 3;
        let end = rest[after..]
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '(' | '"' | '\'' | ',' | '>'))
            .map_or(rest.len(), |i| after + i);
        out.push_str(&rest[..at]);
        out.push_str("://");
        out.push_str(host);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}
