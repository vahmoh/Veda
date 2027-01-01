// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the ACPI tables (`crate::acpi`) say of the PC a guest has: its
//! keyboard controller (the i8042), where the guest has it, with the ports
//! and lines a PC's is at; and the IA-PC boot architecture's flags in the
//! FADT: whether there is a keyboard controller, and that there is no VGA
//! and no CMOS clock.

use alloc::vec::Vec;

use acpi::bytecode::operation::Operation;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::interrupt::{Interrupts, Polarity, Signaling, Trigger};
use acpi::resource::range::{PortDecoding, PortForm, PortRange};
use acpi::resource::template::Template;

use crate::acpi::{Platform, define, id, name};

/// The PC's keyboard controller: its data port, its status and command
/// port, and the keyboard's and the mouse's interrupt lines (GSIs).
pub const I8042_DATA: u16 = 0x60;
pub const I8042_COMMAND: u16 = 0x64;
pub const KEYBOARD_GSI: u32 = 1;
pub const MOUSE_GSI: u32 = 12;

/// Where the FADT has its IA-PC boot architecture flags, and three of them.
const IAPC_BOOT_ARCH: usize = 109;
const BOOT_8042: u16 = 1 << 1;
const BOOT_VGA_NOT_PRESENT: u16 = 1 << 2;
const BOOT_CMOS_RTC_NOT_PRESENT: u16 = 1 << 5;

/// What the tables say of the PC a guest has, with the keyboard
/// controller if `i8042`.
pub fn platform(i8042: bool) -> Platform {
    let mut devices = Vec::new();
    if i8042 {
        let keyboard = [port(I8042_DATA), port(I8042_COMMAND), line(KEYBOARD_GSI)];
        let mouse = [line(MOUSE_GSI)];
        devices = define((
            Operation::Device.of(("PS2K", (name("_HID", id("PNP0303")), name("_CRS", Template::new(&keyboard))))),
            Operation::Device.of(("PS2M", (name("_HID", id("PNP0F13")), name("_CRS", Template::new(&mouse))))),
        ));
    }
    let flags = BOOT_VGA_NOT_PRESENT | BOOT_CMOS_RTC_NOT_PRESENT | if i8042 { BOOT_8042 } else { 0 };
    Platform { devices, boot_flags: Some((IAPC_BOOT_ARCH, flags)) }
}

/// `IO (Decode16, port, port, 1, 1)`.
fn port(port: u16) -> Descriptor<'static> {
    Descriptor::Ports(PortRange {
        form: PortForm::Relocatable,
        decoding: PortDecoding::Bits16,
        minimum: port,
        maximum: port,
        alignment: 1,
        length: 1,
    })
}

/// `IRQNoFlags () { line }`: an ISA interrupt (an edge, active high).
fn line(line: u32) -> Descriptor<'static> {
    let signaling = Signaling { trigger: Trigger::Edge, polarity: Polarity::ActiveHigh, ..Signaling::default() };
    Descriptor::Interrupts(Interrupts { lines: 1 << line, signaling, is_brief: true })
}

#[cfg(test)]
#[path = "../../../../../../validation/unit/libraries/hv/architectures/amd64/acpi/tests.rs"]
mod tests;
