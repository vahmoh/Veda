// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The platform memory topology table (PMTT), a tree of sockets, controllers and modules.

use core::ops::RangeInclusive;

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::layout::patch;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::{Span, record};
use crate::foundation::variant::{Frame, close_span, open_span, tagged};
use crate::foundation::writer::Writer;
use crate::table::system::header::Description;

const LENGTH_POSITION: usize = 2;
const FIXED_LENGTH: usize = 16;
const LAST_FIXED_KIND: u8 = 2;
const CONTROLLER: u8 = 1;
const MODULE: u8 = 2;

record! {
    pub struct MemoryTopology<'data> {
        children: u32,
        devices: List<'data, MemoryDevice<'data>>,
    }
}

impl<'data> Description<'data> for MemoryTopology<'data> {
    const SIGNATURE: [u8; 4] = *b"PMTT";
    const REVISION: u8 = 2;
    const REVISIONS: RangeInclusive<u8> = 2..=u8::MAX;
}

tagged! {
    pub enum MemoryDevice<'data> in DeviceFrame {
        Socket(MemoryUnit) = 0,
        Controller(MemoryUnit) = 1,
        Module(MemoryModule) = 2,
        Vendor(VendorMemoryDevice<'data>) = 0xFF,
    }
}

struct DeviceFrame;

impl DeviceFrame {
    fn open<'data>(reader: &mut Reader<'data>) -> Result<(u64, Reader<'data>)> {
        let mut ahead = reader.clone();
        let kind = reader.clone().read::<u8>()?;
        let whole = open_span::<u16>(&mut ahead, LENGTH_POSITION)?;
        if kind > LAST_FIXED_KIND || whole.remaining().len() < FIXED_LENGTH {
            *reader = ahead;
            return Ok((kind.into(), whole));
        }
        Ok((kind.into(), reader.split(FIXED_LENGTH)?))
    }

    fn close(writer: &mut Writer<'_>, start: usize, kind: u64) -> Result<()> {
        let kind = u8::try_from(kind)?;
        patch(writer, start, &kind)?;
        close_span::<u16>(writer, start, LENGTH_POSITION)
    }
}

record! {
    pub struct MemoryUnit {
        _: 4,
        flags: MemoryDeviceFlags,
        _: 2,
        children: u32,
        identifier: u16,
        _: 2,
    }
}

record! {
    pub struct MemoryModule {
        _: 4,
        flags: MemoryDeviceFlags,
        _: 2,
        children: u32,
        management_handle: u32,
    }
}

record! {
    pub struct VendorMemoryDevice<'data> {
        _: 4,
        flags: MemoryDeviceFlags,
        _: 2,
        children: u32,
        identifier: UniversallyUniqueIdentifier,
        data: &'data [u8],
    }
}

bits! {
    pub struct MemoryDeviceFlags: u16 {
        is_top_level: bool = 0,
        is_physical: bool = 1,
        persistence: MemoryPersistence = 2..=3,
    }
}

enumeration! {
    pub enum MemoryPersistence: u8 {
        Volatile = 0,
        Mixed = 1,
        Persistent = 2,
    }
}

record! {
    pub struct NestedMemoryTopology<'data> {
        _: 4,
        devices: List<'data, NestedMemoryDevice<'data>>,
    }
}

impl<'data> Description<'data> for NestedMemoryTopology<'data> {
    const SIGNATURE: [u8; 4] = *b"PMTT";
    const REVISION: u8 = 1;
    const REVISIONS: RangeInclusive<u8> = 0..=1;
}

tagged! {
    pub enum NestedMemoryDevice<'data> in Frame<u8, 1, u16> {
        Socket(NestedMemorySocket<'data>) = 0,
        Controller(NestedMemoryController<'data>) = 1,
        Module(NestedMemoryModule) = 2,
    }
}

record! {
    pub struct NestedMemorySocket<'data> {
        _: 4,
        flags: MemoryDeviceFlags,
        _: 2,
        identifier: u16,
        _: 2,
        controllers: List<'data, NestedMemoryController<'data>>,
    }
}

record! {
    pub struct NestedMemoryController<'data> in Span<u16, 2> {
        _: u8 where CONTROLLER,
        _: 3,
        flags: MemoryDeviceFlags,
        _: 2,
        read_latency_nanoseconds: u32,
        write_latency_nanoseconds: u32,
        read_megabytes_per_second: u32,
        write_megabytes_per_second: u32,
        access_size: u16,
        access_alignment: u16,
        _: 2,
        let count: u16 = domains,
        domains: List<'data, u32>[count],
        modules: List<'data, NestedMemoryModule>,
    }
}

record! {
    pub struct NestedMemoryModule in Span<u16, 2> {
        _: u8 where MODULE,
        _: 3,
        flags: MemoryDeviceFlags,
        _: 2,
        identifier: u16,
        _: 2,
        size_megabytes: u32,
        management_handle: u32,
    }
}
