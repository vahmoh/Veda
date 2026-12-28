// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `music::cover`.

use super::*;

#[test]
fn tags_and_hashes() {
    let s = CoverSpec::new(Some("aurora:210:42"), 7);
    assert_eq!((s.style, s.hue, s.seed), (Style::Aurora, 210_000, 42));
    assert!((s.hue() - 210.0 / 360.0).abs() < 1e-6);
    // Hues wrap into the first turn.
    assert_eq!(CoverSpec::new(Some("pixel:-30:1"), 7).hue, 330_000);
    assert_eq!(CoverSpec::new(Some("pixel:720.5:1"), 7).hue, 500);
    // No tag, or a style it does not know: from the hash.
    let h = CoverSpec::new(None, 0x1234_5678);
    assert_eq!(h, CoverSpec::new(Some("cubism:10:1"), 0x1234_5678));
    assert_eq!(h.seed, 0x1234_5678);
}

#[test]
fn a_hue_that_is_no_number_is_the_hashs() {
    // "nan" parses as a number that equals nothing, not even itself: a
    // cover drawn for it was never the one wanted, and was drawn again
    // for ever.
    for bad in ["nan", "NaN", "inf", "-inf", "", "x"] {
        // The hash's hue: (0x1234_5600 >> 8) % 360 = 6 degrees.
        let s = CoverSpec::new(Some(&alloc::format!("lofi:{bad}:3")), 0x1234_5600);
        assert_eq!(s, s, "{bad}");
        assert_eq!(s.hue, 6_000, "{bad}");
        assert!(s.hue().is_finite());
    }
    // Huge but finite: still a hue of the first turn.
    assert!(CoverSpec::new(Some("waves:1e300:1"), 0).hue < TURN);
}

#[test]
fn the_least_recently_used_goes_first() {
    let mut r = Recent::new(2);
    r.put(1, "one");
    r.put(2, "two");
    assert_eq!(r.get(&1), Some(&"one"));
    r.put(3, "three");
    assert!(!r.contains(&2), "2 was used least recently");
    assert!(r.contains(&1) && r.contains(&3) && r.len() == 2);
    r.put(3, "three again");
    assert_eq!(r.len(), 2);
    assert_eq!(r.get(&3), Some(&"three again"));
    assert_eq!(r.get(&9), None);
    assert!(Recent::<u8, u8>::new(0).is_empty());
}
