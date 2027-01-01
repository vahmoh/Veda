// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! ACPI tables that tests add to QEMU's (`-acpitable`), describing what a
//! PC's firmware does and QEMU's does not, for the driver VM to pass on:
//! devices on QEMU's PC, named as its firmware names them, on its I/O
//! APIC's lines.

use acpi::Program;
use acpi::foundation::writer::Writer;

/// The tables [`table`] makes.
pub const NAMES: &[&str] = &["touchpad", "gpio", "nhlt"];

/// An SSDT with a HID-over-I2C device (as a laptop's touchpad is described,
/// on GSI 10, active high, since nothing drives that input of QEMU's I/O
/// APIC) below QEMU's virtio GPU at 00:10.0 (the firmware's
/// `\_SB.PCI0.S80`), on its "bus".
const TOUCHPAD: &str = r#"DefinitionBlock ("", "SSDT", 2, "VEDA", "TESTSSDT", 1) {
    External (\_SB.PCI0.S80, DeviceObj)
    Device (\_SB.PCI0.S80.TPD0) {
        Name (_HID, "VTST0001")
        Name (_CID, "PNP0C50")
        Name (_UID, One)
        Name (_CRS, ResourceTemplate () {
            I2cSerialBusV2 (0x15, ControllerInitiated, 400000, AddressingMode7Bit, "\\_SB.PCI0.S80")
            Interrupt (ResourceConsumer, Level, ActiveHigh, Exclusive) { 10 }
        })
        Method (_DSM, 4) {
            If (Arg0 == ToUUID ("3cdff6f7-4267-4555-ad05-b30a3d8938de")) {
                If (Arg2 == 0) { Return (Buffer () { 0x03 }) }
                // Where its HID descriptor is.
                If (Arg2 == 1) { Return (0x20) }
            }
            Return (Buffer () { 0x00 })
        }
    }
}"#;

/// An SSDT with one of the device manager's simulated GPIO controllers, and
/// a device below QEMU's virtio GPU wired to three of its pins: 0 an
/// output, 1 an input that interrupts on both edges, 3 an input.
const GPIO: &str = r#"DefinitionBlock ("", "SSDT", 2, "VEDA", "TESTSSDT", 1) {
    External (\_SB.PCI0.S80, DeviceObj)
    Device (\_SB.TGPI) {
        Name (_HID, "VTST0002")
        Name (_UID, Zero)
    }
    Device (\_SB.PCI0.S80.GPT0) {
        Name (_HID, "VTST0003")
        Name (_CRS, ResourceTemplate () {
            GpioIo (Exclusive, PullNone, 0, 0, IoRestrictionOutputOnly, "\\_SB.TGPI") { 0 }
            GpioIo (Exclusive, PullNone, 0, 0, IoRestrictionInputOnly, "\\_SB.TGPI") { 1 }
            GpioInt (Edge, ActiveBoth, Exclusive, PullNone, 0, "\\_SB.TGPI") { 1 }
            GpioIo (Exclusive, PullNone, 0, 0, IoRestrictionInputOnly, "\\_SB.TGPI") { 3 }
        })
    }
}"#;

/// An NHLT (an Intel audio DSP's links), with none.
const NHLT: &[u8] = b"NHLT\x25\0\0\0\0\xADVEDA  TESTNHLT\x01\0\0\0VEDA\x01\0\0\0\0";

/// The table `name` stands for: `touchpad` ([`TOUCHPAD`]), `gpio`
/// ([`GPIO`]) or `nhlt` ([`NHLT`]).
pub fn table(name: &str) -> Option<Vec<u8>> {
    match name {
        "touchpad" => Some(compile(TOUCHPAD)),
        "gpio" => Some(compile(GPIO)),
        "nhlt" => Some(NHLT.to_vec()),
        _ => None,
    }
}

/// The table that `source` is in ASL.
fn compile(source: &str) -> Vec<u8> {
    let mut memory = vec![0; 1 << 20];
    let program = Program::parse(source, &(), &mut memory).expect("valid ASL");
    let block = program.blocks().next().expect("a definition block");
    let mut table = vec![0; block.length()];
    block.encode(&mut Writer::new(&mut table)).expect("a table of that length");
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every table is a whole one (its length, its checksum), as the
    /// driver VM takes a firmware's table only whole; the NHLT keeps the
    /// name its script finds in Linux's log.
    #[test]
    fn the_tables_are_whole() {
        for name in NAMES {
            let table = table(name).unwrap_or_else(|| panic!("no table {name}"));
            assert!(hv::acpi::is_table(&table), "{name}");
        }
        let nhlt = table("nhlt").unwrap();
        assert_eq!((&nhlt[..4], &nhlt[16..24], nhlt.len()), (&b"NHLT"[..], &b"TESTNHLT"[..], 37));
        assert_eq!(table("battery"), None);
    }
}
