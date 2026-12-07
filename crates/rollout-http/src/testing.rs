//! Test doubles for `rollout-http`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::clock::Clock;
use crate::transport::Transport;
use crate::types::{HttpRequest, HttpResponse, Method, TransportError};

#[derive(Debug, Default)]
struct FakeTransportState {
    outcomes: VecDeque<Result<HttpResponse, TransportError>>,
    requests: Vec<HttpRequest>,
}

/// Replays a scripted queue of outcomes and records every request it receives.
#[derive(Debug, Clone, Default)]
pub struct FakeTransport {
    state: Arc<Mutex<FakeTransportState>>,
}

impl FakeTransport {
    /// Create an empty fake transport.
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueue an HTTP response.
    pub fn push_response(
        &self,
        status: u16,
        headers: Vec<(String, String)>,
        body: impl Into<Vec<u8>>,
    ) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.outcomes.push_back(Ok(HttpResponse {
            status,
            headers,
            body: body.into(),
        }));
    }

    /// Enqueue a JSON HTTP response with a `content-type: application/json` header.
    pub fn push_json(&self, status: u16, value: serde_json::Value) {
        let outcome = match serde_json::to_vec(&value) {
            Ok(body) => Ok(HttpResponse {
                status,
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body,
            }),
            Err(err) => Err(TransportError::Other(format!(
                "failed to encode fake JSON response: {err}"
            ))),
        };
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.outcomes.push_back(outcome);
    }

    /// Enqueue a transport error.
    pub fn push_error(&self, error: TransportError) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.outcomes.push_back(Err(error));
    }

    /// Return a snapshot of every request received so far.
    pub fn requests(&self) -> Vec<HttpRequest> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.requests.clone()
    }

    /// Return the number of scripted outcomes still in the queue.
    pub fn remaining(&self) -> usize {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.outcomes.len()
    }
}

impl Transport for FakeTransport {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.requests.push(request.clone());
        match state.outcomes.pop_front() {
            Some(outcome) => outcome,
            None => Err(TransportError::Other(
                "fake transport queue is empty".to_owned(),
            )),
        }
    }
}

#[derive(Debug)]
struct Route {
    method: Method,
    url_contains: String,
    response: Result<HttpResponse, TransportError>,
    /// `None` answers forever; `Some(n)` answers `n` more requests.
    remaining: Option<usize>,
}

/// A function to run once, after the first request that matches.
struct Hook {
    method: Method,
    url_contains: String,
    run: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hook")
            .field("method", &self.method)
            .field("url_contains", &self.url_contains)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
struct RoutedTransportState {
    request_limit: Duration,
    routes: Vec<Route>,
    hooks: Vec<Hook>,
    requests: Vec<HttpRequest>,
    unmatched: Vec<HttpRequest>,
}

/// Answers each request from the first route whose method and URL match. Unmatched requests get a 404 with a JSON body.
/// Records every request, like `FakeTransport`. Cheap to clone; clones share routes and the record.
#[derive(Debug, Clone, Default)]
pub struct RoutedTransport {
    state: Arc<Mutex<RoutedTransportState>>,
}

impl RoutedTransport {
    /// Create a transport with no routes.
    pub fn new() -> Self {
        Self::default()
    }

    fn add(
        &self,
        method: Method,
        url_contains: &str,
        response: Result<HttpResponse, TransportError>,
        remaining: Option<usize>,
    ) -> &Self {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.routes.push(Route {
            method,
            url_contains: url_contains.to_owned(),
            response,
            remaining,
        });
        drop(state);
        self
    }

    fn json_response(status: u16, body: &serde_json::Value) -> HttpResponse {
        HttpResponse {
            status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: serde_json::to_vec(body).unwrap_or_default(),
        }
    }

    /// Answer matching requests with a JSON body. `url_contains` is matched as a plain substring of the
    /// full request URL. Routes are tried in the order added.
    pub fn route_json(
        &self,
        method: Method,
        url_contains: &str,
        status: u16,
        body: serde_json::Value,
    ) -> &Self {
        self.add(
            method,
            url_contains,
            Ok(Self::json_response(status, &body)),
            None,
        )
    }

    /// Answer matching requests with raw bytes and the given headers.
    pub fn route_bytes(
        &self,
        method: Method,
        url_contains: &str,
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> &Self {
        self.add(
            method,
            url_contains,
            Ok(HttpResponse {
                status,
                headers,
                body,
            }),
            None,
        )
    }

    /// Like `route_json`, but answers only the first `times` matching requests, then stops matching.
    pub fn route_json_times(
        &self,
        method: Method,
        url_contains: &str,
        status: u16,
        body: serde_json::Value,
        times: usize,
    ) -> &Self {
        self.add(
            method,
            url_contains,
            Ok(Self::json_response(status, &body)),
            Some(times),
        )
    }

    /// Answer matching requests with a transport error, as a dropped connection does.
    pub fn route_error(&self, method: Method, url_contains: &str, error: TransportError) -> &Self {
        self.add(method, url_contains, Err(error), None)
    }

    /// Run `hook` once, right after the first request that matches has been answered: a test uses it to change
    /// something outside the transport (a file on disk) at a chosen point of a run.
    pub fn after_request(
        &self,
        method: Method,
        url_contains: &str,
        hook: impl Fn() + Send + Sync + 'static,
    ) -> &Self {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.hooks.push(Hook {
            method,
            url_contains: url_contains.to_owned(),
            run: Some(Arc::new(hook)),
        });
        drop(state);
        self
    }

    /// Set what [`Transport::request_limit`] says. It is zero until a test sets it.
    pub fn set_request_limit(&self, limit: Duration) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.request_limit = limit;
    }

    /// Return a snapshot of every request received so far.
    pub fn requests(&self) -> Vec<HttpRequest> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.requests.clone()
    }

    /// Requests that matched no route.
    pub fn unmatched(&self) -> Vec<HttpRequest> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.unmatched.clone()
    }
}

impl Transport for RoutedTransport {
    fn request_limit(&self) -> Duration {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .request_limit
    }

    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.requests.push(request.clone());
        // The hooks this request sets off, taken out so each runs once, and run after the lock is let go.
        let hooks: Vec<_> = state
            .hooks
            .iter_mut()
            .filter(|hook| {
                hook.method == request.method && request.url.contains(&hook.url_contains)
            })
            .filter_map(|hook| hook.run.take())
            .collect();
        let found = state.routes.iter_mut().find(|route| {
            route.method == request.method
                && request.url.contains(&route.url_contains)
                && route.remaining != Some(0)
        });
        let answer = if let Some(route) = found {
            if let Some(left) = route.remaining.as_mut() {
                *left -= 1;
            }
            route.response.clone()
        } else {
            state.unmatched.push(request.clone());
            Ok(HttpResponse {
                status: 404,
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: br#"{"errors":[{"code":0,"message":"no route"}]}"#.to_vec(),
            })
        };
        drop(state);
        for hook in hooks {
            hook();
        }
        answer
    }
}

#[derive(Debug, Default)]
struct FakeClockState {
    now: Duration,
    sleeps: Vec<Duration>,
    wall: u64,
    wall_unreadable: bool,
}

/// Time moves only when `sleep` or `advance` is called. Records every `sleep`.
#[derive(Debug, Clone, Default)]
pub struct FakeClock {
    state: Arc<Mutex<FakeClockState>>,
}

impl FakeClock {
    /// Create a fake clock starting at `Duration::ZERO`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Return a snapshot of every duration passed to `sleep`.
    pub fn sleeps(&self) -> Vec<Duration> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.sleeps.clone()
    }

    /// Advance the clock without recording a sleep.
    pub fn advance(&self, duration: Duration) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.now = state.now.saturating_add(duration);
    }

    /// Set the wall clock, in Unix seconds, without moving the monotonic clock. It starts at zero.
    pub fn set_wall(&self, secs: u64) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.wall = secs;
        state.wall_unreadable = false;
    }

    /// Make the wall clock unreadable, as a system clock set before 1970 is, until `set_wall`.
    pub fn set_wall_unreadable(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.wall_unreadable = true;
    }
}

impl Clock for FakeClock {
    fn wall_secs(&self) -> Option<u64> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.wall_unreadable {
            None
        } else {
            Some(state.wall)
        }
    }

    fn now(&self) -> Duration {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.now
    }

    async fn sleep(&self, duration: Duration) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.now = state.now.saturating_add(duration);
        state.sleeps.push(duration);
    }
}
