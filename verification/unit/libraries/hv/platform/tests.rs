// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::platform`.

use super::*;

#[test]
fn console_bytes_come_in_order() {
    let words = [u64::from_le_bytes(*b"hello, w"), u64::from_le_bytes(*b"orld\n\0\0\0"), 0, 0];
    let (bytes, n) = console_bytes(13, words);
    assert_eq!(&bytes[..n], b"hello, world\n");
    assert_eq!(console_bytes(99, words).1, 32);
}
