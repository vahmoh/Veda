// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The clock of an audio stream: when its next packet is due, and how much
//! of what it sent has been heard.
//!
//! A source sends its frames at their rate by its own clock, a little ahead
//! of it (the sink keeps a buffer, which this fills as the stream starts),
//! and the sink plays them at its own; the sink's delay (what it reports,
//! or a usual one) is added to what is in flight to say what is heard.
//! When the service was held up (a slow call to the driver), the stream
//! goes on from where it is rather than sending all it owes at once.

/// How far ahead of the clock sending may be: the sink's buffer, filled at
/// the start.
pub const LEAD_NS: u64 = 40_000_000;
/// How far behind the clock the stream may fall before it goes on from
/// now.
const MAX_BEHIND_NS: u64 = 100_000_000;
/// What a sink delays the sound, unless it says (A2DP's sinks report it,
/// with AVDTP 1.3: most are between 100 and 250 ms).
pub const USUAL_DELAY_NS: u64 = 150_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaClock {
    rate: u64,
    /// When the frames sent since start would begin to play, by the
    /// source's clock, and how many were sent.
    start_ns: u64,
    sent: u64,
    /// How much of the mixer's audio has gone into packets, and of it has
    /// been heard (it never goes back).
    consumed: u64,
    played: u64,
}

impl MediaClock {
    /// A stream of `rate` frames a second, starting at `now`.
    pub fn new(rate: u32, now: u64) -> MediaClock {
        MediaClock { rate: rate.max(1) as u64, start_ns: now, sent: 0, consumed: 0, played: 0 }
    }

    /// Starts again from `now`, after a pause (what was heard stays).
    pub fn restart(&mut self, now: u64) {
        self.start_ns = now;
        self.sent = 0;
    }

    fn sent_ns(&self) -> u64 {
        (self.sent as u128 * 1_000_000_000 / self.rate as u128) as u64
    }

    /// Whether the next packet may go at `now`.
    pub fn due(&self, now: u64) -> bool {
        self.start_ns + self.sent_ns() <= now + LEAD_NS
    }

    /// When the next packet is due.
    pub fn next_ns(&self) -> u64 {
        (self.start_ns + self.sent_ns()).saturating_sub(LEAD_NS)
    }

    /// When the sink will have played all that was sent: a packet that is
    /// not whole by then goes with silence for what is missing, rather
    /// than leave the sink without.
    pub fn urgent_ns(&self) -> u64 {
        self.start_ns + self.sent_ns()
    }

    /// A packet of `frames` went at `now`, `from_mixer` of them the mixer's
    /// (the rest silence, for an underrun).
    pub fn sent(&mut self, frames: u64, from_mixer: u64, now: u64) {
        self.sent += frames;
        self.consumed += from_mixer;
        let end = self.start_ns + self.sent_ns();
        if end + MAX_BEHIND_NS < now {
            self.start_ns = now.saturating_sub(self.sent_ns());
        }
    }

    /// The mixer's frames heard by `now`, with the sink delaying the sound
    /// `delay_ns`: those consumed but for those not played yet.
    pub fn played(&mut self, now: u64, delay_ns: u64) -> u64 {
        let heard_ns = now.saturating_sub(delay_ns).saturating_sub(self.start_ns);
        let heard = ((heard_ns as u128 * self.rate as u128 / 1_000_000_000) as u64).min(self.sent);
        let not_heard = self.sent - heard;
        self.played = self.played.max(self.consumed.saturating_sub(not_heard));
        self.played
    }

    /// Frames between the mixer and the ear, at `now`.
    pub fn latency(&self, now: u64, delay_ns: u64) -> u64 {
        let ns = (self.start_ns + self.sent_ns()).saturating_sub(now) + delay_ns;
        (ns as u128 * self.rate as u128 / 1_000_000_000) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    #[test]
    fn packets_go_at_the_rate_a_little_ahead() {
        let mut c = MediaClock::new(48_000, 0);
        // The lead's worth goes at once: three packets of 896 frames (56 ms,
        // the last of them due within the lead).
        let mut sent = 0;
        while c.due(0) {
            c.sent(896, 896, 0);
            sent += 1;
        }
        assert_eq!(sent, 3);
        // Then one each 18.67 ms.
        let next = c.next_ns();
        assert!(!c.due(next - 1));
        assert!(c.due(next));
        c.sent(896, 896, next);
        assert_eq!(c.next_ns() - next, 896 * 1_000_000_000 / 48_000);
    }

    #[test]
    fn a_stream_held_up_goes_on_from_now() {
        let mut c = MediaClock::new(48_000, 0);
        c.sent(896, 896, 0);
        // Held up for half a second: not every packet it owes at once.
        let now = 500 * MS;
        c.sent(896, 896, now);
        let mut burst = 0;
        while c.due(now) {
            c.sent(896, 896, now);
            burst += 1;
        }
        assert!(burst <= 3, "{burst}");
    }

    #[test]
    fn what_is_heard_follows_the_sink_s_delay() {
        let mut c = MediaClock::new(48_000, 0);
        for _ in 0..10 {
            c.sent(960, 960, 0);
        }
        // Nothing yet heard: all in flight, the sink's delay on top.
        assert_eq!(c.played(0, USUAL_DELAY_NS), 0);
        // A second on, all of it.
        assert_eq!(c.played(1000 * MS, USUAL_DELAY_NS), 9600);
        // Never back, though the stream starts again.
        c.restart(1000 * MS);
        assert_eq!(c.played(1000 * MS, USUAL_DELAY_NS), 9600);
        // Silence sent for an underrun is not the mixer's.
        c.sent(960, 0, 1000 * MS);
        assert_eq!(c.played(5000 * MS, 0), 9600);
        assert_eq!(c.latency(5000 * MS, 0), 0);
    }
}
