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

    /// The wait before a retry of a read (a `GET`) that Roblox answered 429 with no usable `Retry-After`: ten times the
    /// base the other retries start from, doubled for each retry (5, 10 and 20 seconds with the default policy).
    /// Roblox's rate limit was seen live on 2026-12-04 to last about 25 seconds, so the half-second backoff the other
    /// retries use ran out of attempts inside it. A write keeps the short backoff (round 52), so it is not sent long
    /// after the reads that shaped it. A zero base waits not at all, so a test that sets one does not sleep.
    fn rate_limited_delay(&self, retry_index: u32) -> Duration {
        if self.base_delay.is_zero() {
            return Duration::ZERO;
        }
        let Some(factor) = 1u128.checked_shl(retry_index) else {
            return self.max_delay;
        };
        let delay_ns = self
            .base_delay
            .as_nanos()
            .saturating_mul(RATE_LIMITED_FACTOR)
            .saturating_mul(factor);
        let max_ns = self.max_delay.as_nanos();
        duration_from_nanos_clamped(delay_ns.min(max_ns))
    }
}

/// How many times the base delay a 429 with no `Retry-After` waits for its first retry.
const RATE_LIMITED_FACTOR: u128 = 10;

/// Per-request options for [`Sender::send`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SendOptions {
    /// Attach the stored CSRF token and perform the 403 handshake. Set for cookie-authenticated requests.
    pub csrf: bool,
    /// The time, on the sender's clock ([`Sender::now`]), by which the request may still be
    /// dispatched: it is not dispatched at or after it. The sender looks at its clock before every
    /// attempt, including the wait for a rate limit, and before it sleeps for a retry checks that
    /// the attempt after the sleep would still be in time. It looks once more immediately before
    /// it dispatches, after any wait, rate-limit reservation and preparation of the request, since
    /// a sleep can end late. Past it, nothing more is dispatched and the result is
    /// [`SendError::TooLate`]. A request already dispatched is not interrupted.
    /// `None` is no limit.
    pub dispatch_by: Option<Duration>,
    /// A Unix second, on the sender's wall clock ([`Sender::wall_secs`]), at or after which nothing
    /// may be dispatched. It is checked at the same places as `dispatch_by`, and past either the
    /// result is [`SendError::TooLate`]: a monotonic clock can stop while the machine sleeps, and
    /// the wall clock then shows the time that passed. When the wall clock cannot be read, the
    /// time is taken to be past. `None` is no limit.
    pub dispatch_by_wall: Option<u64>,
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
    /// The time the caller allowed (`SendOptions::dispatch_by`) ran out before the request could
    /// be sent, or sent again. `attempts` is how many attempts reached the transport.
    /// `outcome_unknown` is whether any of them may have been acted on (it ended in a transport
    /// error or a 5xx): with none, nothing was done, and with `attempts` of 0 nothing was sent.
    #[error(
        "the time allowed ran out before the request could be sent{}",
        if *attempts == 0 { String::new() } else { format!(" again (after {attempts} attempt(s))") }
    )]
    TooLate {
        attempts: u32,
        outcome_unknown: bool,
    },
}

impl SendError {
    /// Whether the request may have been carried out although it failed: its last attempt ended in
    /// a transport error (it may have reached Roblox before the connection failed), or the time
    /// allowed ran out after an attempt that may have been carried out. `false` for a request that
    /// was never sent, or whose attempts were only ever refused.
    pub fn may_have_been_carried_out(&self) -> bool {
        match self {
            Self::Transport { .. } => true,
            Self::TooLate {
                outcome_unknown, ..
            } => *outcome_unknown,
        }
    }
}

/// The answer to a request, and what the sender knows of the attempts that came before it.
///
/// A request that is safe to repeat is sent again after a transport error or a 500, 502, 503 or
/// 504, and the attempt that failed may have been carried out all the same: Roblox may write and
/// then fail to answer. The next attempt then meets what the first one did, and its answer (a 412
/// for an update on a version that is stale now, a 404 for an item that is gone) is not the
/// answer to the request as it was first sent. The caller that reads the status needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub response: HttpResponse,
    /// An attempt of this request before the one that was answered may have been carried out: it
    /// ended in a transport error or in a 500, 502, 503 or 504, and the request was sent again.
    /// The answer itself is not counted: a 5xx says by its status what it leaves open. A 429 is
    /// not counted either, since Roblox says by it that it did not do the request, and neither is
    /// a 403 that only asks for a CSRF token.
    pub earlier_attempt_may_have_been_carried_out: bool,
}

fn answered(response: HttpResponse, earlier: bool) -> Answer {
    Answer {
        response,
        earlier_attempt_may_have_been_carried_out: earlier,
    }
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

    /// The sender's clock: monotonic time since an arbitrary start. [`SendOptions::dispatch_by`]
    /// is a time on it.
    pub fn now(&self) -> Duration {
        self.inner.rate_limiter.clock().now()
    }

    /// The sender's wall clock, in whole Unix seconds; `None` when it cannot be read.
    /// [`SendOptions::dispatch_by_wall`] is a time on it.
    pub fn wall_secs(&self) -> Option<u64> {
        self.inner.rate_limiter.clock().wall_secs()
    }

    /// The longest one request can last on this sender's transport ([`Transport::request_limit`]).
    pub fn request_limit(&self) -> Duration {
        self.inner.transport.request_limit()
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
        self.send_answer(request, options)
            .await
            .map(|answer| answer.response)
    }

    /// As [`Sender::send`], with what the sender knows of the attempts before the answer (see
    /// [`Answer`]). A caller that reads the status as proof of what became of the request, such as
    /// a store that takes a 412 for "the version was not the one expected", uses this one. An
    /// error says the same through [`SendError::may_have_been_carried_out`].
    pub async fn send_answer(
        &self,
        request: HttpRequest,
        options: SendOptions,
    ) -> Result<Answer, SendError> {
        let max_attempts = self.inner.policy.max_attempts.max(1);
        let repeatable = request.is_repeatable();
        let mut attempt: u32 = 1;
        let mut csrf_retried = false;
        // An attempt that may have been acted on: a transport error, or a 5xx.
        let mut unsure = false;
        // How many times a request has reached the transport.
        let mut dispatched: u32 = 0;
        let too_late = |dispatched: u32, unsure: bool| SendError::TooLate {
            attempts: dispatched,
            outcome_unknown: unsure,
        };

        loop {
            if self.late(&options, Duration::ZERO) {
                return Err(too_late(dispatched, unsure));
            }
            if let Some(key) = request.rate_limit_key.as_deref() {
                let wait = self.inner.rate_limiter.reserve(key);
                if self.late(&options, wait) {
                    return Err(too_late(dispatched, unsure));
                }
                if !wait.is_zero() {
                    self.inner.rate_limiter.clock().sleep(wait).await;
                }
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

            // A wait can end late, and preparing the request takes time. Look at the clock once
            // more, immediately before the request leaves: this is the check that counts, the
            // earlier ones only avoid sleeping for nothing.
            if self.late(&options, Duration::ZERO) {
                return Err(too_late(dispatched, unsure));
            }
            dispatched += 1;
            // What the attempts before this one may have been, which is what an answer says of them:
            // this attempt is not among them (a 5xx says by its status what it leaves open).
            let earlier = unsure;
            match self.inner.transport.send(&outgoing).await {
                Err(source) => {
                    unsure = true;
                    if repeatable && attempt < max_attempts {
                        let delay = self.inner.policy.backoff_delay(attempt - 1);
                        if self.late(&options, delay) {
                            return Err(too_late(dispatched, unsure));
                        }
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
                                .unwrap_or_else(|| {
                                    // The long wait is for a read. A write waits the short backoff, so it is not
                                    // sent long after the reads that shaped it (round 52).
                                    if request.method == crate::types::Method::Get {
                                        self.inner.policy.rate_limited_delay(attempt - 1)
                                    } else {
                                        self.inner.policy.backoff_delay(attempt - 1)
                                    }
                                });
                            if self.late(&options, delay) {
                                return Err(too_late(dispatched, unsure));
                            }
                            self.inner.rate_limiter.clock().sleep(delay).await;
                            attempt += 1;
                        } else {
                            return Ok(answered(response, earlier));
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
                        return Ok(answered(response, earlier));
                    }
                    500 | 502 | 503 | 504 => {
                        unsure = true;
                        if repeatable && attempt < max_attempts {
                            let delay = self.inner.policy.backoff_delay(attempt - 1);
                            if self.late(&options, delay) {
                                return Err(too_late(dispatched, unsure));
                            }
                            self.inner.rate_limiter.clock().sleep(delay).await;
                            attempt += 1;
                        } else {
                            return Ok(answered(response, earlier));
                        }
                    }
                    _ => return Ok(answered(response, earlier)),
                },
            }
        }
    }
}

impl<T: Transport, C: Clock> Sender<T, C> {
    /// Whether a request that must wait `wait` more before it can be dispatched would be
    /// dispatched at or after `dispatch_by`.
    fn late(&self, options: &SendOptions, wait: Duration) -> bool {
        if options
            .dispatch_by
            .is_some_and(|by| self.now().saturating_add(wait) >= by)
        {
            return true;
        }
        match options.dispatch_by_wall {
            None => false,
            Some(by) => match self.wall_secs() {
                // The wall clock cannot be read: the time is not known to be in time.
                None => true,
                Some(wall) => {
                    let whole = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
                    wall.saturating_add(whole) >= by
                }
            },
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
