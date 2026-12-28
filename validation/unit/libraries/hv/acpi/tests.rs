// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::acpi`.

use super::*;
use acpi::NoMemory;
use acpi::aml::Namespace;
use acpi::device;
use acpi::name::Path;
use acpi::resource::Resource as Resource2;

/// Where a test machine has its tables, and the room they have.
pub(crate) const AT: u64 = 0xE_0000;
const ROOM: usize = 0x2_0000;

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

    // What an OS finds in the DSDT.
    let len = u32::from_le_bytes(t[dsdt + 4..dsdt + 8].try_into().unwrap()) as usize;
    let mut ns = Namespace::new();
    ns.load(&t[dsdt + HEADER..dsdt + len], &NoMemory).unwrap();
    let roots = device::pci_roots(&ns, &NoMemory);
    assert_eq!(roots.len(), 1);
    let intx = |slot| device::pci_interrupt(&ns, &roots, &device::PciPlace::on_root(0, slot, 0), 1, &NoMemory);
    assert_eq!(intx(3), Some(device::IntxRoute { gsi: 22, level: true, active_low: true }));
    assert_eq!(intx(16), None);
    let at = |p| Path::parse(p).unwrap();
    let place = device::PciPlace::on_root(0, 16, 0);
    assert_eq!(device::pci_companion(&ns, &roots, &place, &NoMemory), Some(at("\\_SB.PCI0.S80")));
}

#[test]
fn a_touchpad_below_its_i2c_controller() {
    // As the Zenbook's: an I2C HID touchpad at 0x15 on I2C1, its
    // interrupt GSI 40; the controller's fast-mode timing.
    let touchpad = Child {
        name: String::from("ETPD"),
        hid: Some(String::from("ASUP1413")),
        cids: alloc::vec![String::from("PNP0C50")],
        uid: Some(String::from("1")),
        sub: None,
        resources: alloc::vec![
            Resource::I2c { address: 0x15, speed_hz: 400_000, ten_bit: false },
            Resource::Interrupt { gsi: 40, edge: false, active_low: true, shared: false, wake: true },
        ],
        hid_descriptor: Some(0x20),
        data: Vec::new(),
    };
    let fmcn = package(&[int(0x64), int(0xD6), int(0x1C)]);
    let i2c = Function {
        devfn: 0xA9,
        intx: Some((2, 52)),
        data: alloc::vec![(String::from("FMCN"), fmcn)],
        children: alloc::vec![touchpad],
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
    let t = describe(&m).tables;
    let dsdt = (u64::from_le_bytes(t[96 + 140..96 + 148].try_into().unwrap()) - AT) as usize;
    let len = u32::from_le_bytes(t[dsdt + 4..dsdt + 8].try_into().unwrap()) as usize;
    let mut ns = Namespace::new();
    ns.load(&t[dsdt + HEADER..dsdt + len], &NoMemory).unwrap();
    let at = |p| Path::parse(p).unwrap();
    let tp = at("\\_SB.PCI0.SA9.ETPD");
    let id = device::identify(&ns, &tp, &NoMemory);
    assert!(id.is("ASUP1413") && id.is("PNP0C50"));
    assert_eq!(id.uid.as_deref(), Some("1"));
    let r = device::resources(&ns, &tp, &NoMemory).unwrap();
    assert!(matches!(&r[0], Resource2::I2c(i) if i.address == 0x15 && i.controller == "\\_SB.PCI0.SA9"));
    assert!(matches!(&r[1], Resource2::Irq { irqs, edge: false, active_low: true, wake: true, .. } if irqs == &[40]));
    let hid = acpi::value::Value::Buffer(uuid(HID_OVER_I2C).unwrap().to_vec());
    let args =
        [hid, acpi::value::Value::Integer(1), acpi::value::Value::Integer(1), acpi::value::Value::Package(Vec::new())];
    assert_eq!(ns.evaluate(&at("\\_SB.PCI0.SA9.ETPD._DSM"), &args, &NoMemory), Ok(acpi::value::Value::Integer(0x20)));
    let timing = ns.evaluate(&at("\\_SB.PCI0.SA9.FMCN"), &[], &NoMemory).unwrap();
    assert!(matches!(timing, acpi::value::Value::Package(p) if p.len() == 3));
}

#[test]
fn amplifiers_below_their_spi_controller_and_their_pins() {
    // As the Zenbook's: two CS35L41 on SPI1 (00:1e.3), the second's chip
    // select, their reset and speaker id on GPIO pins, their
    // interrupt a pin's, on the platform's line 256.
    let pin = |interrupt: bool, pin: u16| Gpio {
        interrupt,
        pins: alloc::vec![pin],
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
        resources: alloc::vec![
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
    let functions = [Function { devfn: 0xF3, intx: Some((4, 37)), data: Vec::new(), children: alloc::vec![amps] }];
    let gpio = [GpioController {
        name: String::from("GPI0"),
        uid: 0,
        pins: alloc::vec![23, 302, 303, 305],
        interrupts: alloc::vec![GpioInterrupt { pin: 303, gsi: 256, edge: false, active_low: true }],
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
    let t = describe(&m).tables;
    let dsdt = (u64::from_le_bytes(t[96 + 140..96 + 148].try_into().unwrap()) - AT) as usize;
    let len = u32::from_le_bytes(t[dsdt + 4..dsdt + 8].try_into().unwrap()) as usize;
    let mut ns = Namespace::new();
    ns.load(&t[dsdt + HEADER..dsdt + len], &NoMemory).unwrap();
    let at = |p| Path::parse(p).unwrap();
    let r = device::resources(&ns, &at("\\_SB.PCI0.SF3.SPK1"), &NoMemory).unwrap();
    assert!(matches!(&r[1], Resource2::Spi(s) if s.chip_select == 1 && s.controller == "\\_SB.PCI0.SF3"));
    let gpios: Vec<_> =
        r[2..].iter().filter_map(|r| if let Resource2::Gpio(g) = r { Some(g.clone()) } else { None }).collect();
    assert_eq!(gpios, [pin(false, 23), pin(false, 305), pin(false, 302), pin(true, 303)]);
    assert_eq!(device::identify(&ns, &at("\\_SB.PCI0.SF3.SPK1"), &NoMemory).sub.as_deref(), Some("10431F62"));
    // The controller: its id and number, its pins, its line.
    let controller = at("\\_SB.GPI0");
    let id = device::identify(&ns, &controller, &NoMemory);
    assert_eq!((id.hid.as_deref(), id.uid.as_deref()), (Some(GPIO_CONTROLLER), Some("0")));
    let lines = device::resources(&ns, &controller, &NoMemory).unwrap();
    assert!(matches!(&lines[..], [Resource2::Irq { irqs, edge: false, active_low: true, .. }] if irqs == &[256]));
    use acpi::value::Value;
    let Ok(Value::Package(dsd)) = ns.evaluate(&at("\\_SB.GPI0._DSD"), &[], &NoMemory) else { panic!() };
    assert_eq!(dsd[0], Value::Buffer(uuid(DEVICE_PROPERTIES).unwrap().to_vec()));
    let numbers = |v: &[u16]| Value::Package(v.iter().map(|&p| Value::Integer(p as u64)).collect());
    assert_eq!(
        dsd[1],
        Value::Package(alloc::vec![
            Value::Package(alloc::vec![Value::String("veda,pins".into()), numbers(&[23, 302, 303, 305])]),
            Value::Package(alloc::vec![Value::String("veda,interrupt-pins".into()), numbers(&[303])]),
        ])
    );
}

#[test]
fn what_cannot_be_described_is_left_out_and_said() {
    // What the device manager says of the PC, as text: names that are
    // no ACPI names, ids with NULs, a connection of more pins than a
    // descriptor holds, a pin that is no INTx's; and a controller of
    // 300 pins.
    let many_pins = Gpio {
        interrupt: false,
        pins: alloc::vec![1; 40_000],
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
        cids: alloc::vec![String::from("PNP0C50"), String::from("A\0B")],
        uid: Some(String::from("x\0")),
        sub: None,
        resources: alloc::vec![
            Resource::Gpio(many_pins),
            Resource::I2c { address: 0x15, speed_hz: 400_000, ten_bit: false }
        ],
        hid_descriptor: None,
        data: alloc::vec![(String::from("BAD-"), int(1)), (String::from("_DSD"), int(2))],
    };
    let unnamed = Child { name: String::from("toolong"), ..touchpad.clone() };
    let functions = [Function {
        devfn: 0x18,
        intx: Some((0, 22)),
        data: alloc::vec![(String::from("\\XYZ"), int(3))],
        children: alloc::vec![touchpad, unnamed],
    }];
    let gpio = [
        GpioController { name: String::from("GP100"), uid: 256, pins: alloc::vec![1], interrupts: Vec::new() },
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
    let t = &d.tables;
    let dsdt = (u64::from_le_bytes(t[96 + 140..96 + 148].try_into().unwrap()) - AT) as usize;
    let len = u32::from_le_bytes(t[dsdt + 4..dsdt + 8].try_into().unwrap()) as usize;
    let mut ns = Namespace::new();
    ns.load(&t[dsdt + HEADER..dsdt + len], &NoMemory).unwrap();
    let at = |p| Path::parse(p).unwrap();
    let tp = at("\\_SB.PCI0.S18.TPD0");
    let id = device::identify(&ns, &tp, &NoMemory);
    assert_eq!((id.hid, id.cids, id.uid), (None, alloc::vec![String::from("PNP0C50")], None));
    let r = device::resources(&ns, &tp, &NoMemory).unwrap();
    assert!(matches!(&r[..], [Resource2::I2c(i)] if i.address == 0x15));
    assert_eq!(ns.evaluate(&at("\\_SB.PCI0.S18.TPD0._DSD"), &[], &NoMemory), Ok(acpi::value::Value::Integer(2)));
    assert!(ns.get(&at("\\_SB.PCI0._PRT")).is_none());
    let Ok(acpi::value::Value::Package(dsd)) = ns.evaluate(&at("\\_SB.GPI0._DSD"), &[], &NoMemory) else { panic!() };
    let acpi::value::Value::Package(properties) = &dsd[1] else { panic!() };
    let acpi::value::Value::Package(pins) = &properties[0] else { panic!() };
    assert!(matches!(&pins[1], acpi::value::Value::Package(p) if p.len() == 300));
}

#[test]
fn the_firmwares_tables_come_whole() {
    let nhlt = table(b"NHLT", 0, b"TESTNHLT", &[1, 2, 3, 4, 5]);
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
