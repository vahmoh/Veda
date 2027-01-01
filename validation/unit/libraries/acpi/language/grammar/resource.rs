// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that every resource macro assembles the descriptor of the typed model.

use acpi::Error;
use acpi::bytecode::assembly::Buffer;
use acpi::bytecode::operation::Operation;
use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::list::List;
use acpi::foundation::text::Text;
use acpi::language::document::diagnostic::Problem;
use acpi::resource::address::{
    AddressRange, Caching, MemoryAttributes, MemoryUsage, PortAttributes, PortCoverage, RangeForm,
    RangeKind,
};
use acpi::resource::channel::{
    ChannelMode, ChannelTiming, ChannelWidth, Channels, FixedChannel, TransferSize,
};
use acpi::resource::clock::{ClockInput, ClockMode, FrequencyScale};
use acpi::resource::descriptor::{Descriptor, Preference, Priority};
use acpi::resource::interrupt::{ExtendedInterrupts, Interrupts, Polarity, Signaling, Trigger};
use acpi::resource::pin::{
    PinConfiguration, PinConnection, PinFlags, PinFunction, PinGroup, PinGroupConfiguration,
    PinGroupFunction, PinMode, PinPull, PinRestriction, PinRole, PinSetting, PinSharing, PinUsage,
};
use acpi::resource::range::{MemoryForm, MemoryRange, PortDecoding, PortForm, PortRange};
use acpi::resource::serial::{
    Addressing, AsynchronousLine, CameraInterface, CharacterFormat, ClockPhase, ClockPolarity,
    DataBits, FlowControl, InterIntegratedCircuit, LineSettings, LineSignals, Parity,
    PeripheralInterface, PeripheralTiming, PhysicalLayer, SerialBus, SerialFlags, SerialProtocol,
    SerialTarget, StopBits, Wiring,
};
use acpi::resource::source::Source;
use acpi::resource::template::Template;

use crate::{assemble, block, compile, is_faithful, name, path, print, problems, seal, translate};

macro_rules! descriptors {
    ($($source:expr => $descriptor:expr,)*) => {
        $(
            let descriptors = [$descriptor];
            let code = compile(&format!("Name (_CRS, ResourceTemplate () {{ {} }})", $source));
            let expected = assemble(name("_CRS", Template::new(&descriptors)));
            assert_eq!(code, expected, "{}", $source);
            assert!(is_faithful(&seal(*b"SSDT", 2, &code), &()), "{}", $source);
        )*
    };
}

const SOURCE: Option<Source<'static>> = Some(Source {
    index: 3,
    path: Some(Text::new(b"\\_SB.X")),
});

#[test]
fn memory_and_ports_are_ranges() {
    descriptors! {
        "Memory24 (ReadOnly, 0x1200, 0x3400, 0x10, 0x56)" => Descriptor::Memory(MemoryRange {
            form: MemoryForm::Bits24,
            is_writable: false,
            minimum: 0x0012_0000,
            maximum: 0x0034_0000,
            alignment: 0x10,
            length: 0x5600,
        }),
        "Memory32 (, 0x12000000, 0x34000000, 0x1000, 0x2000, MEM0)" => {
            Descriptor::Memory(MemoryRange {
                form: MemoryForm::Bits32,
                is_writable: true,
                minimum: 0x1200_0000,
                maximum: 0x3400_0000,
                alignment: 0x1000,
                length: 0x2000,
            })
        },
        "Memory32Fixed (ReadWrite, 0xFED00000, 0x400)" => Descriptor::Memory(MemoryRange {
            form: MemoryForm::Fixed,
            is_writable: true,
            minimum: 0xFED0_0000,
            maximum: 0xFED0_0000,
            alignment: 1,
            length: 0x400,
        }),
        "IO (Decode16, 0x3F8, 0x4F8, 8, 7, COM0)" => Descriptor::Ports(PortRange {
            form: PortForm::Relocatable,
            decoding: PortDecoding::Bits16,
            minimum: 0x3F8,
            maximum: 0x4F8,
            alignment: 8,
            length: 7,
        }),
        "FixedIO (0x2F8, 8)" => Descriptor::Ports(PortRange {
            form: PortForm::Fixed,
            decoding: PortDecoding::Bits10,
            minimum: 0x2F8,
            maximum: 0x2F8,
            alignment: 1,
            length: 8,
        }),
        "Register (FFixedHW, 1, 2, 0x123456789, 3)" => Descriptor::Register(GenericAddress {
            space: AddressSpace::FixedHardware,
            width: 1,
            offset: 2,
            access: AccessSize::DoubleWord,
            address: 0x1_2345_6789,
        }),
        "Register (PCC, 8, 0, 5)" => Descriptor::Register(GenericAddress {
            space: AddressSpace::PlatformCommunicationsChannel,
            width: 8,
            offset: 0,
            access: AccessSize::Undefined,
            address: 5,
        }),
    }
}

#[test]
fn interrupts_and_channels_are_lines() {
    let numbers = [16, 0x1_0001];
    descriptors! {
        "IRQNoFlags () {3, 5, 15}" => Descriptor::Interrupts(Interrupts {
            lines: 1 << 3 | 1 << 5 | 1 << 15,
            signaling: Signaling {
                trigger: Trigger::Edge,
                ..Signaling::default()
            },
            is_brief: true,
        }),
        "IRQ (Level, ActiveLow, SharedAndWake) {0, 9}" => Descriptor::Interrupts(Interrupts {
            lines: 1 | 1 << 9,
            signaling: Signaling {
                trigger: Trigger::Level,
                polarity: Polarity::ActiveLow,
                is_shared: true,
                is_wake_capable: true,
            },
            is_brief: false,
        }),
        "Interrupt (ResourceProducer, Edge, ActiveLow, ExclusiveAndWake, 3, \"\\\\_SB.X\") {16, 0x10001}" => {
            Descriptor::ExtendedInterrupts(ExtendedInterrupts {
                signaling: Signaling {
                    trigger: Trigger::Edge,
                    polarity: Polarity::ActiveLow,
                    is_shared: false,
                    is_wake_capable: true,
                },
                is_consumer: false,
                numbers: numbers[..].into(),
                source: SOURCE,
            })
        },
        "Interrupt (, Level, ActiveHigh, , 0, \"\\\\_SB.X\") {}" => {
            Descriptor::ExtendedInterrupts(ExtendedInterrupts {
                is_consumer: true,
                source: Some(Source {
                    index: 0,
                    path: Some(Text::new(b"\\_SB.X")),
                }),
                ..ExtendedInterrupts::default()
            })
        },
        "Interrupt (, Level, ActiveHigh, , 3) {}" => {
            Descriptor::ExtendedInterrupts(ExtendedInterrupts {
                is_consumer: true,
                source: Some(Source {
                    index: 3,
                    path: None,
                }),
                ..ExtendedInterrupts::default()
            })
        },
        "Interrupt (, Level, ActiveHigh) {}" => {
            Descriptor::ExtendedInterrupts(ExtendedInterrupts {
                is_consumer: true,
                ..ExtendedInterrupts::default()
            })
        },
        "DMA (TypeF, , Transfer8_16) {1, 7}" => Descriptor::Channels(Channels {
            lines: 0x82,
            mode: ChannelMode {
                transfer: TransferSize::ByteAndWord,
                is_bus_master: true,
                timing: ChannelTiming::TypeF,
            },
        }),
        "DMA (Compatibility, NotBusMaster, Transfer16, DMA0) {}" => Descriptor::Channels(Channels {
            lines: 0,
            mode: ChannelMode {
                transfer: TransferSize::Word,
                ..ChannelMode::default()
            },
        }),
        "FixedDMA (0x18, 2)" => Descriptor::FixedChannel(FixedChannel {
            request_line: 0x18,
            channel: 2,
            width: ChannelWidth::Bits32,
        }),
        "FixedDMA (0x18, 2, Width256bit)" => Descriptor::FixedChannel(FixedChannel {
            request_line: 0x18,
            channel: 2,
            width: ChannelWidth::Bits256,
        }),
    }
}

const PORTS: PortAttributes = PortAttributes {
    coverage: PortCoverage::AllPorts,
    is_translated_to_memory: false,
    is_sparse: false,
};

const WRITABLE: MemoryAttributes = MemoryAttributes {
    is_writable: true,
    caching: Caching::Uncacheable,
    usage: MemoryUsage::General,
    is_translated_to_ports: false,
};

fn range() -> AddressRange<'static> {
    AddressRange {
        is_consumer: true,
        minimum: 0x1000,
        maximum: 0x1FFF,
        translation: 0x10,
        length: 0x1000,
        ..AddressRange::default()
    }
}

#[test]
fn ports_have_ranges_of_four_sizes() {
    descriptors! {
        "WordIO (, , , , , 0, 0x1000, 0x1FFF, 0x10, 0x1000)" => Descriptor::Addresses(AddressRange {
            form: RangeForm::Word,
            kind: RangeKind::Ports(PORTS),
            ..range()
        }),
        "WordIO (ResourceProducer, MinFixed, MaxFixed, SubDecode, ISAOnlyRanges, 1, 2, 3, 4, 5, 3, \"\\\\_SB.X\", NAM0, TypeTranslation, SparseTranslation)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::Word,
                kind: RangeKind::Ports(PortAttributes {
                    coverage: PortCoverage::LegacyPorts,
                    is_translated_to_memory: true,
                    is_sparse: true,
                }),
                is_consumer: false,
                is_subtractive: true,
                is_minimum_fixed: true,
                is_maximum_fixed: true,
                granularity: 1,
                minimum: 2,
                maximum: 3,
                translation: 4,
                length: 5,
                source: SOURCE,
            })
        },
        "DWordIO (ResourceConsumer, MinNotFixed, MaxFixed, PosDecode, NonISAOnlyRanges, 0, 0x1000, 0x1FFF, 0x10, 0x1000)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::DoubleWord,
                kind: RangeKind::Ports(PortAttributes {
                    coverage: PortCoverage::NonLegacyPorts,
                    ..PORTS
                }),
                is_maximum_fixed: true,
                ..range()
            })
        },
        "QWordIO (, , , , , 0, 0x1000, 0x1FFF, 0x10, 0x1000)" => Descriptor::Addresses(AddressRange {
            form: RangeForm::QuadWord,
            kind: RangeKind::Ports(PORTS),
            ..range()
        }),
        "ExtendedIO (, , , , , 0, 0x1000, 0x1FFF, 0x10, 0x1000, 0x8000)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::Extended {
                    revision: 1,
                    attributes: 0x8000,
                },
                kind: RangeKind::Ports(PORTS),
                ..range()
            })
        },
    }
}

#[test]
fn memory_has_ranges_of_four_sizes() {
    descriptors! {
        "WordMemory (, , , , , , 0, 0x1000, 0x1FFF, 0x10, 0x1000)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::Word,
                kind: RangeKind::Memory(WRITABLE),
                ..range()
            })
        },
        "DWordMemory (ResourceProducer, SubDecode, MinFixed, MaxNotFixed, Cacheable, ReadOnly, 1, 2, 3, 4, 5, 3, \"\\\\_SB.X\", NAM0, AddressRangeACPI, TypeTranslation)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::DoubleWord,
                kind: RangeKind::Memory(MemoryAttributes {
                    is_writable: false,
                    caching: Caching::Cacheable,
                    usage: MemoryUsage::DescriptionTables,
                    is_translated_to_ports: true,
                }),
                is_consumer: false,
                is_subtractive: true,
                is_minimum_fixed: true,
                is_maximum_fixed: false,
                granularity: 1,
                minimum: 2,
                maximum: 3,
                translation: 4,
                length: 5,
                source: SOURCE,
            })
        },
        "QWordMemory (, , , , Prefetchable, , 0, 0x100000000, 0x1FFFFFFFF, 0, 0x100000000, , , , AddressRangeReserved)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::QuadWord,
                kind: RangeKind::Memory(MemoryAttributes {
                    caching: Caching::Prefetchable,
                    usage: MemoryUsage::Reserved,
                    ..WRITABLE
                }),
                is_consumer: true,
                minimum: 0x1_0000_0000,
                maximum: 0x1_FFFF_FFFF,
                length: 0x1_0000_0000,
                ..AddressRange::default()
            })
        },
        "ExtendedMemory (, , , , WriteCombining, ReadWrite, 0, 0x1000, 0x1FFF, 0x10, 0x1000, , , AddressRangeNVS)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::Extended {
                    revision: 1,
                    attributes: 0,
                },
                kind: RangeKind::Memory(MemoryAttributes {
                    caching: Caching::WriteCombining,
                    usage: MemoryUsage::NonVolatileStorage,
                    ..WRITABLE
                }),
                ..range()
            })
        },
    }
}

#[test]
fn bus_numbers_and_channels_are_ranges() {
    descriptors! {
        "WordBusNumber (ResourceProducer, MinFixed, MaxFixed, PosDecode, 0, 0, 0xFF, 0, 0x100)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::Word,
                kind: RangeKind::BusNumbers,
                is_minimum_fixed: true,
                is_maximum_fixed: true,
                maximum: 0xFF,
                length: 0x100,
                ..AddressRange::default()
            })
        },
        "DWordPCC (5)" => Descriptor::Addresses(AddressRange {
            form: RangeForm::DoubleWord,
            kind: RangeKind::CommunicationChannels,
            is_minimum_fixed: true,
            is_maximum_fixed: true,
            minimum: 5,
            maximum: 5,
            length: 1,
            ..AddressRange::default()
        }),
    }
}

#[test]
fn unknown_spaces_have_ranges_of_four_sizes() {
    descriptors! {
        "WordSpace (0xC0, , , , , 0x5A, 0, 0x1000, 0x1FFF, 0x10, 0x1000)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::Word,
                kind: RangeKind::Unknown {
                    kind: 0xC0,
                    attributes: 0x5A,
                },
                ..range()
            })
        },
        "DWordSpace (0xC0, , , , , 0x5A, 0, 0x1000, 0x1FFF, 0x10, 0x1000)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::DoubleWord,
                kind: RangeKind::Unknown {
                    kind: 0xC0,
                    attributes: 0x5A,
                },
                ..range()
            })
        },
        "QWordSpace (0xC0, , , , , 0x5A, 0, 0x1000, 0x1FFF, 0x10, 0x1000, 3, \"\\\\_SB.X\")" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::QuadWord,
                kind: RangeKind::Unknown {
                    kind: 0xC0,
                    attributes: 0x5A,
                },
                source: SOURCE,
                ..range()
            })
        },
        "ExtendedSpace (0xC0, , , , , 0x5A, 0, 0x1000, 0x1FFF, 0x10, 0x1000, 7)" => {
            Descriptor::Addresses(AddressRange {
                form: RangeForm::Extended {
                    revision: 1,
                    attributes: 7,
                },
                kind: RangeKind::Unknown {
                    kind: 0xC0,
                    attributes: 0x5A,
                },
                ..range()
            })
        },
    }
}

const CONTROLLER: Source<'static> = Source {
    index: 0,
    path: Some(Text::new(b"GPI0")),
};

#[test]
fn pins_are_connected() {
    let pins: List<'_, u16> = [1, 0x203][..].into();
    descriptors! {
        "GpioInt (Edge, ActiveLow, SharedAndWake, PullUp, 100, \"GPI0\", 0, ResourceConsumer, PIN0, RawDataBuffer () {7, 8}) {1, 0x203}" => {
            Descriptor::PinConnection(PinConnection {
                usage: PinUsage {
                    mode: PinMode::Interrupt(Signaling {
                        trigger: Trigger::Edge,
                        polarity: Polarity::ActiveLow,
                        is_shared: true,
                        is_wake_capable: true,
                    }),
                    is_consumer: true,
                },
                pull: PinPull::Up,
                debounce_timeout: 100,
                pins,
                source: CONTROLLER,
                vendor: &[7, 8],
                ..PinConnection::default()
            })
        },
        "GpioInt (Edge, ActiveHigh, , PullDefault, , \"GPI0\", 5) {1, 0x203}" => {
            Descriptor::PinConnection(PinConnection {
                usage: PinUsage {
                    mode: PinMode::Interrupt(Signaling {
                        trigger: Trigger::Edge,
                        ..Signaling::default()
                    }),
                    is_consumer: true,
                },
                pins,
                source: Source {
                    index: 5,
                    ..CONTROLLER
                },
                ..PinConnection::default()
            })
        },
        "GpioIO (Shared, PullDown, 1, 2, IoRestrictionInputOnly, \"GPI0\", 0, ResourceProducer) {1, 0x203}" => {
            Descriptor::PinConnection(PinConnection {
                usage: PinUsage {
                    mode: PinMode::InputOutput {
                        restriction: PinRestriction::InputOnly,
                        is_shared: true,
                    },
                    is_consumer: false,
                },
                pull: PinPull::Down,
                debounce_timeout: 1,
                drive_strength: 2,
                pins,
                source: CONTROLLER,
                ..PinConnection::default()
            })
        },
    }
}

#[test]
fn pins_are_configured_and_grouped() {
    let pins: List<'_, u16> = [1, 0x203][..].into();
    descriptors! {
        "PinFunction (Shared, PullNone, 0x1234, \"GPI0\", 0, ResourceConsumer) {1, 0x203}" => {
            Descriptor::PinFunction(PinFunction {
                sharing: PinSharing { is_shared: true },
                pull: PinPull::Disabled,
                function: 0x1234,
                pins,
                source: CONTROLLER,
                ..PinFunction::default()
            })
        },
        "PinConfig (, 0x0A, 0x12345678, \"GPI0\") {1, 0x203}" => {
            Descriptor::PinConfiguration(PinConfiguration {
                flags: PinFlags {
                    is_consumer: true,
                    is_shared: false,
                },
                setting: PinSetting::DriveStrength,
                value: 0x1234_5678,
                pins,
                source: CONTROLLER,
                ..PinConfiguration::default()
            })
        },
        "PinGroup (\"group\", , GRP0, RawDataBuffer (2) {1, 2}) {1, 0x203}" => {
            Descriptor::PinGroup(PinGroup {
                role: PinRole { is_consumer: false },
                pins,
                label: "group".into(),
                vendor: &[1, 2],
                ..PinGroup::default()
            })
        },
        "PinGroupFunction (Shared, 7, \"GPI0\", 0, \"group\")" => {
            Descriptor::PinGroupFunction(PinGroupFunction {
                flags: PinFlags {
                    is_consumer: true,
                    is_shared: true,
                },
                function: 7,
                source: CONTROLLER,
                label: "group".into(),
                ..PinGroupFunction::default()
            })
        },
        "PinGroupConfig (Exclusive, 1, 2, \"GPI0\", 0, \"group\", ResourceProducer, , RawDataBuffer () {5})" => {
            Descriptor::PinGroupConfiguration(PinGroupConfiguration {
                setting: PinSetting::BiasPullUp,
                value: 2,
                source: CONTROLLER,
                label: "group".into(),
                vendor: &[5],
                ..PinGroupConfiguration::default()
            })
        },
    }
}

const CIRCUIT: Source<'static> = Source {
    index: 0,
    path: Some(Text::new(b"I2C0")),
};

const FLAGS: SerialFlags = SerialFlags {
    is_device_initiated: false,
    is_consumer: true,
    is_shared: false,
};

#[test]
fn circuits_and_peripherals_are_serial_buses() {
    let circuit = SerialProtocol::InterIntegratedCircuit(InterIntegratedCircuit {
        addressing: Addressing::default(),
        target: SerialTarget {
            hertz: 400_000,
            address: 0x50,
        },
    });
    let wires = SerialProtocol::PeripheralInterface(PeripheralInterface {
        wiring: Wiring {
            is_three_wire: true,
            is_selected_high: true,
        },
        timing: PeripheralTiming {
            hertz: 1_000_000,
            data_bits: 8,
            phase: ClockPhase::Second,
            polarity: ClockPolarity::StartsHigh,
            selection: 1,
        },
    });
    descriptors! {
        "I2cSerialBusV2 (0x50, ControllerInitiated, 400000, AddressingMode7Bit, \"I2C0\")" => {
            Descriptor::SerialBus(SerialBus {
                flags: FLAGS,
                protocol: circuit,
                source: CIRCUIT,
                ..SerialBus::default()
            })
        },
        "I2cSerialBusV2 (0x50, DeviceInitiated, 400000, , \"I2C0\", 0, ResourceProducer, , Shared, RawDataBuffer () {1})" => {
            Descriptor::SerialBus(SerialBus {
                flags: SerialFlags {
                    is_device_initiated: true,
                    is_consumer: false,
                    is_shared: true,
                },
                protocol: circuit,
                source: CIRCUIT,
                vendor: &[1],
                ..SerialBus::default()
            })
        },
        "I2cSerialBus (0x50, , 400000, , \"I2C0\", , , NAM0, RawDataBuffer () {1})" => {
            Descriptor::SerialBus(SerialBus {
                revision: 1,
                flags: FLAGS,
                protocol: circuit,
                source: CIRCUIT,
                vendor: &[1],
                ..SerialBus::default()
            })
        },
        "SpiSerialBusV2 (1, PolarityHigh, ThreeWireMode, 8, , 1000000, ClockPolarityHigh, ClockPhaseSecond, \"I2C0\")" => {
            Descriptor::SerialBus(SerialBus {
                flags: FLAGS,
                protocol: wires,
                source: CIRCUIT,
                ..SerialBus::default()
            })
        },
        "SpiSerialBus (1, PolarityHigh, ThreeWireMode, 8, , 1000000, ClockPolarityHigh, ClockPhaseSecond, \"I2C0\")" => {
            Descriptor::SerialBus(SerialBus {
                revision: 1,
                flags: FLAGS,
                protocol: wires,
                source: CIRCUIT,
                ..SerialBus::default()
            })
        },
    }
}

#[test]
fn lines_and_cameras_are_serial_buses() {
    let line = SerialProtocol::AsynchronousLine(AsynchronousLine {
        format: CharacterFormat {
            flow_control: FlowControl::Hardware,
            stop_bits: StopBits::Two,
            data_bits: DataBits::Seven,
            is_big_endian: true,
        },
        settings: LineSettings {
            baud: 115_200,
            receive_queue: 0x20,
            transmit_queue: 0x40,
            parity: Parity::Even,
            signals: LineSignals {
                clear_to_send: true,
                request_to_send: true,
                ..LineSignals::default()
            },
        },
    });
    let plain = SerialProtocol::AsynchronousLine(AsynchronousLine {
        format: CharacterFormat {
            stop_bits: StopBits::One,
            data_bits: DataBits::Eight,
            ..CharacterFormat::default()
        },
        settings: LineSettings {
            baud: 9600,
            receive_queue: 1,
            transmit_queue: 2,
            ..LineSettings::default()
        },
    });
    descriptors! {
        "UartSerialBusV2 (115200, DataBitsSeven, StopBitsTwo, 0xC0, BigEndian, ParityTypeEven, FlowControlHardware, 0x20, 0x40, \"I2C0\")" => {
            Descriptor::SerialBus(SerialBus {
                flags: FLAGS,
                protocol: line,
                source: CIRCUIT,
                ..SerialBus::default()
            })
        },
        "UartSerialBus (9600, , , 0, , , , 1, 2, \"I2C0\")" => {
            Descriptor::SerialBus(SerialBus {
                revision: 1,
                flags: FLAGS,
                protocol: plain,
                source: CIRCUIT,
                ..SerialBus::default()
            })
        },
        "Csi2Bus (, 1, 5, \"I2C0\")" => {
            Descriptor::SerialBus(SerialBus {
                revision: 1,
                flags: FLAGS,
                protocol: SerialProtocol::CameraInterface(CameraInterface {
                    physical_layer: PhysicalLayer::DifferentialPairs,
                    port: 5,
                }),
                source: CIRCUIT,
                ..SerialBus::default()
            })
        },
    }
}

#[test]
fn everything_else_has_a_macro_too() {
    let good = Preference {
        compatibility: Priority::Good,
        performance: Priority::Poor,
        is_brief: false,
    };
    descriptors! {
        "ClockInput (1000, 3, KHz, Variable, \"\\\\_SB.X\", 3)" => {
            Descriptor::ClockInput(ClockInput {
                mode: ClockMode {
                    is_variable: true,
                    scale: FrequencyScale::Kilohertz,
                },
                divisor: 3,
                numerator: 1000,
                source: SOURCE,
                ..ClockInput::default()
            })
        },
        "ClockInput (1000, 3, Hz, Fixed)" => {
            Descriptor::ClockInput(ClockInput {
                divisor: 3,
                numerator: 1000,
                ..ClockInput::default()
            })
        },
        "VendorShort (VND0) {1, 2, 3, 4, 5, 6, 7}" => {
            Descriptor::SmallVendor(&[1, 2, 3, 4, 5, 6, 7])
        },
        "VendorLong () {1, 2, 3}" => Descriptor::Vendor(&[1, 2, 3]),
        "StartDependentFn (0, 2) {}" => Descriptor::StartDependent(good),
        "EndDependentFn ()" => Descriptor::EndDependent,
    }
}

type Layout<'data, 'operand> = (&'data str, &'data str, &'data [&'operand str]);

const USAGE: &str = "ResourceProducer *ResourceConsumer";
const SHARING: &str = "*Exclusive Shared ExclusiveAndWake SharedAndWake";
const PULLS: &str = "PullDefault PullUp PullDown PullNone";

const LAYOUTS: [Layout<'static, 'static>; 36] = [
    ("IRQNoFlags (LABL) {?}", "22 00 00", &["_INT 8:16 lines"]),
    (
        "IRQ (?, ?, ?, LABL) {?}",
        "23 00 00 00",
        &[
            "_HE_ 24:1 Level Edge",
            "_LL_ 27:1 ActiveHigh ActiveLow",
            "_SHR 28:2 SHARING",
            "_INT 8:16 lines",
        ],
    ),
    (
        "DMA (?, ?, ?, LABL) {?}",
        "2A 00 00",
        &[
            "_TYP 21:2 Compatibility TypeA TypeB TypeF",
            "_BM_ 18:1 NotBusMaster *BusMaster",
            "_SIZ 16:2 Transfer8 Transfer8_16 Transfer16",
            "_DMA 8:8 lines",
        ],
    ),
    ("StartDependentFnNoPri () {}", "30", &[]),
    ("StartDependentFn (?, ?) {}", "31 00", &["- 8:2", "- 10:2"]),
    ("EndDependentFn ()", "38", &[]),
    (
        "IO (?, ?, ?, ?, ?, LABL)",
        "47 00 00 00 00 00 00 00",
        &[
            "_DEC 8:1 Decode10 Decode16",
            "_MIN 16:16",
            "_MAX 32:16",
            "_ALN 48:8",
            "_LEN 56:8",
        ],
    ),
    ("FixedIO (?, ?, LABL)", "4B 00 00 00", &["_BAS 8:16", "_LEN 24:8"]),
    (
        "FixedDMA (?, ?, ?, LABL)",
        "55 00 00 00 00 00",
        &[
            "_DMA 8:16",
            "_TYP 24:16",
            "_SIZ 40:8 Width8bit Width16bit *Width32bit Width64bit Width128bit Width256bit",
        ],
    ),
    ("VendorShort (LABL) {?}", "71 00", &["- 8:8"]),
    (
        "Memory24 (?, ?, ?, ?, ?, LABL)",
        "81 09 00 00 00 00 00 00 00 00 00 00",
        &[
            "_RW_ 24:1 ReadOnly *ReadWrite",
            "_MIN 32:16",
            "_MAX 48:16",
            "_ALN 64:16",
            "_LEN 80:16",
        ],
    ),
    (
        "Register (?, ?, ?, ?, ?, LABL)",
        "82 0C 00 00 00 00 00 00 00 00 00 00 00 00 00",
        &[
            "_ASI 24:8 SystemMemory SystemIO PCI_Config EmbeddedControl SMBus SystemCMOS PciBarTarget
                IPMI GeneralPurposeIo GenericSerialBus PCC PlatformRtMechanism FFixedHW=127",
            "_RBW 32:8",
            "_RBO 40:8",
            "_ADR 56:64",
            "_ASZ 48:8 *0",
        ],
    ),
    ("VendorLong (LABL) {?}", "84 01 00 00", &["- 24:8"]),
    (
        "Memory32 (?, ?, ?, ?, ?, LABL)",
        "85 11 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00",
        &[
            "_RW_ 24:1 ReadOnly *ReadWrite",
            "_MIN 32:32",
            "_MAX 64:32",
            "_ALN 96:32",
            "_LEN 128:32",
        ],
    ),
    (
        "Memory32Fixed (?, ?, ?, LABL)",
        "86 09 00 00 00 00 00 00 00 00 00 00",
        &["_RW_ 24:1 ReadOnly *ReadWrite", "_BAS 32:32", "_LEN 64:32"],
    ),
    (
        "Interrupt (?, ?, ?, ?, , , LABL) {?}",
        "89 06 00 00 01 00 00 00 00",
        &[
            "- 24:1 USAGE",
            "_HE_ 25:1 Level Edge",
            "_LL_ 26:1 ActiveHigh ActiveLow",
            "_SHR 27:2 SHARING",
            "_INT 40:32",
        ],
    ),
    (
        "WordBusNumber (?, ?, ?, ?, ?, ?, ?, ?, ?, , , LABL)",
        "88 0D 00 02 00 00 00 00 00 00 00 00 00 00 00 00",
        &[
            "- 32:1 USAGE",
            "_MIF 34:1 *MinNotFixed MinFixed",
            "_MAF 35:1 *MaxNotFixed MaxFixed",
            "_DEC 33:1 *PosDecode SubDecode",
            "_GRA 48:16",
            "_MIN 64:16",
            "_MAX 80:16",
            "_TRA 96:16",
            "_LEN 112:16",
        ],
    ),
    (
        "WordPCC (?, , , LABL)",
        "87 17 00 0A 0C 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 01 00 00 00",
        &["_MIN 80,112:32"],
    ),
    (
        "DWordPCC (?, , , LABL)",
        "87 17 00 0A 0C 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 01 00 00 00",
        &["_MIN 80,112:32"],
    ),
    (
        "QWordPCC (?, , , LABL)",
        "87 17 00 0A 0C 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 01 00 00 00",
        &["_MIN 80,112:32"],
    ),
    (
        "GpioInt (?, ?, ?, ?, ?, \"A\", ?, ?, LABL) {?}",
        "8C 18 00 01 00 00 00 00 00 00 00 00 00 00 17 00 00 19 00 1B 00 00 00 00 00 41 00",
        &[
            "_MOD 56:1 Level Edge",
            "_POL 57:2 ActiveHigh ActiveLow ActiveBoth",
            "_SHR 59:2 SHARING",
            "_PPI 72:8 PULLS",
            "_DBT 96:16 *0",
            "- 128:8 *0",
            "- 40:1 USAGE",
            "_PIN 184:16",
        ],
    ),
    (
        "GpioIo (?, ?, ?, ?, ?, \"A\", ?, ?, LABL) {?}",
        "8C 18 00 01 01 00 00 00 00 00 00 00 00 00 17 00 00 19 00 1B 00 00 00 00 00 41 00",
        &[
            "_SHR 59:2 SHARING",
            "_PPI 72:8 PULLS",
            "_DBT 96:16 *0",
            "_DRS 80:16 *0",
            "_IOR 56:2 *IoRestrictionNone IoRestrictionInputOnly IoRestrictionOutputOnly
                IoRestrictionNoneAndPreserve",
            "- 128:8 *0",
            "- 40:1 USAGE",
            "_PIN 184:16",
        ],
    ),
    (
        "PinFunction (?, ?, ?, \"A\", ?, , LABL) {?}",
        "8D 13 00 01 00 00 00 00 00 12 00 00 14 00 16 00 00 00 00 00 41 00",
        &[
            "_SHR 32:1 *Exclusive Shared",
            "_PPI 48:8 PULLS",
            "_FUN 56:16",
            "- 88:8 *0",
            "_PIN 144:16",
        ],
    ),
    (
        "PinConfig (?, ?, ?, \"A\", ?, ?, LABL) {?}",
        "8F 15 00 01 00 00 00 00 00 00 00 14 00 00 16 00 18 00 00 00 00 00 41 00",
        &[
            "_SHR 32:1 *Exclusive Shared",
            "_TYP 48:8",
            "_VAL 56:32",
            "- 104:8 *0",
            "- 33:1 USAGE",
            "_PIN 160:16",
        ],
    ),
    (
        "PinGroup (\"A\", ?, LABL) {?}",
        "90 0F 00 01 00 00 0E 00 10 00 12 00 00 00 00 00 41 00",
        &["- 32:1 *ResourceProducer ResourceConsumer", "_PIN 112:16"],
    ),
    (
        "PinGroupFunction (?, ?, \"A\", ?, \"B\", ?, LABL)",
        "91 12 00 01 00 00 00 00 00 11 00 13 00 15 00 00 00 41 00 42 00",
        &[
            "_SHR 32:1 *Exclusive Shared",
            "_FUN 48:16",
            "- 64:8 *0",
            "- 33:1 USAGE",
        ],
    ),
    (
        "PinGroupConfig (?, ?, ?, \"A\", ?, \"B\", ?, LABL)",
        "92 15 00 01 00 00 00 00 00 00 00 00 14 00 16 00 18 00 00 00 41 00 42 00",
        &[
            "_SHR 32:1 *Exclusive Shared",
            "_TYP 48:8",
            "_VAL 56:32",
            "- 88:8 *0",
            "- 33:1 USAGE",
        ],
    ),
    (
        "ClockInput (?, ?, ?, ?)",
        "93 09 00 01 00 00 00 00 00 00 00 00",
        &["- 64:32", "- 48:16", "- 33:2 Hz KHz MHz", "- 32:1 Fixed Variable"],
    ),
    (
        "Csi2Bus (?, ?, ?, \"A\", ?, ?, LABL)",
        "8E 0B 00 01 00 04 00 00 00 01 00 00 41 00",
        &[
            "_SLV 48:1 *ControllerInitiated DeviceInitiated",
            "_PHY 56:2",
            "_PRT 58:6 *0",
            "- 32:8 *0",
            "- 49:1 USAGE",
        ],
    ),
    (
        "I2cSerialBus (?, ?, ?, ?, \"A\", ?, ?, LABL)",
        "8E 11 00 01 00 01 00 00 00 01 06 00 00 00 00 00 00 00 41 00",
        &[
            "_ADR 128:16",
            "_SLV 48:1 *ControllerInitiated DeviceInitiated",
            "_SPE 96:32",
            "_MOD 56:1 *AddressingMode7Bit AddressingMode10Bit",
            "- 32:8 *0",
            "- 49:1 USAGE",
        ],
    ),
    (
        "I2cSerialBusV2 (?, ?, ?, ?, \"A\", ?, ?, LABL, ?)",
        "8E 11 00 02 00 01 00 00 00 01 06 00 00 00 00 00 00 00 41 00",
        &[
            "_ADR 128:16",
            "_SLV 48:1 *ControllerInitiated DeviceInitiated",
            "_SPE 96:32",
            "_MOD 56:1 *AddressingMode7Bit AddressingMode10Bit",
            "- 32:8 *0",
            "- 49:1 USAGE",
            "_SHR 50:1 *Exclusive Shared",
        ],
    ),
    (
        "SpiSerialBus (?, ?, ?, ?, ?, ?, ?, ?, \"A\", ?, ?, LABL)",
        "8E 14 00 01 00 02 00 00 00 01 09 00 00 00 00 00 00 00 00 00 00 41 00",
        &[
            "_ADR 152:16",
            "_DPL 57:1 *PolarityLow PolarityHigh",
            "_MOD 56:1 *FourWireMode ThreeWireMode",
            "_LEN 128:8",
            "_SLV 48:1 *ControllerInitiated DeviceInitiated",
            "_SPE 96:32",
            "_POL 144:8 ClockPolarityLow ClockPolarityHigh",
            "_PHA 136:8 ClockPhaseFirst ClockPhaseSecond",
            "- 32:8 *0",
            "- 49:1 USAGE",
        ],
    ),
    (
        "SpiSerialBusV2 (?, ?, ?, ?, ?, ?, ?, ?, \"A\", ?, ?, LABL, ?)",
        "8E 14 00 02 00 02 00 00 00 01 09 00 00 00 00 00 00 00 00 00 00 41 00",
        &[
            "_ADR 152:16",
            "_DPL 57:1 *PolarityLow PolarityHigh",
            "_MOD 56:1 *FourWireMode ThreeWireMode",
            "_LEN 128:8",
            "_SLV 48:1 *ControllerInitiated DeviceInitiated",
            "_SPE 96:32",
            "_POL 144:8 ClockPolarityLow ClockPolarityHigh",
            "_PHA 136:8 ClockPhaseFirst ClockPhaseSecond",
            "- 32:8 *0",
            "- 49:1 USAGE",
            "_SHR 50:1 *Exclusive Shared",
        ],
    ),
    (
        "UartSerialBus (?, ?, ?, ?, ?, ?, ?, ?, ?, \"A\", ?, ?, LABL)",
        "8E 15 00 01 00 03 00 00 00 01 0A 00 00 00 00 00 00 00 00 00 00 00 41 00",
        &[
            "_SPE 96:32",
            "_LEN 60:3 DataBitsFive DataBitsSix DataBitsSeven *DataBitsEight DataBitsNine",
            "_STB 58:2 StopBitsZero *StopBitsOne StopBitsOnePlusHalf StopBitsTwo",
            "_LIN 168:8",
            "_END 63:1 *LittleEndian BigEndian",
            "_PAR 160:8 *ParityTypeNone ParityTypeEven ParityTypeOdd ParityTypeMark
                ParityTypeSpace",
            "_FLC 56:2 *FlowControlNone FlowControlHardware FlowControlXon",
            "_RXL 128:16",
            "_TXL 144:16",
            "- 32:8 *0",
            "- 49:1 USAGE",
        ],
    ),
    (
        "UartSerialBusV2 (?, ?, ?, ?, ?, ?, ?, ?, ?, \"A\", ?, ?, LABL, ?)",
        "8E 15 00 02 00 03 00 00 00 01 0A 00 00 00 00 00 00 00 00 00 00 00 41 00",
        &[
            "_SPE 96:32",
            "_LEN 60:3 DataBitsFive DataBitsSix DataBitsSeven *DataBitsEight DataBitsNine",
            "_STB 58:2 StopBitsZero *StopBitsOne StopBitsOnePlusHalf StopBitsTwo",
            "_LIN 168:8",
            "_END 63:1 *LittleEndian BigEndian",
            "_PAR 160:8 *ParityTypeNone ParityTypeEven ParityTypeOdd ParityTypeMark
                ParityTypeSpace",
            "_FLC 56:2 *FlowControlNone FlowControlHardware FlowControlXon",
            "_RXL 128:16",
            "_TXL 144:16",
            "- 32:8 *0",
            "- 49:1 USAGE",
            "_SHR 50:1 *Exclusive Shared",
        ],
    ),
    (
        "GpioInt (Level, ActiveHigh, Exclusive, PullDefault, 0, \"A\", 0, ResourceProducer) {0, ?}",
        "8C 1A 00 01 00 00 00 00 00 00 00 00 00 00 17 00 00 1B 00 1D 00 00 00 00 00 00 00 41 00",
        &["- 200:16"],
    ),
];

struct Operand {
    tag: &'static str,
    places: Vec<usize>,
    width: usize,
    values: Vec<(String, u64)>,
    default: Option<u64>,
    is_list: bool,
}

impl Operand {
    fn read(description: &'static str) -> Self {
        let (tag, description) = description.split_once(' ').unwrap();
        let (place, values) = description.split_once(' ').unwrap_or((description, ""));
        let (places, width) = place.split_once(':').unwrap();
        let width = width.parse().unwrap();
        let words = match values {
            "USAGE" => USAGE,
            "SHARING" => SHARING,
            "PULLS" => PULLS,
            _ => values,
        };
        let highest = u64::MAX >> (64 - width);
        let mut default = None;
        let mut values: Vec<_> = words
            .split_whitespace()
            .filter(|word| *word != "lines" && *word != "*0")
            .zip(0..)
            .map(|(word, index)| {
                let (word, code) = word.split_once('=').unwrap_or((word, ""));
                let code = code.parse().unwrap_or(index);
                if word.starts_with('*') {
                    default = Some(code);
                }
                (word.replace('*', ""), code)
            })
            .collect();
        if words == "lines" {
            values.extend((0..width).map(|line| (line.to_string(), 1 << line)));
        } else if values.is_empty() {
            default = (words == "*0").then_some(0);
            let numbers = [0, 1, highest / 2 + 1, highest];
            values.extend(numbers.map(|number| (number.to_string(), number)));
        }
        Self {
            tag,
            places: places
                .split(',')
                .map(|place| place.parse().unwrap())
                .collect(),
            width,
            values,
            default,
            is_list: words == "lines",
        }
    }

    fn excess(&self) -> Option<(String, Problem)> {
        if self.is_list {
            let problem = Problem::Invalid(Error::ValueOutOfRange);
            return Some((self.width.to_string(), problem));
        }
        let excess = u32::try_from(self.width).ok()?;
        let excess = 1_u64.checked_shl(excess)?;
        Some((excess.to_string(), Problem::ValueOutOfRange))
    }

    fn value(&self, index: usize) -> (&str, u64) {
        let (word, code) = &self.values[index];
        (word, *code)
    }

    fn insert(&self, code: u64, bytes: &mut [u8]) {
        for place in &self.places {
            for bit in 0..self.width {
                let position = place + bit;
                bytes[position / 8] |= u8::from(code >> bit & 1 != 0) << (position % 8);
            }
        }
    }
}

fn spelled(template: &str, words: &[&str]) -> String {
    let mut words = words.iter();
    let pieces = template.split_inclusive('?').map(|piece| {
        let word = words.next().copied().unwrap_or_default();
        piece.replace('?', word)
    });
    pieces.collect()
}

fn words_of(text: &str) -> Vec<String> {
    let words = text.split(|letter: char| !letter.is_alphanumeric() && letter != '_');
    let words = words.filter(|word| !word.is_empty());
    let words = words.map(|word| match word.strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).unwrap().to_string(),
        None if word == "Ones" => u64::MAX.to_string(),
        None => word.to_lowercase(),
    });
    words.collect()
}

fn assert_layout((template, bytes, operands): Layout<'_, 'static>) {
    let head: Vec<_> = bytes
        .split(' ')
        .map(|byte| u8::from_str_radix(byte, 16).unwrap())
        .collect();
    let operands: Vec<_> = operands.iter().copied().map(Operand::read).collect();
    let lowest: Vec<_> = operands.iter().map(|operand| operand.value(0)).collect();
    let highest: Vec<_> = operands
        .iter()
        .map(|operand| operand.value(operand.values.len() - 1))
        .collect();
    let check = |values: &[(&str, u64)]| {
        let words: Vec<_> = values.iter().map(|(word, _)| *word).collect();
        let source = spelled(template, &words);
        let mut expected = head.clone();
        for (operand, (_, code)) in operands.iter().zip(values) {
            operand.insert(*code, &mut expected);
        }
        expected.extend([0x79, 0]);
        let code = compile(&format!("Name (RSRC, ResourceTemplate () {{{source}}})"));
        assert_eq!(code, assemble(name("RSRC", Buffer(&expected))), "{source}");
        let printed = print(&seal(*b"SSDT", 2, &code), &());
        let (_, shown) = printed.split_once("ResourceTemplate").unwrap();
        let mut shown = words_of(shown).into_iter();
        if shown.next() != words_of(template).into_iter().next() {
            return;
        }
        let written = operands.iter().zip(values);
        for (operand, (_, code)) in written.filter(|(own, (_, code))| own.default != Some(*code)) {
            let (word, _) = operand
                .values
                .iter()
                .find(|value| value.1 == *code)
                .unwrap();
            let word = word.to_lowercase();
            assert!(shown.any(|other| other == word), "{printed} lacks {word}");
        }
    };
    for background in [&lowest, &highest] {
        check(background);
        for (index, operand) in operands.iter().enumerate() {
            let mut values = background.clone();
            for (word, code) in &operand.values {
                values[index] = (word, *code);
                check(&values);
            }
            if let Some(default) = operand.default {
                values[index] = ("", default);
                check(&values);
            }
        }
    }
    let words: Vec<_> = lowest.iter().map(|(word, _)| *word).collect();
    for (index, operand) in operands.iter().enumerate() {
        if let Some((excess, problem)) = operand.excess() {
            let mut words = words.clone();
            words[index] = &excess;
            let source = spelled(template, &words);
            let source = block(&format!("Name (RSRC, ResourceTemplate () {{{source}}})"));
            let refused = translate(&source).unwrap_err();
            assert_eq!(refused.problem, problem, "{source}");
        }
    }
    for operand in operands.iter().filter(|operand| operand.tag != "-") {
        let source = spelled(template, &words);
        let source = format!("Name (RSRC, ResourceTemplate () {{EndDependentFn () {source}}})");
        let position = u64::try_from(operand.places[0] + 8).unwrap();
        let bits = Operation::CreateField.of((path("RSRC"), position, 1_u8, path("FLD0")));
        let term = format!("CreateField (RSRC, LABL.{}, 1, FLD0)", operand.tag);
        let code = compile(&format!("{source} {term}"));
        assert!(
            code.ends_with(&assemble(bits)),
            "{template} {}",
            operand.tag
        );
        let unit = if operand.width < 8 { 1 } else { 8 };
        let bytes = Operation::CreateByteField.of((path("RSRC"), position / unit, path("FLD0")));
        let term = format!("CreateByteField (RSRC, LABL.{}, FLD0)", operand.tag);
        let code = compile(&format!("{source} {term}"));
        assert!(
            code.ends_with(&assemble(bytes)),
            "{template} {}",
            operand.tag
        );
    }
}

#[test]
fn every_argument_has_its_place() {
    LAYOUTS.into_iter().for_each(assert_layout);
}

#[test]
fn addresses_of_every_size_have_the_same_flags() {
    let usage = "- 32:1 USAGE";
    let [decoding, minimum, maximum] = [
        "_DEC 33:1 *PosDecode SubDecode",
        "_MIF 34:1 *MinNotFixed MinFixed",
        "_MAF 35:1 *MaxNotFixed MaxFixed",
    ];
    let ports = [
        "_RNG 40:2 NonISAOnlyRanges=1 ISAOnlyRanges=2 *EntireRange=3",
        "_TTP 44:1 *TypeStatic TypeTranslation",
        "_TRS 45:1 *DenseTranslation SparseTranslation",
    ];
    let memory = [
        "_MEM 41:2 *NonCacheable Cacheable WriteCombining Prefetchable",
        "_RW_ 40:1 ReadOnly *ReadWrite",
        "_MTP 43:2 *AddressRangeMemory AddressRangeReserved AddressRangeACPI AddressRangeNVS",
        "_TTP 45:1 *TypeStatic TypeTranslation",
    ];
    let words = [
        "_GRA 48:16",
        "_MIN 64:16",
        "_MAX 80:16",
        "_TRA 96:16",
        "_LEN 112:16",
    ];
    let double_words = [
        "_GRA 48:32",
        "_MIN 80:32",
        "_MAX 112:32",
        "_TRA 144:32",
        "_LEN 176:32",
    ];
    let quad_words = [
        "_GRA 48:64",
        "_MIN 112:64",
        "_MAX 176:64",
        "_TRA 240:64",
        "_LEN 304:64",
    ];
    let extended = [
        "_GRA 64:64",
        "_MIN 128:64",
        "_MAX 192:64",
        "_TRA 256:64",
        "_LEN 320:64",
    ];
    for (size, tag, length, numbers) in [
        ("Word", "88 0D 00", 16, words),
        ("DWord", "87 17 00", 26, double_words),
        ("QWord", "8A 2B 00", 46, quad_words),
        ("Extended", "8B 35 00", 56, extended),
    ] {
        let is_extended = size == "Extended";
        let (middle, attributes): (_, &[_]) = if is_extended {
            ("?, LABL", &["_ATT 384:64 *0"])
        } else {
            (", , LABL", &[])
        };
        let bytes = |kind: u8| {
            let revision = u8::from(is_extended);
            let start = format!("{tag} {kind:02X} 00 00 {revision:02X}");
            start + &" 00".repeat(length - 7)
        };
        let places = "?, ?, ?, ?, ?";
        assert_layout((
            &format!("{size}IO ({places}, {places}, {middle}, ?, ?)"),
            &bytes(1),
            &[
                &[usage, minimum, maximum, decoding, ports[0]][..],
                &numbers,
                attributes,
                &ports[1..],
            ]
            .concat(),
        ));
        assert_layout((
            &format!("{size}Memory (?, {places}, {places}, {middle}, ?, ?)"),
            &bytes(0),
            &[
                &[usage, decoding, minimum, maximum, memory[0], memory[1]][..],
                &numbers,
                attributes,
                &memory[2..],
            ]
            .concat(),
        ));
        for (word, kind, kinds) in [("?", 0, &["- 24:8"][..]), ("0xC0", 0xC0, &[])] {
            assert_layout((
                &format!("{size}Space ({word}, {places}, {places}, {middle})"),
                &bytes(kind),
                &[
                    kinds,
                    &[usage, decoding, minimum, maximum, "- 40:8"],
                    &numbers,
                    attributes,
                ]
                .concat(),
            ));
        }
    }
}

#[test]
fn impossible_descriptors_are_refused() {
    problems! {
        "Name (_CRS, ResourceTemplate () {IRQNoFlags () {16}})" => Invalid(Error::ValueOutOfRange),
        "Name (_CRS, ResourceTemplate () {DMA (TypeA, , Transfer8) {8}})" => {
            Invalid(Error::ValueOutOfRange)
        },
        "Name (_CRS, ResourceTemplate () {VendorShort () {1, 2, 3, 4, 5, 6, 7, 8}})" => {
            Invalid(Error::ValueOutOfRange)
        },
        "Name (_CRS, ResourceTemplate () {IO (Decode16, 0x10000, 0, 0, 0)})" => ValueOutOfRange,
        "Name (_CRS, ResourceTemplate () {IO (Decode16, 0, 0, 0)})" => TooFewArguments,
        "Name (_CRS, ResourceTemplate () {IO (Decode16, Local0, 0, 0, 0)})" => NotConstant,
        "Name (_CRS, ResourceTemplate () {IO (Decode16, 0, 0, 0, 0, NAM0, 1)})" => TooManyArguments,
        "Name (_CRS, ResourceTemplate () {IO (Decode16, 0, 0, 0, 0, NAM0.NAM1)})" => InvalidName,
        "Name (_CRS, ResourceTemplate () {1})" => MisplacedTerm,
        "Name (_CRS, ResourceTemplate () {1 2 @})" => MisplacedTerm,
        "Name (_CRS, ResourceTemplate () {EndDependentFn})" => InvalidName,
        "Name (_CRS, ResourceTemplate () {IRQNoFlags () {\"text\"}})" => NotConstant,
        "Name (_PRS, ResourceTemplate () {StartDependentFn (IRQ (1), 0) {}})" => NotConstant,
        "Name (_CRS, ResourceTemplate () {Interrupt (, Edge, ActiveBoth) {1}})" => ValueOutOfRange,
        "Name (_CRS, IO (Decode16, 0, 0, 0, 0))" => InvalidName,
    }
}

#[test]
fn numbers_and_offsets_have_to_fit() {
    let translate = |descriptor: String| {
        let source = block(&format!(
            "Name (_CRS, ResourceTemplate () {{{descriptor}}})"
        ));
        translate(&source).map(drop)
    };
    let interrupts = |count: usize| {
        let numbers = vec!["7"; count].join(", ");
        format!("Interrupt (, Edge, ActiveHigh) {{{numbers}}}")
    };
    let pin = |length: usize| {
        let source = "A".repeat(length);
        format!("GpioInt (Edge, ActiveHigh, , PullUp, , \"{source}\") {{1}}")
    };
    let end = 23 + 2 + 1;
    for (largest, larger) in [
        (interrupts(0xFF), interrupts(0x100)),
        (pin(0xFFFF - end), pin(0x1_0000 - end)),
    ] {
        assert_eq!(translate(largest), Ok(()));
        let problem = translate(larger).unwrap_err().problem;
        assert_eq!(problem, Problem::Invalid(Error::ValueOutOfRange));
    }
}

#[test]
fn oversized_descriptors_are_refused() {
    let source = |length: usize| {
        block(&format!(
            "Name (_CRS, ResourceTemplate () {{
                I2cSerialBusV2 (0x50, , 100000, , \"{}\")
            }})",
            "A".repeat(length)
        ))
    };
    let largest = 0xFFFF - 16;
    assert_eq!(
        translate(&source(largest)).map(|table| table.len()),
        Ok(36 + 0xFFFF + 19)
    );
    let problem = translate(&source(largest + 1)).unwrap_err().problem;
    assert_eq!(problem, Problem::Invalid(Error::ValueOutOfRange));
}
