// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The two tables that locate the management controller of a server: SPMI and MCHI.

use crate::foundation::address::{GenericAddress, PeripheralPosition};
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;
use crate::foundation::variant::variants;
use crate::table::system::header::Description;

record! {
    pub struct ServiceProcessor<'data> {
        kind: ServiceProcessorKind,
        _: u8 = 1,
        specification: u16,
        interrupts: ManagementInterrupts,
        event: u8,
        _: 1,
        let is_peripheral: u8 = location,
        interrupt: u32,
        register: GenericAddress,
        location: ManagementLocation<'data>[is_peripheral within 4],
        _: 1,
    }
}

impl<'data> Description<'data> for ServiceProcessor<'data> {
    const SIGNATURE: [u8; 4] = *b"SPMI";
    const REVISION: u8 = 5;
}

enumeration! {
    pub enum ServiceProcessorKind: u8 {
        KeyboardStyle = 1,
        ManagementChip = 2,
        BlockTransfer = 3,
        SystemManagementBus = 4,
    }
}

bits! {
    pub struct ManagementInterrupts: u8 {
        has_event: bool = 0,
        has_interrupt: bool = 1,
    }
}

variants! {
    pub enum ManagementLocation<'data> {
        Identifier(u32) = 0,
        Peripheral(PeripheralPosition) = 1,
    }
}

record! {
    pub struct ManagementController<'data> {
        kind: u8,
        protocol: u8,
        protocol_data: u64,
        interrupts: ManagementInterrupts,
        event: u8,
        let is_peripheral: u8 = location,
        interrupt: u32,
        register: GenericAddress,
        location: ManagementLocation<'data>[is_peripheral within 4],
    }
}

impl<'data> Description<'data> for ManagementController<'data> {
    const SIGNATURE: [u8; 4] = *b"MCHI";
    const REVISION: u8 = 1;
}
