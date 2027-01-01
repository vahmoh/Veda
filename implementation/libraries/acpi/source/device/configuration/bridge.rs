// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Host bridges: the buses they start, their registers and the settings for later devices.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::writer::Writer;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::{Rows, Sequence};
use crate::machine::shape::{Elements, Shape, package, terms};

package! {
    pub struct BridgeRegisters {
        version: u32,
        address: u64,
        length: u64,
    }
}

package! {
    pub struct ConventionalSettings {
        cache_line_size: u8,
        latency_timer: u8,
        reports_system_errors: bool,
        reports_parity_errors: bool,
    }
}

package! {
    pub struct ConventionalRecord {
        _: u8 = 0,
        _: u8 = 1,
        settings: ConventionalSettings [row],
    }
}

package! {
    pub struct SplitRecord {
        _: u8 = 1,
        _: u8 = 1,
        maximum_read_byte_count: u32,
        average_split_transactions: u32,
        total_split_transactions: u32,
    }
}

package! {
    pub struct RegisterUpdate {
        mask: u32,
        value: u32,
    }
}

impl RegisterUpdate {
    #[must_use]
    pub const fn apply(self, register: u32) -> u32 {
        register & self.mask | self.value
    }
}

package! {
    pub struct ExpressRecord {
        _: u8 = 2,
        _: u8 = 1,
        uncorrectable_error_mask: RegisterUpdate [row],
        uncorrectable_error_severity: RegisterUpdate [row],
        correctable_error_mask: RegisterUpdate [row],
        error_capabilities: RegisterUpdate [row],
        device_control: RegisterUpdate [row],
        link_control: RegisterUpdate [row],
        secondary_error_severity: RegisterUpdate [row],
        secondary_error_mask: RegisterUpdate [row],
    }
}

package! {
    pub struct RegisterRecord<'data> {
        _: u8 = 3,
        _: u8 = 1,
        let count = settings,
        settings: Rows<'data, RegisterSetting> [count],
    }
}

package! {
    pub struct RegisterSetting {
        devices: DeviceKinds,
        functions: FunctionKinds,
        location: RegisterLocation,
        capability: u16,
        capability_version: u16,
        vendor: u16,
        vendor_capability: u16,
        vendor_capability_revision: u16,
        match_offset: u16,
        match_mask: u32,
        match_value: u32,
        offset: u16,
        update: RegisterUpdate [row],
    }
}

bits! {
    pub struct DeviceKinds: u32 {
        has_endpoints: bool = 0,
        has_legacy_endpoints: bool = 1,
        has_integrated_endpoints: bool = 2,
        has_event_collectors: bool = 3,
        has_root_ports: bool = 4,
        has_upstream_ports: bool = 5,
        has_downstream_ports: bool = 6,
        has_conventional_bridges: bool = 7,
        has_express_bridges: bool = 8,
    }
}

bits! {
    pub struct FunctionKinds: u32 {
        has_plain_functions: bool = 0,
        has_physical_functions: bool = 1,
        has_virtual_functions: bool = 2,
    }
}

enumeration! {
    pub enum RegisterLocation: u8 {
        Configuration = 0,
        Capability = 1,
        ExtendedCapability = 2,
        VendorCapability = 3,
        DesignatedVendorCapability = 4,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlugRecord<'data> {
    Conventional(ConventionalRecord),
    Split(SplitRecord),
    Express(ExpressRecord),
    Registers(RegisterRecord<'data>),
    Unknown(Object<'data>),
}

impl<'data> Shape<'data> for PlugRecord<'data> {
    const IS_PACKAGE: bool = true;

    fn from_object(object: Object<'data>) -> Result<Self> {
        let mut elements = Elements::open(object)?;
        match elements.take()? {
            0_u8 => object.read().map(Self::Conventional),
            1 => object.read().map(Self::Split),
            2 => object.read().map(Self::Express),
            3 => object.read().map(Self::Registers),
            _ => Ok(Self::Unknown(object)),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Conventional(record) => record.declare(writer),
            Self::Split(record) => record.declare(writer),
            Self::Express(record) => record.declare(writer),
            Self::Registers(record) => record.declare(writer),
            Self::Unknown(object) => object.declare(writer),
        }
    }
}

terms!(PlugRecord<'data>,);

interface! {
    Device {
        segment_group() -> u16 = b"_SEG",
        base_bus() -> u8 = b"_BBN",
        configuration_base() -> u64 = b"_CBA",
        bridge_registers() -> BridgeRegisters = b"_CBR",
        plug_settings() -> ConventionalSettings = inherited b"_HPP",
        plug_records<'machine>() -> Sequence<'machine, PlugRecord<'machine>> = inherited b"_HPX",
    }
}
