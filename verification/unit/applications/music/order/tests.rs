// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `music::order`.

use super::*;
use alloc::vec;

fn reverse(v: &mut [usize]) {
    v.reverse();
}

#[test]
fn library_order_and_neighbours() {
    let o = Order::new(4, false, Some(2), reverse);
    assert_eq!(o.order, [0, 1, 2, 3], "not shuffled");
    assert_eq!(o.neighbour(Some(2), 1, false), Some(3));
    assert_eq!(o.neighbour(Some(3), 1, false), None, "the last");
    assert_eq!(o.neighbour(Some(3), 1, true), Some(0));
    assert_eq!(o.neighbour(Some(0), -1, true), Some(3));
    assert_eq!(o.neighbour(None, 1, false), Some(0), "nothing playing: the first");
    assert_eq!(o.neighbour(Some(9), 1, false), Some(0), "a track not in the order: from the start");
    assert_eq!(Order::new(0, true, None, reverse).neighbour(None, 1, true), None);
    assert!(o.neighbour(Some(1), i64::MAX, true).is_some(), "far steps do not overflow");
}

#[test]
fn shuffled_with_the_track_playing_first() {
    let o = Order::new(5, true, Some(1), reverse);
    assert_eq!(o.order, [1, 3, 2, 4, 0]);
    assert_eq!(o.neighbour(Some(1), 1, false), Some(3));
    assert_eq!(Order::new(1, true, Some(0), |_| panic!("one track is not shuffled")).order, [0]);
}

#[test]
fn what_plays_when_a_track_ends() {
    let o = Order::new(3, false, None, reverse);
    assert_eq!(o.after_end(Some(1), Repeat::Off), AfterEnd::Play(2));
    assert_eq!(o.after_end(Some(2), Repeat::Off), AfterEnd::Stop);
    assert_eq!(o.after_end(Some(2), Repeat::All), AfterEnd::Play(0));
    assert_eq!(o.after_end(Some(2), Repeat::One), AfterEnd::Play(2));
    assert_eq!(o.after_end(None, Repeat::One), AfterEnd::Stop);
    assert_eq!(Repeat::Off.cycled().cycled().cycled(), Repeat::Off);
}

#[test]
fn up_next() {
    let o = Order::new(3, false, None, reverse);
    assert_eq!(o.up_next(Some(0), Repeat::Off, 5), vec![1, 2]);
    assert_eq!(o.up_next(Some(1), Repeat::All, 5), vec![2, 0], "round once, without the track playing");
    assert_eq!(o.up_next(Some(1), Repeat::One, 5), vec![1]);
    assert_eq!(Order::new(1, false, None, reverse).up_next(Some(0), Repeat::All, 5), vec![]);
}
