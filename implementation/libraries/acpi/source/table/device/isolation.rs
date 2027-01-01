// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The input-output virtualization table (IOVT) of LoongArch translation units.

use crate::foundation::address::PeripheralAddress;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::{Body, Span, record};
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::{Content, Description};

record! {
    pub struct IsolationUnits<'data> in Content {
        let count: u16 = units,
        let offset: u16 = at units,
        _: 8,
        units: List<'data, IsolationStructure<'data>>[count .. at offset],
    }
}

impl<'data> Description<'data> for IsolationUnits<'data> {
    const SIGNATURE: [u8; 4] = *b"IOVT";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum IsolationStructure<'data> in Frame<u16, 0, u16> {
        Unit(IsolationUnit<'data>) = 0,
    }
}

record! {
    pub struct IsolationUnit<'data> in Body {
        _: 4,
        flags: IsolationUnitFlags,
        segment: u16,
        physical_address_size: u16,
        virtual_address_size: u16,
        page_levels: u16,
        page_sizes: u64,
        device: u32,
        address: u64,
        length: u32,
        interrupt_kind: IsolationInterrupt,
        _: 3,
        interrupt: u32,
        domain: u32,
        maximum_devices: u32,
        let count: u32 = entries,
        let offset: u32 = at entries,
        entries: List<'data, IsolationEntry>[count at offset],
    }
}

bits! {
    pub struct IsolationUnitFlags: u32 {
        is_express_device: bool = 0,
        has_domain: bool = 1,
        includes_all: bool = 2,
    }
}

enumeration! {
    pub enum IsolationInterrupt: u8 {
        Message = 0,
        Wire = 1,
    }
}

record! {
    pub struct IsolationEntry in Span<u8, 1> {
        kind: IsolationEntryKind,
        _: 1,
        flags: u8,
        _: 3,
        device: PeripheralAddress,
    }
}

enumeration! {
    pub enum IsolationEntryKind: u8 {
        Single = 0,
        RangeStart = 1,
        RangeEnd = 2,
    }
}
