// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `runtime::io`.

use super::*;

#[test]
fn fixed_buffers_cut_long_text() {
    let mut b = FixedBuffer::new();
    let what = "at the disco";
    write!(b, "panic: {what}").unwrap();
    assert_eq!(b.bytes(), b"panic: at the disco");
    let long = "x".repeat(UNALLOCATED_MESSAGE_MAX);
    write!(b, "{long}{long}").unwrap();
    assert_eq!(b.bytes().len(), UNALLOCATED_MESSAGE_MAX);
    assert!(b.bytes().starts_with(b"panic: at the disco") && b.bytes().ends_with(b"x"));
    // Full: more is dropped, not an error.
    assert!(write!(b, "more").is_ok());
    assert_eq!(b.bytes().len(), UNALLOCATED_MESSAGE_MAX);
}
