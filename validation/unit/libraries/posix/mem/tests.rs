// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::mem`.

use super::*;

#[test]
fn protections() {
    assert_eq!(map_prot(0), 0);
    assert_eq!(map_prot(PROT_READ), map_flags::READ);
    assert_eq!(map_prot(PROT_WRITE), map_flags::READ | map_flags::WRITE);
    assert_eq!(map_prot(PROT_EXEC), map_flags::READ | map_flags::EXECUTE);
}
