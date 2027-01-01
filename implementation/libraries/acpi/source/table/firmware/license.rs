// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The two software licensing tables: volume activation (SLIC) and the product key (MSDM).

use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::text::FixedText;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

record! {
    pub struct SoftwareLicense<'data> {
        structures: List<'data, LicenseStructure<'data>>,
    }
}

impl<'data> Description<'data> for SoftwareLicense<'data> {
    const SIGNATURE: [u8; 4] = *b"SLIC";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum LicenseStructure<'data> in Frame<u32, 0, u32> {
        PublicKey(LicensePublicKey<'data>) = 0,
        Marker(LicenseMarker<'data>) = 1,
    }
}

record! {
    pub struct LicensePublicKey<'data> {
        _: 8,
        kind: u8,
        version: u8,
        _: 2,
        algorithm: u32,
        magic: FixedText<4>,
        bit_length: u32,
        exponent: u32,
        modulus: &'data [u8],
    }
}

record! {
    pub struct LicenseMarker<'data> {
        _: 8,
        version: u32,
        manufacturer: FixedText<6>,
        product: FixedText<8>,
        flag: FixedText<8>,
        license_version: u32,
        _: 16,
        signature: &'data [u8],
    }
}

record! {
    pub struct ProductKey<'data> {
        version: u32 = 1,
        _: 4,
        kind: u32 = 1,
        _: 4,
        let length: u32 = key,
        key: &'data [u8][length],
    }
}

impl<'data> Description<'data> for ProductKey<'data> {
    const SIGNATURE: [u8; 4] = *b"MSDM";
    const REVISION: u8 = 3;
}
