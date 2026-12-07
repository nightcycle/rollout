use std::future::Future;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderName, HeaderValue};
use reqwest::redirect::Policy;

use crate::types::{Body, HttpRequest, HttpResponse, Method, TransportError};

const MAX_SAME_HOST_REDIRECTS: usize = 10;

/// Low-level HTTP transport.
pub trait Transport: Send + Sync {
    fn send(
        &self,
        request: &HttpRequest,
    ) -> impl Future<Output = Result<HttpResponse, TransportError>> + Send;

    /// The longest one request can last before this transport gives it up: the time after which
    /// a request it was handed has ended, or been abandoned on this side. A caller that must not
    /// have a request outlive some deadline stops dispatching that long before it. A transport
    /// that does not know says zero.
    fn request_limit(&self) -> Duration {
        Duration::ZERO
    }
}

/// Redirect policy for [`ReqwestTransport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redirects {
    /// Follow redirects that stay on the same host; stop at one that leaves it. The default.
    SameHost,
    /// Follow none. A 3xx response is returned to the caller as it is.
    None,
}

/// The real transport. Sets the user agent, a per-request timeout, and a redirect policy.
/// Never follows a redirect to a different host with the original headers.
#[derive(Debug, Clone)]
pub struct ReqwestTransport {
    client: reqwest::Client,
    /// The client for a request that asks to follow no redirect ([`HttpRequest::no_redirects`]).
    unredirected: reqwest::Client,
    redirects: Redirects,
    timeout: Duration,
}

impl ReqwestTransport {
    /// Build a `ReqwestTransport` with the given user agent and per-request timeout.
    pub fn new(user_agent: &str, timeout: Duration) -> Result<Self, TransportError> {
        Self::with_redirects(user_agent, timeout, Redirects::SameHost)
    }

    /// Build a `ReqwestTransport` with the given user agent, per-request timeout, and redirect policy.
    pub fn with_redirects(
        user_agent: &str,
        timeout: Duration,
        redirects: Redirects,
    ) -> Result<Self, TransportError> {
        let build = |policy: Policy| {
            reqwest::Client::builder()
                .user_agent(user_agent)
                .timeout(timeout)
                .redirect(policy)
                .build()
                .map_err(|err| TransportError::Other(format!("failed to build HTTP client: {err}")))
        };
        let client = build(redirect_policy(redirects))?;
        let unredirected = build(Policy::none())?;

        Ok(Self {
            client,
            unredirected,
            redirects,
            timeout,
        })
    }

    /// The client a request goes through: one that follows no redirect when the request asks for that.
    fn client_for(&self, request: &HttpRequest) -> &reqwest::Client {
        if request.no_redirects {
            &self.unredirected
        } else {
            &self.client
        }
    }

    /// Return the redirect policy this transport was built with.
    pub fn redirects(&self) -> Redirects {
        self.redirects
    }
}

fn redirect_policy(redirects: Redirects) -> Policy {
    match redirects {
        Redirects::SameHost => Policy::custom(|attempt| {
            if attempt.previous().len() >= MAX_SAME_HOST_REDIRECTS {
                return attempt.error("too many redirects");
            }

            let Some(initial) = attempt.previous().first() else {
                return attempt.stop();
            };
            let next = attempt.url();

            let same_host = match (initial.host_str(), next.host_str()) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => false,
            };
            let same_port = initial.port_or_known_default() == next.port_or_known_default();
            let downgraded = initial.scheme() == "https" && next.scheme() != "https";

            if !same_host || !same_port || downgraded {
                // Stop instead of forwarding original headers to another host or insecure scheme.
                attempt.stop()
            } else {
                attempt.follow()
            }
        }),
        Redirects::None => Policy::none(),
    }
}

impl Transport for ReqwestTransport {
    fn request_limit(&self) -> Duration {
        self.timeout
    }

    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let method = match request.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Patch => reqwest::Method::PATCH,
            Method::Delete => reqwest::Method::DELETE,
        };

        let mut builder = self.client_for(request).request(method, &request.url);
        let mut has_content_type = false;

        for (name, value) in &request.headers {
            if name.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            let header_name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| TransportError::Other(format!("invalid header name: {name}")))?;
            let header_value = HeaderValue::from_str(value).map_err(|_| {
                TransportError::Other(format!("invalid header value for header '{name}'"))
            })?;
            builder = builder.header(header_name, header_value);
        }

        if let Some(body) = &request.body {
            match body {
                Body::Json(value) => {
                    let bytes = serde_json::to_vec(value).map_err(|err| {
                        TransportError::Other(format!("failed to encode JSON body: {err}"))
                    })?;
                    if !has_content_type {
                        builder = builder.header(CONTENT_TYPE, "application/json");
                    }
                    builder = builder.body(bytes);
                }
                Body::Bytes { content_type, data } => {
                    if !has_content_type && !content_type.is_empty() {
                        let ct = HeaderValue::from_str(content_type).map_err(|_| {
                            TransportError::Other("invalid content-type header".to_owned())
                        })?;
                        builder = builder.header(CONTENT_TYPE, ct);
                    }
                    builder = builder.body(data.clone());
                }
            }
        }

        let hide_url = request.hide_url;
        let response = builder
            .send()
            .await
            .map_err(|err| map_reqwest_error(err, hide_url))?;
        let status = response.status().as_u16();

        let mut headers = Vec::with_capacity(response.headers().len());
        for (name, value) in response.headers() {
            let value_str = match value.to_str() {
                Ok(s) => s.to_owned(),
                Err(_) => String::from_utf8_lossy(value.as_bytes()).into_owned(),
            };
            headers.push((name.as_str().to_owned(), value_str));
        }

        let body = response
            .bytes()
            .await
            .map_err(|err| map_reqwest_error(err, hide_url))?
            .to_vec();

        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

/// The error a request came to. With `hide_url`, the URL is taken off the error first, so its text holds no part of it.
fn map_reqwest_error(err: reqwest::Error, hide_url: bool) -> TransportError {
    let err = if hide_url { err.without_url() } else { err };
    if err.is_timeout() {
        TransportError::Timeout
    } else if err.is_connect() {
        TransportError::Connect(err.to_string())
    } else {
        TransportError::Other(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_that_asks_for_no_redirect_goes_through_the_client_that_follows_none() {
        let transport = ReqwestTransport::with_redirects(
            "rollout-test/0.1",
            Duration::from_secs(5),
            Redirects::SameHost,
        )
        .unwrap();
        let mut request = HttpRequest::new(Method::Put, "https://example.test/chunk");
        assert!(std::ptr::eq(
            transport.client_for(&request),
            &transport.client
        ));
        request.no_redirects = true;
        assert!(std::ptr::eq(
            transport.client_for(&request),
            &transport.unredirected
        ));
    }

    /// A closed port on the loopback address: the connection is refused and nothing else happens.
    fn closed_port() -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        port
    }

    #[tokio::test]
    async fn c56_a_secret_url_is_not_in_the_text_of_a_transport_error() {
        // The HTTP library sends a request to a proxy named in the environment, the loopback address included, and
        // this test is for a connection that is refused: with a proxy set it is not run.
        if ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
            .iter()
            .any(|name| std::env::var_os(name).is_some())
        {
            eprintln!("not run: a proxy is set in the environment");
            return;
        }
        // The limit is long on purpose: a refused connection answers at once on Linux and macOS and after a second or
        // so on Windows, and a timeout has no text to judge.
        let transport = ReqwestTransport::with_redirects(
            "rollout-test/0.1",
            Duration::from_secs(30),
            Redirects::SameHost,
        )
        .unwrap();
        let url = format!(
            "http://127.0.0.1:{}/up?X-Signature=SECRETSIG",
            closed_port()
        );
        let mut request = HttpRequest::new(Method::Put, url);
        request.hide_url = true;
        let hidden = transport.send(&request).await.unwrap_err().to_string();
        // It is the error that carries the library's own text, which is the text that could quote the URL.
        assert!(hidden.starts_with("connection failed: "), "{hidden}");
        assert!(!hidden.contains("SECRETSIG"), "{hidden}");
        assert!(!hidden.contains("://"), "{hidden}");
        assert!(!hidden.contains("X-Signature"), "{hidden}");

        // Another request is as it was: the error quotes the URL.
        request.hide_url = false;
        let plain = transport.send(&request).await.unwrap_err().to_string();
        assert!(plain.contains("://"), "{plain}");
    }
}
