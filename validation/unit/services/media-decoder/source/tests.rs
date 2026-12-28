// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `media_decoder::source`.

extern crate std;

use super::*;

#[test]
fn seeks_land_where_lseek_would() {
    assert_eq!(resolve(10, Some(100), 5, 0), Some(5));
    assert_eq!(resolve(10, Some(100), 5, 1), Some(15));
    assert_eq!(resolve(10, Some(100), -5, 1), Some(5));
    assert_eq!(resolve(10, Some(100), -1, 2), Some(99));
    assert_eq!(resolve(10, None, -1, 2), None, "the end of a source of no known size");
    assert_eq!(resolve(10, Some(100), -11, 1), None, "before the start");
    assert_eq!(resolve(u64::MAX, Some(100), 1, 1), None, "past the end of numbers");
    assert_eq!(resolve(0, Some(100), 0, 7), None);
}
