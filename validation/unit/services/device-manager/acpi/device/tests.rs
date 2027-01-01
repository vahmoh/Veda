// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `device_manager::acpi::device`: devices, what they use, and
//! what they answer, as their drivers get them.

use alloc::vec;

use acpi::Error;

use super::super::tests::Board;
use super::*;

/// The resources of a device with `descriptors`, in a board with the
/// controllers they name.
fn resources(descriptors: &str) -> Vec<AcpiResource> {
    let board = Board::default();
    let ns = board.with(&format!(
        r"Scope (\_SB) {{
            Device (GPI0) {{}}
            Device (PC00) {{
                Device (SPI1) {{}}
                Device (DEV0) {{ Name (_CRS, ResourceTemplate () {{ {descriptors} }}) }}
            }}
        }}"
    ));
    let device = ns.describe("\\_SB.PC00.DEV0").unwrap();
    assert_eq!(device.resource_error, "");
    device.resources
}

/// A pin of a `GpioIo` or `GpioInt`, as the simplest of them has it.
fn pin(interrupt: bool, pins: Vec<u16>) -> AcpiResource {
    AcpiResource::Gpio {
        interrupt,
        pins,
        controller: "\\_SB.GPI0".into(),
        pull: 0,
        restriction: 0,
        shared: false,
        edge: false,
        polarity: 0,
        wake: false,
        debounce: 0,
    }
}

#[test]
fn a_laptops_amplifier() {
    let r = resources(
        r#"SpiSerialBusV2 (1, PolarityLow, FourWireMode, 8, ControllerInitiated, 4000000,
            ClockPolarityLow, ClockPhaseFirst, "\\_SB.PC00.SPI1")
        SpiSerialBusV2 (2, PolarityHigh, FourWireMode, 16, ControllerInitiated, 1000000,
            ClockPolarityHigh, ClockPhaseSecond, "SPI1")
        GpioIo (Exclusive, PullUp, 0, 0, IoRestrictionOutputOnly, "\\_SB.GPI0") { 23, 305 }
        GpioInt (Edge, ActiveBoth, SharedAndWake, PullUp, 100, "\\_SB.GPI0") { 303 }"#,
    );
    let spi = |chip_select, speed_hz, bits, high| AcpiResource::Spi {
        controller: "\\_SB.PC00.SPI1".into(),
        chip_select,
        speed_hz,
        bits,
        cpol: high,
        cpha: high,
        cs_active_high: high,
    };
    // The second names its controller as it is found from the device.
    assert_eq!(r[..2], [spi(1, 4_000_000, 8, false), spi(2, 1_000_000, 16, true)]);
    let AcpiResource::Gpio { pull, restriction, .. } = r[2] else { panic!("{:?}", r[2]) };
    assert_eq!((pull, restriction), (1, 2));
    let AcpiResource::Gpio { ref pins, edge, polarity, shared, wake, debounce, .. } = r[3] else { panic!() };
    assert_eq!((&pins[..], edge, polarity, shared, wake, debounce), (&[303][..], true, 2, true, true, 100));
}

#[test]
fn what_a_line_is_for_decides_what_is_said_of_it() {
    let r = resources(
        r#"GpioIo (Exclusive, PullDefault, 0, 0, IoRestrictionNone, "\\_SB.GPI0") { 1 }
        GpioInt (Level, ActiveHigh, Exclusive, PullDefault, 0, "\\_SB.GPI0") { 2, 3 }"#,
    );
    assert_eq!(r, [pin(false, vec![1]), pin(true, vec![2, 3])]);
}

#[test]
fn a_touchpads_connection_and_interrupt() {
    let r = resources(
        r#"I2cSerialBusV2 (0x15, ControllerInitiated, 400000, AddressingMode7Bit, "\\_SB.PC00.I2C9")
        I2cSerialBusV2 (0x115, ControllerInitiated, 1000000, AddressingMode10Bit, "\\_SB.PC00.SPI1")
        Interrupt (ResourceConsumer, Level, ActiveLow, ExclusiveAndWake) { 40, 41 }"#,
    );
    let i2c = |controller: &str, address, speed_hz, ten_bit| AcpiResource::I2c {
        controller: controller.into(),
        address,
        speed_hz,
        ten_bit,
    };
    // A controller the tables do not have is as it is written.
    assert_eq!(r[0], i2c("\\_SB.PC00.I2C9", 0x15, 400_000, false));
    assert_eq!(r[1], i2c("\\_SB.PC00.SPI1", 0x115, 1_000_000, true));
    assert_eq!(r[2], AcpiResource::Irq { irqs: vec![40, 41], edge: false, active_low: true, shared: false });
}

#[test]
fn memory_ports_interrupts_and_the_rest() {
    let r = resources(
        "Interrupt (ResourceConsumer, Level, ActiveLow, Shared) { 14 }
        Memory32Fixed (ReadWrite, 0xFD6E0000, 0x10000)
        Memory32 (ReadOnly, 0xFE000000, 0xFEFFFFFF, 0x1000, 0x2000)
        IO (Decode16, 0x60, 0x64, 1, 4)
        FixedIO (0x70, 2)
        IRQNoFlags () { 1, 12 }
        IRQ (Level, ActiveLow, Shared) { 9 }
        WordBusNumber (ResourceProducer, MinFixed, MaxFixed, PosDecode, 0, 0, 0xFF, 0, 0x100)
        QWordMemory (ResourceProducer, PosDecode, MinFixed, MaxFixed, Cacheable, ReadWrite, 0, 0, 0xFFF, 0, 0x1000)
        DMA (Compatibility, NotBusMaster, Transfer8) { 2 }
        VendorShort () { 1, 2, 3 }
        VendorLong () { 4, 5 }",
    );
    let irq =
        |irqs: &[u32], edge, active_low, shared| AcpiResource::Irq { irqs: irqs.to_vec(), edge, active_low, shared };
    let other = |kind| AcpiResource::Other { kind };
    let expected = [
        irq(&[14], false, true, true),
        AcpiResource::Memory { base: 0xFD6E_0000, length: 0x1_0000 },
        AcpiResource::Memory { base: 0xFE00_0000, length: 0x2000 },
        AcpiResource::Io { base: 0x60, length: 4 },
        AcpiResource::Io { base: 0x70, length: 2 },
        irq(&[1, 12], true, false, false),
        irq(&[9], false, true, true),
        // Address spaces (by one number, however wide they are), a DMA
        // channel, and the vendors' own.
        other(0x87),
        other(0x87),
        other(0x05),
        other(0x0E),
        other(0x84),
    ];
    assert_eq!(r, expected);
}

#[test]
fn a_device_as_its_driver_sees_it() {
    let board = Board::default();
    let ns = board.with(
        r#"Scope (\_SB) {
            Device (SPI1) {
                Device (SPK1) {
                    Name (_HID, "CSC3551")
                    Name (_SUB, "10431F62")
                    Name (_UID, 1)
                    Method (_STA) { Return (0x0B) }
                    Method (_CRS) { Return (ResourceTemplate () { Memory32Fixed (ReadWrite, 0x1000, 0x10) }) }
                }
                Device (KBD) {
                    Name (_HID, EisaId ("PNP0303"))
                    Name (_CID, Package () { EisaId ("PNP030B"), "VEDA0303" })
                    Name (_UID, "left")
                }
                Device (GONE) { Name (_HID, "GONE0001") Name (_STA, Zero) }
                // None of what it says can be had.
                Device (BAD) {
                    Method (_HID) { Return (1 / Zero) }
                    Method (_STA) { Return ("yes") }
                    Method (_CRS) { Return (Buffer () { 0x86, 9, 0 }) }
                }
                Name (DATA, 1)
            }
        }"#,
    );
    let amplifier = AcpiDevice {
        path: "\\_SB.SPI1.SPK1".into(),
        hid: "CSC3551".into(),
        cids: vec![],
        uid: "1".into(),
        sub: "10431F62".into(),
        status: 0xB,
        resources: vec![AcpiResource::Memory { base: 0x1000, length: 0x10 }],
        resource_error: String::new(),
    };
    let nothing = |path: &str| AcpiDevice {
        path: path.into(),
        hid: String::new(),
        cids: vec![],
        uid: String::new(),
        sub: String::new(),
        status: 0xF,
        resources: vec![],
        resource_error: String::new(),
    };
    let keyboard = AcpiDevice {
        hid: "PNP0303".into(),
        cids: vec!["PNP030B".into(), "VEDA0303".into()],
        uid: "left".into(),
        ..nothing("\\_SB.SPI1.KBD")
    };
    let [first, second, bad] = &ns.children("\\_SB.SPI1")[..] else { panic!("{:?}", ns.children("\\_SB.SPI1")) };
    assert_eq!((first, second), (&amplifier, &keyboard));
    assert!(bad.resource_error.starts_with("_CRS: "), "{bad:?}");
    assert_eq!(*bad, AcpiDevice { resource_error: bad.resource_error.clone(), ..nothing("\\_SB.SPI1.BAD") });

    assert_eq!(ns.describe("\\_SB.SPI1.SPK1"), Some(amplifier));
    assert_eq!(ns.describe("\\_SB.SPI1.GONE").unwrap().status, 0);
    assert_eq!(ns.describe("\\_SB.SPI1.SPK2"), None);
    assert_eq!(ns.children("\\_SB.SPI1.SPK2"), []);
}

#[test]
fn a_dsm_answers_with_numbers() {
    let board = Board::default();
    let ns = board.with(
        r#"Scope (\_SB) {
            Device (TPD0) {
                Method (_DSM, 4, Serialized) {
                    If (Arg0 == ToUUID ("3cdff6f7-4267-4555-ad05-b30a3d8938de")) {
                        If (Arg1 == 1 && Arg2 == 1 && SizeOf (Arg3) == 0) { Return (0x20) }
                        Return (Buffer () { 3 })
                    }
                    Return (1 / Zero)
                }
            }
            Device (NONE) {}
        }"#,
    );
    let hid = hv::acpi::HID_OVER_I2C;
    let ask = |path, uuid: &[u8], function| ns.dsm(path, uuid, 1, function);
    assert_eq!(ask("\\_SB.TPD0", hid.as_bytes(), 1), Some(0x20));
    assert_eq!(ask("\\_SB.TPD0", hid.as_bytes(), 0), None);
    assert_eq!(ask("\\_SB.TPD0", &[0; 16], 1), None);
    assert_eq!(ask("\\_SB.TPD0", &[], 1), None);
    assert_eq!(ask("\\_SB.NONE", hid.as_bytes(), 1), None);
    assert_eq!(ask("\\_SB.GONE", hid.as_bytes(), 1), None);
}

#[test]
fn constants_are_the_aml_that_stands_for_them() {
    let board = Board::default();
    let ns = board.with(
        r#"Scope (\_SB) {
            Device (DEV0) {
                Name (PROP, Package () { 0x264, "cirrus,dev-index", Buffer () { 1, 2 } })
                Name (PINS, Package (300) {})
                Method (WORK) { Return (Package () { One, 0x1234 }) }
                Name (LINK, Package () { \_SB })
                Method (FAIL) { Return (1 / Zero) }
            }
        }"#,
    );
    let data = |name| ns.data("\\_SB.DEV0", name);
    let mut properties = vec![0x12, 0x1D, 3, 0x0B, 0x64, 0x02, 0x0D];
    properties.extend(b"cirrus,dev-index\0");
    properties.extend([0x11, 5, 0x0A, 2, 1, 2]);
    assert_eq!(data("PROP"), Ok(Some(properties)));
    assert_eq!(data("WORK"), Ok(Some(vec![0x12, 6, 2, 0x01, 0x0B, 0x34, 0x12])));
    assert_eq!(data("FAIL"), Err(Error::DivisionByZero));
    // What refers to an object of these tables is no constant.
    assert!(data("LINK").is_err() && data("PINS").is_err());
    // No such object, no such name, no such device.
    for name in ["NONE", "", "TOOLONG", "A.B", "\\_SB"] {
        assert_eq!(data(name), Ok(None), "{name}");
    }
    assert_eq!(ns.data("\\_SB.DEV1", "PROP"), Ok(None));
}
