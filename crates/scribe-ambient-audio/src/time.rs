//! Moments and clocks.

use std::{
    fmt,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Local, Offset, TimeZone, Utc};

use crate::RATE;

/// A moment: microseconds since 1970 in UTC. A sample at 16 kHz lasts 62.5,
/// so this places every sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(pub i64);

impl Time {
    pub fn from_millis(millis: i64) -> Self {
        Self(millis.saturating_mul(1_000))
    }

    pub fn millis(self) -> i64 {
        self.0.div_euclid(1_000)
    }

    /// This moment plus the length of `samples` at 16 kHz.
    pub fn plus_samples(self, samples: u64) -> Self {
        Self(self.0 + samples_to_micros(samples))
    }

    pub fn plus(self, duration: Duration) -> Self {
        Self(self.0.saturating_add(duration.as_micros() as i64))
    }

    /// How long after `earlier` this is; zero when it is not after it.
    pub fn since(self, earlier: Time) -> Duration {
        Duration::from_micros(self.0.saturating_sub(earlier.0).max(0) as u64)
    }

    pub(crate) fn utc(self) -> DateTime<Utc> {
        DateTime::from_timestamp_micros(self.0).unwrap_or_default()
    }
}

/// `2026-12-28T22:02:31.412Z`, for logs and test failures.
impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.utc().format("%Y-%m-%dT%H:%M:%S%.3fZ"))
    }
}

pub(crate) fn samples_to_micros(samples: u64) -> i64 {
    (i128::from(samples) * 1_000_000 / i128::from(RATE)) as i64
}

/// The samples of a stretch at 16 kHz, to the nearest one.
pub(crate) fn micros_to_samples(micros: i64) -> u64 {
    let twice = i128::from(micros.max(0)) * i128::from(RATE) * 2 + 1_000_000;
    (twice / 2_000_000) as u64
}

/// One look at the clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    /// The time of day, which the user or Windows may set.
    pub time: Time,
    /// A clock that only goes forward, from any starting point. On Windows
    /// it counts the time the PC slept; on Linux it doesn't.
    pub steady: Duration,
}

/// Where the time comes from. [`SystemClock`] is the real one; tests move
/// their own.
pub trait Clock: Send + Sync {
    fn now(&self) -> Now;
    /// Seconds the local time is ahead of UTC at `time`.
    fn local_offset(&self, time: Time) -> i32;
}

pub struct SystemClock {
    started: Instant,
}

impl Default for SystemClock {
    fn default() -> Self {
        Self {
            started: Instant::now(),
        }
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Now {
        let since_1970 = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Now {
            time: Time(since_1970.as_micros() as i64),
            steady: self.started.elapsed(),
        }
    }

    fn local_offset(&self, time: Time) -> i32 {
        Local
            .offset_from_utc_datetime(&time.utc().naive_utc())
            .fix()
            .local_minus_utc()
    }
}

/// The local day `time` falls on, `2026-12-28`.
pub(crate) fn day(clock: &dyn Clock, time: Time) -> String {
    let local = Time(time.0 + i64::from(clock.local_offset(time)) * 1_000_000);
    local.utc().format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_and_time_convert_without_drifting() {
        let start = Time(1_767_003_751_412_345);
        for samples in [0, 1, 2, 511, 16_000, 400_000, 16_000 * 3600 * 24] {
            let end = start.plus_samples(samples);
            assert_eq!(micros_to_samples(end.0 - start.0), samples);
        }
        assert_eq!(
            start.plus_samples(16_000).since(start),
            Duration::from_secs(1)
        );
        assert_eq!(start.since(start.plus_samples(1)), Duration::ZERO);
        assert_eq!(start.to_string(), "2025-12-29T10:22:31.412Z");
        assert_eq!(Time(-1).millis(), -1);
    }
}
