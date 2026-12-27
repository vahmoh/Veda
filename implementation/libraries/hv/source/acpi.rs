// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The platform's ACPI tables: the machine as they describe it to the
//! guest, as a PC's firmware describes a PC: hardware-reduced ACPI (no
//! fixed hardware, no SCI) and no MADT (the processors are the platform's,
//! which the guest learns of as its architecture's platform says). The
//! DSDT holds the PCI root (bus 0, the windows the BARs are in), its
//! functions and where their INTx go (`_PRT`: the GSIs the guest has,
//! level-triggered), and the devices of the architecture's machine
//! ([`Platform`]: a PC's keyboard controller, `crate::amd64::acpi`). Below a
//! function are the devices the PC's firmware describes there that the
//! guest has — a touchpad on an I2C controller, amplifiers on an SPI
//! controller — with their ids, their place on the function's bus, the
//! lines their interrupts are on, the GPIO pins they are wired to, what
//! their `_DSM` answers HID over I2C, and constant data of theirs and the
//! function's (an I2C controller's timing). Those pins are on GPIO
//! controllers of the platform's (`VEDA0001`), one for each of the PC's
//! that the pins are on, with the PC's numbers for them: the pins it has
//! (`veda,pins` in its `_DSD`), and the lines the ones that interrupt are
//! on (its `_CRS`, in the order of `veda,interrupt-pins`). The FADT has the
//! flags of the architecture's boot architecture. Tables of the PC's
//! firmware that describe a function's hardware come with it, as the
//! firmware has them (an Intel audio controller's NHLT: the links of its
//! DSP).
//!
//! The tables go where the guest's memory map has room for them
//! ([`Machine::at`]); the boot parameters say where the RSDP is.
//!
//! What the PC's firmware describes comes from the device manager, as text:
//! what of it the tables cannot hold (a name that is not an ACPI name, an
//! id with a NUL in it, more GPIO pins than a descriptor takes) is left out
//! of them, and said ([`describe`]).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

use acpi::asm::{
    DEVICE_PROPERTIES, OEM_ID, cat, checksum, device, dsm, dword_memory, eisa, i2c_descriptor, int, interrupt_of, name,
    package, qword_memory, resource_template, scope, spi_descriptor_of, string, table, try_device,
    try_gpio_descriptor_of, try_name, try_string, word_bus_number,
};
use acpi::resource::Spi;
use acpi::tables::HEADER_LEN as HEADER;

/// A GPIO connection, as [`Resource::Gpio`] holds it.
pub use acpi::resource::Gpio;

/// A PCI function as the guest has it.
#[derive(Debug, Clone)]
pub struct Function {
    /// Where on the guest's bus 0: device << 3 | function.
    pub devfn: u8,
    /// Its INTx, if the guest has the line: the pin (1 for INTA# to 4)
    /// and the GSI.
    pub intx: Option<(u8, u32)>,
    /// Constant objects of its own the firmware gives its driver (an I2C
    /// controller's timing, `FMCN`...): names and AML terms.
    pub data: Vec<(String, Vec<u8>)>,
    /// The devices the firmware describes below it that the guest has.
    pub children: Vec<Child>,
}

/// A device the PC's firmware describes below a function: on the bus it
/// controls.
#[derive(Debug, Clone)]
pub struct Child {
    /// Its name, the firmware's (`TPD0`).
    pub name: String,
    pub hid: Option<String>,
    pub cids: Vec<String>,
    pub uid: Option<String>,
    pub sub: Option<String>,
    pub resources: Vec<Resource>,
    /// What its `_DSM` answers HID over I2C: its HID descriptor's address.
    pub hid_descriptor: Option<u16>,
    /// Constant objects (`_DSD`): names and AML terms.
    pub data: Vec<(String, Vec<u8>)>,
}

/// A resource of a described device, as the guest has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resource {
    /// Its address on its function's I2C bus.
    I2c { address: u16, speed_hz: u32, ten_bit: bool },
    /// Its connection to its function's SPI bus.
    Spi { chip_select: u16, speed_hz: u32, bits: u8, cpol: bool, cpha: bool, cs_active_high: bool, three_wire: bool },
    /// An interrupt line the guest has (a GSI).
    Interrupt { gsi: u32, edge: bool, active_low: bool, shared: bool, wake: bool },
    /// GPIO pins it is wired to, on a controller of the guest's
    /// (`controller`: its path, `\_SB.GPI0`), by the PC's numbers.
    Gpio(Gpio),
}

/// The hardware id of the platform's GPIO controllers.
pub const GPIO_CONTROLLER: &str = "VEDA0001";

/// A GPIO controller of the guest's: the pins of one of the PC's that its
/// devices are wired to, by the PC's numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpioController {
    /// Its name in `\_SB` (the PC's controller's, `GPI0`).
    pub name: String,
    /// Its number for [`crate::platform::hypercall::GPIO`] (its `_UID`).
    pub uid: u32,
    /// Its pins, in order.
    pub pins: Vec<u16>,
    /// The pins that interrupt, and the lines they do on.
    pub interrupts: Vec<GpioInterrupt>,
}

/// A GPIO pin's interrupt: the line (a GSI the platform makes), as the
/// pin's connection describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpioInterrupt {
    pub pin: u16,
    pub gsi: u32,
    pub edge: bool,
    pub active_low: bool,
}

/// HID over I2C's `_DSM` (function 1: the HID descriptor's address).
pub use acpi::asm::HID_OVER_I2C;

/// The bytes `ToUUID` makes of a UUID's text.
pub use acpi::asm::uuid;

/// What the architecture's machine adds to the tables.
#[derive(Debug, Clone, Default)]
pub struct Platform {
    /// The definitions of its own devices, in `\_SB` (AML).
    pub devices: Vec<u8>,
    /// Its boot architecture's flags in the FADT: where they are, and
    /// their value.
    pub boot_flags: Option<(usize, u16)>,
}

/// What the tables describe.
pub struct Machine<'a> {
    pub functions: &'a [Function],
    pub gpio: &'a [GpioController],
    /// What the architecture's machine adds.
    pub platform: &'a Platform,
    /// Where the tables go in the guest's memory, the RSDP first.
    pub at: u64,
    /// Where the functions' BARs are, below and above 4 GiB.
    pub pci_low: Range<u64>,
    pub pci_high: Range<u64>,
    /// Tables of the PC's firmware that describe the functions' hardware,
    /// whole ([`is_table`]).
    pub firmware_tables: &'a [Vec<u8>],
}

const OEM_TABLE_ID: &[u8; 8] = b"DRIVERVM";
/// The FADT of ACPI 6.5, whole.
const FADT_LENGTH: usize = 276;

/// FADT flags: hardware-reduced ACPI.
const HW_REDUCED_ACPI: u32 = 1 << 20;

/// The tables, and what they leave out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description {
    /// The tables, to be written at [`Machine::at`].
    pub tables: Vec<u8>,
    /// What of the machine they leave out, as it cannot be described: for
    /// the monitor to say.
    pub left_out: Vec<String>,
}

/// The tables, to be written at [`Machine::at`]: the RSDP, the XSDT, the
/// FADT, the DSDT and the firmware's, one after the other, each at a
/// multiple of 16; and what of the machine they leave out.
pub fn describe(m: &Machine) -> Description {
    let mut left_out = Vec::new();
    let xsdt_at = m.at + 48;
    let xsdt_length = HEADER + 8 * (1 + m.firmware_tables.len());
    let fadt_at = (xsdt_at + xsdt_length as u64).next_multiple_of(16);
    let dsdt_at = (fadt_at + FADT_LENGTH as u64).next_multiple_of(16);
    let dsdt = table(b"DSDT", 2, OEM_TABLE_ID, &dsdt(m, &mut left_out));
    let mut end = dsdt_at + dsdt.len() as u64;
    let firmware_at: Vec<u64> = m
        .firmware_tables
        .iter()
        .map(|t| {
            let at = end.next_multiple_of(16);
            end = at + t.len() as u64;
            at
        })
        .collect();
    let listed: Vec<u8> =
        core::iter::once(fadt_at).chain(firmware_at.iter().copied()).flat_map(u64::to_le_bytes).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&rsdp(xsdt_at));
    out.resize((xsdt_at - m.at) as usize, 0);
    out.extend_from_slice(&table(b"XSDT", 1, OEM_TABLE_ID, &listed));
    out.resize((fadt_at - m.at) as usize, 0);
    out.extend_from_slice(&table(b"FACP", 6, OEM_TABLE_ID, &fadt(m, dsdt_at)));
    out.resize((dsdt_at - m.at) as usize, 0);
    out.extend_from_slice(&dsdt);
    for (t, at) in m.firmware_tables.iter().zip(firmware_at) {
        out.resize((at - m.at) as usize, 0);
        out.extend_from_slice(t);
    }
    Description { tables: out, left_out }
}

/// Whether `bytes` are a whole table, as one of the firmware's must be to
/// go in the guest's: the length its header gives, and adding up to zero.
pub fn is_table(bytes: &[u8]) -> bool {
    bytes.len() >= HEADER
        && u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize == bytes.len()
        && checksum(bytes) == 0
}

/// The RSDP of ACPI 2.0 and later, which points to the XSDT.
fn rsdp(xsdt_at: u64) -> [u8; 36] {
    let mut r = [0u8; 36];
    r[..8].copy_from_slice(b"RSD PTR ");
    r[9..15].copy_from_slice(OEM_ID);
    r[15] = 2;
    r[20..24].copy_from_slice(&36u32.to_le_bytes());
    r[24..32].copy_from_slice(&xsdt_at.to_le_bytes());
    r[8] = checksum(&r[..20]);
    r[32] = checksum(&r);
    r
}

/// The FADT after its header.
fn fadt(m: &Machine, dsdt_at: u64) -> Vec<u8> {
    let mut f = [0u8; FADT_LENGTH];
    // The DSDT, below 4 GiB, at both of its addresses.
    f[40..44].copy_from_slice(&(dsdt_at as u32).to_le_bytes());
    if let Some((at, flags)) = m.platform.boot_flags {
        f[at..at + 2].copy_from_slice(&flags.to_le_bytes());
    }
    f[112..116].copy_from_slice(&HW_REDUCED_ACPI.to_le_bytes());
    // ACPI 6.5.
    f[131] = 5;
    f[140..148].copy_from_slice(&dsdt_at.to_le_bytes());
    f[268..276].copy_from_slice(b"VedaVeda");
    f[HEADER..].to_vec()
}

/// The DSDT's definitions; what cannot be described goes to `left_out`.
fn dsdt(m: &Machine, left_out: &mut Vec<String>) -> Vec<u8> {
    let mut sb = pci_root(m, left_out);
    for c in m.gpio {
        match gpio_controller(c) {
            Some(d) => sb.extend_from_slice(&d),
            None => left_out.push(format!("the GPIO controller {:?}: its name is no ACPI name", c.name)),
        }
    }
    sb.extend_from_slice(&m.platform.devices);
    scope("\\_SB", &sb)
}

/// Whether `text` is a name a device or an object of one can have: one
/// segment.
fn is_name(text: &str) -> bool {
    acpi::name::seg(text).is_some()
}

/// The PCI root: bus 0, the windows the BARs are in, the functions and
/// where their INTx go.
fn pci_root(m: &Machine, left_out: &mut Vec<String>) -> Vec<u8> {
    let crs = cat(&[
        &word_bus_number(0, 0),
        &dword_memory(m.pci_low.start as u32, (m.pci_low.end - 1) as u32),
        &qword_memory(m.pci_high.start, m.pci_high.end - 1),
    ]);
    let mut body = cat(&[
        &name("_HID", &eisa("PNP0A03")),
        &name("_UID", &int(0)),
        &name("_SEG", &int(0)),
        &name("_BBN", &int(0)),
        &name("_CRS", &resource_template(&crs)),
    ]);
    let routes: Vec<Vec<u8>> = m
        .functions
        .iter()
        .filter_map(|f| {
            let (pin, gsi) = f.intx?;
            if !(1..=4).contains(&pin) {
                let (slot, function) = (f.devfn >> 3, f.devfn & 7);
                left_out.push(format!("00:{slot:02x}.{function}'s INTx: pin {pin} is none of INTA# to INTD#"));
                return None;
            }
            let all_functions = (f.devfn as u64 >> 3) << 16 | 0xFFFF;
            Some(package(&[int(all_functions), int(pin as u64 - 1), int(0), int(gsi as u64)]))
        })
        .collect();
    if !routes.is_empty() {
        body.extend_from_slice(&name("_PRT", &package(&routes)));
    }
    for f in m.functions {
        let path = format!("\\_SB.PCI0.{}", function_name(f.devfn));
        let address = (f.devfn as u64 >> 3) << 16 | (f.devfn as u64 & 7);
        let mut fd = name("_ADR", &int(address));
        data(&mut fd, &f.data, &path, left_out);
        for c in &f.children {
            match child(c, &path, left_out) {
                Some(d) => fd.extend_from_slice(&d),
                None => left_out.push(format!("a device below {path}: {:?} is no ACPI name", c.name)),
            }
        }
        body.extend_from_slice(&device(&function_name(f.devfn), &fd));
    }
    device("PCI0", &body)
}

/// Constant objects (`name`, AML term) of the device at `path`, added to
/// `body` as names of its, but those whose name is no ACPI name.
fn data(body: &mut Vec<u8>, data: &[(String, Vec<u8>)], path: &str, left_out: &mut Vec<String>) {
    for (n, value) in data {
        match try_name(n, value).filter(|_| is_name(n)) {
            Some(d) => body.extend_from_slice(&d),
            None => left_out.push(format!("{path}'s data {n:?}: no ACPI name")),
        }
    }
}

/// A GPIO controller of the platform's: `None` if its name is no ACPI
/// name.
fn gpio_controller(c: &GpioController) -> Option<Vec<u8>> {
    if !is_name(&c.name) {
        return None;
    }
    let lines: Vec<u8> =
        c.interrupts.iter().flat_map(|i| interrupt_of(i.gsi, i.edge, i.active_low, false, false)).collect();
    let numbers = |pins: &mut dyn Iterator<Item = u16>| package(&pins.map(|p| int(p as u64)).collect::<Vec<_>>());
    let properties = package(&[
        package(&[string("veda,pins"), numbers(&mut c.pins.iter().copied())]),
        package(&[string("veda,interrupt-pins"), numbers(&mut c.interrupts.iter().map(|i| i.pin))]),
    ]);
    let dsd = package(&[acpi::asm::buffer(&uuid(DEVICE_PROPERTIES).unwrap_or_default()), properties]);
    try_device(
        &c.name,
        &cat(&[
            &name("_HID", &string(GPIO_CONTROLLER)),
            &name("_UID", &int(c.uid as u64)),
            &name("_CRS", &resource_template(&lines)),
            &name("_DSD", &dsd),
        ]),
    )
}

/// The name of the device of function `devfn` (`S18` for 00:03.0).
fn function_name(devfn: u8) -> String {
    format!("S{:02X}", devfn)
}

/// An id: compressed when it is an EISA one (`PNP0C50`), else a string;
/// `None` if it has a NUL, which no AML string can hold.
fn id(text: &str) -> Option<Vec<u8>> {
    let b = text.as_bytes();
    let eisa_form =
        b.len() == 7 && b[..3].iter().all(u8::is_ascii_uppercase) && b[3..].iter().all(u8::is_ascii_hexdigit);
    if eisa_form { Some(eisa(text)) } else { try_string(text) }
}

/// A described device below the function at `parent`: `None` if its name
/// is no ACPI name. What of it cannot be described goes to `left_out`.
fn child(c: &Child, parent: &str, left_out: &mut Vec<String>) -> Option<Vec<u8>> {
    if !is_name(&c.name) {
        return None;
    }
    let path = format!("{parent}.{}", c.name);
    let mut say = |what: &str| left_out.push(format!("{path}: {what} cannot be described"));
    let mut body = Vec::new();
    if let Some(hid) = &c.hid {
        match id(hid) {
            Some(v) => body.extend_from_slice(&name("_HID", &v)),
            None => say(&format!("its _HID {hid:?}")),
        }
    }
    let mut cids = Vec::new();
    for cid in &c.cids {
        match id(cid) {
            Some(v) => cids.push(v),
            None => say(&format!("its _CID {cid:?}")),
        }
    }
    match cids.as_slice() {
        [] => {}
        [one] => body.extend_from_slice(&name("_CID", one)),
        many => body.extend_from_slice(&name("_CID", &package(many))),
    }
    if let Some(uid) = &c.uid {
        match uid.parse::<u64>().map(int).ok().or_else(|| try_string(uid)) {
            Some(v) => body.extend_from_slice(&name("_UID", &v)),
            None => say(&format!("its _UID {uid:?}")),
        }
    }
    if let Some(sub) = &c.sub {
        match try_string(sub) {
            Some(v) => body.extend_from_slice(&name("_SUB", &v)),
            None => say(&format!("its _SUB {sub:?}")),
        }
    }
    let mut descriptors = Vec::new();
    for r in &c.resources {
        match r {
            &Resource::I2c { address, speed_hz, ten_bit } => {
                descriptors.extend(i2c_descriptor(address, speed_hz, ten_bit, parent));
            }
            &Resource::Spi { chip_select, speed_hz, bits, cpol, cpha, cs_active_high, three_wire } => {
                let controller = parent.into();
                let spi = Spi { controller, chip_select, speed_hz, bits, cpol, cpha, cs_active_high, three_wire };
                descriptors.extend(spi_descriptor_of(&spi));
            }
            &Resource::Interrupt { gsi, edge, active_low, shared, wake } => {
                descriptors.extend(interrupt_of(gsi, edge, active_low, shared, wake));
            }
            Resource::Gpio(g) => match try_gpio_descriptor_of(g) {
                Some(d) => descriptors.extend(d),
                None => say(&format!("its GPIO connection to {:?}", g.controller)),
            },
        }
    }
    body.extend_from_slice(&name("_CRS", &resource_template(&descriptors)));
    if let (Some(address), Some(hid)) = (c.hid_descriptor, uuid(HID_OVER_I2C)) {
        body.extend_from_slice(&dsm(&hid, 1, &int(address as u64)));
    }
    data(&mut body, &c.data, &path, left_out);
    try_device(&c.name, &body)
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/hv/acpi/tests.rs"]
mod tests;
