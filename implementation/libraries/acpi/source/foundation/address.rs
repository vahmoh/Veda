// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Address spaces and the generic address structure that locates a register in any of them.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;

enumeration! {
    pub enum AddressSpace: u8 {
        SystemMemory = 0x00,
        SystemPort = 0x01,
        PeripheralConfiguration = 0x02,
        EmbeddedController = 0x03,
        SystemManagementBus = 0x04,
        RealTimeClockMemory = 0x05,
        BaseAddressRegister = 0x06,
        IntelligentPlatformManagement = 0x07,
        GeneralPurposePins = 0x08,
        GenericSerialBus = 0x09,
        PlatformCommunicationsChannel = 0x0A,
        PlatformRuntimeMechanism = 0x0B,
        FixedHardware = 0x7F,
    }
}

enumeration! {
    pub enum AccessSize: u8 {
        Undefined = 0,
        Byte = 1,
        Word = 2,
        DoubleWord = 3,
        QuadWord = 4,
    }
}

record! {
    pub struct GenericAddress {
        space: AddressSpace,
        width: u8,
        offset: u8,
        access: AccessSize,
        address: u64,
    }
}

impl GenericAddress {
    pub const ABSENT: Self = Self {
        space: AddressSpace::SystemMemory,
        width: 0,
        offset: 0,
        access: AccessSize::Undefined,
        address: 0,
    };

    #[must_use]
    pub const fn is_present(&self) -> bool {
        self.address != 0
    }
}

bits! {
    pub struct PeripheralFunction: u8 {
        function: u8 = 0..=2,
        device: u8 = 3..=7,
    }
}

record! {
    pub struct PeripheralPosition {
        segment: u8,
        bus: u8,
        device: u8,
        function: u8,
    }
}

record! {
    pub struct PeripheralStep {
        device: u8,
        function: u8,
    }
}

bits! {
    pub struct PeripheralAddress: u16 {
        function: u8 = 0..=2,
        device: u8 = 3..=7,
        bus: u8 = 8..=15,
    }
}
