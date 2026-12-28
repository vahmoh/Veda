// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videogen::countdown`.

use super::*;

#[test]
fn flashes_fall_on_whole_seconds() {
    let flashes: Vec<u32> = (0..FRAMES).filter(|&f| is_flash(f)).collect();
    assert_eq!(flashes, (1..=11).map(|k| k * 30).collect::<Vec<_>>());
    assert!(picture(30).iter().all(|&p| p == 0xFFFF_FFFF));
    assert!(picture(31).iter().any(|&p| p != 0xFFFF_FFFF));
}

#[test]
fn the_bars_are_75_percent() {
    let p = picture(0);
    for (i, &rgb) in BARS.iter().enumerate() {
        assert_eq!(p[100 * WIDTH + i * 80 + 40], 0xFF00_0000 | rgb);
    }
}

#[test]
fn beeps_start_on_the_second() {
    let pcm = sound();
    assert_eq!(pcm.len(), 2 * 576_000);
    for k in 1..12usize {
        let at = 2 * k * 48_000;
        assert_eq!(pcm[at - 2], 0, "silence before beep {k}");
        assert_eq!(pcm[at], 8192, "beep {k} starts at full level");
        assert_eq!(pcm[at + 1], 8192, "in both channels");
        assert!(pcm[at + 2 * 2399] != 0 && pcm[at + 2 * 2400] == 0, "beep {k} lasts 50 ms");
    }
    let loud = pcm.iter().filter(|&&s| s != 0).count();
    assert!(loud <= 11 * 2 * 2400, "silent otherwise");
}
