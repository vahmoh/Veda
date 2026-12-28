// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `font::name`.

use super::*;
use alloc::vec::Vec;

/// [`lookup_in`] a raw `name` table.
fn lookup(table: &[u8], id: u16) -> Option<String> {
    lookup_in(ttf_parser::name::Table::parse(table)?.names, id)
}

#[test]
fn decodes_and_prefers_windows_english() {
    // Two records for name id 1: Mac Roman "Caf\x8e" and Windows "Win" (preferred).
    let mac = [b'C', b'a', b'f', 0x8E];
    let win: Vec<u8> = "Wïn".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
    let mut d = Vec::new();
    for v in [0u16, 2, 6 + 24] {
        d.extend_from_slice(&v.to_be_bytes());
    }
    for v in [1u16, 0, 0, 1, mac.len() as u16, 0] {
        d.extend_from_slice(&v.to_be_bytes());
    }
    for v in [3u16, 1, 0x409, 1, win.len() as u16, mac.len() as u16] {
        d.extend_from_slice(&v.to_be_bytes());
    }
    d.extend_from_slice(&mac);
    d.extend_from_slice(&win);
    assert_eq!(lookup(&d, 1).as_deref(), Some("Wïn"));
    assert_eq!(lookup(&d, 2), None);
    // Mac-only lookup through the Roman table.
    let mut m = d.clone();
    m[6 + 12 + 6] = 0;
    m[6 + 12 + 7] = 9; // second record becomes name id 9
    assert_eq!(lookup(&m, 1).as_deref(), Some("Café"));
    for n in 0..d.len() {
        let _ = lookup(&d[..n], 1);
    }
}
