// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The core system resource table (CSRT) of resources that nothing else covers.

use crate::foundation::bits::enumeration;
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::table::system::header::Description;

record! {
    pub struct CoreResources<'data> {
        groups: List<'data, ResourceGroup<'data>>,
    }
}

impl<'data> Description<'data> for CoreResources<'data> {
    const SIGNATURE: [u8; 4] = *b"CSRT";
    const REVISION: u8 = 0;
}

record! {
    pub struct ResourceGroup<'data> in Span<u32, 0> {
        _: 4,
        vendor: u32,
        subsystem_vendor: u32,
        device: u16,
        subsystem_device: u16,
        revision: u16,
        _: 2,
        let length: u32 = shared,
        shared: &'data [u8][length],
        resources: List<'data, CoreResource<'data>>,
    }
}

record! {
    pub struct CoreResource<'data> in Span<u32, 0> {
        _: 4,
        kind: CoreResourceKind,
        subkind: u16,
        identifier: u32,
        data: &'data [u8],
    }
}

enumeration! {
    pub enum CoreResourceKind: u16 {
        Interrupt = 1,
        Timer = 2,
        Transfer = 3,
    }
}

record! {
    pub struct TransferControllerInformation {
        major_version: u16,
        minor_version: u16,
        address_low: u32,
        address_high: u32,
        interrupt: u32,
        polarity: u8,
        trigger: u8,
        channel_count: u8,
        address_width: u8,
        first_request_line: u16,
        handshake_signals: u16,
        maximum_block_size: u32,
    }
}
