// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `logkeeper`.

use super::*;

#[test]
fn linux_messages_become_lines() {
    assert_eq!(
        message(b"6,1234,5678901,-;i915 0000:00:02.0: [drm] GT0: GUC: submission enabled\n").as_deref(),
        Some("[    5.678901] i915 0000:00:02.0: [drm] GT0: GUC: submission enabled\n")
    );
    // The dictionary's lines are left out; a record that is not one is.
    assert_eq!(
        message(b"7,5,12,-,caller=T1;usb 1-1: new device\n SUBSYSTEM=usb\n DEVICE=c189:1\n").as_deref(),
        Some("[    0.000012] usb 1-1: new device\n")
    );
    assert_eq!(message(b"garbage"), None);
}

#[test]
fn the_starts_kept_are_numbered() {
    let names = ["0002", "0010", "0001", "LOST.DIR", "12345678", "123456789", ""].map(String::from);
    assert_eq!(starts(names.into_iter()), [1, 2, 10, 12_345_678]);
}

#[test]
fn veda_has_a_fat32_file_system_named_so() {
    let mut sector = [0u8; 512];
    sector[71..82].copy_from_slice(b"VEDA       ");
    sector[82..90].copy_from_slice(b"FAT32   ");
    sector[510..].copy_from_slice(&[0x55, 0xAA]);
    assert!(is_veda(&sector));
    sector[71..82].copy_from_slice(b"NO NAME    ");
    assert!(!is_veda(&sector));
}
