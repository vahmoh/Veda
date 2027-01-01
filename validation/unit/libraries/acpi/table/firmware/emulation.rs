// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the tables that hypervisors write.

use acpi::foundation::list::List;
use acpi::foundation::text::Text;
use acpi::table::firmware::emulation::{
    EmulatedDeviceFlags, EmulatedDevices, HiddenDevices, HypervisorEnvironment,
    HypervisorInterruptFlags,
};

use crate::{assert_table, seal, wire};

#[test]
fn emulated_devices_are_better_than_real_ones() {
    let expected = EmulatedDevices {
        flags: EmulatedDeviceFlags {
            clock_needs_no_acknowledgement: false,
            timer_needs_one_read: true,
        },
    };
    assert_table(&expected, &seal(*b"WAET", 1, &[2, 0, 0, 0]));
}

#[test]
fn devices_can_be_hidden() {
    let paths = [Text::from("\\_SB.COM1"), Text::from("\\_SB.COM2")];
    let expected = HiddenDevices {
        hides_console: true,
        paths: List::new(&paths),
    };
    let content = wire![1_u8, b"\\_SB.COM1\0\\_SB.COM2\0"];
    assert_table(&expected, &seal(*b"STAO", 1, &content));
}

#[test]
fn guests_find_their_hypervisor() {
    let expected = HypervisorEnvironment {
        grant_table_address: 1,
        grant_table_length: 2,
        interrupt: 31,
        flags: HypervisorInterruptFlags {
            is_edge_triggered: false,
            is_active_low: true,
        },
    };
    let content = wire![1_u64, 2_u64, 31_u32, 2_u8];
    assert_table(&expected, &seal(*b"XENV", 1, &content));
}
