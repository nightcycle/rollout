//! Test doubles for `rollout-http`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::clock::Clock;
use crate::transport::Transport;
use crate::types::{HttpRequest, HttpResponse, TransportError};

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

#[derive(Debug, Default)]
struct FakeClockState {
    now: Duration,
    sleeps: Vec<Duration>,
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
}

impl Clock for FakeClock {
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
