// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `apps_common::format`.

use super::*;

#[test]
fn names_and_uptimes() {
    assert_eq!(cstr(b" Veda 0.1 \0junk"), "Veda 0.1");
    assert_eq!(cstr(b"no end"), "no end");
    assert_eq!(cstr(b"\xffx\0"), "\u{fffd}x");
    let s = 1_000_000_000;
    assert_eq!(uptime(45 * s), "45 s");
    assert_eq!(uptime(750 * s), "12 min 30 s");
    assert_eq!(uptime((2 * 3600 + 5 * 60 + 9) * s), "2 h 05 min");
    assert_eq!(uptime((3 * 86_400 + 4 * 3600 + 5 * 60) * s), "3 d 4 h 05 min");
}
