// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The trusted platform module table (TPM2), which tells how to talk to a version 2 chip.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;
use crate::foundation::variant::variants;
use crate::table::system::header::Description;

record! {
    pub struct PlatformModule<'data> {
        class: PlatformClass,
        _: 2,
        control_address: u64,
        let method: u32 = start,
        start: StartMethod<'data>[method filling 12 before 12],
        log: Option<ModuleLog>,
    }
}

impl<'data> Description<'data> for PlatformModule<'data> {
    const SIGNATURE: [u8; 4] = *b"TPM2";
    const REVISION: u8 = 4;
}

enumeration! {
    pub enum PlatformClass: u16 {
        Client = 0,
        Server = 1,
    }
}

variants! {
    pub enum StartMethod<'data> {
        NotAllowed(()) = 0,
        Method(()) = 2,
        MemoryMapped(()) = 6,
        CommandBuffer(()) = 7,
        CommandBufferWithMethod(()) = 8,
        SecureMonitor(SecureMonitorStart) = 11,
        InterIntegratedCircuit(()) = 12,
        SecurityProcessor(SecurityProcessorStart) = 13,
        FirmwareFramework(FirmwareFrameworkStart) = 15,
    }
}

record! {
    pub struct SecureMonitorStart {
        interrupt: u32,
        interrupt_flags: SecureMonitorInterruptFlags,
        operation_flags: SecureMonitorOperationFlags,
        _: 2,
        function: u32,
    }
}

bits! {
    pub struct SecureMonitorInterruptFlags: u8 {
        is_supported: bool = 0,
    }
}

bits! {
    pub struct SecureMonitorOperationFlags: u8 {
        can_idle: bool = 0,
    }
}

record! {
    pub struct SecurityProcessorStart {
        start_address: u64,
        reply_address: u64,
    }
}

record! {
    pub struct FirmwareFrameworkStart {
        flags: u8,
        attributes: u8,
        partition: u16,
    }
}

record! {
    pub struct ModuleLog {
        minimum_length: u32,
        address: u64,
    }
}
