// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The direct memory access remapping table (DMAR) of Intel translation hardware.

use crate::foundation::address::PeripheralStep;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::foundation::text::Text;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

record! {
    pub struct MemoryRemapping<'data> {
        last_address_bit: u8,
        flags: MemoryRemappingFlags,
        _: 10,
        structures: List<'data, RemappingStructure<'data>>,
    }
}

impl<'data> Description<'data> for MemoryRemapping<'data> {
    const SIGNATURE: [u8; 4] = *b"DMAR";
    const REVISION: u8 = 1;
}

bits! {
    pub struct MemoryRemappingFlags: u8 {
        remaps_interrupts: bool = 0,
        refuses_extended_controllers: bool = 1,
        asks_for_boot_protection: bool = 2,
    }
}

tagged! {
    pub enum RemappingStructure<'data> in Frame<u16, 0, u16> {
        Hardware(RemappingHardware<'data>) = 0,
        ReservedMemory(RemappingReservedMemory<'data>) = 1,
        RootPorts(RemappingRootPorts<'data>) = 2,
        Affinity(RemappingAffinity) = 3,
        NamespaceDevice(RemappingNamespaceDevice<'data>) = 4,
        TranslationCaches(RemappingTranslationCaches<'data>) = 5,
        IntegratedDevices(RemappingIntegratedDevices<'data>) = 6,
    }
}

record! {
    pub struct RemappingHardware<'data> {
        _: 4,
        flags: RemappingHardwareFlags,
        size: RegisterSetSize,
        segment: u16,
        address: u64,
        scopes: List<'data, DeviceScope<'data>>,
    }
}

bits! {
    pub struct RemappingHardwareFlags: u8 {
        includes_all: bool = 0,
    }
}

bits! {
    pub struct RegisterSetSize: u8 {
        page_exponent: u8 = 0..=3,
    }
}

record! {
    pub struct RemappingReservedMemory<'data> {
        _: 6,
        segment: u16,
        first_address: u64,
        last_address: u64,
        scopes: List<'data, DeviceScope<'data>>,
    }
}

record! {
    pub struct RemappingRootPorts<'data> {
        _: 4,
        flags: RemappingRootPortFlags,
        _: 1,
        segment: u16,
        scopes: List<'data, DeviceScope<'data>>,
    }
}

bits! {
    pub struct RemappingRootPortFlags: u8 {
        includes_all: bool = 0,
    }
}

record! {
    pub struct RemappingAffinity {
        _: 8,
        address: u64,
        domain: u32,
    }
}

record! {
    pub struct RemappingNamespaceDevice<'data> {
        _: 7,
        number: u8,
        path: Text<'data>,
    }
}

record! {
    pub struct RemappingTranslationCaches<'data> {
        _: 4,
        flags: RemappingTranslationCacheFlags,
        _: 1,
        segment: u16,
        scopes: List<'data, DeviceScope<'data>>,
    }
}

bits! {
    pub struct RemappingTranslationCacheFlags: u8 {
        is_required: bool = 0,
    }
}

record! {
    pub struct RemappingIntegratedDevices<'data> {
        _: 6,
        segment: u16,
        scopes: List<'data, DeviceScope<'data>>,
    }
}

record! {
    pub struct DeviceScope<'data> in Span<u8, 1> {
        kind: DeviceScopeKind,
        _: 1,
        flags: u8,
        _: 1,
        identifier: u8,
        start_bus: u8,
        path: List<'data, PeripheralStep>,
    }
}

enumeration! {
    pub enum DeviceScopeKind: u8 {
        Endpoint = 1,
        Bridge = 2,
        InterruptController = 3,
        EventTimer = 4,
        NamespaceDevice = 5,
    }
}
