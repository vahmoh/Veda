// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The two tables that show pictures: the boot logo (BGRT) and the regulatory marks (RGRT).

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct BootGraphic {
        version: u16 = 1,
        status: BootGraphicStatus,
        kind: BootGraphicKind,
        address: u64,
        horizontal_offset: u32,
        vertical_offset: u32,
    }
}

impl Description<'_> for BootGraphic {
    const SIGNATURE: [u8; 4] = *b"BGRT";
    const REVISION: u8 = 1;
}

bits! {
    pub struct BootGraphicStatus: u8 {
        is_displayed: bool = 0,
        rotation: BootGraphicRotation = 1..=2,
    }
}

enumeration! {
    pub enum BootGraphicRotation: u8 {
        None = 0,
        Quarter = 1,
        Half = 2,
        ThreeQuarters = 3,
    }
}

enumeration! {
    pub enum BootGraphicKind: u8 {
        Bitmap = 0,
    }
}

record! {
    pub struct RegulatoryGraphic<'data> {
        version: u16 = 1,
        kind: RegulatoryGraphicKind,
        _: 1,
        image: &'data [u8],
    }
}

impl<'data> Description<'data> for RegulatoryGraphic<'data> {
    const SIGNATURE: [u8; 4] = *b"RGRT";
    const REVISION: u8 = 1;
}

enumeration! {
    pub enum RegulatoryGraphicKind: u8 {
        PortableNetworkGraphics = 1,
    }
}
