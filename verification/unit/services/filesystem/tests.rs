// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem`.

use super::*;

#[test]
fn bytes_are_the_same_or_not() {
    assert!(same(&[1, 2, 3], &[1, 2, 3]) && same(&[], &[]));
    assert!(!same(&[1, 2, 3], &[1, 2, 4]) && !same(&[1, 2, 3], &[1, 2]) && !same(&[0], &[]));
}
