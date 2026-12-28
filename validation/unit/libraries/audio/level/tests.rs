// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::level`.

use super::*;
use alloc::vec::Vec;

/// The peak level of `samples` in dBFS ([`SILENCE_DB`] for silence or an
/// empty block).
fn peak_dbfs(samples: &[i16]) -> f32 {
    let p = measure(samples).1 as f32 / 32768.0;
    power_db(p * p)
}

fn sine(amplitude: f32, n: usize) -> Vec<i16> {
    (0..n).map(|i| (amplitude * 32767.0 * (i as f32 * 0.3).sin()) as i16).collect()
}

#[test]
fn levels_of_known_signals() {
    assert_eq!(rms_dbfs(&[]), SILENCE_DB);
    assert_eq!(rms_dbfs(&[0; 100]), SILENCE_DB);
    assert_eq!(peak_dbfs(&[0; 100]), SILENCE_DB);
    // A full-scale square wave: 0 dBFS RMS and peak.
    let square: Vec<i16> = (0..1000).map(|i| if i % 2 == 0 { -32768 } else { 32767 }).collect();
    assert!(rms_dbfs(&square).abs() < 0.01 && peak_dbfs(&square).abs() < 0.01);
    // A sine at half scale: -9 dBFS RMS (-6 dB peak, -3 dB crest).
    let s = sine(0.5, 16_000);
    assert!((rms_dbfs(&s) + 9.03).abs() < 0.1, "{}", rms_dbfs(&s));
    assert!((peak_dbfs(&s) + 6.02).abs() < 0.1, "{}", peak_dbfs(&s));
}

#[test]
fn meter_attacks_fast_and_releases_slowly() {
    let mut m = LevelMeter::new(16_000);
    assert_eq!(m.level_db(), SILENCE_DB);
    assert_eq!(m.normalized(), 0.0);
    let loud = sine(0.5, 160);
    // 80 ms of tone: within 1 dB of its level (10 ms attack).
    for _ in 0..8 {
        m.process(&loud);
    }
    assert!((m.level_db() + 9.0).abs() < 1.0, "{}", m.level_db());
    assert!((m.normalized() - 0.85).abs() < 0.03, "{}", m.normalized());
    // 100 ms of silence: still on display (300 ms release) ...
    for _ in 0..10 {
        m.process(&[0; 160]);
    }
    assert!(m.level_db() > -40.0 && m.normalized() > 0.3, "{}", m.level_db());
    // ... and the peak is held.
    assert!((m.peak_db() + 6.0).abs() < 0.2);
    // One more second: off the display, the peak falling.
    for _ in 0..100 {
        m.process(&[0; 160]);
    }
    assert!(m.level_db() < -60.0 && m.normalized() == 0.0, "{}", m.level_db());
    assert!(m.peak_db() < -6.5);
    assert!(m.process(&[]).is_finite());
    m.reset();
    assert_eq!(m.level_db(), SILENCE_DB);
    // Odd settings are tamed: an instant attack here.
    m.set_ballistics(f32::NAN, f32::INFINITY);
    m.set_range(f32::NAN, f32::NAN);
    m.process(&loud);
    assert!((m.level_db() + 9.0).abs() < 1.0 && m.normalized().is_finite(), "{}", m.level_db());
}

#[test]
fn maps_a_range_to_animations() {
    assert_eq!(normalize(-50.0, -50.0, -6.0), 0.0);
    assert_eq!(normalize(-6.0, -50.0, -6.0), 1.0);
    assert!((normalize(-28.0, -50.0, -6.0) - 0.5).abs() < 1e-6);
    assert_eq!(normalize(SILENCE_DB, -50.0, -6.0), 0.0);
    assert_eq!(normalize(f32::NAN, -50.0, -6.0), 0.0);
    assert_eq!(normalize(-10.0, -6.0, -50.0), 0.0);
    let mut m = LevelMeter::new(16_000);
    m.set_range(-50.0, -6.0);
    m.process(&sine(0.5, 1600));
    // -9 dBFS of a -50..-6 range.
    assert!((m.normalized() - 41.0 / 44.0).abs() < 0.03, "{}", m.normalized());
}
