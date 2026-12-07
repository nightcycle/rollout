use std::fmt;
use std::str::FromStr;

/// HTTP method supported by `rollout-http`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    /// Return the uppercase HTTP method token.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    /// Return `true` if this method is inherently safe to repeat.
    pub fn is_idempotent(&self) -> bool {
        matches!(self, Self::Get | Self::Put | Self::Delete)
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when parsing an unsupported HTTP method string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unsupported HTTP method: {0}")]
pub struct ParseMethodError(String);

impl FromStr for Method {
    type Err = ParseMethodError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.eq_ignore_ascii_case("GET") {
            Ok(Self::Get)
        } else if s.eq_ignore_ascii_case("POST") {
            Ok(Self::Post)
        } else if s.eq_ignore_ascii_case("PUT") {
            Ok(Self::Put)
        } else if s.eq_ignore_ascii_case("PATCH") {
            Ok(Self::Patch)
        } else if s.eq_ignore_ascii_case("DELETE") {
            Ok(Self::Delete)
        } else {
            Err(ParseMethodError(s.to_owned()))
        }
    }
}

/// Request payload.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Json(serde_json::Value),
    Bytes { content_type: String, data: Vec<u8> },
}

/// An outgoing HTTP request.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Body>,
    /// The caller's promise that repeating this request is safe. GET, PUT and DELETE are always treated as safe to repeat.
    pub idempotent: bool,
    /// Requests sharing a key share a rate limit bucket. `None` means unlimited.
    pub rate_limit_key: Option<String>,
    /// Follow no redirect for this request: a 3xx answer is returned as it is, whatever policy the transport was
    /// built with. For a request that goes to a URL the caller does not control (a pre-signed upload URL).
    pub no_redirects: bool,
    /// The URL is not to be shown (a pre-signed upload URL carries a signature): a transport takes it out of the text
    /// of any error it makes, so that no part of it is shown.
    pub hide_url: bool,
}

impl HttpRequest {
    /// Construct a request with no headers, no body, `idempotent = false`, no rate limit key, and the transport's own
    /// redirect policy.
    pub fn new(method: Method, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            idempotent: false,
            rate_limit_key: None,
            no_redirects: false,
            hide_url: false,
        }
    }

    /// Return `true` if the request is safe to repeat on transient failures.
    pub fn is_repeatable(&self) -> bool {
        self.method.is_idempotent() || self.idempotent
    }
}

/// An HTTP response returned by a [`Transport`](crate::Transport).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// Look up the first header matching `name` (ASCII case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header_name, _)| header_name.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Return `true` for 2xx status codes (`200..=299`).
    pub fn is_success(&self) -> bool {
        (200..=299).contains(&self.status)
    }

    /// Decode the body as lossy UTF-8.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Parse the body as JSON.
    pub fn json(&self) -> Result<serde_json::Value, serde_json::Error> {
        serde_json::from_slice(&self.body)
    }
}

/// Network-level failure only.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("request timed out")]
    Timeout,
    #[error("transport error: {0}")]
    Other(String),
}
