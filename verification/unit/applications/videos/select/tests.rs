// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::select`.

use super::*;
use alloc::vec;

fn pic(slot: u32, generation: u32, seq: u64, pts_us: i64) -> Picture {
    Picture { slot, meta: SlotMeta { generation, seq, pts_us, duration_us: 41_667, width: 64, height: 36, flags: 0 } }
}

#[test]
fn the_newest_picture_due_is_shown() {
    let ready = vec![pic(0, 1, 1, 0), pic(1, 1, 2, 41_667), pic(2, 1, 3, 83_333)];
    // Seen at 50 ms: the picture of 41.7 ms; the first is skipped.
    let c = choose(&ready, None, 1, 50_000, 6_000);
    assert_eq!(c.show.map(|p| p.slot), Some(1));
    assert_eq!(c.drop, [0]);
    assert_eq!(c.next_due_us, Some(83_333));
    // Within half a refresh of its time: shown on that blank.
    let c = choose(&ready[2..], Some(&ready[1]), 1, 78_000, 6_667);
    assert_eq!(c.show.map(|p| p.slot), Some(2));
}

#[test]
fn nothing_new_keeps_what_is_shown() {
    let shown = pic(4, 1, 7, 100_000);
    let ready = vec![pic(5, 1, 8, 141_667)];
    let c = choose(&ready, Some(&shown), 1, 120_000, 6_000);
    assert_eq!(c.show, None);
    assert!(c.drop.is_empty());
    assert_eq!(c.next_due_us, Some(141_667));
}

#[test]
fn a_new_generation_shows_its_first_picture_at_once() {
    let shown = pic(0, 1, 9, 9_000_000);
    // After a seek to 2 s: the old picture's generation is gone, and
    // the first new picture is shown even though the clock is behind.
    let ready = vec![pic(1, 1, 10, 9_041_667), pic(2, 2, 11, 2_000_000), pic(3, 2, 12, 2_041_667)];
    let c = choose(&ready, Some(&shown), 2, 0, 6_000);
    assert_eq!(c.show.map(|p| p.slot), Some(2));
    assert_eq!(c.drop, [1]);
    assert_eq!(c.next_due_us, Some(2_041_667));
    // Paused on a picture, nothing newer is due: it stays.
    let c = choose(&ready[2..], Some(&ready[1]), 2, 2_000_000, 6_000);
    assert_eq!(c.show, None);
}

#[test]
fn a_later_generation_waits_for_the_player() {
    // The decoder carried out seek 3 before the player heard of it:
    // generation 3's picture stays, generation 1's goes.
    let ready = vec![pic(0, 1, 5, 0), pic(1, 3, 6, 9_000_000), pic(2, 2, 7, 40_000)];
    let c = choose(&ready, None, 2, 50_000, 0);
    assert_eq!(c.show.map(|p| p.slot), Some(2));
    assert_eq!(c.drop, [0]);
    // Across the wrap of the numbers.
    let ready = vec![pic(0, u32::MAX, 1, 0), pic(1, 1, 2, 0)];
    let c = choose(&ready, None, 0, 0, 0);
    assert_eq!((c.show, c.drop), (None, vec![0]));
}

#[test]
fn publication_order_wins_over_times() {
    // A damaged file whose times go back: shown in the order decoded.
    let ready = vec![pic(0, 1, 2, 500_000), pic(1, 1, 1, 400_000)];
    let c = choose(&ready, None, 1, 600_000, 0);
    assert_eq!(c.show.map(|p| p.slot), Some(0));
    assert_eq!(c.drop, [1]);
}
