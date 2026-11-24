// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the Bluetooth service decides by rules: which PIN to try by itself
//! when a device pairs the old way, when to connect a device again after
//! its link was lost, and how the audio's bit rate follows the link.

use crate::class::Class;
use proto::bluetooth::DeviceKind;

/// The PIN to try without asking, for a device of `class` that pairs the
/// old way (before Bluetooth 2.1): audio devices without a keypad nearly
/// all take "0000", once. Others have the user type what the device shows
/// or its manual says.
pub fn automatic_pin(class: Class) -> Option<&'static str> {
    match class.kind() {
        DeviceKind::Headphones | DeviceKind::Speaker | DeviceKind::CarAudio => Some("0000"),
        _ => None,
    }
}

/// The waits before each attempt to connect a device again after its link
/// was lost (it went out of range): soon at first, then less often, then
/// not at all (the device connects by itself when it comes back on).
const RECONNECT_MS: [u64; 7] = [1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000];

/// Attempts to connect a device again, after it was lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reconnect {
    attempt: usize,
    /// When the next attempt is due.
    pub due_ms: u64,
}

impl Reconnect {
    /// The link was lost at `now`.
    pub fn after_loss(now: u64) -> Reconnect {
        Reconnect { attempt: 0, due_ms: now + RECONNECT_MS[0] }
    }

    /// An attempt failed at `now`: the next one, or `None` to stop.
    pub fn failed(self, now: u64) -> Option<Reconnect> {
        let attempt = self.attempt + 1;
        RECONNECT_MS.get(attempt).map(|wait| Reconnect { attempt, due_ms: now + wait })
    }
}

/// How long the media may stay silent before the stream is suspended,
/// which lets the device save its battery and the radio rest.
pub const IDLE_SUSPEND_MS: u64 = 4_000;

/// The bitpool of a stream as its link allows: lower when the link drops
/// packets (the radio is congested, the device far), and back up after a
/// while without drops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bitrate {
    /// The bitpool now, the one it started at (the most), and the least.
    pub bitpool: u8,
    ceiling: u8,
    floor: u8,
    /// When it last changed, and when the link last dropped packets.
    changed_ms: u64,
    dropped_ms: u64,
}

/// How far a congestion lowers the bitpool, and a quiet period raises it.
const LOWER_BY: u8 = 8;
const RAISE_BY: u8 = 4;
/// Lowers no oftener than this; raising waits this long without drops.
const SETTLE_MS: u64 = 1_000;
const QUIET_MS: u64 = 10_000;
/// The least bitpool to fall to, if the sink allows less: about A2DP's
/// middle quality's half, still clear speech and music.
const LEAST: u8 = 18;

impl Bitrate {
    /// Starting at `bitpool`, never below `min` (the sink's).
    pub fn new(bitpool: u8, min: u8, now: u64) -> Bitrate {
        Bitrate { bitpool, ceiling: bitpool, floor: min.max(LEAST).min(bitpool), changed_ms: now, dropped_ms: now }
    }

    /// The link dropped packets: the new bitpool, if it changes.
    pub fn congested(&mut self, now: u64) -> Option<u8> {
        self.dropped_ms = now;
        if now.saturating_sub(self.changed_ms) < SETTLE_MS || self.bitpool <= self.floor {
            return None;
        }
        self.bitpool = self.bitpool.saturating_sub(LOWER_BY).max(self.floor);
        self.changed_ms = now;
        Some(self.bitpool)
    }

    /// Time passed: the new bitpool, if a quiet period raises it.
    pub fn tick(&mut self, now: u64) -> Option<u8> {
        let quiet = now.saturating_sub(self.dropped_ms) >= QUIET_MS && now.saturating_sub(self.changed_ms) >= QUIET_MS;
        if self.bitpool >= self.ceiling || !quiet {
            return None;
        }
        self.bitpool = (self.bitpool + RAISE_BY).min(self.ceiling);
        self.changed_ms = now;
        Some(self.bitpool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_devices_get_the_usual_pin() {
        assert_eq!(automatic_pin(Class(0x240404)), Some("0000"));
        // Headphones of another make, a car kit.
        assert_eq!(automatic_pin(Class(0x200418)), Some("0000"));
        assert_eq!(automatic_pin(Class(0x200420)), Some("0000"));
        assert_eq!(automatic_pin(Class(0x002540)), None, "a keyboard shows the user what to type");
        assert_eq!(automatic_pin(Class(0x5A020C)), None);
    }

    #[test]
    fn reconnection_slows_then_stops() {
        let mut r = Reconnect::after_loss(0);
        assert_eq!(r.due_ms, 1_000);
        let mut waits = alloc::vec![];
        let mut now = 0;
        while let Some(next) = r.failed(now) {
            waits.push(next.due_ms - now);
            now = next.due_ms;
            r = next;
        }
        assert_eq!(waits, [2_000, 4_000, 8_000, 16_000, 32_000, 60_000]);
    }

    #[test]
    fn the_bitrate_follows_the_link() {
        let mut b = Bitrate::new(51, 2, 0);
        assert_eq!(b.congested(500), None, "too soon after the start");
        assert_eq!(b.congested(2_000), Some(43));
        assert_eq!(b.congested(2_500), None, "too soon after the last change");
        assert_eq!(b.congested(4_000), Some(35));
        for t in [6_000, 8_000, 10_000] {
            b.congested(t);
        }
        assert_eq!(b.bitpool, 18, "not below the least");
        assert_eq!(b.congested(20_000), None);
        // Quiet for ten seconds: up again, a step at a time.
        assert_eq!(b.tick(25_000), None);
        assert_eq!(b.tick(30_000), Some(22));
        assert_eq!(b.tick(40_000), Some(26));
        let mut top = Bitrate::new(51, 2, 0);
        assert_eq!(top.tick(100_000), None, "not above where it started");
        // A sink whose least bitpool is above the least kept.
        assert_eq!(Bitrate::new(35, 30, 0).floor, 30);
    }
}
