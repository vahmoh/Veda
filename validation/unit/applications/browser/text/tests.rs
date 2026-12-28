// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::text`.

use super::*;

#[test]
fn any_text_is_one_field() {
    for s in ["", "plain", "a\tb", "two\nlines\r\n", "back\\slash", "\\t", "end\\"] {
        assert_eq!(unescape(&escape(s)), s);
        assert!(!escape(s).contains(['\t', '\n', '\r']));
    }
    let l = line(&["a\tb", "c", ""]);
    assert_eq!(fields(&l), ["a\tb", "c", ""]);
    // A stray backslash stands for itself.
    assert_eq!(unescape("a\\qb\\"), "aqb\\");
    let text = "x\ty\n\n  \nz\n";
    assert_eq!(records(text).count(), 2);
}

#[test]
fn long_texts_are_clipped_at_whole_characters() {
    assert_eq!(clip("short", 10), "short");
    assert_eq!(clip("exactly", 7), "exactly");
    assert_eq!(clip("a longer text", 8), "a longer\u{2026}");
    // No character is cut in two.
    assert_eq!(clip("añb", 2), "a\u{2026}");
    assert_eq!(clip("日本語", 4), "日\u{2026}");
    assert_eq!(clip("日本語", 0), "\u{2026}");
    assert_eq!(clip("", 0), "");
}
#[test]
fn a_day_is_written_as_people_write_it() {
    assert_eq!(date(0), "1 January 1970");
    assert_eq!(date(951_782_400), "29 February 2000");
    assert_eq!(date(1_797_033_600 + 86_399), "12 December 2026");
    assert_eq!(date(4_102_444_800), "1 January 2100");
}
