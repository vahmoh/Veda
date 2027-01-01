// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of coordination: shared domains of performance, throttling and idle states.

use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::processor::coordination::{Coordination, SharedDomain, SharedIdleDomain};
use acpi::machine::sequence::Sequence;

use crate::{answers, codes, declares, name};

#[test]
fn processors_share_domains() {
    let domain = SharedDomain {
        domain: 1,
        coordination: Coordination::EverySibling,
        processor_count: 8,
    };
    let idle = SharedIdleDomain {
        domain: 2,
        coordination: Coordination::AnySibling,
        processor_count: 2,
        state_index: 3,
    };
    answers! {
        Device,
        (
            name("_PSD", Package((Package((5_u8, 0_u8, 1_u8, 0xFC_u8, 8_u8)),))),
            name("_TSD", Package((5_u8, 0_u8, 1_u8, 0xFC_u8, 8_u8))),
            name("_CSD", Package((Package((6_u8, 0_u8, 2_u8, 0xFD_u8, 2_u8, 3_u8)),))),
            name("_CDM", 4_u8),
            name("_VDM", 5_u8),
        ),
        performance_domain() => Sequence::new(&[domain]),
        throttling_domain() => Sequence::new(&[domain]),
        idle_domains() => Sequence::new(&[idle]),
        clock_domain() => 4,
        voltage_domain() => 5,
    }
    declares! {
        SharedDomain: domain => Package([5_u8, 0, 1, 0xFC, 8]),
        SharedIdleDomain: idle => Package([6_u8, 0, 2, 0xFD, 2, 3]),
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        Coordination: u32 {
            EverySibling = 0xFC,
            AnySibling = 0xFD,
            Hardware = 0xFE,
        }
    }
}
