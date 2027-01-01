// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `device_manager::acpi`: loading, initialising and bounding what
//! tables written in ASL say, on a board that its tests fill in.

use alloc::vec;
use core::cell::RefCell;
use std::collections::BTreeMap;

use acpi::foundation::platform::{Function, Location, TICKS_PER_MICROSECOND, Width};
use acpi::foundation::writer::Writer;
use acpi::{Error, Platform, Program};

use super::*;

/// What a test's board has: bytes of memory, and the configuration space of
/// PCI functions (zeros but what is put there). Nothing else of it can be
/// read, and nothing written.
#[derive(Default)]
struct Hardware {
    memory: BTreeMap<u64, u8>,
    functions: BTreeMap<Function, [u8; 256]>,
    /// The time, and how much of it a look at the clock takes.
    now: u64,
    look: u64,
}

#[derive(Default)]
pub(super) struct Board(RefCell<Hardware>);

impl Board {
    pub fn put(&self, address: u64, bytes: &[u8]) {
        self.0.borrow_mut().memory.extend((address..).zip(bytes.iter().copied()));
    }

    /// `bytes` at `offset` in the configuration space of function
    /// `device.function` of bus 0.
    pub fn put_pci(&self, (device, function): (u8, u8), offset: usize, bytes: &[u8]) {
        let function = Function { device, function, ..Function::default() };
        let mut board = self.0.borrow_mut();
        let space = board.functions.entry(function).or_insert([0; 256]);
        space[offset..offset + bytes.len()].copy_from_slice(bytes);
    }

    /// Has each look at the clock take `time`.
    pub fn slow(&self, time: Duration) {
        self.0.borrow_mut().look = ticks(time);
    }

    /// The board with the DSDT that has `terms`, which loads whole.
    pub fn with(&self, terms: &str) -> Namespace<'static, &Board> {
        let ns = Namespace::new(vec![0; 1 << 20].leak(), self).unwrap();
        assert_eq!(ns.load(&table("DSDT", terms)), Faults::default());
        ns
    }
}

impl Platform for &Board {
    fn read(&mut self, location: Location, width: Width) -> Result<u64> {
        let board = self.0.borrow();
        let byte = |i: usize| match location {
            Location::Memory { address } => board.memory.get(&(address + i as u64)),
            Location::Configuration { function, offset } => {
                board.functions.get(&function).and_then(|space| space.get(usize::from(offset) + i))
            }
            _ => panic!("{location:?} is read"),
        };
        let mut value = [0; 8];
        for (i, b) in value.iter_mut().enumerate().take(width.bytes().into()) {
            *b = *byte(i).ok_or(Error::DeviceFailure)?;
        }
        Ok(u64::from_le_bytes(value))
    }

    fn write(&mut self, location: Location, _: Width, value: u64) -> Result<()> {
        panic!("{value:#x} is written to {location:?}")
    }

    fn time(&mut self) -> u64 {
        let mut board = self.0.borrow_mut();
        board.now += board.look.max(TICKS_PER_MICROSECOND);
        board.now
    }
}

impl Host for &Board {}

/// The table that has `terms` (in ASL), a DSDT or an SSDT.
pub(super) fn table(signature: &str, terms: &str) -> Vec<u8> {
    let source = format!(r#"DefinitionBlock ("", "{signature}", 2, "VEDA", "TEST", 1) {{ {terms} }}"#);
    let mut memory = vec![0; 1 << 20];
    let program = Program::parse(&source, &(), &mut memory);
    let program = program.unwrap_or_else(|e| panic!("{e:?}: {}", &source[e.position..]));
    let block = program.blocks().next().unwrap();
    let mut table = vec![0; block.length()];
    block.encode(&mut Writer::new(&mut table)).unwrap();
    table
}

/// A laptop's touchpad as Intel's reference code describes it: a
/// placeholder `_HID`, and resource templates whose I2C address and GPIO
/// pin its `_INI` fills in from the firmware's settings, through buffer
/// fields over them; present from Windows 8 on (`OSYS`, which `\_SB._INI`
/// sets).
const TOUCHPAD: &str = r#"
    OperationRegion (GNVS, SystemMemory, 0x5000, 0x10)
    Field (GNVS, AnyAcc, Lock, Preserve) { OSYS, 16, TPDT, 8, GPDI, 16 }
    Scope (\_SB) {
        Method (_INI) { OSYS = 0x07DF }
        Device (GPI0) {}
        Device (PC00) {
            Name (_HID, EisaId ("PNP0A08"))
            Device (I2C1) {
                Name (_ADR, 0x00150001)
                Device (TPD0) {
                    Name (_HID, "XXXX0000")
                    Name (_CID, "PNP0C50")
                    Name (SBFB, ResourceTemplate () {
                        I2cSerialBusV2 (0, ControllerInitiated, 400000, AddressingMode7Bit, "\\_SB.PC00.I2C1")
                    })
                    Name (SBFG, ResourceTemplate () {
                        GpioInt (Level, ActiveLow, ExclusiveAndWake, PullDefault, 0, "\\_SB.GPI0") { 0 }
                    })
                    CreateWordField (SBFB, 16, BADR)
                    CreateWordField (SBFG, 23, INT1)
                    Method (_INI) {
                        If (TPDT == 1) {
                            _HID = "ELAN0662"
                            BADR = 0x15
                        }
                        INT1 = GPDI
                    }
                    Method (_STA) {
                        If (OSYS < 0x07DC) { Return (0) }
                        Return (0x0F)
                    }
                    Method (_CRS) { Return (ConcatenateResTemplate (SBFB, SBFG)) }
                }
            }
        }
    }"#;

#[test]
fn initialisation_finishes_describing_a_touchpad() {
    use proto::pci::AcpiResource::{Gpio, I2c};
    let board = Board::default();
    // OSYS 0 until \_SB._INI says Windows 2015; the touchpad ELAN's (TPDT
    // 1), on GPIO pin 0x137.
    board.put(0x5000, &[0, 0, 1, 0x37, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let ns = board.with(TOUCHPAD);
    assert_eq!(ns.devices(), 4);
    let connections = |ns: &Namespace<'_, &Board>| {
        let touchpad = ns.describe("\\_SB.PC00.I2C1.TPD0").unwrap();
        let [I2c { address, .. }, Gpio { pins, .. }] = &touchpad.resources[..] else { panic!("{touchpad:?}") };
        (touchpad.hid.clone(), *address, pins.clone())
    };
    // As loaded: the placeholder, not present (before Windows 8), nothing
    // in its templates.
    assert_eq!(connections(&ns), (String::from("XXXX0000"), 0, vec![0]));
    assert_eq!(ns.children("\\_SB.PC00.I2C1"), []);
    assert_eq!(ns.pci_roots(), []);

    assert_eq!(ns.initialize(), Faults::default());
    assert_eq!(connections(&ns), (String::from("ELAN0662"), 0x15, vec![0x137]));
    let [touchpad] = &ns.children("\\_SB.PC00.I2C1")[..] else { panic!("no touchpad") };
    assert_eq!((&touchpad.cids[..], touchpad.status), (&[String::from("PNP0C50")][..], 0xF));
    assert_eq!(ns.pci_roots(), [0]);
}

#[test]
fn what_cannot_be_loaded_is_said_and_left_out() {
    let board = Board::default();
    let ns = Namespace::new(vec![0; 1 << 20].leak(), &board).unwrap();
    // A condition on memory that cannot be read leaves its device out; what
    // follows is there.
    let faults = ns.load(&table(
        "DSDT",
        r#"OperationRegion (NONE, SystemMemory, 0x9000, 4)
           Field (NONE, ByteAcc, NoLock, Preserve) { NOPE, 8 }
           Scope (\_SB) {
               If (NOPE == 1) { Device (GONE) {} }
               Device (DEV0) { Method (_INI) { Local0 = 1 / Zero } }
           }"#,
    ));
    assert_eq!((faults.count, faults.first.len()), (1, 1));
    assert!(faults.first[0].starts_with("byte 0x"), "{faults:?}");
    assert!(ns.describe("\\_SB.GONE").is_none() && ns.describe("\\_SB.DEV0").is_some());
    // An _INI that fails, by its name.
    let first = vec![String::from("\\_SB.DEV0._INI: ") + &Error::DivisionByZero.to_string()];
    assert_eq!(ns.initialize(), Faults { count: 1, first });
    // A table of another kind, and one cut short.
    let mut other = table("SSDT", "");
    other[..4].copy_from_slice(b"NHLT");
    assert_eq!(ns.load(&other), Faults { count: 1, first: vec![Error::SignatureMismatch.to_string()] });
    assert_eq!(ns.load(&table("SSDT", "Device (GONE) {}")[..40]).count, 1);
    assert!(ns.describe("\\GONE").is_none());
}

#[test]
fn a_fault_met_again_is_said_once() {
    let board = Board::default();
    // Three processors ask one method whether they are there, which reads an
    // I/O port.
    let ns = board.with(
        r#"OperationRegion (PORT, SystemIO, 0xCD8, 4)
           Field (PORT, ByteAcc, NoLock, Preserve) { CPEN, 8 }
           Method (CSTA) { Return (CPEN) }
           Device (CPU0) { Method (_STA) { Return (CSTA ()) } }
           Device (CPU1) { Method (_STA) { Return (CSTA ()) } }
           Device (CPU2) { Method (_STA) { Return (CSTA ()) } }"#,
    );
    let first = vec![format!("\\CSTA: {} (3 times)", Error::Unsupported)];
    assert_eq!(ns.initialize(), Faults { count: 3, first });
}

#[test]
fn what_loading_and_questions_leave_is_cleared() {
    let board = Board::default();
    let mut memory = vec![0; 1 << 20];
    let ns = Namespace::new(&mut memory, &board).unwrap();
    // Loading makes 64 buffers of 8 KiB, and the questions 1000 more.
    let method = "Method (MAKE) { Local0 = Buffer (0x2000) {} Return (SizeOf (Local0)) }";
    let calls = "If (MAKE () == 0) {}\n".repeat(64);
    assert_eq!(ns.load(&table("DSDT", &format!("{method} {calls}"))), Faults::default());
    ns.initialize();
    for _ in 0..1000 {
        assert_eq!(ns.data("\\", "MAKE"), Ok(Some(vec![0x0B, 0x00, 0x20])));
    }
    // They all have room where the first ones were.
    let used = memory.iter().rposition(|&b| b != 0).unwrap() >> 10;
    assert!((512..576).contains(&used), "{used} KiB");
}

/// Methods that never end, one of them asleep.
const ENDLESS: &str = r#"
    Scope (\_SB) {
        Device (SPIN) { Method (_CRS) { While (One) {} } }
        Device (DOZE) { Method (_CRS) { While (One) { Sleep (100) } } }
        Device (FINE) { Name (_HID, "FINE0001") }
    }"#;

#[test]
fn a_question_has_its_time_and_no_more() {
    let board = Board::default();
    let ns = board.with(ENDLESS);
    board.slow(Duration::from_millis(100));
    let ended = |path: &str| ns.describe(path).unwrap().resource_error == format!("_CRS: {}", Error::TimeExhausted);
    assert!(ended("\\_SB.SPIN") && ended("\\_SB.DOZE"));
    // The next has its own.
    assert_eq!(ns.describe("\\_SB.FINE").unwrap().hid, "FINE0001");
}

#[test]
fn sleeping_takes_no_time() {
    let board = Board::default();
    let ns = board.with(r"Method (NAPS) { Local0 = Timer Sleep (3000) Stall (50) Return ((Timer - Local0) / 10000) }");
    let slept = ns.data("\\", "NAPS");
    // `Return (0x0BB8)`: the three seconds it believes to have slept.
    assert_eq!(slept, Ok(Some(vec![0x0B, 0xB8, 0x0B])));
    assert!(board.0.borrow().now < ticks(Duration::from_millis(1)));
}

#[test]
fn questions_together_are_bounded_as_their_owner_says() {
    let board = Board::default();
    let ns = board.with(ENDLESS);
    board.slow(Duration::from_millis(100));
    assert!(!ns.exhausted());
    ns.limit(Some(Duration::from_millis(1500)));
    assert_eq!(ns.describe("\\_SB.FINE").unwrap().hid, "FINE0001");
    assert!(!ns.exhausted());
    ns.describe("\\_SB.SPIN");
    ns.describe("\\_SB.SPIN");
    assert!(ns.exhausted());
    assert_eq!(ns.describe("\\_SB.FINE").unwrap().hid, "");
    ns.limit(None);
    assert_eq!(ns.describe("\\_SB.FINE").unwrap().hid, "FINE0001");
}
