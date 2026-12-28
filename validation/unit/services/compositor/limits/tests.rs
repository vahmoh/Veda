// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::limits`.

use super::*;

#[test]
fn positions_are_kept_near_the_origin() {
    assert_eq!(coordinate(-COORD_MAX), Ok(-COORD_MAX));
    assert_eq!(coordinate(COORD_MAX), Ok(COORD_MAX));
    for v in [COORD_MAX + 1, -COORD_MAX - 1, i32::MAX, i32::MIN] {
        assert_eq!(coordinate(v), Err(DisplayError::Invalid));
    }
}

#[test]
fn rectangles_are_checked_before_they_are_used() {
    assert_eq!(rect(dp::Rect::new(-5, 7, 10, 20)), Ok(Rect::new(-5, 7, 10, 20)));
    assert_eq!(rect(dp::Rect::new(0, 0, u32::MAX, 1)), Err(DisplayError::Invalid));
    assert_eq!(rect(dp::Rect::new(i32::MAX, 0, 1, 1)), Err(DisplayError::Invalid));
}

#[test]
fn text_is_cut_at_a_character_boundary() {
    assert_eq!(truncated(String::from("short"), 8), "short");
    assert_eq!(truncated(String::from("abcdef"), 4), "abcd");
    // "é" is two bytes: the cut does not split it.
    assert_eq!(truncated(String::from("aé"), 2), "a");
    assert_eq!(truncated(String::from("ééé"), 5), "éé");
}

#[test]
fn sizes_are_those_of_the_screen_at_most() {
    let l = Limits::new(Rect::new(0, 0, 1280, 800));
    assert_eq!(l.window(), (1280, 800));
    assert_eq!(l.popup(), (640, 400));
    assert_eq!(Limits::size(0, u32::MAX, l.window()), (1, 800));
    assert_eq!(Limits::size(300, 200, l.window()), (300, 200));
    assert_eq!(l.buffer_bytes_per_process(), 1280 * 800 * 4 * BUFFER_SCREENS_PER_PROCESS);
}
