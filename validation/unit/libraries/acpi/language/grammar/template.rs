// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of resource templates in source text: their end, size and dependent functions.

use acpi::bytecode::assembly::Buffer;
use acpi::bytecode::operation::Operation;
use acpi::foundation::error::Error;
use acpi::resource::descriptor::{Descriptor, Preference, Priority};
use acpi::resource::range::{PortForm, PortRange};
use acpi::resource::template::Template;

use crate::{assert_canonical, block, name, problems, translate, translations};

const fn ports(minimum: u16) -> Descriptor<'static> {
    Descriptor::Ports(PortRange {
        form: PortForm::Fixed,
        decoding: acpi::resource::range::PortDecoding::Bits10,
        minimum,
        maximum: minimum,
        alignment: 1,
        length: 8,
    })
}

const fn choice(
    compatibility: Priority,
    performance: Priority,
    is_brief: bool,
) -> Descriptor<'static> {
    Descriptor::StartDependent(Preference {
        compatibility,
        performance,
        is_brief,
    })
}

#[test]
fn templates_are_buffers_with_an_end() {
    let descriptors = [ports(1), ports(2)];
    translations! {
        "Name (_CRS, ResourceTemplate () {})" => name("_CRS", Buffer(&[0x79, 0])),
        "Name (_CRS, ResourceTemplate {})" => name("_CRS", Buffer(&[0x79, 0])),
        "Name (_CRS, ResourceTemplate () {FixedIO (1, 8) FixedIO (2, 8)})" => {
            name("_CRS", Template::new(&descriptors))
        },
        "Return (ResourceTemplate () {FixedIO (1, 8)})" => {
            Operation::Return.of((Template::new(&descriptors[..1]),))
        },
        "Name (_CRS, ResourceTemplate () {VendorLong () {}})" => {
            name("_CRS", Buffer(&[0x84, 0, 0, 0x79, 0]))
        },
    }
}

#[test]
fn dependent_functions_offer_a_choice() {
    let descriptors = [
        choice(Priority::Good, Priority::Acceptable, false),
        ports(1),
        ports(2),
        choice(Priority::Acceptable, Priority::Acceptable, true),
        ports(3),
        Descriptor::EndDependent,
        ports(4),
    ];
    translations! {
        "Name (_PRS, ResourceTemplate () {
            StartDependentFn (0, 1) {FixedIO (1, 8) FixedIO (2, 8)}
            StartDependentFnNoPri () {FixedIO (3, 8)}
            EndDependentFn ()
            FixedIO (4, 8)
        })" => name("_PRS", Template::new(&descriptors)),
    }
}

#[test]
fn what_a_descriptor_cannot_tell_is_refused() {
    let interrupt = |rest: &str| {
        format!(
            "Name (_CRS, ResourceTemplate () {{ \
                Interrupt (ResourceConsumer, Level, ActiveLow, Shared{rest}) {{5}} }})"
        )
    };
    problems! {
        "Name (_CRS, ResourceTemplate () {IRQNoFlags () {3, 4, 3}})" =>
            { Invalid(Error::ValueOutOfRange) },
        "Name (_CRS, ResourceTemplate () {IRQ (Edge, ActiveHigh) {16}})" =>
            { Invalid(Error::ValueOutOfRange) },
        "Name (_CRS, ResourceTemplate () {DMA (TypeB, NotBusMaster, Transfer8) {0, 0}})" =>
            { Invalid(Error::ValueOutOfRange) },
        "Name (_PRS, ResourceTemplate () {
            StartDependentFn (0, 0) {StartDependentFn (0, 1) {}}
            EndDependentFn ()
        })" => MisplacedTerm,
        "Name (_PRS, ResourceTemplate () {
            StartDependentFnNoPri () {StartDependentFnNoPri () {}}
            EndDependentFn ()
        })" => MisplacedTerm,
        "Name (_PRS, ResourceTemplate () {StartDependentFn (0, 0) {EndDependentFn ()}})" =>
            MisplacedTerm,
        &interrupt(", , \"SRC0\"") => TooFewArguments,
        "Name (_CRS, ResourceTemplate () {
            WordBusNumber (, MinFixed, MaxFixed, , 0, 0, 1, 0, 2, , \"SRC0\")
        })" => TooFewArguments,
    }
    for rest in ["", ", 0", ", 0, \"SRC0\"", ", , , LABL", ", 0, , LABL"] {
        assert!(translate(&block(&interrupt(rest))).is_ok(), "{rest}");
    }
}

#[test]
fn large_templates_keep_their_bytes() {
    let descriptors: Vec<_> = (0..500).map(ports).collect();
    let ports: Vec<String> = (0..500)
        .map(|port| format!("FixedIO ({port}, 8)"))
        .collect();
    let source = ports.join(" ");
    let source = format!("Name (_CRS, ResourceTemplate () {{ {source} }})");
    translations! {
        source.as_str() => name("_CRS", Template::new(&descriptors)),
    }
}

#[test]
fn descriptors_of_every_length_stay_whole() {
    for length in 0..260 {
        let numbers = vec!["0xA5"; length].join(", ");
        let source = format!(
            "Name (_CRS, ResourceTemplate () {{VendorLong () {{{numbers}}} FixedIO (1, 8)}})"
        );
        let low = u8::try_from(length % 256).unwrap();
        let mut bytes = vec![0x84, low, u8::from(length > 255)];
        bytes.extend(vec![0xA5; length]);
        bytes.extend([0x4B, 1, 0, 8, 0x79, 0]);
        translations! {
            source.as_str() => name("_CRS", Buffer(&bytes)),
        }
    }
}

const CANONICAL: [&str; 49] = [
    "IRQNoFlags () {3, 5, 15}",
    "IRQ (Level, ActiveLow, SharedAndWake) {0, 9}",
    "DMA (TypeF, BusMaster, Transfer8_16) {1, 7}",
    "DMA (Compatibility, NotBusMaster, Transfer16) {}",
    "FixedDMA (0x18, 2)",
    "FixedDMA (0x18, 2, Width256bit)",
    "IO (Decode16, 0x03F8, 0x04F8, 8, 7)",
    "FixedIO (0x02F8, 8)",
    "VendorShort () {0x01, 0x02}",
    "VendorLong () {0x01, 0x02, 0x03}",
    "Memory24 (ReadOnly, 0x1200, 0x3400, 0x10, 0x56)",
    "Memory32 (ReadWrite, 0x12000000, 0x34000000, 0x1000, 0x2000)",
    "Memory32Fixed (ReadWrite, 0xFED00000, 0x0400)",
    "Register (FFixedHW, 1, 2, 0x0000000123456789, 3)",
    "Register (PCC, 8, 0, 5)",
    "Interrupt (ResourceProducer, Edge, ActiveLow, ExclusiveAndWake, 3, \"\\\\_SB.X\") {0x10, 0x00010001}",
    "Interrupt (ResourceConsumer, Level, ActiveHigh, Exclusive, , , IRQ0) {7}",
    "Interrupt (ResourceConsumer, Level, ActiveHigh, Exclusive, , , .ZERO) {7}",
    "WordIO (ResourceConsumer, MinNotFixed, MaxNotFixed, PosDecode, EntireRange, 0, 0x1000, 0x1FFF, 0x10, 0x1000)",
    "WordIO (ResourceProducer, MinFixed, MaxFixed, SubDecode, ISAOnlyRanges, 1, 2, 3, 4, 5, 3, \"\\\\_SB.X\", PORT, TypeTranslation, SparseTranslation)",
    "DWordIO (ResourceConsumer, MinNotFixed, MaxFixed, PosDecode, NonISAOnlyRanges, 0, 0x1000, 0x1FFF, 0x10, 0x1000)",
    "QWordIO (ResourceConsumer, MinNotFixed, MaxNotFixed, PosDecode, EntireRange, 0, 1, 2, 3, 4)",
    "ExtendedIO (ResourceConsumer, MinNotFixed, MaxNotFixed, PosDecode, EntireRange, 0, 1, 2, 3, 4, 0x8000)",
    "WordMemory (ResourceConsumer, PosDecode, MinNotFixed, MaxNotFixed, NonCacheable, ReadWrite, 0, 1, 2, 3, 4)",
    "DWordMemory (ResourceProducer, SubDecode, MinFixed, MaxNotFixed, Cacheable, ReadOnly, 1, 2, 3, 4, 5, 3, \"\\\\_SB.X\", , AddressRangeACPI, TypeTranslation)",
    "QWordMemory (ResourceConsumer, PosDecode, MinNotFixed, MaxNotFixed, Prefetchable, ReadWrite, 0, 0x0000000100000000, 0x00000001FFFFFFFF, 0, 0x0000000100000000, , , , AddressRangeReserved)",
    "ExtendedMemory (ResourceConsumer, PosDecode, MinNotFixed, MaxNotFixed, WriteCombining, ReadWrite, 0, 1, 2, 3, 4, 0, , AddressRangeNVS)",
    "WordBusNumber (ResourceProducer, MinFixed, MaxFixed, PosDecode, 0, 0, 0xFF, 0, 0x0100)",
    "WordSpace (0xC0, ResourceConsumer, PosDecode, MinNotFixed, MaxNotFixed, 0x5A, 0, 1, 2, 3, 4)",
    "DWordSpace (0xC0, ResourceConsumer, PosDecode, MinNotFixed, MaxNotFixed, 0x5A, 0, 1, 2, 3, 4)",
    "QWordSpace (0xC0, ResourceConsumer, PosDecode, MinNotFixed, MaxNotFixed, 0x5A, 0, 1, 2, 3, 4, 3, \"\\\\_SB.X\")",
    "ExtendedSpace (0xC0, ResourceConsumer, PosDecode, MinNotFixed, MaxNotFixed, 0x5A, 0, 1, 2, 3, 4, 7)",
    "DWordPCC (5)",
    "GpioInt (Edge, ActiveLow, SharedAndWake, PullUp, 0x64, \"GPI0\", 0, ResourceConsumer, , RawDataBuffer () {0x07, 0x08}) {1, 0x0203}",
    "GpioIO (Shared, PullDown, 1, 2, IoRestrictionInputOnly, \"GPI0\", 0, ResourceProducer) {1, 0x0203}",
    "PinFunction (Shared, PullNone, 0x1234, \"GPI0\") {1, 0x0203}",
    "PinConfig (Exclusive, 0x0A, 0x12345678, \"GPI0\") {1, 0x0203}",
    "PinGroup (\"group\", ResourceProducer, , RawDataBuffer () {0x01, 0x02}) {1, 0x0203}",
    "PinGroupFunction (Shared, 7, \"GPI0\", 0, \"group\")",
    "PinGroupConfig (Exclusive, 1, 2, \"GPI0\", 0, \"group\", ResourceProducer, , RawDataBuffer () {0x05})",
    "I2CSerialBusV2 (0x50, DeviceInitiated, 0x00061A80, AddressingMode7Bit, \"I2C0\", 0, ResourceProducer, , Shared, RawDataBuffer () {0x01})",
    "I2CSerialBus (0x50, ControllerInitiated, 0x00061A80, AddressingMode7Bit, \"I2C0\", 0, ResourceConsumer, , RawDataBuffer () {0x01})",
    "SPISerialBusV2 (1, PolarityHigh, ThreeWireMode, 8, ControllerInitiated, 0x000F4240, ClockPolarityHigh, ClockPhaseSecond, \"SPI0\")",
    "SPISerialBus (1, PolarityHigh, ThreeWireMode, 8, ControllerInitiated, 0x000F4240, ClockPolarityHigh, ClockPhaseSecond, \"SPI0\")",
    "UARTSerialBusV2 (0x0001C200, DataBitsSeven, StopBitsTwo, 0xC0, BigEndian, ParityTypeEven, FlowControlHardware, 0x20, 0x40, \"COM0\")",
    "UARTSerialBus (0x2580, DataBitsEight, StopBitsOne, 0, LittleEndian, ParityTypeNone, FlowControlNone, 1, 2, \"COM0\")",
    "CSI2Bus (ControllerInitiated, 1, 5, \"I2C0\")",
    "ClockInput (0x03E8, 3, KHz, Variable, \"\\\\_SB.X\", 3)",
    "ClockInput (0x03E8, 3, Hz, Fixed)",
];

#[test]
fn templates_are_printed_as_they_are_written() {
    for descriptor in CANONICAL {
        assert_canonical(&format!(
            "Name (_CRS, ResourceTemplate () {{\n    {descriptor}\n}})"
        ));
    }
    let lines = CANONICAL
        .map(|descriptor| format!("    {descriptor}\n"))
        .concat();
    assert_canonical(&format!("Name (_CRS, ResourceTemplate () {{\n{lines}}})"));
}

#[test]
fn choices_are_indented() {
    assert_canonical(
        "\
Name (_PRS, ResourceTemplate () {
    StartDependentFn (0, 1) {
        FixedIO (1, 8)
        FixedIO (2, 8)
    }
    StartDependentFnNoPri () {
        FixedIO (3, 8)
    }
    EndDependentFn ()
    FixedIO (4, 8)
})",
    );
    assert_canonical("Name (_CRS, ResourceTemplate () {})");
}

#[test]
fn damaged_templates_stay_buffers() {
    for bytes in [
        "0x79",
        "0x79, 0x01",
        "0x47, 0x01, 0x79, 0x00",
        "0x7F, 0x79, 0x00",
        "0x79, 0x00, 0x79, 0x00",
        "0x22, 0x01, 0x00, 0x00",
        "0x86, 0x09, 0x00, 0x01",
        "0x89, 0x06, 0x00, 0x01, 0x00, 0x00, 0x41, 0x42, 0x43, 0x79, 0x00",
        "0x89, 0x07, 0x00, 0x01, 0x00, 0x00, 0x41, 0x00, 0x42, 0x00, 0x79, 0x00",
    ] {
        assert_canonical(&format!("Name (_CRS, Buffer () {{{bytes}}})"));
    }
}

#[test]
fn half_a_pin_is_no_pin() {
    assert_canonical(
        "\
Name (_CRS, Buffer () {
    0x90, 0x17, 0x00, 0x01, 0x00, 0x00, 0x0E, 0x00, 0x13, 0x00, 0x18, 0x00, 0x02, 0x00, 0x01, 0x00,
    0x03, 0x02, 0x67, 0x72, 0x6F, 0x75, 0x70, 0x00, 0x01, 0x02, 0x79, 0x00
})",
    );
}

#[test]
fn connections_are_printed_as_they_are_written() {
    assert_canonical(
        "\
Field (ABCD, BufferAcc, NoLock, Preserve) {
    Connection (I2CSerialBusV2 (0x50, ControllerInitiated, 1, AddressingMode7Bit, \"I2C0\")),
    EFGH, 8,
    Connection (\\_SB.PIN0),
    IJKL, 8,
    Connection (RawDataBuffer () {0x01, 0x02}),
    MNOP, 8,
    Connection (RawDataBuffer () {0x30, 0x79, 0x00})
}",
    );
}
