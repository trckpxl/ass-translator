//! Exponential backoff with full jitter.

use std::time::Duration;

/// Backoff tuning.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// Total attempts, including the first.
    pub max_attempts: u32,
    pub base: Duration,
    pub max: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        RetryPolicy {
            max_attempts: 4,
            base: Duration::from_millis(500),
            max: Duration::from_secs(15),
        }
    }
}

impl RetryPolicy {
    /// Delay before retry number `attempt` (1-based), with full jitter.
    pub fn delay(&self, attempt: u32, jitter: f64) -> Duration {
        let exponent = attempt.saturating_sub(1).min(20);
        let raw = self.base.as_secs_f64() * 2f64.powi(exponent as i32);
        let capped = raw.min(self.max.as_secs_f64());
        let jitter = jitter.clamp(0.0, 1.0);
        Duration::from_secs_f64(capped * jitter)
    }
}

/// Run `op` until it succeeds or the attempts are exhausted.
///
/// `should_retry` decides whether a failure is worth retrying; non-retryable
/// failures are returned immediately.
pub fn retry<T, E, F>(
    policy: &RetryPolicy,
    mut op: F,
    should_retry: impl Fn(&E) -> bool,
    mut sleep: impl FnMut(Duration),
) -> Result<T, E>
where
    F: FnMut() -> Result<T, E>,
{
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match op() {
            Ok(value) => return Ok(value),
            Err(err) => {
                if attempt >= policy.max_attempts || !should_retry(&err) {
                    return Err(err);
                }
                let jitter = pseudo_jitter(attempt);
                sleep(policy.delay(attempt, jitter));
            }
        }
    }
}

/// Deterministic jitter source so tests are reproducible without a `rand` dep.
///
/// Values are spread across `[0, 1)` using a cheap hash of the attempt number.
fn pseudo_jitter(attempt: u32) -> f64 {
    let mut x = attempt.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    (x as f64) / (u32::MAX as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn delay_grows_exponentially_and_caps() {
        let policy = RetryPolicy {
            max_attempts: 10,
            base: Duration::from_millis(100),
            max: Duration::from_secs(1),
        };
        let no_jitter = 1.0;
        assert_eq!(policy.delay(1, no_jitter), Duration::from_millis(100));
        assert_eq!(policy.delay(2, no_jitter), Duration::from_millis(200));
        assert_eq!(policy.delay(3, no_jitter), Duration::from_millis(400));
        assert_eq!(policy.delay(9, no_jitter), Duration::from_secs(1));
    }

    #[test]
    fn jitter_zero_gives_zero_delay() {
        let policy = RetryPolicy::default();
        assert_eq!(policy.delay(3, 0.0), Duration::ZERO);
    }

    #[test]
    fn retry_returns_success_after_failures() {
        let policy = RetryPolicy {
            max_attempts: 5,
            base: Duration::from_millis(1),
            max: Duration::from_millis(5),
        };
        let calls = RefCell::new(0);
        let naps = RefCell::new(Vec::new());
        let result: Result<u32, u32> = retry(
            &policy,
            || {
                *calls.borrow_mut() += 1;
                if *calls.borrow() < 3 {
                    Err(1)
                } else {
                    Ok(7)
                }
            },
            |e| *e == 1,
            |d| naps.borrow_mut().push(d),
        );
        assert_eq!(result, Ok(7));
        assert_eq!(*calls.borrow(), 3);
        assert_eq!(naps.borrow().len(), 2);
    }

    #[test]
    fn retry_stops_on_non_retryable_error() {
        let policy = RetryPolicy::default();
        let calls = RefCell::new(0);
        let result: Result<(), &str> = retry(
            &policy,
            || {
                *calls.borrow_mut() += 1;
                Err("fatal")
            },
            |_| false,
            |_| {},
        );
        assert_eq!(result, Err("fatal"));
        assert_eq!(*calls.borrow(), 1);
    }

    #[test]
    fn retry_exhausts_attempts() {
        let policy = RetryPolicy {
            max_attempts: 3,
            base: Duration::from_millis(1),
            max: Duration::from_millis(2),
        };
        let calls = RefCell::new(0);
        let result: Result<(), &str> = retry(
            &policy,
            || {
                *calls.borrow_mut() += 1;
                Err("nope")
            },
            |_| true,
            |_| {},
        );
        assert_eq!(result, Err("nope"));
        assert_eq!(*calls.borrow(), 3);
    }

    #[test]
    fn jitter_is_in_unit_interval() {
        for attempt in 0..64 {
            let j = pseudo_jitter(attempt);
            assert!((0.0..1.0).contains(&j), "jitter {j} out of range");
        }
    }
}
