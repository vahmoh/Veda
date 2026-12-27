// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::redraw`.

use super::*;

#[test]
fn what_lacked_something_is_drawn_again_later_and_once() {
    let mut r = Redraw::default();
    assert_eq!((r.deadline(), r.take(u64::MAX)), (None, None));
    // Two frames lack something before it is time: both parts, when the
    // first is due.
    r.lacked(Rect::new(0, 0, 10, 10), 1000);
    r.lacked(Rect::new(30, 5, 10, 10), 2000);
    assert_eq!(r.deadline(), Some(1000 + RETRY_NS));
    assert_eq!(r.take(999 + RETRY_NS), None);
    assert_eq!(r.take(1000 + RETRY_NS), Some(Rect::new(0, 0, 40, 15)));
    assert_eq!((r.deadline(), r.take(u64::MAX)), (None, None));
    // The frame that drew them lacks something still: later again.
    r.lacked(Rect::new(30, 5, 10, 10), 1000 + RETRY_NS);
    assert_eq!(r.deadline(), Some(1000 + 2 * RETRY_NS));
    assert_eq!(r.take(1000 + 2 * RETRY_NS), Some(Rect::new(30, 5, 10, 10)));
}
