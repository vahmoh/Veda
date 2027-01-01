// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the Arm performance monitoring unit table.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::table::processor::performance::{
    MonitorFlags, MonitorKind, OverflowFlags, PerformanceMonitor, PerformanceMonitors,
};
use acpi::table::system::header::Table;

use crate::{assert_table, codes, seal, wire};

fn node(length: u16) -> Vec<u8> {
    wire![
        length,
        [5_u8, 4],
        1_u32,
        2_u64,
        3_u32,
        4_u64,
        5_u64,
        6_u32,
        0_u32,
        3_u32,
        7_u32,
        8_u32,
    ]
}

#[test]
fn monitors_carry_their_own_length() {
    let monitors = [PerformanceMonitor {
        flags: MonitorFlags {
            has_second_page: true,
            is_affine_to_container: false,
            has_wide_atomics: true,
        },
        kind: MonitorKind::Cache,
        identifier: 1,
        primary_instance: 2,
        secondary_instance: 3,
        first_page: 4,
        second_page: 5,
        overflow_interrupt: 6,
        overflow_flags: OverflowFlags {
            is_edge_triggered: true,
            is_message_signaled: true,
        },
        processor_affinity: 7,
        implementation: 8,
    }; 2];
    let expected = PerformanceMonitors {
        monitors: List::new(&monitors),
    };
    let content = wire![node(56), node(56)];
    assert_table(&expected, &seal(*b"APMT", 0, &content));
    let longer = wire![node(60), 0xFFFF_FFFF_u32, node(56)];
    let bytes = seal(*b"APMT", 0, &longer);
    let table = Table::<PerformanceMonitors<'_>>::parse(&bytes).unwrap();
    assert_eq!(table.content, expected);
}

#[test]
fn a_length_without_progress_ends_the_list() {
    let bytes = seal(*b"APMT", 0, &node(1));
    let table = Table::<PerformanceMonitors<'_>>::parse(&bytes).unwrap();
    let mut monitors = table.content.monitors.iter();
    let error = Error::InvalidStructure { position: 36 };
    assert_eq!(monitors.next(), Some(Err(error)));
    assert_eq!(monitors.next(), None);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        MonitorKind: u8 {
            MemoryController = 0,
            MemoryManagementUnit = 1,
            ExpressRootComplex = 2,
            NamespaceDevice = 3,
            Cache = 4,
        }
    }
}
