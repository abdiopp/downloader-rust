//! Shared control signal and global bandwidth limiter.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Run,
    Pause,
    Cancel,
}

/// Tells a running transfer to stop. Unlike a bare atomic, tasks can *await*
/// it, so a stalled connection still reacts immediately.
#[derive(Debug)]
pub struct Control(watch::Sender<Signal>);

impl Default for Control {
    fn default() -> Self {
        Control(watch::channel(Signal::Run).0)
    }
}

impl Control {
    pub fn get(&self) -> Signal {
        *self.0.borrow()
    }

    /// A cancel is final: a later pause can't downgrade it.
    pub fn set(&self, s: Signal) {
        self.0.send_if_modified(|cur| {
            let change = *cur != Signal::Cancel && *cur != s;
            if change {
                *cur = s;
            }
            change
        });
    }

    /// Resolves once the transfer should stop.
    pub async fn stopped(&self) -> Signal {
        let mut rx = self.0.subscribe();
        let s = rx.wait_for(|s| *s != Signal::Run).await;
        s.map(|s| *s).unwrap_or(Signal::Cancel)
    }

    /// Sleep, or return the signal if told to stop first.
    pub async fn sleep(&self, d: Duration) -> Option<Signal> {
        tokio::select! {
            s = self.stopped() => Some(s),
            _ = tokio::time::sleep(d) => None,
        }
    }
}

/// Caps the combined rate of every connection that passes bytes through it.
#[derive(Debug)]
pub struct Limiter {
    /// Bytes/sec, 0 = unlimited.
    rate: AtomicU64,
    /// When the bytes admitted so far will have been "paid for".
    paid_until: Mutex<Instant>,
}

impl Default for Limiter {
    fn default() -> Self {
        Limiter {
            rate: AtomicU64::new(0),
            paid_until: Mutex::new(Instant::now()),
        }
    }
}

impl Limiter {
    pub fn set_rate(&self, bytes_per_sec: u64) {
        if self.rate.swap(bytes_per_sec, Ordering::Relaxed) != bytes_per_sec {
            *self.paid_until.lock().unwrap() = Instant::now();
        }
    }

    pub fn rate(&self) -> u64 {
        self.rate.load(Ordering::Relaxed)
    }

    /// Account for `n` received bytes; returns how long to wait before
    /// reading more.
    pub fn take(&self, n: usize) -> Duration {
        let rate = self.rate();
        if rate == 0 {
            return Duration::ZERO;
        }
        let mut until = self.paid_until.lock().unwrap();
        let now = Instant::now();
        *until = (*until).max(now) + Duration::from_secs_f64(n as f64 / rate as f64);
        *until - now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_charges_time_for_bytes() {
        let l = Limiter::default();
        assert_eq!(l.take(1_000_000), Duration::ZERO);
        l.set_rate(1000);
        l.take(500);
        let w = l.take(500).as_secs_f64();
        assert!((0.9..=1.0).contains(&w), "{w}");
    }

    #[tokio::test]
    async fn cancel_is_final() {
        let c = Control::default();
        c.set(Signal::Cancel);
        c.set(Signal::Pause);
        assert_eq!(c.stopped().await, Signal::Cancel);
    }
}
