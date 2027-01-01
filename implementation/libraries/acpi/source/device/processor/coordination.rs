// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Coordination: which processors change their states together and who keeps them in step.

use crate::foundation::bits::enumeration;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::package;

enumeration! {
    pub enum Coordination: u32 {
        EverySibling = 0xFC,
        AnySibling = 0xFD,
        Hardware = 0xFE,
    }
}

package! {
    pub struct SharedDomain {
        _: u8 = 5,
        _: u8 = 0,
        domain: u32,
        coordination: Coordination,
        processor_count: u32,
    }
}

package! {
    pub struct SharedIdleDomain {
        _: u8 = 6,
        _: u8 = 0,
        domain: u32,
        coordination: Coordination,
        processor_count: u32,
        state_index: u32,
    }
}

interface! {
    Device {
        performance_domain<'machine>() -> Sequence<'machine, SharedDomain> = b"_PSD",
        throttling_domain<'machine>() -> Sequence<'machine, SharedDomain> = b"_TSD",
        idle_domains<'machine>() -> Sequence<'machine, SharedIdleDomain> = b"_CSD",
        clock_domain() -> u32 = b"_CDM",
        voltage_domain() -> u32 = inherited b"_VDM",
    }
}
