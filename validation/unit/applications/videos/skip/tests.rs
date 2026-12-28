// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::skip`.

use super::*;

#[test]
fn behind_skips_more_and_catching_up_less() {
    let mut c = SkipControl::new();
    assert_eq!(c.window(48, 20), None, "once is not enough");
    assert_eq!(c.window(48, 20), Some(SkipLevel::LoopFilter));
    assert_eq!(c.window(48, 20), None);
    assert_eq!(c.window(48, 20), Some(SkipLevel::NonReference));
    c.window(48, 20);
    assert_eq!(c.window(48, 20), Some(SkipLevel::KeyframesOnly));
    c.window(48, 20);
    assert_eq!(c.window(48, 20), None, "it skips no more than that");
    // In between: neither.
    assert_eq!(c.window(48, 4), None);
    for _ in 0..2 {
        assert_eq!(c.window(48, 0), None);
    }
    assert_eq!(c.window(48, 0), Some(SkipLevel::NonReference));
    assert_eq!(c.window(0, 0), None, "nothing due says nothing");
    c.reset();
    assert_eq!(c.window(48, 0), None);
}

#[test]
fn skipping_less_too_soon_waits_longer_next_time() {
    let mut c = SkipControl::new();
    // Behind: the loop filter goes; caught up: it comes back.
    c.window(30, 30);
    assert_eq!(c.window(30, 30), Some(SkipLevel::LoopFilter));
    for _ in 0..2 {
        assert_eq!(c.window(30, 0), None);
    }
    assert_eq!(c.window(30, 0), Some(SkipLevel::Nothing));
    // Behind again at once: back to skipping, and now it takes six
    // windows caught up, not three, to skip less.
    c.window(30, 30);
    assert_eq!(c.window(30, 30), Some(SkipLevel::LoopFilter));
    for _ in 0..5 {
        assert_eq!(c.window(30, 0), None);
    }
    assert_eq!(c.window(30, 0), Some(SkipLevel::Nothing));
}
