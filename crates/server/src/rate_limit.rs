//! Per-connection command rate limits (spec 5.6).
//!
//! Mouse events are capped at 200/s and silently dropped when over budget;
//! all other commands are capped at 20/s and answered with `rate_limited`.

use std::time::{Duration, Instant};

pub const RATE_WINDOW: Duration = Duration::from_secs(1);
pub const MOUSE_LIMIT: u32 = 200;
pub const COMMAND_LIMIT: u32 = 20;

pub struct RateLimiter {
    window_start: Instant,
    mouse: u32,
    other: u32,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            window_start: Instant::now(),
            mouse: 0,
            other: 0,
        }
    }

    pub fn allow_mouse(&mut self) -> bool {
        self.allow(true, Instant::now())
    }

    pub fn allow_command(&mut self) -> bool {
        self.allow(false, Instant::now())
    }

    fn allow(&mut self, mouse: bool, now: Instant) -> bool {
        if now.duration_since(self.window_start) >= RATE_WINDOW {
            self.window_start = now;
            self.mouse = 0;
            self.other = 0;
        }

        let (counter, limit) = if mouse {
            (&mut self.mouse, MOUSE_LIMIT)
        } else {
            (&mut self.other, COMMAND_LIMIT)
        };

        if *counter >= limit {
            false
        } else {
            *counter += 1;
            true
        }
    }
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_budget_is_200_per_window() {
        let mut limiter = RateLimiter::new();
        let t0 = Instant::now();
        for i in 0..MOUSE_LIMIT {
            assert!(limiter.allow(true, t0 + Duration::from_micros(u64::from(i))));
        }
        assert!(!limiter.allow(true, t0 + Duration::from_millis(500)));
        assert!(limiter.allow(true, t0 + RATE_WINDOW + Duration::from_millis(1)));
    }

    #[test]
    fn command_budget_is_20_per_window() {
        let mut limiter = RateLimiter::new();
        let t0 = Instant::now();
        for _ in 0..COMMAND_LIMIT {
            assert!(limiter.allow(false, t0));
        }
        assert!(!limiter.allow(false, t0));
        assert!(limiter.allow(false, t0 + RATE_WINDOW));
    }

    #[test]
    fn budgets_are_independent() {
        let mut limiter = RateLimiter::new();
        let t0 = Instant::now();
        for _ in 0..COMMAND_LIMIT {
            assert!(limiter.allow(false, t0));
        }
        assert!(!limiter.allow(false, t0));
        assert!(limiter.allow(true, t0));
    }
}
