// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::amd64::acpi`.

use acpi::NoMemory;
use acpi::aml::Namespace;
use acpi::device;
use acpi::name::Path;
use acpi::resource::Resource;

use super::*;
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
    let dsdt = (u64::from_le_bytes(t[96 + 140..96 + 148].try_into().unwrap()) - at) as usize;
    let len = u32::from_le_bytes(t[dsdt + 4..dsdt + 8].try_into().unwrap()) as usize;
    let mut ns = Namespace::new();
    ns.load(&t[dsdt + 36..dsdt + len], &NoMemory).unwrap();
    let path = |p| Path::parse(p).unwrap();
    let keyboard = device::resources(&ns, &path("\\_SB.PS2K"), &NoMemory).unwrap();
    assert_eq!(keyboard[..2], [Resource::Io { base: 0x60, length: 1 }, Resource::Io { base: 0x64, length: 1 }]);
    assert!(matches!(&keyboard[2], Resource::Irq { irqs, edge: true, .. } if irqs == &[1]));
    assert!(device::identify(&ns, &path("\\_SB.PS2M"), &NoMemory).is("PNP0F13"));
    // Without the controller, the flags say so.
    let flags = platform(false).boot_flags.map(|(_, f)| f);
    assert_eq!(flags, Some(BOOT_VGA_NOT_PRESENT | BOOT_CMOS_RTC_NOT_PRESENT));
}
