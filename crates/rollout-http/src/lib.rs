//! HTTP transport for rollout: retries, rate limits, CSRF handling and secret redaction.
//!
//! See `docs/04-api-client.md`.

mod clock;
mod rate_limit;
mod secret;
mod sender;
pub mod testing;
mod transport;
mod types;

pub use clock::{Clock, SystemClock};
pub use rate_limit::{RateLimit, RateLimiter};
pub use secret::{Secret, redact};
pub use sender::{Answer, RetryPolicy, SendError, SendOptions, Sender};
pub use transport::{Redirects, ReqwestTransport, Transport};
pub use types::{Body, HttpRequest, HttpResponse, Method, ParseMethodError, TransportError};
