//! A monotonic microsecond clock per process, and the viewer's estimate of how far the
//! host's clock is from its own (from Ping/Pong round trips, NTP style).

use std::sync::OnceLock;
use std::time::Instant;

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

pub fn now_us() -> u64 {
    us_at(Instant::now())
}

pub fn us_at(t: Instant) -> u64 {
    t.saturating_duration_since(epoch()).as_micros() as u64
}

/// Host clock minus viewer clock, taken from the ping with the smallest round trip among
/// the recent ones (the least queueing, so the most trustworthy).
#[derive(Default)]
pub struct ClockSync {
    samples: Vec<(u64, i64)>, // (rtt_us, offset_us)
    pub last_rtt_us: u64,
}

impl ClockSync {
    pub fn add(&mut self, sent_us: u64, host_us: u64, now_us: u64) {
        let rtt = now_us.saturating_sub(sent_us);
        let offset = host_us as i64 - (sent_us + rtt / 2) as i64;
        self.last_rtt_us = rtt;
        self.samples.push((rtt, offset));
        if self.samples.len() > 20 {
            self.samples.remove(0);
        }
    }

    pub fn offset_us(&self) -> Option<i64> {
        self.samples.iter().min_by_key(|s| s.0).map(|s| s.1)
    }
}

#[cfg(test)]
mod tests {
    use super::ClockSync;

    #[test]
    fn offset_comes_from_the_fastest_ping() {
        let mut c = ClockSync::default();
        // Host clock is 1_000_000 µs ahead. A slow ping (queued on the way back) and a fast one.
        c.add(100, 1_000_150, 400); // rtt 300, looks like +999_900
        c.add(1_000, 1_001_010, 1_020); // rtt 20, +1_000_000
        assert_eq!(c.offset_us(), Some(1_000_000));
        assert_eq!(c.last_rtt_us, 20);
    }
}
