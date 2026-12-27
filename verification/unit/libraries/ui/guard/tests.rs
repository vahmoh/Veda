// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::guard`.

use super::*;

const WHERE: Rect = Rect::new(10, 20, 300, 100);

/// A frame at `now` that asks `what` in `area`: whether its answer
/// counts, and what the window system is told.
fn frame(g: &mut Guard, what: Id, area: Rect, now: u64) -> (bool, Option<Rect>) {
    g.begin();
    let from = g.ask(what, area, now);
    (from.is_some_and(|from| now >= from), g.end())
}

#[test]
fn an_answer_counts_once_the_question_has_been_in_its_place() {
    let mut g = Guard::default();
    assert_eq!(frame(&mut g, 1, WHERE, 5), (false, Some(WHERE)));
    assert_eq!(frame(&mut g, 1, WHERE, 4 + SETTLE_NS), (false, None));
    assert_eq!(frame(&mut g, 1, WHERE, 5 + SETTLE_NS), (true, None));
    // Another question, where the one answered was.
    let mut now = 6 + SETTLE_NS;
    assert_eq!(frame(&mut g, 2, WHERE, now), (false, None));
    now += SETTLE_NS;
    assert_eq!(frame(&mut g, 2, WHERE, now), (true, None));
    // It moves in its window, or with it.
    let below = WHERE.translate(0, 40);
    assert_eq!(frame(&mut g, 2, below, now), (false, Some(below)));
    now += SETTLE_NS;
    assert_eq!(frame(&mut g, 2, below, now), (true, None));
    g.moved(now);
    assert_eq!(frame(&mut g, 2, below, now), (false, None));
    // It went, and is asked again.
    now += SETTLE_NS;
    g.begin();
    assert_eq!(g.end(), Some(Rect::default()));
    assert_eq!(frame(&mut g, 2, below, now), (false, Some(below)));
}

#[test]
fn an_answer_does_not_count_where_another_window_lies_or_just_lay() {
    let mut g = Guard::default();
    frame(&mut g, 1, WHERE, 0);
    assert!(frame(&mut g, 1, WHERE, SETTLE_NS).0);
    g.covered(true, SETTLE_NS);
    assert!(!frame(&mut g, 1, WHERE, 9 * SETTLE_NS).0);
    // The window over it goes, between two clicks.
    g.covered(false, 9 * SETTLE_NS);
    assert!(!frame(&mut g, 1, WHERE, 9 * SETTLE_NS + 1).0);
    assert!(frame(&mut g, 1, WHERE, 10 * SETTLE_NS).0);
}
