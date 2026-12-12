//! Minimal async throttle: guarantees a minimum interval between operations (e.g. MusicBrainz's
//! 1 request/second rule). Cheap to share behind an `Arc`.

use std::sync::Mutex;
use std::time::Duration;

use tokio::time::Instant;

pub struct Throttle {
    interval: Mutex<Duration>,
    next: tokio::sync::Mutex<Instant>,
}

impl Throttle {
    pub fn new(interval: Duration) -> Self {
        Self { interval: Mutex::new(interval), next: tokio::sync::Mutex::new(Instant::now()) }
    }

    /// Requests per second convenience constructor.
    pub fn per_second(n: f64) -> Self {
        Self::new(Duration::from_secs_f64(1.0 / n.max(0.0001)))
    }

    pub fn set_interval(&self, interval: Duration) {
        *self.interval.lock().unwrap() = interval;
    }

    pub fn interval(&self) -> Duration {
        *self.interval.lock().unwrap()
    }

    /// Wait for our turn. Holding the lock while sleeping keeps callers strictly ordered.
    pub async fn wait(&self) {
        let mut next = self.next.lock().await;
        let now = Instant::now();
        if *next > now {
            tokio::time::sleep_until(*next).await;
        }
        *next = Instant::now() + self.interval();
    }

    /// Push the next permitted time further out (after a 429/503 with Retry-After).
    pub async fn back_off(&self, d: Duration) {
        let mut next = self.next.lock().await;
        let candidate = Instant::now() + d;
        if candidate > *next {
            *next = candidate;
        }
    }
}
