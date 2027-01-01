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
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;

use acpi::Object;
use acpi::bytecode::assembly::{Buffer, Package, Term};
use acpi::bytecode::operation::{Argument, Operation};
use acpi::bytecode::token::Token;
use acpi::device::configuration::property::PropertySection;
use acpi::foundation::checksum::complement as checksum;
use acpi::foundation::identifier::{CompressedIdentifier, UniversallyUniqueIdentifier};
use acpi::foundation::list::List;
use acpi::foundation::name::Segment;
use acpi::foundation::writer::Writer;
use acpi::resource::address::{AddressRange, MemoryAttributes, RangeForm, RangeKind};
use acpi::resource::descriptor::Descriptor;
use acpi::resource::interrupt::{ExtendedInterrupts, Polarity, Signaling, Trigger};
use acpi::resource::pin::{PinConnection, PinMode, PinUsage};
use acpi::resource::serial::{
    Addressing, ClockPhase, ClockPolarity, InterIntegratedCircuit, PeripheralInterface, PeripheralTiming, SerialBus,
    SerialFlags, SerialProtocol, SerialTarget, Wiring,
};
use acpi::resource::source::Source;
use acpi::resource::template::Template;
use acpi::table::system::header::HEADER_LENGTH as HEADER;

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

/// A GPIO connection (`GpioIo` or `GpioInt`), as [`Resource::Gpio`] holds
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpio {
    /// Whether it is an interrupt's (`GpioInt`).
    pub interrupt: bool,
    pub pins: Vec<u16>,
    /// Its controller's path.
    pub controller: String,
    /// 0 as the firmware set it, 1 up, 2 down, 3 none.
    pub pull: u8,
    /// `GpioIo`'s: 0 none, 1 input only, 2 output only, 3 as the firmware
    /// left it.
    pub restriction: u8,
    /// `GpioInt`'s: on an edge, or while the pin is at a level.
    pub edge: bool,
    /// `GpioInt`'s: 0 active high, 1 active low, 2 both.
    pub polarity: u8,
    pub shared: bool,
    pub wake: bool,
    /// How long the pin has to be steady, in hundredths of a millisecond.
    pub debounce: u16,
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
pub const HID_OVER_I2C: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x3CDF_F6F7_4267_4555_AD05_B30A_3D89_38DE);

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

const OEM_ID: &[u8; 6] = b"VEDA  ";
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
    let dsdt = table(b"DSDT", 2, &dsdt(m, &mut left_out));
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
    out.extend_from_slice(&table(b"XSDT", 1, &listed));
    out.resize((fadt_at - m.at) as usize, 0);
    out.extend_from_slice(&table(b"FACP", 6, &fadt(m, dsdt_at)));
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

/// A whole table: its header, then `body`.
fn table(signature: &[u8; 4], revision: u8, body: &[u8]) -> Vec<u8> {
    let mut t = Vec::with_capacity(HEADER + body.len());
    t.extend_from_slice(signature);
    t.extend_from_slice(&((HEADER + body.len()) as u32).to_le_bytes());
    t.extend_from_slice(&[revision, 0]);
    t.extend_from_slice(OEM_ID);
    t.extend_from_slice(OEM_TABLE_ID);
    t.extend_from_slice(&1u32.to_le_bytes());
    t.extend_from_slice(b"VEDA");
    t.extend_from_slice(&1u32.to_le_bytes());
    t.extend_from_slice(body);
    t[9] = checksum(&t);
    t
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

/// AML that is there already, to go as it is where a term does.
struct Assembled<'a>(&'a [u8]);

impl Term for Assembled<'_> {
    fn assemble(&self, _: Argument, writer: &mut Writer<'_>) -> acpi::Result<()> {
        writer.append(self.0)
    }
}

/// The AML of `term`, a statement or several: an error if AML cannot hold
/// it (a string with a NUL in it, a device past 256 MiB).
fn assemble(term: impl Term) -> acpi::Result<Vec<u8>> {
    let mut length = Writer::measuring();
    term.assemble(Argument::Terms, &mut length)?;
    let mut aml = vec![0; length.position()];
    term.assemble(Argument::Terms, &mut Writer::new(&mut aml))?;
    Ok(aml)
}

/// The AML of `term`, a definition of the platform's own. Panics if AML
/// cannot hold it.
pub(crate) fn define(term: impl Term) -> Vec<u8> {
    assemble(term).expect("a definition AML can hold")
}

/// `Name (n, value)`.
pub(crate) fn name(n: &str, value: impl Term) -> impl Term {
    Operation::Name.of((n, value))
}

/// The DSDT's definitions; what cannot be described goes to `left_out`.
fn dsdt(m: &Machine, left_out: &mut Vec<String>) -> Vec<u8> {
    let mut sb = pci_root(m, left_out);
    for c in m.gpio {
        match gpio_controller(c) {
            Ok(d) => sb.extend(d),
            Err(_) => left_out.push(format!("the GPIO controller {:?}: its name is no ACPI name", c.name)),
        }
    }
    sb.extend_from_slice(&m.platform.devices);
    define(Operation::Scope.of(("\\_SB", Assembled(&sb))))
}

/// The PCI root: bus 0, the windows the BARs are in, the functions and
/// where their INTx go.
fn pci_root(m: &Machine, left_out: &mut Vec<String>) -> Vec<u8> {
    let memory = RangeKind::Memory(MemoryAttributes { is_writable: true, ..MemoryAttributes::default() });
    let windows = [
        window(RangeForm::Word, RangeKind::BusNumbers, &(0..1)),
        window(RangeForm::DoubleWord, memory, &m.pci_low),
        window(RangeForm::QuadWord, memory, &m.pci_high),
    ];
    let mut body = define((
        name("_HID", id("PNP0A03")),
        name("_UID", 0_u8),
        name("_SEG", 0_u8),
        name("_BBN", 0_u8),
        name("_CRS", Template::new(&windows)),
    ));
    let mut routes = Vec::new();
    for f in m.functions {
        let Some((pin, gsi)) = f.intx else { continue };
        if !(1..=4).contains(&pin) {
            let (slot, function) = (f.devfn >> 3, f.devfn & 7);
            left_out.push(format!("00:{slot:02x}.{function}'s INTx: pin {pin} is none of INTA# to INTD#"));
            continue;
        }
        let all_functions = (f.devfn as u32 >> 3) << 16 | 0xFFFF;
        routes.push(Package((all_functions, pin - 1, 0_u8, gsi)));
    }
    if !routes.is_empty() {
        body.extend(define(name("_PRT", Package(routes.as_slice()))));
    }
    for f in m.functions {
        let own = function_name(f.devfn);
        let path = format!("\\_SB.PCI0.{own}");
        let address = (f.devfn as u32 >> 3) << 16 | (f.devfn as u32 & 7);
        let mut fd = define(name("_ADR", address));
        data(&mut fd, &f.data, &path, left_out);
        for c in &f.children {
            match child(c, &path, left_out) {
                Ok(d) => fd.extend(d),
                Err(_) => left_out.push(format!("a device below {path}: {:?} is no ACPI name", c.name)),
            }
        }
        body.extend(define(Operation::Device.of((own.as_str(), Assembled(&fd)))));
    }
    define(Operation::Device.of(("PCI0", Assembled(&body))))
}

/// What a bridge passes on to its bus: all of `range`, where it is.
fn window(form: RangeForm, kind: RangeKind, range: &Range<u64>) -> Descriptor<'static> {
    Descriptor::Addresses(AddressRange {
        form,
        kind,
        is_minimum_fixed: true,
        is_maximum_fixed: true,
        minimum: range.start,
        maximum: range.end - 1,
        length: range.end - range.start,
        ..AddressRange::default()
    })
}

/// Constant objects (`name`, AML term) of the device at `path`, added to
/// `body` as names of its, but those whose name is no ACPI name.
fn data(body: &mut Vec<u8>, data: &[(String, Vec<u8>)], path: &str, left_out: &mut Vec<String>) {
    for (n, value) in data {
        match Segment::parse(n).and_then(|n| assemble(Operation::Name.of((n, Assembled(value))))) {
            Ok(d) => body.extend(d),
            Err(_) => left_out.push(format!("{path}'s data {n:?}: no ACPI name")),
        }
    }
}

/// A GPIO controller of the platform's: an error if its name is no ACPI
/// name.
fn gpio_controller(c: &GpioController) -> acpi::Result<Vec<u8>> {
    let lines: Vec<Descriptor> =
        c.interrupts.iter().map(|i| interrupt(&i.gsi, i.edge, i.active_low, false, false)).collect();
    let interrupt_pins: Vec<u16> = c.interrupts.iter().map(|i| i.pin).collect();
    let properties = Package((
        Package(("veda,pins", Package(c.pins.as_slice()))),
        Package(("veda,interrupt-pins", Package(interrupt_pins.as_slice()))),
    ));
    assemble(Operation::Device.of((
        Segment::parse(&c.name)?,
        (
            name("_HID", GPIO_CONTROLLER),
            name("_UID", c.uid),
            name("_CRS", Template::new(&lines)),
            name("_DSD", Package((PropertySection::PROPERTIES, properties))),
        ),
    )))
}

/// The name of the device of function `devfn` (`S18` for 00:03.0).
fn function_name(devfn: u8) -> String {
    format!("S{:02X}", devfn)
}

/// An id: compressed when it is an EISA one (`PNP0C50`), else a string.
pub(crate) fn id(text: &str) -> Object<'_> {
    match CompressedIdentifier::parse(text) {
        Ok(id) => Object::Integer(id.value().into()),
        Err(_) => text.into(),
    }
}

/// A described device below the function at `parent`: an error if its name
/// is no ACPI name. What of it cannot be described goes to `left_out`.
fn child(c: &Child, parent: &str, left_out: &mut Vec<String>) -> acpi::Result<Vec<u8>> {
    let own = Segment::parse(&c.name)?;
    let path = format!("{parent}.{}", c.name);
    let mut say = |what: &str| left_out.push(format!("{path}: {what} cannot be described"));
    let mut body = Vec::new();
    if let Some(hid) = &c.hid {
        match assemble(name("_HID", id(hid))) {
            Ok(d) => body.extend(d),
            Err(_) => say(&format!("its _HID {hid:?}")),
        }
    }
    let mut cids = Vec::new();
    for cid in &c.cids {
        match assemble(name("_CID", id(cid))) {
            Ok(_) => cids.push(id(cid)),
            Err(_) => say(&format!("its _CID {cid:?}")),
        }
    }
    match cids.as_slice() {
        [] => {}
        [one] => body.extend(assemble(name("_CID", one))?),
        many => body.extend(assemble(name("_CID", Package(many)))?),
    }
    if let Some(uid) = &c.uid {
        let value = uid.parse().map_or_else(|_| uid.as_str().into(), Object::Integer);
        match assemble(name("_UID", value)) {
            Ok(d) => body.extend(d),
            Err(_) => say(&format!("its _UID {uid:?}")),
        }
    }
    if let Some(sub) = &c.sub {
        match assemble(name("_SUB", sub.as_str())) {
            Ok(d) => body.extend(d),
            Err(_) => say(&format!("its _SUB {sub:?}")),
        }
    }
    let mut descriptors = Vec::new();
    for r in &c.resources {
        let d = descriptor(r, parent);
        match r {
            Resource::Gpio(g) if Writer::measuring().write(&d).is_err() => {
                say(&format!("its GPIO connection to {:?}", g.controller));
            }
            _ => descriptors.push(d),
        }
    }
    body.extend(assemble(name("_CRS", Template::new(&descriptors)))?);
    if let Some(address) = c.hid_descriptor {
        body.extend(define(hid_over_i2c(address)));
    }
    data(&mut body, &c.data, &path, left_out);
    assemble(Operation::Device.of((own, Assembled(&body))))
}

/// HID over I2C's `_DSM`: function 1 answers with the HID descriptor's
/// address, function 0 with the functions there are (a bit each), anything
/// else with nothing.
fn hid_over_i2c(address: u16) -> impl Term {
    let function = Token::Argument(2);
    let known = (
        Operation::If.of((Operation::LogicalEqual.of((function, 0_u8)), Operation::Return.of((Buffer(&[0b11]),)))),
        Operation::If.of((Operation::LogicalEqual.of((function, 1_u8)), Operation::Return.of((address,)))),
    );
    let asked = Operation::LogicalEqual.of((Token::Argument(0), HID_OVER_I2C));
    let nothing = Operation::Return.of((Buffer(&[0]),));
    Operation::Method.of(("_DSM", 4_u8, (Operation::If.of((asked, known)), nothing)))
}

/// The descriptor of resource `r` of a device below the function at
/// `parent`.
fn descriptor<'a>(r: &'a Resource, parent: &'a str) -> Descriptor<'a> {
    match r {
        &Resource::I2c { address, speed_hz, ten_bit } => {
            let addressing = Addressing { is_ten_bit: ten_bit, ..Addressing::default() };
            let target = SerialTarget { hertz: speed_hz, address };
            serial_bus(SerialProtocol::InterIntegratedCircuit(InterIntegratedCircuit { addressing, target }), parent)
        }
        &Resource::Spi { chip_select, speed_hz, bits, cpol, cpha, cs_active_high, three_wire } => {
            let wiring = Wiring { is_three_wire: three_wire, is_selected_high: cs_active_high };
            let timing = PeripheralTiming {
                hertz: speed_hz,
                data_bits: bits,
                phase: if cpha { ClockPhase::Second } else { ClockPhase::First },
                polarity: if cpol { ClockPolarity::StartsHigh } else { ClockPolarity::StartsLow },
                selection: chip_select,
            };
            serial_bus(SerialProtocol::PeripheralInterface(PeripheralInterface { wiring, timing }), parent)
        }
        Resource::Interrupt { gsi, edge, active_low, shared, wake } => {
            interrupt(gsi, *edge, *active_low, *shared, *wake)
        }
        Resource::Gpio(g) => gpio_connection(g),
    }
}

/// A device's place on the bus of `controller`.
fn serial_bus(protocol: SerialProtocol, controller: &str) -> Descriptor<'_> {
    Descriptor::SerialBus(SerialBus {
        flags: SerialFlags { is_consumer: true, ..SerialFlags::default() },
        protocol,
        source: provider(controller),
        ..SerialBus::default()
    })
}

/// The interrupt line `gsi`.
fn interrupt(gsi: &u32, edge: bool, active_low: bool, shared: bool, wake: bool) -> Descriptor<'_> {
    let polarity = if active_low { Polarity::ActiveLow } else { Polarity::ActiveHigh };
    Descriptor::ExtendedInterrupts(ExtendedInterrupts {
        signaling: signaling(edge, polarity, shared, wake),
        is_consumer: true,
        numbers: List::new(core::slice::from_ref(gsi)),
        source: None,
    })
}

/// The `GpioIo` or `GpioInt` of `g`.
fn gpio_connection(g: &Gpio) -> Descriptor<'_> {
    let mode = if g.interrupt {
        PinMode::Interrupt(signaling(g.edge, g.polarity.into(), g.shared, g.wake))
    } else {
        PinMode::InputOutput { restriction: g.restriction.into(), is_shared: g.shared }
    };
    Descriptor::PinConnection(PinConnection {
        usage: PinUsage { mode, is_consumer: true },
        pull: g.pull.into(),
        debounce_timeout: g.debounce,
        pins: List::new(&g.pins),
        source: provider(&g.controller),
        ..PinConnection::default()
    })
}

fn signaling(edge: bool, polarity: Polarity, shared: bool, wake: bool) -> Signaling {
    let trigger = if edge { Trigger::Edge } else { Trigger::Level };
    Signaling { trigger, polarity, is_shared: shared, is_wake_capable: wake }
}

/// The device at `path`, as what a resource is of.
fn provider(path: &str) -> Source<'_> {
    Source { index: 0, path: Some(path.into()) }
}

#[cfg(test)]
#[path = "../../../../validation/unit/libraries/hv/acpi/tests.rs"]
pub(crate) mod tests;
