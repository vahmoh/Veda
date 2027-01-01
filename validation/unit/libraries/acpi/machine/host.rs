// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// A simulated host that records every request, and tests of what hosts offer by default.

use std::collections::BTreeMap;

use acpi::foundation::error::{Error, Result};
use acpi::foundation::platform::{CacheExtent, Location, Platform, Width};
use acpi::foundation::text::{FixedText, Text};
use acpi::machine::definition::Definition;
use acpi::machine::host::{Fault, Host, INTERFACES, PhysicalTable, TableQuery, Transaction};
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::Machine;
use acpi::table::system::header::{Header, Identity};

use crate::{Laboratory, Randomness, compile, seal, used_memory};

#[derive(Debug, Default)]
pub(crate) struct Simulator {
    pub(crate) clock: u64,
    pub(crate) registers: BTreeMap<String, u64>,
    pub(crate) memory: BTreeMap<u64, u8>,
    pub(crate) journal: Vec<String>,
    pub(crate) faults: Vec<Fault>,
    pub(crate) notifications: Vec<(Node, u64)>,
    pub(crate) is_recording: bool,
    pub(crate) pending: u32,
    pub(crate) failure: Option<Error>,
    pub(crate) is_locked_by_firmware: bool,
    pub(crate) is_frozen: bool,
    pub(crate) tables: Vec<(String, u64, u32)>,
    pub(crate) clearing: Vec<Location>,
    pub(crate) react: Option<Reaction>,
}

pub(crate) type Reaction = fn(&mut Simulator, Location, Option<u64>);

impl Simulator {
    pub(crate) fn store(&mut self, address: u64, bytes: &[u8]) {
        for (offset, byte) in (0_u64..).zip(bytes) {
            self.memory.insert(address + offset, *byte);
        }
    }

    pub(crate) fn load(&self, address: u64, length: u64) -> Vec<u8> {
        (address..address + length)
            .map(|address| self.memory.get(&address).copied().unwrap_or_default())
            .collect()
    }

    pub(crate) fn register(&mut self, location: Location) -> &mut u64 {
        self.registers.entry(format!("{location:?}")).or_default()
    }

    pub(crate) fn port(&mut self, address: u64) -> &mut u64 {
        self.register(Location::Port { address })
    }

    fn record(&mut self, entry: impl FnOnce() -> String) {
        if self.is_recording {
            self.journal.push(entry());
        }
    }

    fn hesitate(&mut self) -> Result<()> {
        if self.pending == 0 {
            return self.failure.map_or(Ok(()), Err);
        }
        self.pending -= 1;
        Err(Error::Pending)
    }
}

impl Platform for Simulator {
    fn read(&mut self, location: Location, width: Width) -> Result<u64> {
        assert!(location.fits(width), "{location:?} {width:?}");
        self.hesitate()?;
        if let Some(react) = self.react {
            react(self, location, None);
        }
        let value = if let Location::Memory { address } = location {
            (0..u64::from(width.bytes()))
                .rev()
                .fold(0, |value, offset| {
                    (value << 8)
                        | u64::from(
                            self.memory
                                .get(&(address + offset))
                                .copied()
                                .unwrap_or_default(),
                        )
                })
        } else {
            self.registers
                .get(&format!("{location:?}"))
                .copied()
                .unwrap_or_default()
                & width.mask()
        };
        self.record(|| format!("read {location:?} {width:?} = {value:#X}"));
        Ok(value)
    }

    fn write(&mut self, location: Location, width: Width, value: u64) -> Result<()> {
        assert!(location.fits(width), "{location:?} {width:?}");
        self.hesitate()?;
        self.record(|| format!("write {location:?} {width:?} = {value:#X}"));
        if let Location::Memory { address } = location {
            self.store(address, &value.to_le_bytes()[..usize::from(width.bytes())]);
        } else if self.clearing.contains(&location) {
            *self.register(location) &= !value;
        } else {
            *self.register(location) = value;
        }
        if let Some(react) = self.react {
            react(self, location, Some(value));
        }
        Ok(())
    }

    fn time(&mut self) -> u64 {
        self.clock += u64::from(!self.is_frozen);
        self.clock
    }

    fn idle(&mut self, until: u64) {
        if !self.is_frozen {
            self.clock = self.clock.max(until);
        }
    }

    fn stall(&mut self, microseconds: u64) {
        self.clock += microseconds * 10;
        self.record(|| format!("stall {microseconds}"));
    }

    fn flush(&mut self, extent: CacheExtent) {
        self.record(|| format!("flush {extent:?}"));
    }
}

impl Host for Simulator {
    fn notify(&mut self, node: Node, value: u64) {
        self.notifications.push((node, value));
    }

    fn debug(&mut self, object: Object<'_>) {
        self.journal.push(format!("debug {object:?}"));
    }

    fn fatal(&mut self, kind: u8, code: u32, argument: u64) {
        self.journal.push(format!("fatal {kind} {code} {argument}"));
    }

    fn breakpoint(&mut self) {
        self.journal.push("breakpoint".to_owned());
    }

    fn acquire_global_lock(&mut self) -> Result<()> {
        if self.is_locked_by_firmware {
            return Err(Error::Pending);
        }
        self.record(|| "lock".to_owned());
        Ok(())
    }

    fn release_global_lock(&mut self) {
        self.record(|| "unlock".to_owned());
    }

    fn find_table(&mut self, query: TableQuery<'_>) -> Option<PhysicalTable> {
        self.record(|| format!("{query:?}"));
        let found = self
            .tables
            .iter()
            .find(|(signature, _, _)| query.signature == signature.as_str())?;
        Some(PhysicalTable {
            address: found.1,
            length: found.2,
        })
    }

    fn exchange(&mut self, transaction: Transaction<'_>) -> Result<()> {
        self.hesitate()?;
        self.journal.push(format!(
            "{:?} {:?} address {:#X} offset {} bits {} {:?} length {} connection {:?} buffer {:?}",
            transaction.direction,
            transaction.space,
            transaction.address,
            transaction.offset,
            transaction.bits,
            transaction.attribute,
            transaction.access_length,
            transaction.connection,
            transaction.buffer,
        ));
        for byte in transaction.buffer.iter_mut() {
            *byte = byte.wrapping_add(1);
        }
        Ok(())
    }

    fn loaded(&mut self, definition: Definition) {
        self.record(|| format!("loaded {definition:?}"));
    }

    fn unloaded(&mut self, definition: Definition) {
        self.record(|| format!("unloaded {definition:?}"));
    }

    fn diagnose(&mut self, fault: Fault) {
        self.faults.push(fault);
    }
}

#[derive(Debug, Default)]
pub(crate) struct Pendulum {
    pub(crate) swings: u64,
}

impl Platform for Pendulum {
    fn read(&mut self, _: Location, _: Width) -> Result<u64> {
        Ok(0)
    }

    fn write(&mut self, _: Location, _: Width, _: u64) -> Result<()> {
        Ok(())
    }

    fn time(&mut self) -> u64 {
        self.swings += 1;
        self.swings % 2
    }
}

impl Host for Pendulum {}

pub(crate) struct Gremlin {
    randomness: Randomness,
    accesses: u32,
    clock: u64,
    haste: u64,
}

impl Gremlin {
    const LONGEST_LIFE: u32 = 1 << 23;

    pub(crate) fn torment(mut attack: impl FnMut(&mut Self)) {
        for seed in 0..1_000 {
            attack(&mut Self {
                randomness: Randomness::new(seed),
                accesses: 0,
                clock: 0,
                haste: if seed == 0 { 1 } else { 20_000 },
            });
        }
    }

    fn answer(&mut self, location: Location, width: Width) -> Result<u64> {
        assert!(location.fits(width), "{location:?} {width:?}");
        self.accesses += 1;
        assert!(self.accesses < Self::LONGEST_LIFE, "this never ends");
        match self.randomness.below(16) {
            0 => Err(Error::Pending),
            1 if self.randomness.below(8) == 0 => Err(Error::DeviceFailure),
            2..=5 => Ok(0),
            6..=9 => Ok(1),
            10 => Ok(width.mask()),
            11 | 12 => Ok(1 << (self.randomness.next() % u64::from(width.bits()))),
            _ => Ok(self.randomness.next() & width.mask()),
        }
    }
}

impl Platform for Gremlin {
    fn read(&mut self, location: Location, width: Width) -> Result<u64> {
        self.answer(location, width)
    }

    fn write(&mut self, location: Location, width: Width, value: u64) -> Result<()> {
        assert_eq!(value & !width.mask(), 0, "{location:?} {width:?}");
        self.answer(location, width).map(drop)
    }

    fn time(&mut self) -> u64 {
        self.clock += self.randomness.next() % self.haste;
        self.clock
    }

    fn stall(&mut self, microseconds: u64) {
        assert!(microseconds <= 1 << 16, "{microseconds} microseconds");
    }
}

impl Host for Gremlin {
    fn exchange(&mut self, transaction: Transaction<'_>) -> Result<()> {
        transaction.buffer.fill_with(|| self.randomness.byte());
        Ok(())
    }
}

#[derive(Debug, Default)]
struct Minimal;

impl Platform for Minimal {
    fn time(&mut self) -> u64 {
        0
    }
}

impl Host for Minimal {}

#[test]
fn the_default_host_supports_the_standard_interfaces_only() {
    let mut host = Minimal;
    let editions = [
        "2000",
        "2001",
        "2001 SP1",
        "2001.1",
        "2001 SP2",
        "2001.1 SP1",
        "2006",
        "2006.1",
        "2006 SP1",
        "2006 SP2",
        "2009",
        "2012",
        "2013",
        "2015",
        "2016",
        "2017",
        "2017.2",
        "2018",
        "2018.2",
        "2019",
        "2020",
        "2021",
        "2022",
    ];
    for edition in editions {
        let interface = format!("Windows {edition}");
        assert!(host.supports(interface.as_str().into()), "{interface}");
    }
    let features = [
        "Module Device",
        "Processor Device",
        "3.0 Thermal Model",
        "3.0 _SCP Extensions",
        "Processor Aggregator Device",
        "Extended Address Space Descriptor",
    ];
    for feature in features {
        assert!(host.supports(Text::from(feature)), "{feature}");
    }
    for stranger in ["", "Linux", "Windows", "Windows 2015 ", "windows 2015"] {
        assert!(!host.supports(Text::from(stranger)), "{stranger}");
    }
    assert_eq!(INTERFACES.len(), editions.len() + features.len());
}

#[test]
fn the_default_host_refuses_what_it_cannot_do() {
    let mut host = Minimal;
    assert_eq!(
        host.read(Location::Memory { address: 0 }, Width::Byte),
        Err(Error::Unsupported)
    );
    assert_eq!(
        host.write(Location::Port { address: 0 }, Width::Byte, 0),
        Err(Error::Unsupported)
    );
    assert_eq!(host.acquire_global_lock(), Ok(()));
    let empty = Text::from("");
    assert_eq!(
        host.find_table(TableQuery {
            signature: empty,
            manufacturer: empty,
            product: empty
        }),
        None
    );
}

#[test]
fn queries_recognize_their_table_by_its_header() {
    let header = |manufacturer: [u8; 6], product: [u8; 8]| Header {
        signature: FixedText::new(*b"OEM1"),
        length: 36,
        revision: 1,
        checksum: 0,
        identity: Identity {
            manufacturer: FixedText::new(manufacturer),
            product: FixedText::new(product),
            ..Identity::default()
        },
    };
    let padded = header(*b"Intel\0", *b"TABLE\0\0\0");
    let filled = header(*b"Intel ", *b"TABLE123");
    let matches = |header: &Header, texts: [&str; 3]| {
        let [signature, manufacturer, product] = texts.map(Text::from);
        let query = TableQuery {
            signature,
            manufacturer,
            product,
        };
        query.matches(header)
    };
    for (texts, expected) in [
        (["OEM1", "Intel", "TABLE"], [true, false]),
        (["OEM1", "Intel ", "TABLE123"], [false, true]),
        (["OEM1", "Intel ", "TABLE"], [false, false]),
        (["OEM1", "Intel", ""], [true, false]),
        (["OEM1", "", "TABLE123"], [false, true]),
        (["OEM1", "", ""], [true, true]),
        (["OEM1\0", "\0ntel ", "\0"], [true, true]),
        (["OEM1", "Intel\0", "TABLE\0\0x"], [true, false]),
        (["OEM1", "INTEL", ""], [false, false]),
        (["OEM1", "Inte", ""], [false, false]),
        (["OEM1", "", "TABLE1234"], [false, false]),
        (["OEM2", "", ""], [false, false]),
        (["OEM12", "", ""], [false, false]),
        (["OEM", "", ""], [false, false]),
        (["", "", ""], [false, false]),
    ] {
        let outcomes = [&padded, &filled].map(|header| matches(header, texts));
        assert_eq!(outcomes, expected, "{texts:?}");
    }
}

#[test]
fn the_default_host_lets_every_program_run() {
    let mut laboratory = Laboratory::from_source(
        "Device (DEV0) {}
        Name (HAND, 0)
        Name (DATA, Buffer (0) {})
        OperationRegion (REGI, GenericSerialBus, 0, 1)
        Field (REGI, BufferAcc, NoLock, Preserve) {Connection (RawDataBuffer () {1}), FLD0, 8}
        Method (MAIN, 1) {
            Notify (DEV0, 1)
            Debug = \"text\"
            Fatal (1, 2, 3)
            BreakPoint
            Acquire (\\_GL, 0xFFFF)
            Release (\\_GL)
            CopyObject (Arg0, DATA)
            Load (DATA, HAND)
            Unload (HAND)
            Return (5)
        }
        Method (FAIL) {Return (FLD0)}",
    );
    let mut memory = used_memory(1 << 16);
    let mut machine = Machine::new(&mut memory).unwrap();
    let mut host = Minimal;
    machine
        .load(&mut host, &laboratory.tables.pop().unwrap())
        .unwrap();
    let table = seal(*b"SSDT", 2, &compile("Name (NEWS, 1)"));
    let outcome = machine.call(&mut host, Node::ROOT, "MAIN", &[Object::Buffer(&table)]);
    assert_eq!(outcome, Ok(Object::Integer(5)));
    let outcome = machine.call(&mut host, Node::ROOT, "FAIL", &[]);
    assert_eq!(outcome, Err(Error::Unsupported));
}
