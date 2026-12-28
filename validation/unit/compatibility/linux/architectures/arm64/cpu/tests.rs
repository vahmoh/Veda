// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `linux_compatibility::architecture::cpu` (ARM64).

use super::*;

#[test]
fn features_are_named_as_linux_names_them() {
    assert_eq!(features([0b11, 0]), "fp asimd");
    assert_eq!(features([1 | 1 << 3 | 1 << 31, 1 << 16]), "fp aes pacg rng");
    assert_eq!(NAMES.map(|names| names.split(' ').count()), [32, 17]);
}

#[test]
fn an_entry_is_linux_s() {
    // QEMU's 62.5 MHz timer.
    assert_eq!(entry(1, 62_500_000, [0b11, 0]), "processor\t: 1\nBogoMIPS\t: 125.00\nFeatures\t: fp asimd\n\n");
    assert!(entry(0, 24_000_000, [1, 0]).contains("BogoMIPS\t: 48.00\n"));
}
