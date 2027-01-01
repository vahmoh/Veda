// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::amd64::acpi`.

use super::*;
use crate::acpi::tests::Guest;
use crate::acpi::{Machine, describe};

#[test]
fn a_pcs_keyboard_controller() {
    let at = super::super::memory::ACPI_AT;
    let pc = platform(true);
    let m = Machine {
        functions: &[],
        gpio: &[],
        platform: &pc,
        at,
        pci_low: 0xC000_0000..0xFEC0_0000,
        pci_high: 0..1,
        firmware_tables: &[],
    };
    let t = describe(&m).tables;
    assert!(t.len() <= super::super::memory::ACPI_ROOM);
    // The FADT's boot architecture flags.
    assert_eq!(&t[96..100], b"FACP");
    let flags = u16::from_le_bytes([t[96 + IAPC_BOOT_ARCH], t[96 + IAPC_BOOT_ARCH + 1]]);
    assert_eq!(flags, BOOT_8042 | BOOT_VGA_NOT_PRESENT | BOOT_CMOS_RTC_NOT_PRESENT);
    // What an OS finds in the DSDT.
    let mut guest = Guest::new(&t, at);
    assert_eq!(guest.ids("\\_SB.PS2K"), ["PNP0303"]);
    let keyboard = guest.resources("\\_SB.PS2K");
    let [Descriptor::Ports(data), Descriptor::Ports(command), Descriptor::Interrupts(line)] = keyboard[..] else {
        panic!("{keyboard:?}")
    };
    assert_eq!([data, command].map(|p| (p.minimum, p.maximum, p.length)), [(0x60, 0x60, 1), (0x64, 0x64, 1)]);
    assert_eq!((line.lines, line.signaling.trigger), (1 << 1, Trigger::Edge));
    assert_eq!(guest.ids("\\_SB.PS2M"), ["PNP0F13"]);
    assert!(matches!(guest.resources("\\_SB.PS2M")[..], [Descriptor::Interrupts(Interrupts { lines: 0x1000, .. })]));
    // Without the controller, the flags say so.
    let flags = platform(false).boot_flags.map(|(_, f)| f);
    assert_eq!(flags, Some(BOOT_VGA_NOT_PRESENT | BOOT_CMOS_RTC_NOT_PRESENT));
}
