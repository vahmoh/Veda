// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::acpi`.

use alloc::string::ToString;

use acpi::Node;
use acpi::device::Device;
use acpi::device::configuration::function::FunctionInterface;
use acpi::device::configuration::routing::{InterruptPin, InterruptRoute, InterruptSource, PeripheralBus};
use acpi::device::identity::address::SlotAddress;
use acpi::device::identity::identifier::{Search, UniqueIdentifier};
use acpi::machine::host::Fault;
use acpi::resource::pin::{PinPull, PinRestriction};

use super::*;

/// Where a test machine has its tables, and the room they have.
const AT: u64 = 0xE_0000;
const ROOM: usize = 0x2_0000;

/// The guest's OS as its tables see it: one that reaches no hardware, and
/// finds no fault in them.
struct System;

impl acpi::Platform for System {
    fn time(&mut self) -> u64 {
        0
    }
}

impl acpi::Host for System {
    fn diagnose(&mut self, fault: Fault) {
        panic!("{fault:?}");
    }
}

/// What the guest's OS finds in its DSDT.
pub(crate) struct Guest(acpi::Machine<'static>);

impl Guest {
    /// With `tables`, which are at `at`.
    pub(crate) fn new(tables: &[u8], at: u64) -> Guest {
        let dsdt = (u64::from_le_bytes(tables[96 + 140..96 + 148].try_into().unwrap()) - at) as usize;
        let len = u32::from_le_bytes(tables[dsdt + 4..dsdt + 8].try_into().unwrap()) as usize;
        let mut machine = acpi::Machine::new(vec![0; 1 << 20].leak()).unwrap();
        machine.load(&mut System, &tables[dsdt..dsdt + len]).unwrap();
        Guest(machine)
    }

    fn node(&self, path: &str) -> Node {
        self.0.find(Node::ROOT, path).unwrap()
    }

    /// The ids of the device at `path`: its `_HID` and its `_CID`s.
    pub(crate) fn ids(&mut self, path: &str) -> Vec<String> {
        let device = Device::new(self.node(path));
        let hid = device.hardware_identifier(&mut self.0, &mut System).unwrap().map(|id| id.to_string());
        let cids = device.compatible_identifiers(&mut self.0, &mut System).unwrap().unwrap_or_default();
        hid.into_iter().chain(cids.iter().map(|id| id.unwrap().to_string())).collect()
    }

    fn uid(&mut self, path: &str) -> Option<UniqueIdentifier<'_>> {
        Device::new(self.node(path)).unique_identifier(&mut self.0, &mut System).unwrap()
    }

    pub(crate) fn resources(&mut self, path: &str) -> Vec<Descriptor<'_>> {
        let crs = Device::new(self.node(path)).resources(&mut self.0, &mut System).unwrap().unwrap();
        crs.descriptors.iter().map(Result::unwrap).collect()
    }

    fn value(&mut self, path: &str) -> Object<'_> {
        self.0.evaluate(&mut System, self.node(path), &[]).unwrap()
    }
}

fn function(devfn: u8, intx: Option<(u8, u32)>) -> Function {
    Function { devfn, intx, data: Vec::new(), children: Vec::new() }
}

#[test]
fn the_tables_add_up() {
    let functions = [function(0x18, Some((1, 22))), function(0x80, None)];
    let m = Machine {
        functions: &functions,
        gpio: &[],
        platform: &Platform::default(),
        at: AT,
        pci_low: 0xC000_0000..0xFEC0_0000,
        pci_high: 0..1,
        firmware_tables: &[],
    };
    let t = describe(&m).tables;
    assert!(t.len() <= ROOM);
    let sum = |b: &[u8]| b.iter().fold(0u8, |a, &x| a.wrapping_add(x));
    assert_eq!((&t[..8], sum(&t[..20]), sum(&t[..36])), (&b"RSD PTR "[..], 0, 0));
    // Each table sums to zero over its length.
    for at in [48, 96] {
        let len = u32::from_le_bytes(t[at + 4..at + 8].try_into().unwrap()) as usize;
        assert_eq!(sum(&t[at..at + len]), 0);
    }
    assert_eq!(&t[96..100], b"FACP");
    let dsdt = (u64::from_le_bytes(t[96 + 140..96 + 148].try_into().unwrap()) - AT) as usize;
    assert_eq!(&t[dsdt..dsdt + 4], b"DSDT");

    // What an OS finds in the DSDT: one root, bus 0; INTA# of slot 3
    // alone on a line; the function in slot 16.
    let mut guest = Guest::new(&t, AT);
    let mut roots = Search::new(&["PNP0A03"]);
    let root = roots.next(&mut guest.0, &mut System).unwrap().unwrap();
    assert_eq!(root.node(), guest.node("\\_SB.PCI0"));
    assert_eq!(roots.next(&mut guest.0, &mut System), Ok(None));
    assert_eq!(root.base_bus(&mut guest.0, &mut System), Ok(Some(0)));
    let routes = PeripheralBus::new(root.node()).interrupt_routes(&mut guest.0, &mut System).unwrap().unwrap();
    let route = InterruptRoute {
        address: SlotAddress { slot: 3, function: SlotAddress::EVERY_FUNCTION },
        pin: InterruptPin::A,
        source: InterruptSource::Global(22),
    };
    assert_eq!(routes.iter().collect::<Vec<_>>(), [Ok(route)]);
    let s80 = Device::new(guest.node("\\_SB.PCI0.S80"));
    assert_eq!(s80.address(&mut guest.0, &mut System), Ok(Some(SlotAddress { slot: 16, function: 0 })));
}

#[test]
fn a_touchpad_below_its_i2c_controller() {
    // As the Zenbook's: an I2C HID touchpad at 0x15 on I2C1, its
    // interrupt GSI 40; the controller's fast-mode timing.
    let touchpad = Child {
        name: String::from("ETPD"),
        hid: Some(String::from("ASUP1413")),
        cids: vec![String::from("PNP0C50")],
        uid: Some(String::from("1")),
        sub: None,
        resources: vec![
            Resource::I2c { address: 0x15, speed_hz: 400_000, ten_bit: false },
            Resource::Interrupt { gsi: 40, edge: false, active_low: true, shared: false, wake: true },
        ],
        hid_descriptor: Some(0x20),
        data: Vec::new(),
    };
    let timing = [0x64, 0xD6, 0x1C].map(Object::Integer);
    let fmcn = [0x12, 0x08, 0x03, 0x0A, 0x64, 0x0A, 0xD6, 0x0A, 0x1C].to_vec();
    let i2c = Function {
        devfn: 0xA9,
        intx: Some((2, 52)),
        data: vec![(String::from("FMCN"), fmcn)],
        children: vec![touchpad],
    };
    let functions = [i2c];
    let m = Machine {
        functions: &functions,
        gpio: &[],
        platform: &Platform::default(),
        at: AT,
        pci_low: 0xC000_0000..0xFEC0_0000,
        pci_high: 0..1,
        firmware_tables: &[],
    };
    let mut guest = Guest::new(&describe(&m).tables, AT);
    let tp = "\\_SB.PCI0.SA9.ETPD";
    assert_eq!(guest.ids(tp), ["ASUP1413", "PNP0C50"]);
    assert_eq!(guest.uid(tp), Some(UniqueIdentifier::Number(1)));
    let address = Descriptor::SerialBus(SerialBus {
        flags: SerialFlags { is_device_initiated: false, is_consumer: true, is_shared: false },
        protocol: SerialProtocol::InterIntegratedCircuit(InterIntegratedCircuit {
            addressing: Addressing { is_ten_bit: false, legacy_register: 0 },
            target: SerialTarget { hertz: 400_000, address: 0x15 },
        }),
        source: Source { index: 0, path: Some("\\_SB.PCI0.SA9".into()) },
        ..SerialBus::default()
    });
    let line = Descriptor::ExtendedInterrupts(ExtendedInterrupts {
        signaling: Signaling {
            trigger: Trigger::Level,
            polarity: Polarity::ActiveLow,
            is_shared: false,
            is_wake_capable: true,
        },
        is_consumer: true,
        numbers: List::new(&[40]),
        source: None,
    });
    assert_eq!(guest.resources(tp), [address, line]);
    // HID over I2C's _DSM: the functions there are, and the descriptor's
    // address; nothing to another interface.
    let device = Device::new(guest.node(tp));
    let hid = FunctionInterface { identifier: HID_OVER_I2C, revision: 1 };
    let other = FunctionInterface { identifier: PropertySection::PROPERTIES, revision: 1 };
    let functions = device.functions(&mut guest.0, &mut System, &hid).unwrap().unwrap();
    assert_eq!([0, 1, 2].map(|f| functions.contains(f)), [true, true, false]);
    assert_eq!(device.invoke(&mut guest.0, &mut System, &hid, 1, &[]), Ok(Some(0x20_u64)));
    let functions = device.functions(&mut guest.0, &mut System, &other).unwrap().unwrap();
    assert!(!functions.contains(0));
    assert_eq!(guest.value("\\_SB.PCI0.SA9.FMCN"), Object::from(timing.as_slice()));
}

#[test]
fn amplifiers_below_their_spi_controller_and_their_pins() {
    // As the Zenbook's: two CS35L41 on SPI1 (00:1e.3), the second's chip
    // select, their reset and speaker id on GPIO pins, their
    // interrupt a pin's, on the platform's line 256.
    let pin = |interrupt: bool, pin: u16| Gpio {
        interrupt,
        pins: vec![pin],
        controller: String::from("\\_SB.GPI0"),
        pull: 0,
        restriction: 0,
        edge: false,
        polarity: if interrupt { 1 } else { 0 },
        shared: false,
        wake: false,
        debounce: 0,
    };
    let spi = |cs| Resource::Spi {
        chip_select: cs,
        speed_hz: 4_000_000,
        bits: 8,
        cpol: false,
        cpha: false,
        cs_active_high: false,
        three_wire: false,
    };
    let amps = Child {
        name: String::from("SPK1"),
        hid: Some(String::from("CSC3551")),
        cids: Vec::new(),
        uid: Some(String::from("1")),
        sub: Some(String::from("10431F62")),
        resources: vec![
            spi(0),
            spi(1),
            Resource::Gpio(pin(false, 23)),
            Resource::Gpio(pin(false, 305)),
            Resource::Gpio(pin(false, 302)),
            Resource::Gpio(pin(true, 303)),
        ],
        hid_descriptor: None,
        data: Vec::new(),
    };
    let functions = [Function { devfn: 0xF3, intx: Some((4, 37)), data: Vec::new(), children: vec![amps] }];
    let gpio = [GpioController {
        name: String::from("GPI0"),
        uid: 0,
        pins: vec![23, 302, 303, 305],
        interrupts: vec![GpioInterrupt { pin: 303, gsi: 256, edge: false, active_low: true }],
    }];
    let m = Machine {
        functions: &functions,
        gpio: &gpio,
        platform: &Platform::default(),
        at: AT,
        pci_low: 0xC000_0000..0xFEC0_0000,
        pci_high: 0..1,
        firmware_tables: &[],
    };
    let mut guest = Guest::new(&describe(&m).tables, AT);
    let spk1 = "\\_SB.PCI0.SF3.SPK1";
    assert_eq!(guest.ids(spk1), ["CSC3551"]);
    assert_eq!(guest.value("\\_SB.PCI0.SF3.SPK1._SUB"), "10431F62".into());
    let chip_select = |selection| {
        Descriptor::SerialBus(SerialBus {
            flags: SerialFlags { is_device_initiated: false, is_consumer: true, is_shared: false },
            protocol: SerialProtocol::PeripheralInterface(PeripheralInterface {
                wiring: Wiring { is_three_wire: false, is_selected_high: false },
                timing: PeripheralTiming {
                    hertz: 4_000_000,
                    data_bits: 8,
                    phase: ClockPhase::First,
                    polarity: ClockPolarity::StartsLow,
                    selection,
                },
            }),
            source: Source { index: 0, path: Some("\\_SB.PCI0.SF3".into()) },
            ..SerialBus::default()
        })
    };
    let active_low =
        Signaling { trigger: Trigger::Level, polarity: Polarity::ActiveLow, is_shared: false, is_wake_capable: false };
    let wired = |mode, pin: &'static u16| {
        Descriptor::PinConnection(PinConnection {
            usage: PinUsage { mode, is_consumer: true },
            pull: PinPull::Default,
            debounce_timeout: 0,
            pins: List::new(core::slice::from_ref(pin)),
            source: Source { index: 0, path: Some("\\_SB.GPI0".into()) },
            ..PinConnection::default()
        })
    };
    let io = PinMode::InputOutput { restriction: PinRestriction::Unrestricted, is_shared: false };
    assert_eq!(
        guest.resources(spk1),
        [
            chip_select(0),
            chip_select(1),
            wired(io, &23),
            wired(io, &305),
            wired(io, &302),
            wired(PinMode::Interrupt(active_low), &303),
        ]
    );
    // The controller: its id and number, its pins, its line.
    let controller = "\\_SB.GPI0";
    assert_eq!(guest.ids(controller), [GPIO_CONTROLLER]);
    assert_eq!(guest.uid(controller), Some(UniqueIdentifier::Number(0)));
    let line =
        ExtendedInterrupts { signaling: active_low, is_consumer: true, numbers: List::new(&[256]), source: None };
    assert_eq!(guest.resources(controller), [Descriptor::ExtendedInterrupts(line)]);
    let (pins, interrupt_pins) = ([23, 302, 303, 305].map(Object::Integer), [Object::Integer(303)]);
    let pins = ["veda,pins".into(), Object::from(pins.as_slice())];
    let interrupt_pins = ["veda,interrupt-pins".into(), Object::from(interrupt_pins.as_slice())];
    let properties = [Object::from(pins.as_slice()), Object::from(interrupt_pins.as_slice())];
    let dsd = [PropertySection::PROPERTIES.as_bytes().into(), Object::from(properties.as_slice())];
    assert_eq!(guest.value("\\_SB.GPI0._DSD"), Object::from(dsd.as_slice()));
}

#[test]
fn what_cannot_be_described_is_left_out_and_said() {
    // What the device manager says of the PC, as text: names that are
    // no ACPI names, ids with NULs, a connection of more pins than a
    // descriptor holds, a pin that is no INTx's; and a controller of
    // 300 pins.
    let many_pins = Gpio {
        interrupt: false,
        pins: vec![1; 40_000],
        controller: String::from("\\_SB.GPI0"),
        pull: 0,
        restriction: 0,
        edge: false,
        polarity: 0,
        shared: false,
        wake: false,
        debounce: 0,
    };
    let touchpad = Child {
        name: String::from("TPD0"),
        hid: Some(String::from("ELAN\0")),
        cids: vec![String::from("PNP0C50"), String::from("A\0B")],
        uid: Some(String::from("x\0")),
        sub: None,
        resources: vec![Resource::Gpio(many_pins), Resource::I2c { address: 0x15, speed_hz: 400_000, ten_bit: false }],
        hid_descriptor: None,
        data: vec![(String::from("BAD-"), vec![1]), (String::from("_DSD"), vec![0x0A, 2])],
    };
    let unnamed = Child { name: String::from("toolong"), ..touchpad.clone() };
    let functions = [Function {
        devfn: 0x18,
        intx: Some((0, 22)),
        data: vec![(String::from("\\XYZ"), vec![0x0A, 3])],
        children: vec![touchpad, unnamed],
    }];
    let gpio = [
        GpioController { name: String::from("GP100"), uid: 256, pins: vec![1], interrupts: Vec::new() },
        GpioController { name: String::from("GPI0"), uid: 0, pins: (0..300).collect(), interrupts: Vec::new() },
    ];
    let m = Machine {
        functions: &functions,
        gpio: &gpio,
        platform: &Platform::default(),
        at: AT,
        pci_low: 0xC000_0000..0xFEC0_0000,
        pci_high: 0..1,
        firmware_tables: &[],
    };
    let d = describe(&m);
    assert_eq!(
        d.left_out,
        [
            "00:03.0's INTx: pin 0 is none of INTA# to INTD#",
            "\\_SB.PCI0.S18's data \"\\\\XYZ\": no ACPI name",
            "\\_SB.PCI0.S18.TPD0: its _HID \"ELAN\\0\" cannot be described",
            "\\_SB.PCI0.S18.TPD0: its _CID \"A\\0B\" cannot be described",
            "\\_SB.PCI0.S18.TPD0: its _UID \"x\\0\" cannot be described",
            "\\_SB.PCI0.S18.TPD0: its GPIO connection to \"\\\\_SB.GPI0\" cannot be described",
            "\\_SB.PCI0.S18.TPD0's data \"BAD-\": no ACPI name",
            "a device below \\_SB.PCI0.S18: \"toolong\" is no ACPI name",
            "the GPIO controller \"GP100\": its name is no ACPI name",
        ]
    );
    // The rest is there, as an OS reads it.
    let mut guest = Guest::new(&d.tables, AT);
    let tp = "\\_SB.PCI0.S18.TPD0";
    assert_eq!((guest.ids(tp), guest.uid(tp)), (vec![String::from("PNP0C50")], None));
    assert!(matches!(
        guest.resources(tp)[..],
        [Descriptor::SerialBus(SerialBus {
            protocol: SerialProtocol::InterIntegratedCircuit(InterIntegratedCircuit {
                target: SerialTarget { address: 0x15, .. },
                ..
            }),
            ..
        })]
    ));
    assert_eq!(guest.value("\\_SB.PCI0.S18.TPD0._DSD"), Object::Integer(2));
    assert_eq!(guest.0.find(Node::ROOT, "\\_SB.PCI0._PRT"), Err(acpi::Error::UndefinedName));
    let dsd = guest.value("\\_SB.GPI0._DSD").package().unwrap();
    let properties = dsd.get(1).unwrap().package().unwrap();
    let pins = properties.get(0).unwrap().package().unwrap();
    assert_eq!(pins.get(1).unwrap().package().unwrap().length(), 300);
}

#[test]
fn the_firmwares_tables_come_whole() {
    let nhlt = table(b"NHLT", 0, &[1, 2, 3, 4, 5]);
    assert!(is_table(&nhlt));
    let (mut cut, mut wrong) = (nhlt.clone(), nhlt.clone());
    cut.pop();
    wrong[40] ^= 1;
    assert!(!is_table(&cut) && !is_table(&wrong) && !is_table(&nhlt[..20]));

    let functions = [function(0xF8, None)];
    let firmware_tables = [nhlt.clone()];
    let m = Machine {
        functions: &functions,
        gpio: &[],
        platform: &Platform::default(),
        at: AT,
        pci_low: 0xC000_0000..0xFEC0_0000,
        pci_high: 0..1,
        firmware_tables: &firmware_tables,
    };
    let t = describe(&m).tables;
    let u64_at = |at: usize| u64::from_le_bytes(t[at..at + 8].try_into().unwrap());
    // The XSDT lists the FADT, then the firmware's table, which is as
    // it was; every table adds up.
    let xsdt = &t[48..];
    assert_eq!(&xsdt[..4], b"XSDT");
    assert_eq!(u32::from_le_bytes(xsdt[4..8].try_into().unwrap()) as usize, HEADER + 16);
    let (fadt, listed) = ((u64_at(48 + HEADER) - AT) as usize, (u64_at(48 + HEADER + 8) - AT) as usize);
    assert_eq!(&t[fadt..fadt + 4], b"FACP");
    assert_eq!(&t[listed..listed + nhlt.len()], &nhlt[..]);
    assert!(listed % 16 == 0 && t.len() == listed + nhlt.len());
    let dsdt = (u64::from_le_bytes(t[fadt + 140..fadt + 148].try_into().unwrap()) - AT) as usize;
    for at in [48, fadt, dsdt, listed] {
        let len = u32::from_le_bytes(t[at + 4..at + 8].try_into().unwrap()) as usize;
        assert!(is_table(&t[at..at + len]), "the table at {at:#x}");
    }
}
