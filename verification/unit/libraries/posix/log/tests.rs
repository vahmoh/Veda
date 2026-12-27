// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::log`.

use alloc::vec;
use alloc::vec::Vec;

use super::*;

fn pieces(text: &[u8]) -> Vec<usize> {
    let mut lens = Vec::new();
    write_lines(text, |p| lens.push(p.len()));
    lens
}

#[test]
fn lines_go_together_up_to_the_kernels_limit() {
    assert_eq!(pieces(b"one\ntwo\n"), [8]);
    assert!(pieces(b"").is_empty());
    // 3000-byte lines: one a piece, never cut.
    let mut text = vec![b'a'; 2999];
    text.push(b'\n');
    let line = text.clone();
    text.extend_from_slice(&line);
    text.extend_from_slice(&line);
    assert_eq!(pieces(&text), [3000, 3000, 3000]);
    // A line longer than the limit goes in pieces of it.
    assert_eq!(pieces(&[b'b'; CHUNK + 10]), [CHUNK, 10]);
}
