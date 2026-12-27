// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::scale`.

use super::*;

#[test]
fn keeps_a_lower_resolution_only_if_it_helps() {
    // Asked for more than there is, the lowest resolution there is.
    assert_eq!(Scale::new(9, 99, 18.0).divisor(), SCALES[SCALES.len() - 1]);
    assert_eq!(Scale::new(5, 3, 18.0).level, 3);
    // Slow frames that a lower resolution speeds up: it goes down.
    let mut s = Scale::new(0, 6, 18.0);
    assert!(s.judge(25.0, 2.0));
    assert_eq!(s.level, 1);
    assert!(!s.judge(19.0, 2.0));
    assert_eq!(s.level, 1);
    // Slow frames that it does not speed up: back up, and no more
    // tries for a while.
    let mut s = Scale::new(0, 6, 18.0);
    assert!(s.judge(25.0, 2.0));
    assert!(s.judge(24.5, 2.0));
    assert_eq!(s.level, 0);
    assert!(!s.judge(25.0, 2.0));
    // Room to spare: up, kept while fast enough.
    let mut s = Scale::new(3, 6, 18.0);
    assert!(s.judge(9.0, 2.0));
    assert_eq!(s.level, 2);
    assert!(!s.judge(12.0, 2.0));
    assert_eq!(s.level, 2);
}
