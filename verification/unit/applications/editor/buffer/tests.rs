// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `editor::buffer`.

use super::*;

fn buf(s: &str) -> Buffer {
    Buffer::from_text(s)
}

#[test]
fn moves_over_whole_characters() {
    // e + combining acute, then a thumbs-up with a skin tone.
    let b = buf("e\u{301}\u{1f44d}\u{1f3fd}!");
    let stops: Vec<usize> = core::iter::successors(Some(Pos::new(0, 0)), |&p| {
        let n = b.next(p);
        (n != p).then_some(n)
    })
    .map(|p| p.col)
    .collect();
    assert_eq!(stops, [0, 3, 11, 12]);
    assert_eq!(b.prev(Pos::new(0, 11)).col, 3);
    assert_eq!(b.prev(Pos::new(0, 3)).col, 0);
}

#[test]
fn words_keep_their_accents() {
    let b = buf("cafe\u{301} au lait");
    let end = "cafe\u{301}".len();
    assert_eq!(b.word_right(Pos::new(0, 0)).col, end);
    assert_eq!(b.word_left(Pos::new(0, end)).col, 0);
    assert_eq!(b.word_at(Pos::new(0, 2)), (Pos::new(0, 0), Pos::new(0, end)));
}

#[test]
fn round_trip_and_line_endings() {
    // Lines that end in one way, in both, and with a `\r` that ends none.
    let texts =
        ["", "a", "a\n", "one\ntwo\nthree", "\n\n", "x\r\ny\r\n", "a\r\nb\nc\r\n", "a\rb\r", "\r\r\n", "\r\n\r"];
    for text in texts {
        let b = buf(text);
        assert_eq!(b.text(), text, "{text:?}");
        assert!(b.lines().all(|l| !l.contains('\n')), "{text:?}");
    }
    // What ends a line is no part of it; a file is named by most of its.
    let of = |text| (buf(text).line_ending, String::from(buf(text).line(0)));
    assert_eq!(of("a\r\nb"), (LineEnding::CrLf, "a".into()));
    assert_eq!(of("a\r\nb\nc\r\n"), (LineEnding::CrLf, "a".into()));
    assert_eq!(of("a\r\nb\nc\n"), (LineEnding::Lf, "a".into()));
    assert_eq!(of("a\r\r\nb"), (LineEnding::CrLf, "a\r".into()));
    assert_eq!(buf("a\nb").line(1), "b");
    assert_eq!(buf("ab\ncd").len(), 5);
}

#[test]
fn insert_and_delete() {
    let mut b = buf("hello world");
    let end = b.insert(Pos::new(0, 5), ",\nbig");
    assert_eq!(end, Pos::new(1, 3));
    assert_eq!(b.text(), "hello,\nbig world");
    assert_eq!(b.slice(Pos::new(0, 3), Pos::new(1, 2)), "lo,\nbi");
    assert_eq!(b.delete(Pos::new(1, 2), Pos::new(0, 3)), "lo,\nbi");
    assert_eq!(b.text(), "helg world");
    // What was inserted is what is there up to the position returned.
    for text in ["a\nb\n", "\r", "é\r", "a\r\nb\r"] {
        let (before, at) = (b.clone(), Pos::new(0, 2));
        let end = b.insert(at, text);
        assert_eq!(end, end_of(at, text), "{text:?}");
        assert_eq!(b.delete(at, end), text);
        assert_eq!(b, before, "{text:?}");
    }
    assert_eq!(end_of(Pos::new(4, 2), "xy\nabc"), Pos::new(5, 3));
    assert_eq!(end_of(Pos::new(4, 2), "xy"), Pos::new(4, 4));
}

#[test]
fn utf8_movement() {
    let b = buf("aé€\nb");
    let mut p = Pos::new(0, 0);
    let mut stops = Vec::new();
    for _ in 0..6 {
        stops.push(p);
        p = b.next(p);
    }
    assert_eq!(stops, [Pos::new(0, 0), Pos::new(0, 1), Pos::new(0, 3), Pos::new(0, 6), Pos::new(1, 0), Pos::new(1, 1)]);
    assert_eq!(b.prev(Pos::new(0, 6)), Pos::new(0, 3));
    assert_eq!(b.clamp(Pos::new(0, 5)), Pos::new(0, 3));
    assert_eq!(b.clamp(Pos::new(9, 9)), Pos::new(1, 1));
}

#[test]
fn words() {
    let b = buf("let x_1 = foo(bar);\n  next");
    assert_eq!(b.word_right(Pos::new(0, 0)), Pos::new(0, 3));
    assert_eq!(b.word_right(Pos::new(0, 3)), Pos::new(0, 7));
    assert_eq!(b.word_right(Pos::new(0, 13)), Pos::new(0, 14));
    assert_eq!(b.word_right(Pos::new(0, 19)), Pos::new(1, 6));
    assert_eq!(b.word_left(Pos::new(1, 2)), Pos::new(0, 17));
    assert_eq!(b.word_left(Pos::new(0, 7)), Pos::new(0, 4));
    assert_eq!(b.word_at(Pos::new(0, 5)), (Pos::new(0, 4), Pos::new(0, 7)));
    assert_eq!(b.word_at(Pos::new(0, 7)), (Pos::new(0, 4), Pos::new(0, 7)));
    assert_eq!(b.word_at(Pos::new(0, 13)), (Pos::new(0, 13), Pos::new(0, 14)));
}

#[test]
fn search() {
    let b = buf("abc ABC abc\nxabc");
    assert_eq!(b.find("abc", Pos::new(0, 1), true), Some((Pos::new(0, 8), Pos::new(0, 11))));
    assert_eq!(b.find("abc", Pos::new(0, 1), false), Some((Pos::new(0, 4), Pos::new(0, 7))));
    assert_eq!(b.find("abc", Pos::new(1, 2), true), Some((Pos::new(0, 0), Pos::new(0, 3))));
    assert_eq!(b.find_back("abc", Pos::new(0, 8), true), Some((Pos::new(0, 0), Pos::new(0, 3))));
    assert_eq!(b.find_back("abc", Pos::new(0, 0), true), Some((Pos::new(1, 1), Pos::new(1, 4))));
    assert_eq!(b.find_all("abc", false, 100).len(), 4);
    assert_eq!(b.find("zzz", Pos::new(0, 0), true), None);
    assert_eq!(b.find_back("zzz", Pos::new(0, 0), true), None);
    let one = buf("only");
    assert_eq!(one.find("only", Pos::new(0, 2), true), Some((Pos::new(0, 0), Pos::new(0, 4))));
    assert_eq!(one.find_back("only", Pos::new(0, 0), true), Some((Pos::new(0, 0), Pos::new(0, 4))));
    assert_eq!(buf("é ÉE").find("ée", Pos::new(0, 0), false), None);
}
