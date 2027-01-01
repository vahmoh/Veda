// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the boot logo and the regulatory marks.

use acpi::table::firmware::graphic::{
    BootGraphic, BootGraphicKind, BootGraphicRotation, BootGraphicStatus, RegulatoryGraphic,
    RegulatoryGraphicKind,
};

use crate::{assert_table, codes, positions, seal, wire};

#[test]
fn the_logo_is_located() {
    let expected = BootGraphic {
        version: 1,
        status: BootGraphicStatus {
            is_displayed: true,
            rotation: BootGraphicRotation::ThreeQuarters,
        },
        kind: BootGraphicKind::Bitmap,
        address: 0x7000_0000,
        horizontal_offset: 100,
        vertical_offset: 200,
    };
    let content = wire![1_u16, [7_u8, 0], 0x7000_0000_u64, 100_u32, 200_u32];
    assert_table(&expected, &seal(*b"BGRT", 1, &content));
    assert_eq!(BootGraphic::default().version, 1);
}

#[test]
fn regulatory_marks_are_embedded() {
    let expected = RegulatoryGraphic {
        kind: RegulatoryGraphicKind::PortableNetworkGraphics,
        image: b"\x89PNG",
        ..RegulatoryGraphic::default()
    };
    let content = wire![1_u16, [1_u8, 0], b"\x89PNG"];
    assert_table(&expected, &seal(*b"RGRT", 1, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        BootGraphicRotation: u8 {
            None = 0,
            Quarter = 1,
            Half = 2,
            ThreeQuarters = 3,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        BootGraphicStatus {
            is_displayed = 0,
            rotation = 1..=2,
        }
    }
}
