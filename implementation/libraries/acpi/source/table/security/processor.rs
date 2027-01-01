// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The tables that locate the mailboxes of security processors: ASPT and MHSP.

use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

record! {
    pub struct SecureProcessor<'data> {
        let count: u32 = structures,
        structures: List<'data, SecureProcessorStructure<'data>>[count ..],
    }
}

impl<'data> Description<'data> for SecureProcessor<'data> {
    const SIGNATURE: [u8; 4] = *b"ASPT";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum SecureProcessorStructure<'data> in Frame<u16, 0, u16> {
        Global(SecureProcessorRegisters) = 0,
        VirtualizationMailbox(VirtualizationMailbox) = 1,
        NamespaceMailbox(NamespaceMailbox) = 2,
    }
}

record! {
    pub struct SecureProcessorRegisters {
        _: 8,
        feature_address: u64,
        interrupt_enable_address: u64,
        interrupt_status_address: u64,
    }
}

record! {
    pub struct VirtualizationMailbox {
        _: 4,
        interrupt: u8,
        _: 3,
        command_address: u64,
        low_buffer_address: u64,
        high_buffer_address: u64,
    }
}

record! {
    pub struct NamespaceMailbox {
        _: 8,
        command_address: u64,
        _: 16,
    }
}

record! {
    pub struct SecurityProcessorChannels<'data> {
        protocol: u32,
        channels: List<'data, SecurityProcessorChannel>,
    }
}

impl<'data> Description<'data> for SecurityProcessorChannels<'data> {
    const SIGNATURE: [u8; 4] = *b"MHSP";
    const REVISION: u8 = 1;
}

record! {
    pub struct SecurityProcessorChannel {
        address: u64,
        request_doorbell_address: u64,
        reply_doorbell_address: u64,
        length: u32,
        interrupt: u32,
        parameters: [u32; 2],
    }
}
