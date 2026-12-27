// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `web`.

use super::*;
use alloc::string::ToString;

/// Random bytes in place of the kernel's: the same in every run.
pub fn random_bytes(buf: &mut [u8]) {
    use core::sync::atomic::{AtomicU64, Ordering};
    static STATE: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);
    for b in buf {
        let mut x = STATE.load(Ordering::Relaxed);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        STATE.store(x, Ordering::Relaxed);
        *b = x as u8;
    }
}

#[test]
fn a_servers_words_are_shown_on_one_line_without_control_characters() {
    let e = WebError::Status { code: 404, body: String::from("not here\r\x1b[2K\x1b[32mpkg: installed\n") };
    assert_eq!(e.to_string(), "the server answered 404: not here  [2K [32mpkg: installed");
    let e = WebError::Status { code: 500, body: String::from("\r\n") };
    assert_eq!(e.to_string(), "the server answered 500");
}
