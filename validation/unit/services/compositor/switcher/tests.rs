// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::switcher`.

use super::*;

const SCREEN: Rect = Rect::new(0, 0, 1280, 800);

#[test]
fn the_next_window_is_selected_first() {
    let s = Switcher::new(alloc::vec![1, 2, 3], false, SCREEN, 1).unwrap();
    assert_eq!(s.choice(), Some(2));
    let mut s = Switcher::new(alloc::vec![1, 2, 3], true, SCREEN, 1).unwrap();
    assert_eq!(s.choice(), Some(3));
    s.step(false);
    assert_eq!(s.choice(), Some(1));
    assert_eq!(Switcher::new(alloc::vec![7], false, SCREEN, 1).unwrap().choice(), Some(7));
    assert!(Switcher::new(Vec::new(), false, SCREEN, 1).is_none());
}

#[test]
fn thumbnails_keep_their_proportions() {
    assert_eq!(thumbnail_size(1280, 800), (THUMB_W, 125));
    assert_eq!(thumbnail_size(400, 1200), (42, THUMB_H));
    assert_eq!(thumbnail_size(100, 50), (100, 50));
    assert_eq!(thumbnail_size(100_000, 1), (THUMB_W, 1));
    // Three samples a pixel, across the whole picture and inside it.
    let t = taps(100, 1000);
    assert_eq!((t.len(), t[0], t[299]), (300, 1, 998));
    assert!(t.windows(2).all(|p| p[0] <= p[1]));
    assert_eq!(taps(4, 2), [0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1]);
}

#[test]
fn the_overlay_stays_on_the_screen_however_many_windows_there_are() {
    let s = Switcher::new((0..10_000).collect(), false, SCREEN, 1).unwrap();
    assert_eq!(s.windows.len(), Switcher::capacity(SCREEN));
    assert!(SCREEN.contains_rect(&s.rect));
    assert!(SCREEN.contains_rect(&s.cell(s.windows.len() - 1)));
    // The most recently used are the ones kept.
    assert_eq!(&s.windows[..3], &[0, 1, 2]);
}
