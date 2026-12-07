//! Calls any operation in Roblox's API document by ID.
//!
//! Turns "call this operation with these parameters" into one HTTP request and
//! a decoded result. It picks the host and the credential, places each
//! parameter where the spec says it goes, and hands the request to
//! `rollout-http`. It knows nothing about resources.
//!
//! See `docs/04-api-client.md`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rollout_http::{
    Answer, Body, Clock, HttpRequest, HttpResponse, SendError, SendOptions, Sender, Transport,
    redact,
};
use rollout_lenient::{BodyProblem, Warning, Warnings, decode_error_body, parse_json_body};
use rollout_spec::{Operation, ParamLocation, Period, Spec};
use serde_json::{Map, Value};

mod storage;

pub use rollout_http::Secret;
pub use storage::{StorageAnswer, UrlRefusal, upload_host};

/// Everything except the RFC 3986 unreserved characters is encoded.
const ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

const API_KEY_HEADER: &str = "x-api-key";
const COOKIE_HEADER: &str = "cookie";

/// The credentials a client may send.
#[derive(Debug, Clone, Default)]
pub struct Credentials {
    pub api_key: Option<Secret>,
    pub cookie: Option<Secret>,
}

impl Credentials {
    /// No credentials at all.
    pub fn none() -> Self {
        Self::default()
    }

    /// Reads `ROLLOUT_API_KEY` and `ROBLOSECURITY` through `get`.
    ///
    /// A missing, empty or whitespace-only value is `None`. Surrounding
    /// whitespace and one pair of surrounding quotes are stripped.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            api_key: get("ROLLOUT_API_KEY").and_then(|v| clean_value(&v)),
            cookie: get("ROBLOSECURITY").and_then(|v| clean_value(&v)),
        }
    }

    /// Like [`Credentials::from_lookup`] over the process environment.
    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }
}

fn clean_value(raw: &str) -> Option<Secret> {
    let mut value = raw.trim();
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            value = value[1..value.len() - 1].trim();
            break;
        }
    }
    if value.is_empty() {
        None
    } else {
        Some(Secret::new(value))
    }
}

/// Which credential a request carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthUsed {
    ApiKey,
    Cookie,
    None,
}

/// Whether the cookie may be used at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookiePolicy {
    Allow,
    KeyOnly,
}

/// How to choose the credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthOverride {
    /// Choose by the rules in the docs. The default.
    #[default]
    Auto,
    /// Send no credential at all, whatever the spec says.
    Anonymous,
}

/// One uploaded file in a multipart form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormFile {
    pub field: String,
    pub file_name: String,
    pub content_type: String,
    pub data: Vec<u8>,
}

/// A request body.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum CallBody {
    #[default]
    None,
    Json(Value),
    Bytes {
        content_type: String,
        data: Vec<u8>,
    },
    Multipart {
        fields: Vec<(String, String)>,
        files: Vec<FormFile>,
    },
}

/// Per-call options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CallOptions {
    pub auth: AuthOverride,
    /// The time, on the client's clock ([`Client::clock_now`]), by which the request may still be
    /// dispatched. The sender checks it before every attempt, retries and waits included; past it
    /// nothing is dispatched and the call fails with [`SendError::TooLate`] inside
    /// [`ClientError::Transport`] (see [`ClientError::ran_out_of_time`]). A request already
    /// dispatched is not interrupted. `None` is no limit.
    pub dispatch_by: Option<Duration>,
    /// A Unix second, on the client's wall clock ([`Client::wall_secs`]), at or after which
    /// nothing is dispatched, checked at the same places as `dispatch_by`. A wall clock that
    /// cannot be read counts as past it. `None` is no limit.
    pub dispatch_by_wall: Option<u64>,
    /// The call is rollout's own bookkeeping (state and lock entries in a data store), not a
    /// change to the experience: it is left out of [`Client::writes_dispatched`].
    pub bookkeeping: bool,
    /// Do not try another credential when the first one is refused. Left false, a GET made with
    /// automatic credentials that the API key is refused for (401 or 403) is made again with no
    /// credential, then with the cookie, where the operation allows it. See
    /// `docs/04-api-client.md`. `rollout doctor` sets it, so that it tests the key itself and
    /// makes no extra request.
    pub no_fallback: bool,
}

/// What would be sent. Produced without touching the network.
#[derive(Clone)]
pub struct PlannedRequest {
    pub operation_id: String,
    pub transport_index: usize,
    pub auth: AuthUsed,
    pub request: HttpRequest,
    pub csrf: bool,
    pub warnings: Warnings,
}

impl fmt::Debug for PlannedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut request = self.request.clone();
        for (name, value) in &mut request.headers {
            if name.eq_ignore_ascii_case(API_KEY_HEADER) || name.eq_ignore_ascii_case(COOKIE_HEADER)
            {
                *value = "[redacted]".to_owned();
            }
        }
        f.debug_struct("PlannedRequest")
            .field("operation_id", &self.operation_id)
            .field("transport_index", &self.transport_index)
            .field("auth", &self.auth)
            .field("request", &request)
            .field("csrf", &self.csrf)
            .field("warnings", &self.warnings)
            .finish()
    }
}

/// A decoded successful response.
#[derive(Debug, Clone, PartialEq)]
pub struct CallOutcome {
    pub operation_id: String,
    /// The credential of the request that was answered.
    pub auth: AuthUsed,
    /// `Some(AuthUsed::ApiKey)` when that credential was refused with a 401 or a 403 and the
    /// request was made again with `auth`. `None` when the first choice answered.
    pub refused: Option<AuthUsed>,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The body as JSON, when it is JSON.
    pub json: Option<Value>,
    /// Includes, once for each operation in the life of the client, the note that a refused
    /// credential was replaced.
    pub warnings: Warnings,
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("unknown operation `{id}`")]
    UnknownOperation { id: String },
    #[error("{operation}: missing path parameter `{name}`")]
    MissingParameter { operation: String, name: String },
    /// A path parameter that is exactly `.` or `..`: a URL parser resolves such a segment, and the request would go
    /// to another path with the credential.
    #[error(
        "{operation}: path parameter `{name}` is `{value}`, which is a dot segment a URL would resolve to another path; not sent"
    )]
    DotSegment {
        operation: String,
        name: String,
        value: String,
    },
    /// No usable way to authenticate. `reason` says what would make it work.
    #[error("{operation}: no usable credential: {reason}")]
    NeedsCredential { operation: String, reason: String },
    /// Building the request body failed.
    #[error("{operation}: could not build the request body: {message}")]
    Body { operation: String, message: String },
    /// The server answered with a non-2xx status.
    #[error("{operation}: HTTP {status}: {message}")]
    Http {
        operation: String,
        status: u16,
        message: String,
        code: Option<String>,
        excerpt: String,
        /// An attempt of the request before the one that was answered may have been carried out
        /// (a transport error or a 5xx, after which the sender sent it again). The answer is then
        /// not the answer to the request as it was first sent: a 412 may be the refusal of a retry
        /// by the version the first attempt made. See [`ClientError::may_have_been_carried_out`].
        earlier_attempt_may_have_been_carried_out: bool,
    },
    #[error("{operation}: {source}")]
    Transport {
        operation: String,
        #[source]
        source: SendError,
    },
    /// A file download failed. Only the host is named: CDN URLs can carry signed query strings.
    #[error("download from {url_host}: {message}")]
    Download { url_host: String, message: String },
    /// A chunk of a file could not be sent to the storage URL Roblox named, or was refused before it was sent
    /// (a URL that is not `https://`, a verb that is not `PUT`). Only the host is named: the URL carries a signature.
    #[error("upload to {url_host}: {message}")]
    Storage { url_host: String, message: String },
}

impl ClientError {
    /// For a call that was not dispatched, or not dispatched again, because the time it was
    /// allowed (`CallOptions::dispatch_by`) ran out: whether any attempt that was made may have
    /// been acted on (a transport error or a 5xx; `false` for a request never sent or one only
    /// refused). `None` for any other error.
    pub fn ran_out_of_time(&self) -> Option<bool> {
        match self {
            Self::Transport {
                source:
                    SendError::TooLate {
                        outcome_unknown, ..
                    },
                ..
            } => Some(*outcome_unknown),
            _ => None,
        }
    }

    /// Whether the request may have been carried out by Roblox although the call failed, so that
    /// a caller that has to say whether a write was made does not take the failure for a refusal.
    ///
    /// Only an answer that is a refusal (a 4xx other than 408) to a request that nothing before it
    /// could have carried out says "not done". Everything else leaves it open: a transport
    /// error, a request that timed out (408), a server that failed or any other status that is
    /// not a refusal, and the answer of a retry whose earlier attempt ended so (the
    /// `earlier_attempt_may_have_been_carried_out` field of [`ClientError::Http`]), such as the 412
    /// that meets the version the first attempt made. A request that was never sent (no operation,
    /// no parameter, no credential, no body) was not carried out.
    pub fn may_have_been_carried_out(&self) -> bool {
        match self {
            Self::Http {
                status,
                earlier_attempt_may_have_been_carried_out,
                ..
            } => {
                *earlier_attempt_may_have_been_carried_out
                    || !(400..500).contains(status)
                    || *status == 408
            }
            Self::Transport { source, .. } => source.may_have_been_carried_out(),
            Self::UnknownOperation { .. }
            | Self::MissingParameter { .. }
            | Self::DotSegment { .. }
            | Self::NeedsCredential { .. }
            | Self::Body { .. }
            | Self::Download { .. }
            // A chunk is not a write to Roblox's API: what became of it is read from the storage's answer.
            | Self::Storage { .. } => false,
        }
    }
}

/// Calls operations from a [`Spec`] through a [`Sender`].
pub struct Client<T: Transport, C: Clock> {
    spec: Arc<Spec>,
    sender: Sender<T, C>,
    credentials: Credentials,
    cookie_policy: CookiePolicy,
    /// Limits already given to the sender's limiter, so a bucket is not reset on every call.
    limits: Mutex<HashMap<String, rollout_http::RateLimit>>,
    /// Operations whose change of credential has been reported already.
    reported: Mutex<HashSet<String>>,
    /// How many requests that are not GETs have been dispatched, bookkeeping aside.
    writes: std::sync::atomic::AtomicUsize,
}

impl<T: Transport, C: Clock> fmt::Debug for Client<T, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("credentials", &self.credentials)
            .field("cookie_policy", &self.cookie_policy)
            .finish_non_exhaustive()
    }
}

impl<T: Transport, C: Clock> Client<T, C> {
    pub fn new(spec: Arc<Spec>, sender: Sender<T, C>, credentials: Credentials) -> Self {
        Self {
            spec,
            sender,
            credentials,
            cookie_policy: CookiePolicy::Allow,
            limits: Mutex::new(HashMap::new()),
            reported: Mutex::new(HashSet::new()),
            writes: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// How many requests that are not GETs this client has dispatched (a request refused before it
    /// was sent does not count), leaving out calls marked [`CallOptions::bookkeeping`]. Zero means
    /// nothing was changed on Roblox through this client.
    pub fn writes_dispatched(&self) -> usize {
        self.writes.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn with_cookie_policy(mut self, policy: CookiePolicy) -> Self {
        self.cookie_policy = policy;
        self
    }

    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    /// The scopes an API key needs to call all of these operations through
    /// their API key transports, sorted and de-duplicated. Operations that are
    /// unknown or have no API key transport contribute nothing.
    pub fn required_scopes(&self, operations: &[&str]) -> Vec<String> {
        let mut scopes = BTreeSet::new();
        for id in operations {
            let Some(operation) = self.spec.operation(id) else {
                continue;
            };
            for transport in operation.transports.iter().filter(|t| t.auth.api_key) {
                scopes.extend(transport.scopes.iter().cloned());
            }
        }
        scopes.into_iter().collect()
    }

    /// Whether a call to this operation could be authorised with the credentials at hand. Sends
    /// nothing, and does not look at the parameters. `Err(NeedsCredential)` carries the reason.
    pub fn check_credential(
        &self,
        operation: &str,
        options: &CallOptions,
    ) -> Result<(), ClientError> {
        let op = self
            .spec
            .operation(operation)
            .ok_or_else(|| ClientError::UnknownOperation {
                id: operation.to_owned(),
            })?;
        self.choose(op, options).map(|_| ())
    }

    /// Build the request without sending it.
    pub fn plan(
        &self,
        operation: &str,
        params: &Map<String, Value>,
        body: CallBody,
        options: &CallOptions,
    ) -> Result<PlannedRequest, ClientError> {
        let op = self
            .spec
            .operation(operation)
            .ok_or_else(|| ClientError::UnknownOperation {
                id: operation.to_owned(),
            })?;
        let (transport_index, auth) = self.choose(op, options)?;
        self.plan_choice(op, transport_index, auth, params, body)
    }

    /// Build the request for a transport and credential already chosen.
    fn plan_choice(
        &self,
        op: &Operation,
        transport_index: usize,
        auth: AuthUsed,
        params: &Map<String, Value>,
        body: CallBody,
    ) -> Result<PlannedRequest, ClientError> {
        let transport = &op.transports[transport_index];

        let mut warnings = Warnings::new();
        let mut used: HashSet<&str> = HashSet::new();

        // Path.
        let mut url = String::from(transport.base_url.trim_end_matches('/'));
        let mut rest = transport.path.as_str();
        while let Some((before, after)) = rest.split_once('{') {
            let Some((name, tail)) = after.split_once('}') else {
                break;
            };
            url.push_str(before);
            let found = find_key(params, name)
                .and_then(|key| params.get_key_value(key))
                .filter(|(_, v)| !v.is_null());
            let Some((key, value)) = found else {
                return Err(ClientError::MissingParameter {
                    operation: op.id.clone(),
                    name: name.to_owned(),
                });
            };
            used.insert(key.as_str());
            let text = scalar_text(value);
            if text == "." || text == ".." {
                return Err(ClientError::DotSegment {
                    operation: op.id.clone(),
                    name: name.to_owned(),
                    value: text,
                });
            }
            url.push_str(&encode(&text));
            rest = tail;
        }
        url.push_str(rest);

        // Query and headers, in spec order.
        let mut query: Vec<(String, String)> = Vec::new();
        let mut headers: Vec<(String, String)> = Vec::new();
        for parameter in &transport.parameters {
            let Some(key) = find_key(params, &parameter.name) else {
                continue;
            };
            used.insert(key);
            let Some(value) = params.get(key) else {
                continue;
            };
            match parameter.location {
                ParamLocation::Query => push_query(&mut query, &parameter.name, value),
                ParamLocation::Header => {
                    if let Some(text) = header_text(value) {
                        headers.push((parameter.name.clone(), text));
                    }
                }
                ParamLocation::Path | ParamLocation::Cookie => {}
            }
        }

        // Parameters the spec does not list.
        for (key, value) in params {
            if used.contains(key.as_str()) {
                continue;
            }
            warnings.push(Warning {
                context: op.id.clone(),
                pointer: key.clone(),
                expected: "a parameter the spec lists".to_owned(),
                found: "unknown parameter, sent as query".to_owned(),
            });
            push_query(&mut query, key, value);
        }

        if !query.is_empty() {
            let joined = query
                .iter()
                .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
                .collect::<Vec<_>>()
                .join("&");
            url.push(if url.contains('?') { '&' } else { '?' });
            url.push_str(&joined);
        }

        // Credential and fixed headers.
        let mut csrf = false;
        match auth {
            AuthUsed::ApiKey => {
                if let Some(key) = &self.credentials.api_key {
                    headers.push((API_KEY_HEADER.to_owned(), key.expose().to_owned()));
                }
            }
            AuthUsed::Cookie => {
                if let Some(cookie) = &self.credentials.cookie {
                    headers.push((
                        COOKIE_HEADER.to_owned(),
                        format!(".ROBLOSECURITY={}", cookie.expose()),
                    ));
                    csrf = true;
                }
            }
            AuthUsed::None => {}
        }
        if !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("accept"))
        {
            headers.push(("accept".to_owned(), "application/json".to_owned()));
        }

        let mut request = HttpRequest::new(convert_method(op.method), url);
        request.headers = headers;
        request.body =
            match body {
                CallBody::None => None,
                CallBody::Json(value) => Some(Body::Json(value)),
                CallBody::Bytes { content_type, data } => Some(Body::Bytes { content_type, data }),
                CallBody::Multipart { fields, files } => {
                    let boundary =
                        choose_boundary(&fields, &files).map_err(|message| ClientError::Body {
                            operation: op.id.clone(),
                            message,
                        })?;
                    let (content_type, data) = encode_multipart(&fields, &files, &boundary)
                        .map_err(|message| ClientError::Body {
                            operation: op.id.clone(),
                            message,
                        })?;
                    Some(Body::Bytes { content_type, data })
                }
            };
        request.idempotent = op.method == rollout_spec::Method::Patch;
        if transport.rate_limit.is_some() {
            request.rate_limit_key = Some(op.id.clone());
        }

        Ok(PlannedRequest {
            operation_id: op.id.clone(),
            transport_index,
            auth,
            request,
            csrf,
            warnings,
        })
    }

    /// The client's clock: monotonic time since an arbitrary start, the one
    /// [`CallOptions::dispatch_by`] is a time on.
    pub fn clock_now(&self) -> Duration {
        self.sender.now()
    }

    /// The client's wall clock, in whole Unix seconds, read afresh; `None` when the system clock
    /// cannot be read. [`CallOptions::dispatch_by_wall`] is a time on it, and the engine measures
    /// the lock's lease on it.
    pub fn wall_secs(&self) -> Option<u64> {
        self.sender.wall_secs()
    }

    /// The longest one request can last on the client's transport: a write dispatched this long
    /// before a deadline has ended, or been given up on this side, by the deadline.
    pub fn request_limit(&self) -> Duration {
        self.sender.request_limit()
    }

    /// Sleep for `duration` through the client's clock. Anything that waits goes through this, so
    /// tests that use a fake clock never really sleep.
    pub async fn sleep(&self, duration: Duration) {
        self.sender.sleep(duration).await;
    }

    /// Plan, send and decode.
    ///
    /// A GET made with automatic credentials that the API key is refused for (401 or 403) is made
    /// again, once for each other way in the operation has: with no credential if a transport is
    /// public, then with the cookie if a transport accepts one and the project allows it. The
    /// first answer that succeeds is the result, and `refused` says that a credential was
    /// replaced. When none succeeds, the error is the key's, and its message says what else was
    /// tried. A call that is not a GET is never made again with another credential.
    pub async fn call(
        &self,
        operation: &str,
        params: &Map<String, Value>,
        body: CallBody,
        options: &CallOptions,
    ) -> Result<CallOutcome, ClientError> {
        let op = self
            .spec
            .operation(operation)
            .ok_or_else(|| ClientError::UnknownOperation {
                id: operation.to_owned(),
            })?;
        let (index, auth) = self.choose(op, options)?;
        let may_retry = auth == AuthUsed::ApiKey
            && options.auth == AuthOverride::Auto
            && !options.no_fallback
            && op.method == rollout_spec::Method::Get;
        let spare = may_retry.then(|| body.clone());
        let plan = self.plan_choice(op, index, auth, params, body)?;
        let mut refusal = match self.attempt(plan, options).await {
            Ok(outcome) => return Ok(outcome),
            Err(error) => error,
        };
        let Some(spare) = spare else {
            return Err(refusal);
        };
        if !matches!(
            refusal,
            ClientError::Http {
                status: 401 | 403,
                ..
            }
        ) {
            return Err(refusal);
        }

        let mut tried: Vec<String> = Vec::new();
        for (index, auth) in self.other_ways_in(op) {
            let result = match self.plan_choice(op, index, auth, params, spare.clone()) {
                Ok(plan) => self.attempt(plan, options).await,
                Err(error) => Err(error),
            };
            match result {
                Ok(mut outcome) => {
                    outcome.refused = Some(AuthUsed::ApiKey);
                    self.report_replaced_key(&refusal, auth, &mut outcome.warnings);
                    return Ok(outcome);
                }
                Err(error) => {
                    let secrets = self.secrets();
                    let how = match &error {
                        ClientError::Http {
                            status, message, ..
                        } => format!("HTTP {status}: {message}"),
                        other => redact(&other.to_string(), &secrets),
                    };
                    tried.push(format!("{}: {how}", credential_phrase(auth)));
                }
            }
        }
        if !tried.is_empty()
            && let ClientError::Http { message, .. } = &mut refusal
        {
            let note = format!("also tried {}", tried.join("; then "));
            *message = if message.is_empty() {
                note
            } else {
                format!("{message} ({note})")
            };
        }
        Err(refusal)
    }

    /// The transports and credentials to try after the API key was refused, in order: no
    /// credential when a transport is public, then the cookie when a transport accepts one, one is
    /// set, and the project allows it.
    fn other_ways_in(&self, op: &Operation) -> Vec<(usize, AuthUsed)> {
        let mut ways = Vec::new();
        if let Some(index) = op.transports.iter().position(|t| t.auth.is_public()) {
            ways.push((index, AuthUsed::None));
        }
        let cookie_ok =
            self.credentials.cookie.is_some() && self.cookie_policy == CookiePolicy::Allow;
        if cookie_ok && let Some(index) = op.transports.iter().position(|t| t.auth.cookie) {
            ways.push((index, AuthUsed::Cookie));
        }
        ways
    }

    /// Say, once for each operation, that the API key was refused and another way in answered.
    fn report_replaced_key(&self, refusal: &ClientError, used: AuthUsed, warnings: &mut Warnings) {
        let ClientError::Http {
            operation, message, ..
        } = refusal
        else {
            return;
        };
        let first_time = self
            .reported
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(operation.clone());
        if !first_time {
            return;
        }
        let why = if message.is_empty() {
            "no reason given"
        } else {
            message.as_str()
        };
        warnings.push(Warning {
            context: operation.clone(),
            pointer: String::new(),
            expected: "the API key to be accepted".to_owned(),
            found: format!(
                "the API key was refused for {operation} ({why}); read {} instead",
                credential_phrase(used)
            ),
        });
    }

    fn note_dispatch(&self, is_write: bool, options: &CallOptions) {
        if is_write && !options.bookkeeping {
            self.writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Send one planned request and decode the answer.
    async fn attempt(
        &self,
        plan: PlannedRequest,
        options: &CallOptions,
    ) -> Result<CallOutcome, ClientError> {
        let operation_id = plan.operation_id.clone();

        let limit = self
            .spec
            .operation(&operation_id)
            .and_then(|op| op.transports.get(plan.transport_index))
            .and_then(|t| t.rate_limit);
        if let Some(limit) = limit {
            self.ensure_limit(&operation_id, limit);
        }

        let is_write = plan.request.method != rollout_http::Method::Get;
        let Answer {
            response,
            earlier_attempt_may_have_been_carried_out,
        } = self
            .sender
            .send_answer(
                plan.request,
                SendOptions {
                    csrf: plan.csrf,
                    dispatch_by: options.dispatch_by,
                    dispatch_by_wall: options.dispatch_by_wall,
                },
            )
            .await
            .inspect(|_| self.note_dispatch(is_write, options))
            .inspect_err(|error| {
                if !matches!(error, SendError::TooLate { attempts: 0, .. }) {
                    self.note_dispatch(is_write, options);
                }
            })
            .map_err(|source| ClientError::Transport {
                operation: operation_id.clone(),
                source,
            })?;

        let secrets = self.secrets();
        let clean = |text: &str| redact(text, &secrets);

        if !response.is_success() {
            let info = decode_error_body(response.header("content-type"), &response.body);
            return Err(ClientError::Http {
                operation: operation_id,
                status: response.status,
                message: clean(&info.message),
                code: info.code.as_deref().map(&clean),
                excerpt: clean(&info.excerpt),
                earlier_attempt_may_have_been_carried_out,
            });
        }

        let mut warnings = plan.warnings;
        let json = decode_success(&operation_id, &response, &mut warnings, &clean);
        let HttpResponse {
            status,
            headers,
            body,
        } = response;
        Ok(CallOutcome {
            operation_id,
            auth: plan.auth,
            refused: None,
            status,
            headers,
            body,
            json,
            warnings,
        })
    }

    /// GET a URL with no credentials, through the same sender (rate limits do not apply; retries do).
    /// Only `https://` URLs are accepted; anything else is `ClientError::Download` without a request being made.
    /// A non-2xx answer is `ClientError::Download` with the status.
    pub async fn fetch_url(&self, url: &str) -> Result<Vec<u8>, ClientError> {
        let host = url_host(url);
        let download = |message: String| ClientError::Download {
            url_host: host.clone(),
            message,
        };
        let has_https = url
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"));
        if !has_https {
            return Err(download("only https:// URLs are accepted".to_owned()));
        }
        if host.is_empty() || host == UNKNOWN_HOST {
            return Err(download("the URL has no host".to_owned()));
        }
        let request = HttpRequest::new(rollout_http::Method::Get, url);
        let response = self
            .sender
            .send(request, SendOptions::default())
            .await
            .map_err(|source| download(source.to_string().replace(url, &host)))?;
        if !response.is_success() {
            return Err(download(format!("HTTP {}", response.status)));
        }
        Ok(response.body)
    }

    /// `PUT` one chunk of a file to a pre-signed storage URL, which is not Roblox's API. The request carries no
    /// header of its own: nothing that identifies the caller goes to the storage. `https://` and `PUT` only; a
    /// redirect is not followed. `options` gives the lease's limits and nothing else. See `storage.rs`.
    pub async fn put_chunk(
        &self,
        url: &str,
        verb: &str,
        data: Vec<u8>,
        options: &CallOptions,
    ) -> Result<StorageAnswer, ClientError> {
        let limits = SendOptions {
            csrf: false,
            dispatch_by: options.dispatch_by,
            dispatch_by_wall: options.dispatch_by_wall,
        };
        storage::put_chunk(&self.sender, url, verb, data, limits).await
    }

    fn secrets(&self) -> Vec<&Secret> {
        self.credentials
            .api_key
            .iter()
            .chain(self.credentials.cookie.iter())
            .collect()
    }

    fn ensure_limit(&self, key: &str, limit: rollout_spec::RateLimit) {
        let seconds = match limit.period {
            Period::Second => 1,
            Period::Minute => 60,
            Period::Hour => 3_600,
            Period::Day => 86_400,
        };
        let limit = rollout_http::RateLimit {
            max: limit.max,
            per: Duration::from_secs(seconds),
        };
        let mut limits = self.limits.lock().unwrap_or_else(|e| e.into_inner());
        if limits.get(key) != Some(&limit) {
            self.sender.rate_limiter().set_limit(key, limit);
            limits.insert(key.to_owned(), limit);
        }
    }

    /// Pick the first usable transport and the credential it gets.
    fn choose(
        &self,
        op: &Operation,
        options: &CallOptions,
    ) -> Result<(usize, AuthUsed), ClientError> {
        let creds = &self.credentials;
        let cookie_ok = creds.cookie.is_some() && self.cookie_policy == CookiePolicy::Allow;
        match options.auth {
            AuthOverride::Anonymous if !op.transports.is_empty() => {
                return Ok((0, AuthUsed::None));
            }
            AuthOverride::Anonymous => {}
            AuthOverride::Auto => {
                for (index, transport) in op.transports.iter().enumerate() {
                    if transport.auth.api_key && creds.api_key.is_some() {
                        return Ok((index, AuthUsed::ApiKey));
                    }
                    if transport.auth.is_public() {
                        return Ok((index, AuthUsed::None));
                    }
                    if transport.auth.cookie && cookie_ok {
                        return Ok((index, AuthUsed::Cookie));
                    }
                }
            }
        }

        let any_key = op.transports.iter().any(|t| t.auth.api_key);
        let any_cookie = op.transports.iter().any(|t| t.auth.cookie);
        let reason = if any_key && any_cookie && self.cookie_policy == CookiePolicy::Allow {
            "set ROLLOUT_API_KEY, or set ROBLOSECURITY"
        } else if any_key {
            "set ROLLOUT_API_KEY"
        } else if any_cookie && self.cookie_policy == CookiePolicy::KeyOnly {
            "this operation only accepts a cookie, and the project is set to key-only"
        } else if any_cookie {
            "this operation only accepts a cookie; set ROBLOSECURITY"
        } else {
            "this operation accepts no credential that rollout can send"
        };
        Err(ClientError::NeedsCredential {
            operation: op.id.clone(),
            reason: reason.to_owned(),
        })
    }
}

/// "with the cookie" or "with no credential".
fn credential_phrase(auth: AuthUsed) -> &'static str {
    match auth {
        AuthUsed::ApiKey => "with the API key",
        AuthUsed::Cookie => "with the cookie",
        AuthUsed::None => "with no credential",
    }
}

const UNKNOWN_HOST: &str = "(unknown host)";

/// The host of a URL, without scheme, credentials, port, path or query.
fn url_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    let host = if authority.starts_with('[') {
        authority
            .split_once(']')
            .map_or(authority, |(h, _)| h)
            .trim_start_matches('[')
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        UNKNOWN_HOST.to_owned()
    } else {
        host.to_owned()
    }
}

fn decode_success(
    operation_id: &str,
    response: &HttpResponse,
    warnings: &mut Warnings,
    clean: &dyn Fn(&str) -> String,
) -> Option<Value> {
    if response.body.is_empty() {
        return None;
    }
    let content_type = response.header("content-type");
    match parse_json_body(content_type, &response.body) {
        Ok(value) => Some(value),
        Err(BodyProblem::Empty) => None,
        Err(problem) => {
            let lower = content_type.unwrap_or("").to_ascii_lowercase();
            if lower.contains("json") || lower.contains("html") {
                warnings.push(Warning {
                    context: operation_id.to_owned(),
                    pointer: String::new(),
                    expected: "a JSON body".to_owned(),
                    found: clean(&problem.to_string()),
                });
            }
            None
        }
    }
}

fn convert_method(method: rollout_spec::Method) -> rollout_http::Method {
    match method {
        rollout_spec::Method::Get => rollout_http::Method::Get,
        rollout_spec::Method::Post => rollout_http::Method::Post,
        rollout_spec::Method::Put => rollout_http::Method::Put,
        rollout_spec::Method::Patch => rollout_http::Method::Patch,
        rollout_spec::Method::Delete => rollout_http::Method::Delete,
    }
}

fn encode(text: &str) -> String {
    utf8_percent_encode(text, ENCODE).to_string()
}

/// Find the given key that names `name`: exact, then ignoring case, then
/// ignoring case and underscores.
fn find_key<'a>(params: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    if let Some((key, _)) = params.get_key_value(name) {
        return Some(key.as_str());
    }
    let lower = name.to_lowercase();
    if let Some(key) = params.keys().find(|k| k.to_lowercase() == lower) {
        return Some(key.as_str());
    }
    let squashed = squash(name);
    params
        .keys()
        .find(|k| squash(k) == squashed)
        .map(String::as_str)
}

fn squash(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn push_query(query: &mut Vec<(String, String)>, name: &str, value: &Value) {
    match value {
        Value::Null => {}
        Value::Array(items) => {
            for item in items.iter().filter(|item| !item.is_null()) {
                query.push((name.to_owned(), scalar_text(item)));
            }
        }
        other => query.push((name.to_owned(), scalar_text(other))),
    }
}

fn header_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Array(items) => Some(
            items
                .iter()
                .filter(|item| !item.is_null())
                .map(scalar_text)
                .collect::<Vec<_>>()
                .join(","),
        ),
        other => Some(scalar_text(other)),
    }
}

const MAX_BOUNDARY_ATTEMPTS: usize = 1_000;

/// Encode a multipart/form-data body. Returns the value for the content-type header and the bytes.
/// `boundary` must be 1 to 70 characters of ASCII letters, digits, `-` or `_`; anything else is Err.
pub fn encode_multipart(
    fields: &[(String, String)],
    files: &[FormFile],
    boundary: &str,
) -> Result<(String, Vec<u8>), String> {
    if boundary.is_empty() || boundary.len() > 70 {
        return Err("multipart boundary must be 1 to 70 characters".to_owned());
    }
    if !boundary
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(
            "multipart boundary may only contain ASCII letters, digits, '-' or '_'".to_owned(),
        );
    }

    let mut out = Vec::new();
    for (name, value) in fields {
        out.extend_from_slice(b"--");
        out.extend_from_slice(boundary.as_bytes());
        out.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        push_escaped_param(&mut out, name);
        out.extend_from_slice(b"\"\r\n\r\n");
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    for file in files {
        if file.content_type.contains(['\r', '\n']) {
            return Err("multipart file content-type must not contain CR or LF".to_owned());
        }
        out.extend_from_slice(b"--");
        out.extend_from_slice(boundary.as_bytes());
        out.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        push_escaped_param(&mut out, &file.field);
        out.extend_from_slice(b"\"; filename=\"");
        push_escaped_param(&mut out, &file.file_name);
        out.extend_from_slice(b"\"\r\nContent-Type: ");
        out.extend_from_slice(file.content_type.as_bytes());
        out.extend_from_slice(b"\r\n\r\n");
        out.extend_from_slice(&file.data);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"--");
    out.extend_from_slice(boundary.as_bytes());
    out.extend_from_slice(b"--\r\n");

    Ok((format!("multipart/form-data; boundary={boundary}"), out))
}

/// A content type for a file name, from its extension, ignoring case.
pub fn content_type_for(file_name: &str) -> &'static str {
    let Some(ext) = Path::new(file_name).extension().and_then(OsStr::to_str) else {
        return "application/octet-stream";
    };
    match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tga" => "image/x-tga",
        "webp" => "image/webp",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "fbx" => "model/fbx",
        "rbxmx" | "rbxlx" => "application/xml",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "json" => "application/json",
        // Includes rbxm, rbxl and any unknown extension.
        _ => "application/octet-stream",
    }
}

fn push_escaped_param(out: &mut Vec<u8>, value: &str) {
    for &byte in value.as_bytes() {
        match byte {
            b'"' => out.extend_from_slice(b"%22"),
            b'\r' => out.extend_from_slice(b"%0D"),
            b'\n' => out.extend_from_slice(b"%0A"),
            _ => out.push(byte),
        }
    }
}

fn choose_boundary(fields: &[(String, String)], files: &[FormFile]) -> Result<String, String> {
    for attempt in 0..MAX_BOUNDARY_ATTEMPTS {
        let candidate = format!("rollout-form-{attempt}");
        let needle = candidate.as_bytes();
        let collision = fields.iter().any(|(name, value)| {
            contains_bytes(name.as_bytes(), needle) || contains_bytes(value.as_bytes(), needle)
        }) || files.iter().any(|file| {
            contains_bytes(file.field.as_bytes(), needle)
                || contains_bytes(file.file_name.as_bytes(), needle)
                || contains_bytes(file.content_type.as_bytes(), needle)
                || contains_bytes(&file.data, needle)
        });
        if !collision {
            return Ok(candidate);
        }
    }
    Err(format!(
        "could not choose a multipart boundary after {MAX_BOUNDARY_ATTEMPTS} attempts"
    ))
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod storage_tests;
#[cfg(test)]
mod tests;
