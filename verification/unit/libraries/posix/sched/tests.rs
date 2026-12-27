// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::sched`.

use super::*;

#[test]
fn nice_values_are_kernel_priorities_in_even_steps() {
    use abi::priority::{HIGH, LOW, NORMAL};
    assert_eq!(kernel_priority(0), NORMAL);
    assert_eq!(kernel_priority(1), NORMAL - 1);
    assert_eq!(kernel_priority(19), LOW);
    assert_eq!(kernel_priority(-1), NORMAL + 1);
    assert_eq!(kernel_priority(-20), HIGH);
    // The nicer, the less favoured.
    for n in -20..19 {
        assert!(kernel_priority(n) >= kernel_priority(n + 1), "{n}");
    }
}
