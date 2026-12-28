// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::amd64::platform`.

use super::*;

#[test]
fn msi_results_hold_address_and_data() {
    assert_eq!(msi_result(0xFEE0_00B0, 0), 0xFEE0_00B0);
    assert_eq!(msi_result(0xFEE0_1000, 0x41), 0x41_FEE0_1000);
}

#[test]
fn signature_spells_veda() {
    let [b, c, d] = signature_registers();
    let mut s = [0u8; 12];
    s[..4].copy_from_slice(&b.to_le_bytes());
    s[4..8].copy_from_slice(&c.to_le_bytes());
    s[8..].copy_from_slice(&d.to_le_bytes());
    assert_eq!(&s, b"VedaVedaVeda");
}
