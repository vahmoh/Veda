// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `media_decoder::ffi`.

extern crate std;

use super::*;

#[test]
fn texts_and_errors() {
    assert_eq!(text(b"av1\0junk"), "av1");
    assert_eq!(text(b"no terminator"), "no terminator");
    assert_eq!(text(b"bad \xff byte\0"), "bad \u{fffd} byte");
    assert_eq!(error(-4), proto::media::MediaError::Corrupt);
    assert_eq!(error(-10), proto::media::MediaError::Internal);
}
