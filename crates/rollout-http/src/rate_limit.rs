use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::clock::Clock;

/// Token-bucket rate limit: `max` tokens per `per` duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    pub max: u64,
    pub per: Duration,
}

#[derive(Debug, Clone)]
struct Bucket {
    /// Maximum tokens (`max`).
    max: u128,
    /// Duration for a full refill in nanoseconds (`per.as_nanos()`), which is also the cost of 1 token in sub-tokens.
    cost: u128,
    /// Maximum sub-tokens (`max * cost`).
    capacity: u128,
    /// Currently available sub-tokens at `last_refill`.
    available: u128,
    /// Monotonic time corresponding to `available`. May be ahead of `now` when tasks have reserved future tokens.
    last_refill: Duration,
}

impl Bucket {
    fn new(limit: RateLimit, now: Duration) -> Option<Self> {
        let per_ns = limit.per.as_nanos();
        if limit.max == 0 || per_ns == 0 {
            return None;
        }
        let max = u128::from(limit.max);
        let cost = per_ns;
        let capacity = max.saturating_mul(cost);
        Some(Self {
            max,
            cost,
            capacity,
            available: capacity,
            last_refill: now,
        })
    }

    /// Reserve one token and return the exact wait duration needed before it becomes available.
    fn reserve(&mut self, now: Duration) -> Duration {
        if now >= self.last_refill {
            let elapsed_ns = now.saturating_sub(self.last_refill).as_nanos();
            let refilled = elapsed_ns.saturating_mul(self.max);
            self.available = self.available.saturating_add(refilled).min(self.capacity);
            self.last_refill = now;

            if self.available >= self.cost {
                self.available -= self.cost;
                Duration::ZERO
            } else {
                let deficit = self.cost - self.available;
                let extra_ns = deficit.div_ceil(self.max);
                let wait = duration_from_nanos_clamped(extra_ns);
                self.last_refill = now.saturating_add(wait);
                self.available = self
                    .available
                    .saturating_add(extra_ns.saturating_mul(self.max))
                    .saturating_sub(self.cost)
                    .min(self.capacity);
                wait
            }
        } else if self.available >= self.cost {
            self.available -= self.cost;
            self.last_refill.saturating_sub(now)
        } else {
            let deficit = self.cost - self.available;
            let extra_ns = deficit.div_ceil(self.max);
            let extra = duration_from_nanos_clamped(extra_ns);
            let ready_at = self.last_refill.saturating_add(extra);
            let wait = ready_at.saturating_sub(now);
            self.last_refill = ready_at;
            self.available = self
                .available
                .saturating_add(extra_ns.saturating_mul(self.max))
                .saturating_sub(self.cost)
                .min(self.capacity);
            wait
        }
    }
}

/// Token bucket per key. A key with no limit set never waits.
#[derive(Debug, Clone)]
pub struct RateLimiter<C: Clock> {
    clock: C,
    buckets: Arc<Mutex<HashMap<String, Bucket>>>,
}

impl<C: Clock> RateLimiter<C> {
    /// Create a new rate limiter driven by `clock`.
    pub fn new(clock: C) -> Self {
        Self {
            clock,
            buckets: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Set or replace the rate limit for `key`.
    pub fn set_limit(&self, key: impl Into<String>, limit: RateLimit) {
        let now = self.clock.now();
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        let key = key.into();
        if let Some(bucket) = Bucket::new(limit, now) {
            buckets.insert(key, bucket);
        } else {
            buckets.remove(&key);
        }
    }

    /// Acquire one token for `key`, sleeping on the clock if the bucket is empty.
    pub async fn acquire(&self, key: &str) {
        let wait = self.reserve(key);
        if !wait.is_zero() {
            self.clock.sleep(wait).await;
        }
    }

    /// Reserve one token for `key` and say how long to wait before it may be used. A caller that
    /// must not wait past a time of its own reserves, looks at the wait, and sleeps only if it can.
    pub(crate) fn reserve(&self, key: &str) -> Duration {
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        let Some(bucket) = buckets.get_mut(key) else {
            return Duration::ZERO;
        };
        let now = self.clock.now();
        bucket.reserve(now)
    }

    pub(crate) fn clock(&self) -> &C {
        &self.clock
    }
}

pub(crate) fn duration_from_nanos_clamped(ns: u128) -> Duration {
    let secs = (ns / 1_000_000_000).min(u128::from(u64::MAX)) as u64;
    let subsec_nanos = (ns % 1_000_000_000) as u32;
    Duration::new(secs, subsec_nanos)
}
