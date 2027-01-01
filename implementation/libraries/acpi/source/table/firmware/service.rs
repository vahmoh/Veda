// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The tables of globally identified data: firmware services (UEFI) and others (MISC).

use crate::foundation::address::GenericAddress;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::table::system::header::{Content, Description};

pub const SYSTEM_MANAGEMENT_COMMUNICATION: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0xC68E_D8E2_9DC6_4CBD_9D94_DB65_ACC5_C332);

record! {
    pub struct FirmwareService<'data> in Content {
        identifier: UniversallyUniqueIdentifier,
        let offset: u16 = at data,
        data: &'data [u8][at offset],
    }
}

impl<'data> Description<'data> for FirmwareService<'data> {
    const SIGNATURE: [u8; 4] = *b"UEFI";
    const REVISION: u8 = 1;
}

record! {
    pub struct ManagementCommunication {
        interrupt: u32,
        buffer_address: u64,
        invocation: Option<GenericAddress>,
    }
}

record! {
    pub struct MiscellaneousEntries<'data> {
        entries: List<'data, MiscellaneousEntry<'data>>,
    }
}

impl<'data> Description<'data> for MiscellaneousEntries<'data> {
    const SIGNATURE: [u8; 4] = *b"MISC";
    const REVISION: u8 = 1;
}

record! {
    pub struct MiscellaneousEntry<'data> in Span<u32, 16> {
        identifier: UniversallyUniqueIdentifier,
        _: 4,
        revision: u32,
        producer: u32,
        data: &'data [u8],
    }
}
