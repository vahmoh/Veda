// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::clock`.

use super::*;

const MS: u64 = 1_000_000;

#[test]
fn clocks_run_and_stand() {
    let c = Clock::running(5_000_000, 100 * MS, 3);
    assert_eq!(c.at(100 * MS), 5_000_000);
    assert_eq!(c.at(150 * MS), 5_050_000);
    assert_eq!(c.at(90 * MS), 4_990_000);
    assert_eq!(c.when(5_100_000), Some(200 * MS));
    let s = Clock::still(7, 3);
    assert_eq!((s.at(u64::MAX), s.when(8)), (7, None));
}

#[test]
fn the_map_says_what_is_heard() {
    let mut m = AudioMap::new(48_000);
    assert_eq!(m.media_at(0), None);
    m.push(0, 1_000_000, 48_000);
    // Continuous: one run.
    m.push(48_000, 2_000_000, 24_000);
    assert_eq!(m.runs.len(), 1);
    assert_eq!(m.media_at(24_000), Some(1_500_000));
    // A jump (a gap the decoder did not fill).
    m.push(72_000, 9_000_000, 48_000);
    assert_eq!(m.media_at(72_000), Some(9_000_000));
    assert_eq!(m.media_at(71_999), Some(2_499_979));
    assert_eq!(m.start_us(), Some(1_000_000));
    assert_eq!(m.end_us(), Some(10_000_000));
    // Silence after the end counts on.
    assert_eq!(m.media_at(120_000 + 4_800), Some(10_100_000));
    m.forget_before(100_000);
    assert_eq!(m.runs.len(), 1);
    assert_eq!(m.media_at(10), None, "before what is kept: forgotten");
    assert_eq!(m.media_at(100_000), Some(9_583_333));
    m.clear();
    assert_eq!(m.media_at(100_000), None);
}

#[test]
fn what_is_queued_counts_from_the_position_sought() {
    // 2 s of sound were written at stream frames 480 000 on, for a seek
    // to 30 s: before any of it is heard, all of it is queued, wherever
    // the clock stood before the seek (that is another generation's).
    let mut m = AudioMap::new(48_000);
    assert_eq!(m.queued_us(0), 0, "nothing written");
    m.push(480_000, 30_000_000, 96_000);
    assert_eq!(m.queued_us(470_000), 2_000_000);
    // Half of it heard: the other half is queued.
    assert_eq!(m.queued_us(528_000), 1_000_000);
    // All heard, and the output ran on into silence: nothing.
    assert_eq!(m.queued_us(700_000), 0);
    // After a backward seek (a cleared map), a little sound counts as
    // little, not as what is left of a position far ahead.
    m.clear();
    m.push(700_000, 1_000_000, 4_800);
    assert_eq!(m.queued_us(690_000), 100_000);
}

#[test]
fn far_times_do_not_overflow() {
    let c = Clock::running(i64::MIN, 5, 1);
    assert_eq!(c.when(i64::MAX), Some(u64::MAX));
    let c = Clock::running(i64::MAX, u64::MAX - 5, 1);
    assert_eq!(c.when(i64::MIN), Some(0));
}

#[test]
fn the_clock_follows_the_sound_smoothly() {
    let mut model = ClockModel::new();
    model.stand(0, 1);
    // The first reading starts it.
    let c = model.update(1000 * MS, Some(0), 1);
    assert!(c.running);
    // Readings that step by a device period (10 ms) around the truth:
    // the clock stays within a few ms of it.
    let mut worst = 0;
    for k in 1..200u64 {
        let now = 1000 * MS + k * 5 * MS;
        let truth = (k * 5_000) as i64;
        let heard = truth - (truth % 10_000);
        let c = model.update(now, Some(heard), 1);
        worst = worst.max((c.at(now) - truth).abs());
    }
    assert!(worst < 12_000, "within a device period: {worst} µs");
    // A jump of the sound beyond the threshold: the clock jumps too.
    let now = 3000 * MS;
    let c = model.update(now, Some(60_000_000), 1);
    assert_eq!(c.at(now), 60_000_000);
}

#[test]
fn the_clock_stops_when_the_sound_does() {
    let mut model = ClockModel::new();
    model.update(0, Some(0), 1);
    model.update(10 * MS, Some(10_000), 1);
    for k in 2..6 {
        model.update(k * 10 * MS, Some(10_000), 1);
    }
    let c = model.clock();
    assert!(!c.running && c.at(u64::MAX) == 10_000);
    // It moves again: it runs again.
    let c = model.update(100 * MS, Some(20_000), 1);
    assert!(c.running && c.at(100 * MS) == 20_000);
    // A new generation (a seek) starts from its own sound.
    let c = model.update(110 * MS, Some(5_000_000), 2);
    assert_eq!((c.generation, c.at(110 * MS)), (2, 5_000_000));
    model.freeze(120 * MS);
    assert!(!model.clock().running && model.clock().at(0) == 5_010_000);
}
