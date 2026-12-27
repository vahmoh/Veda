// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `lock::layout`.

use super::*;

const SCREENS: [(i32, i32); 9] = [
    (640, 480),
    (800, 600),
    (1280, 800),
    (1366, 768),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
    (3440, 1440),
    (1080, 1920),
];

#[test]
fn everything_is_on_the_screen_in_order() {
    for (w, h) in SCREENS {
        let l = Layout::new(w, h);
        let screen = Rect::new(0, 0, w, h);
        let ring_top = l.avatar.1 - l.ring as i32;
        for r in [l.clock, l.date, l.name, l.field, l.submit, l.message, l.hint, l.volume, l.ring_bounds()] {
            assert!(screen.contains_rect(&r), "{w}x{h}: {r:?}");
        }
        // Top to bottom, nothing over anything else.
        assert!(l.clock.bottom() <= l.date.y, "{w}x{h}");
        assert!(l.date.bottom() < ring_top, "{w}x{h}");
        assert!(l.avatar.1 + l.ring as i32 <= l.name.y, "{w}x{h}");
        assert!(l.name.bottom() <= l.field.y && l.field.bottom() <= l.message.y, "{w}x{h}");
        assert!(l.message.bottom() < l.hint.y, "{w}x{h}");
        // The volume's indicator covers none of the card.
        assert!(l.message.bottom() < l.volume.y, "{w}x{h}");
        // The button is in the field.
        assert!(l.field.contains_rect(&l.submit), "{w}x{h}");
        // The accounts to choose from take the ring's, the name's and the
        // field's place, under the date and over the line, rows whole.
        assert!(screen.contains_rect(&l.chooser), "{w}x{h}: {:?}", l.chooser);
        assert!(l.date.bottom() < l.chooser.y && l.chooser.bottom() <= l.message.y, "{w}x{h}");
        assert!((1..=6).contains(&l.rows) && l.chooser.h == l.rows as i32 * l.row_h, "{w}x{h}");
        assert!(2 * l.row_avatar < l.row_h, "{w}x{h}");
    }
    // A screen of the usual size shows a few accounts at once.
    assert!(Layout::new(1280, 800).rows >= 3);
}

#[test]
fn sizes_follow_the_screen_and_stay_readable() {
    let small = Layout::new(640, 480);
    let usual = Layout::new(1280, 800);
    let big = Layout::new(3840, 2160);
    assert_eq!(usual.unit, 1.0);
    assert!(small.clock_size < usual.clock_size && usual.clock_size < big.clock_size);
    for l in [small, usual, big, Layout::new(1080, 1920)] {
        assert!(l.message_size >= 8.0 && l.field.w >= 180, "{l:?}");
    }
    // A tall screen sizes by its width.
    assert!(Layout::new(1080, 1920).unit < Layout::new(1920, 1920).unit);
    // Nothing breaks on a screen of nothing.
    let none = Layout::new(0, 0);
    assert!(none.unit > 0.0);
}
