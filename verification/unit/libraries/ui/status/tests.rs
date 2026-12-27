// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::status`.

use super::*;

const WHITE: Color = Color::WHITE;

/// The alpha of each pixel of a glyph drawn into a transparent box.
fn alpha(w: i32, draw: impl FnOnce(&mut Canvas, Rect)) -> alloc::vec::Vec<u8> {
    let mut b = Bitmap::new(w, SIZE);
    draw(&mut Canvas::for_bitmap(&mut b), Rect::new(0, 0, w, SIZE));
    b.pixels.iter().map(|p| (p >> 24) as u8).collect()
}

#[test]
fn straight_edges_fall_on_whole_pixels() {
    // The wired mark: its middle wire covers columns 9 and 10 fully and
    // nothing beside them, as do the wires to the lower boxes.
    let a = alpha(SIZE, |c, r| Network::Wired.draw(c, r, WHITE));
    let at = |x: i32, y: i32| a[(y * SIZE + x) as usize];
    assert_eq!((at(8, 9), at(9, 9), at(10, 9), at(11, 9)), (0, 255, 255, 0));
    assert_eq!((at(3, 12), at(4, 12), at(5, 12), at(6, 12)), (0, 255, 255, 0));
    // The crossbar: rows 10 and 11, solid.
    assert_eq!((at(7, 9), at(7, 10), at(7, 11), at(7, 12)), (0, 255, 255, 0));
    // The speaker's box: solid from row 7 to row 12.
    let s = alpha(SPEAKER_WIDTH, |c, r| draw_volume(c, r, 1.0, false, WHITE));
    let col = |y: i32| s[(y * SPEAKER_WIDTH + 3) as usize];
    assert_eq!((col(6), col(7), col(12), col(13)), (0, 255, 255, 0));
}

#[test]
fn faint_parts_show_less() {
    let a = alpha(SIZE, |c, r| Network::Wifi(1).draw(c, r, WHITE));
    // The top of each arc, in the middle column: the first lit, the
    // outer two faint.
    let top = |r: f32| a[((15.5 - r) as i32 * SIZE + 10) as usize];
    assert_eq!(top(4.5), 255);
    assert!(top(8.5) < 100 && top(8.5) > 50, "{}", top(8.5));
    assert_eq!(top(8.5), top(12.5));
}

#[test]
fn a_slash_cuts_a_gap_on_both_sides() {
    let a = alpha(SIZE, |c, r| Network::WifiOff.draw(c, r, WHITE));
    let on = alpha(SIZE, |c, r| Network::WifiIdle.draw(c, r, WHITE));
    let at = |v: &[u8], x: i32, y: i32| v[(y * SIZE + x) as usize];
    // On the slash (from (3, 2.5) to (17, 16.5)): solid, but for a
    // corner of the pixel.
    assert!(at(&a, 10, 9) > 250);
    // Where it crosses the middle arc, the arc is cut away on either
    // side of it (pixels whose centres are 1.77 from its middle).
    assert!(at(&on, 10, 7) > 0 && at(&a, 10, 7) == 0);
    assert!(at(&on, 5, 7) > 0 && at(&a, 5, 7) == 0);
}

#[test]
fn a_padlock_leaves_the_fan_where_it_was() {
    // In a box wider than both: the fan's left part is the same pixels,
    // and the padlock's body reaches past the fan's box (columns 4-23).
    let w = 28;
    let plain = alpha(w, |c, r| Network::Wifi(4).draw(c, r, WHITE));
    let locked = alpha(w, |c, r| Network::Wifi(4).draw_locked(c, r, WHITE));
    let column = |v: &[u8], x: i32| (0..SIZE).map(|y| v[(y * w + x) as usize]).collect::<alloc::vec::Vec<_>>();
    for x in 0..13 {
        assert_eq!(column(&plain, x), column(&locked, x), "column {x}");
    }
    assert_eq!((plain[(16 * w + 24) as usize], locked[(16 * w + 24) as usize]), (0, 255));
}

#[test]
fn volume_shows_in_waves() {
    let count = |v: f32| {
        let a = alpha(SPEAKER_WIDTH, |c, r| draw_volume(c, r, v, false, WHITE));
        // Along the middle row, right of the cone: one run per wave.
        let row = &a[(10 * SPEAKER_WIDTH) as usize..(11 * SPEAKER_WIDTH) as usize];
        row[10..].split(|&x| x < 128).filter(|run| !run.is_empty()).count()
    };
    assert_eq!([count(0.05), count(0.5), count(1.0)], [1, 2, 3]);
    let muted = alpha(SPEAKER_WIDTH, |c, r| draw_volume(c, r, 1.0, true, WHITE));
    assert_eq!(muted[(10 * SPEAKER_WIDTH + 15) as usize], 255, "the cross's middle");
}
