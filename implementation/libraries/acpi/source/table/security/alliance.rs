// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The trusted computing table (TCPA), which locates the log of a version 1.2 chip.

use crate::foundation::address::{GenericAddress, PeripheralPosition};
use crate::foundation::bits::bits;
use crate::foundation::record::record;
use crate::foundation::variant::variants;
use crate::table::system::header::Description;

record! {
    pub struct AllianceModule<'data> {
        let class: u16 = platform,
        platform: AlliancePlatform<'data>[class],
    }
}

impl<'data> Description<'data> for AllianceModule<'data> {
    const SIGNATURE: [u8; 4] = *b"TCPA";
    const REVISION: u8 = 2;
}

variants! {
    pub enum AlliancePlatform<'data> {
        Client(AllianceClient) = 0,
        Server(AllianceServer) = 1,
    }
}

record! {
    pub struct AllianceClient {
        minimum_log_length: u32,
        log_address: u64,
    }
}

record! {
    pub struct AllianceServer {
        _: 2,
        minimum_log_length: u64,
        log_address: u64,
        specification: u16,
        device: AllianceDeviceFlags,
        interrupts: AllianceInterruptFlags,
        event: u8,
        _: 3,
        interrupt: u32,
        base: GenericAddress,
        _: 4,
        configuration: GenericAddress,
        position: PeripheralPosition,
    }
}

bits! {
    pub struct AllianceDeviceFlags: u8 {
        is_peripheral: bool = 0,
        is_configured_by_bus: bool = 1,
        has_configuration_address: bool = 2,
    }
}

bits! {
    pub struct AllianceInterruptFlags: u8 {
        is_edge_triggered: bool = 0,
        is_active_low: bool = 1,
        has_event: bool = 2,
        has_interrupt: bool = 3,
    }
}
