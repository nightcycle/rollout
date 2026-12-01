use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::clock::Clock;
use crate::rate_limit::{RateLimiter, duration_from_nanos_clamped};
use crate::transport::Transport;
use crate::types::{HttpRequest, HttpResponse, TransportError};

const CSRF_HEADER: &str = "x-csrf-token";

/// Retry and backoff configuration for [`Sender`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    pub max_retry_after: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(30),
            max_retry_after: Duration::from_secs(120),
        }
    }
}

impl RetryPolicy {
    fn backoff_delay(&self, retry_index: u32) -> Duration {
        if self.base_delay.is_zero() {
            return Duration::ZERO;
        }
        let Some(factor) = 1u128.checked_shl(retry_index) else {
            return self.max_delay;
        };
        let delay_ns = self.base_delay.as_nanos().saturating_mul(factor);
        let max_ns = self.max_delay.as_nanos();
        duration_from_nanos_clamped(delay_ns.min(max_ns))
    }
}

/// Per-request options for [`Sender::send`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SendOptions {
    /// Attach the stored CSRF token and perform the 403 handshake. Set for cookie-authenticated requests.
    pub csrf: bool,
}

/// Error returned when a request cannot obtain an HTTP response.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    #[error("request failed after {attempts} attempt(s): {source}")]
    Transport {
        attempts: u32,
        #[source]
        source: TransportError,
    },
}

#[derive(Debug)]
struct SenderInner<T: Transport, C: Clock> {
    transport: T,
    rate_limiter: RateLimiter<C>,
    policy: RetryPolicy,
    csrf_token: Mutex<Option<String>>,
}

/// Sends HTTP requests with rate limiting, retries, and Roblox CSRF token handling.
#[derive(Debug)]
pub struct Sender<T: Transport, C: Clock> {
    inner: Arc<SenderInner<T, C>>,
}

impl<T: Transport, C: Clock> Clone for Sender<T, C> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T: Transport, C: Clock> Sender<T, C> {
    /// Create a new `Sender`.
    pub fn new(transport: T, clock: C, policy: RetryPolicy) -> Self {
        Self {
            inner: Arc::new(SenderInner {
                transport,
                rate_limiter: RateLimiter::new(clock),
                policy,
                csrf_token: Mutex::new(None),
            }),
        }
    }

    /// Access the sender's shared rate limiter.
    pub fn rate_limiter(&self) -> &RateLimiter<C> {
        &self.inner.rate_limiter
    }

    /// Sleep for `duration` through the sender's clock, so a caller that waits (for an operation
    /// to finish, say) is as testable as the sender's own retries.
    pub async fn sleep(&self, duration: Duration) {
        self.inner.rate_limiter.clock().sleep(duration).await;
    }

    /// Send a request according to the retry policy, rate limits, and options.
    pub async fn send(
        &self,
        request: HttpRequest,
        options: SendOptions,
    ) -> Result<HttpResponse, SendError> {
        let max_attempts = self.inner.policy.max_attempts.max(1);
        let repeatable = request.is_repeatable();
        let mut attempt: u32 = 1;
        let mut csrf_retried = false;

        loop {
            if let Some(key) = request.rate_limit_key.as_deref() {
                self.inner.rate_limiter.acquire(key).await;
            }

            let mut outgoing = request.clone();
            let sent_csrf = if options.csrf {
                let stored = self
                    .inner
                    .csrf_token
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if let Some(token) = stored {
                    set_header(&mut outgoing.headers, CSRF_HEADER, token.clone());
                    Some(token)
                } else {
                    find_header(&outgoing.headers, CSRF_HEADER).map(str::to_owned)
                }
            } else {
                None
            };

            match self.inner.transport.send(&outgoing).await {
                Err(source) => {
                    if repeatable && attempt < max_attempts {
                        let delay = self.inner.policy.backoff_delay(attempt - 1);
                        self.inner.rate_limiter.clock().sleep(delay).await;
                        attempt += 1;
                    } else {
                        return Err(SendError::Transport {
                            attempts: attempt,
                            source,
                        });
                    }
                }
                Ok(response) => match response.status {
                    429 => {
                        if attempt < max_attempts {
                            let delay = parse_retry_after(&response)
                                .map(|d| d.min(self.inner.policy.max_retry_after))
                                .unwrap_or_else(|| self.inner.policy.backoff_delay(attempt - 1));
                            self.inner.rate_limiter.clock().sleep(delay).await;
                            attempt += 1;
                        } else {
                            return Ok(response);
                        }
                    }
                    403 if options.csrf => {
                        if let Some(new_token) = response
                            .header(CSRF_HEADER)
                            .filter(|token| !token.is_empty())
                        {
                            {
                                let mut guard = self
                                    .inner
                                    .csrf_token
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                *guard = Some(new_token.to_owned());
                            }
                            if !csrf_retried && sent_csrf.as_deref() != Some(new_token) {
                                csrf_retried = true;
                                continue;
                            }
                        }
                        return Ok(response);
                    }
                    500 | 502 | 503 | 504 => {
                        if repeatable && attempt < max_attempts {
                            let delay = self.inner.policy.backoff_delay(attempt - 1);
                            self.inner.rate_limiter.clock().sleep(delay).await;
                            attempt += 1;
                        } else {
                            return Ok(response);
                        }
                    }
                    _ => return Ok(response),
                },
            }
        }
    }
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn set_header(headers: &mut Vec<(String, String)>, name: &str, value: String) {
    headers.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
    headers.push((name.to_owned(), value));
}

fn parse_retry_after(response: &HttpResponse) -> Option<Duration> {
    let raw = response.header("retry-after")?.trim();
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds: u64 = raw.parse().ok()?;
    Some(Duration::from_secs(seconds))
}
