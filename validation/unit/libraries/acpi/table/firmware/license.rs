// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the software licensing tables.

use acpi::foundation::list::List;
use acpi::foundation::text::FixedText;
use acpi::table::firmware::license::{
    LicenseMarker, LicensePublicKey, LicenseStructure, ProductKey, SoftwareLicense,
};

use crate::{assert_table, seal, wire};

#[test]
fn volume_licenses_pair_a_key_with_a_marker() {
    let structures = [
        LicenseStructure::PublicKey(LicensePublicKey {
            kind: 6,
            version: 2,
            algorithm: 0x2400,
            magic: FixedText::new(*b"RSA1"),
            bit_length: 0x400,
            exponent: 0x1_0001,
            modulus: &[7; 128],
        }),
        LicenseStructure::Marker(LicenseMarker {
            version: 0x2_0001,
            manufacturer: FixedText::new(*b"TESTER"),
            product: FixedText::new(*b"HARNESS "),
            flag: FixedText::new(*b"WINDOWS "),
            license_version: 0x2_0001,
            signature: &[8; 128],
        }),
    ];
    let expected = SoftwareLicense {
        structures: List::new(&structures),
    };
    let content = wire![
        0_u32,
        0x9C_u32,
        [6_u8, 2, 0, 0],
        0x2400_u32,
        b"RSA1",
        0x400_u32,
        0x1_0001_u32,
        [7_u8; 128],
        1_u32,
        0xB6_u32,
        0x2_0001_u32,
        b"TESTERHARNESS WINDOWS ",
        0x2_0001_u32,
        [0_u8; 16],
        [8_u8; 128],
    ];
    assert_table(&expected, &seal(*b"SLIC", 1, &content));
}

#[test]
fn product_keys_are_plain_text() {
    let expected = ProductKey {
        key: b"AAAAA-BBBBB-CCCCC-DDDDD-EEEEE",
        ..ProductKey::default()
    };
    let content = wire![
        1_u32,
        0_u32,
        1_u32,
        0_u32,
        29_u32,
        b"AAAAA-BBBBB-CCCCC-DDDDD-EEEEE",
    ];
    assert_table(&expected, &seal(*b"MSDM", 3, &content));
}
