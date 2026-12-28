// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `font::kern`.

use super::*;
use crate::tests::ALL;

#[test]
fn kern_table_format0() {
    // Microsoft kern table with one horizontal format 0 subtable: (1,2) = -50, (3,4) = 20.
    let mut d = Vec::new();
    for v in [0u16, 1, 0, 14 + 12, 0x0001, 2, 12, 1, 0] {
        d.extend_from_slice(&v.to_be_bytes());
    }
    for (l, r, v) in [(1u16, 2u16, -50i16), (3, 4, 20)] {
        d.extend_from_slice(&l.to_be_bytes());
        d.extend_from_slice(&r.to_be_bytes());
        d.extend_from_slice(&v.to_be_bytes());
    }
    let k = kern(ttf_parser::kern::Table::parse(&d)).unwrap();
    assert!(k.is_some());
    assert_eq!(k.lookup(1, 2), -50);
    assert_eq!(k.lookup(3, 4), 20);
    assert_eq!(k.lookup(2, 1), 0);
    // Truncated tables never panic.
    for n in 0..d.len() {
        if let Some(k) = kern(ttf_parser::kern::Table::parse(&d[..n])) {
            let _ = k.lookup(1, 2);
        }
    }
}

#[test]
fn cache_roundtrip() {
    let c = KernCache::new();
    assert_eq!(c.get(0x0001_0002), None);
    c.put(0x0001_0002, -123);
    assert_eq!(c.get(0x0001_0002), Some(-123));
    c.put(0x0001_0002, 0);
    assert_eq!(c.get(0x0001_0002), Some(0));
}

/// Reports the lookups and PairPos formats of the bundled fonts' kerning.
#[test]
fn bundled_gpos_structure() {
    let u16_at = |d: &[u8], o: usize| u16::from_be_bytes([d[o], d[o + 1]]);
    for (name, data) in ALL {
        let face = Face::parse(data, 0).unwrap();
        let Kerning::Gpos { subtables, lookup_ends } = Kerning::new(&face) else {
            std::println!("{name}: no kern lookups");
            continue;
        };
        let f1 = subtables.iter().filter(|st| matches!(st, PairAdjustment::Format1 { .. })).count();
        let f2 = subtables.len() - f1;
        // The lookup types of the kern feature's lookups, from the table's bytes.
        let table = face.tables().gpos.unwrap();
        let mut lookups = Vec::new();
        for index in preferred_features(&table).unwrap() {
            kern_feature_lookups(&table, index, &mut lookups);
        }
        let gpos = face.raw_face().table(Tag::from_bytes(b"GPOS")).unwrap();
        let list = u16_at(gpos, 8) as usize;
        let types: Vec<u16> =
            lookups.iter().map(|&i| u16_at(gpos, list + u16_at(gpos, list + 2 + i as usize * 2) as usize)).collect();
        std::println!(
            "{name}: {} kern lookups (types {types:?}), {} subtables (fmt1 {f1}, fmt2 {f2})",
            lookup_ends.len(),
            subtables.len()
        );
        assert!(f1 > 0 && f2 > 0, "{name}: both PairPos formats are used");
        if name.starts_with("Lato") {
            assert_eq!(types, [9], "Lato wraps its kern lookup in an extension lookup");
        }
    }
}
