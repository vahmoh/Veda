// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `terminal::text`.

use super::*;
use alloc::vec;

fn lines_of(chunks: &[&[u8]]) -> Vec<Vec<u8>> {
    let mut s = LineSplitter::new();
    let mut out = Vec::new();
    let mut take = |l: &[u8]| {
        out.push(l.to_vec());
        true
    };
    for c in chunks {
        s.feed(c, &mut take);
    }
    s.finish(&mut take);
    out
}

#[test]
fn text_from_chunks() {
    let mut u = Utf8Stream::new();
    let bytes = "h\u{e9}\u{4e2d}".as_bytes();
    // Characters cut between chunks come out whole.
    assert_eq!(u.push(&bytes[..2]), "h");
    assert_eq!(u.push(&bytes[2..4]), "\u{e9}");
    assert_eq!(u.push(&bytes[4..]), "\u{4e2d}");
    // Invalid bytes are replaced, not dropped.
    assert_eq!(u.push(b"a\xffb"), "a\u{fffd}b");
    assert_eq!(u.push(b"\xe4\xb8"), "");
    assert_eq!(u.finish(), "\u{fffd}");
}

#[test]
fn lines() {
    assert_eq!(
        lines_of(&[b"ab", b"c\nd", b"\n\ne"]),
        vec![b"abc\n".to_vec(), b"d\n".to_vec(), b"\n".to_vec(), b"e".to_vec()]
    );
    assert_eq!(lines_of(&[b"x\r\n"]), vec![b"x\r\n".to_vec()]);
    assert_eq!(trim_line_end(b"x\r\n"), b"x");
    // A line without end is passed on in pieces.
    let long = vec![b'a'; MAX_LINE + 10];
    let got = lines_of(&[&long]);
    assert_eq!(got.iter().map(Vec::len).collect::<Vec<_>>(), [MAX_LINE, 10]);
    // Stopping early.
    let mut s = LineSplitter::new();
    let mut n = 0;
    assert!(!s.feed(b"1\n2\n3\n", &mut |_| {
        n += 1;
        n < 2
    }));
    assert_eq!(n, 2);
}

#[test]
fn counting() {
    let mut c = Counts::default();
    c.add(b"one two\nthr");
    c.add(b"ee\n four");
    assert_eq!(c.total(), (3, 4, 19));
    let mut c = Counts::default();
    c.add(b"\xff\xfe x\n");
    assert_eq!(c.total(), (1, 2, 5));
    assert_eq!(Counts::default().total(), (0, 0, 0));
}

#[test]
fn binary_and_bounds() {
    assert!(!is_binary(b"plain text\n"));
    assert!(is_binary(b"\x7fELF\x02\x01\x01\x00"));
    let mut late = vec![b'a'; BINARY_PROBE];
    late.push(0);
    assert!(!is_binary(&late));
    let mut cap = Capture::new(5);
    assert!(cap.push(b"abc"));
    assert!(!cap.cut());
    assert!(!cap.push(b"defg"));
    assert!(cap.cut());
    assert!(!cap.push(b"h"));
    assert_eq!(cap.into_bytes(), b"abcde");
    let mut last = LastLines::new(2);
    for l in [&b"1\n"[..], b"2\n", b"3"] {
        last.push(l);
    }
    assert_eq!(last.lines().collect::<Vec<_>>(), [&b"2\n"[..], b"3"]);
}
