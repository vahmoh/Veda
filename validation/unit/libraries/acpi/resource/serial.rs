// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of serial bus connections for every bus and for vendor defined ones.

use acpi::Error;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::Text;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::serial::{
    Addressing, AsynchronousLine, CameraInterface, CharacterFormat, ClockPhase, ClockPolarity,
    DataBits, FlowControl, InterIntegratedCircuit, LineSettings, LineSignals, Parity,
    PeripheralInterface, PeripheralTiming, PhysicalLayer, SerialBus, SerialFlags, SerialProtocol,
    SerialTarget, StopBits, Wiring,
};
use acpi::resource::source::Source;

use crate::{assert_encoding, assert_round_trip, codes, positions};

const SOURCE: Source<'static> = Source {
    index: 0,
    path: Some(Text::new(b"\\S")),
};

fn check(bytes: &[u8], flags: SerialFlags, protocol: SerialProtocol, vendor: &[u8]) {
    let expected = SerialBus {
        flags,
        protocol,
        vendor,
        source: SOURCE,
        ..SerialBus::default()
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(bytes),
        Descriptor::SerialBus(expected)
    );
    assert_encoding(&expected, &bytes[3..]);
}

#[test]
fn two_wire_buses_address_their_targets() {
    let bytes = [
        0x8E, 20, 0, 2, 0, 1, 6, 1, 0x42, 1, 8, 0, 0x80, 0x1A, 6, 0, 0x2C, 0, 0xAA, 0xBB, b'\\',
        b'S', 0,
    ];
    let circuit = InterIntegratedCircuit {
        addressing: Addressing {
            is_ten_bit: true,
            legacy_register: 0x42,
        },
        target: SerialTarget {
            hertz: 400_000,
            address: 0x2C,
        },
    };
    let flags = SerialFlags {
        is_device_initiated: false,
        is_consumer: true,
        is_shared: true,
    };
    check(
        &bytes,
        flags,
        SerialProtocol::InterIntegratedCircuit(circuit),
        &[0xAA, 0xBB],
    );
}

#[test]
fn peripheral_interfaces_select_their_targets() {
    let bytes = [
        0x8E, 21, 0, 2, 0, 2, 2, 3, 0, 1, 9, 0, 0x40, 0x42, 0x0F, 0, 8, 1, 1, 2, 1, b'\\', b'S', 0,
    ];
    let timing = PeripheralTiming {
        hertz: 1_000_000,
        data_bits: 8,
        phase: ClockPhase::Second,
        polarity: ClockPolarity::StartsHigh,
        selection: 0x0102,
    };
    let wiring = Wiring {
        is_three_wire: true,
        is_selected_high: true,
    };
    let flags = SerialFlags {
        is_consumer: true,
        ..SerialFlags::default()
    };
    check(
        &bytes,
        flags,
        SerialProtocol::PeripheralInterface(PeripheralInterface { wiring, timing }),
        &[],
    );
}

#[test]
fn asynchronous_lines_describe_their_characters() {
    let bytes = [
        0x8E, 22, 0, 2, 0, 3, 2, 0xB5, 0, 1, 10, 0, 0, 0xC2, 1, 0, 32, 0, 16, 0, 1, 0xC0, b'\\',
        b'S', 0,
    ];
    let format = CharacterFormat {
        flow_control: FlowControl::Hardware,
        stop_bits: StopBits::One,
        data_bits: DataBits::Eight,
        is_big_endian: true,
    };
    let settings = LineSettings {
        baud: 115_200,
        receive_queue: 32,
        transmit_queue: 16,
        parity: Parity::Even,
        signals: LineSignals {
            clear_to_send: true,
            request_to_send: true,
            ..LineSignals::default()
        },
    };
    let flags = SerialFlags {
        is_consumer: true,
        ..SerialFlags::default()
    };
    check(
        &bytes,
        flags,
        SerialProtocol::AsynchronousLine(AsynchronousLine { format, settings }),
        &[],
    );
}

#[test]
fn cameras_and_vendors_have_no_fixed_data() {
    let bytes = [
        0x8E, 13, 0, 2, 0, 4, 2, 0x0D, 0, 1, 1, 0, 0x99, b'\\', b'S', 0,
    ];
    let link = CameraInterface {
        physical_layer: PhysicalLayer::DifferentialPairs,
        port: 3,
    };
    let flags = SerialFlags {
        is_consumer: true,
        ..SerialFlags::default()
    };
    check(
        &bytes,
        flags,
        SerialProtocol::CameraInterface(link),
        &[0x99],
    );
    let bytes = [
        0x8E, 13, 0, 2, 0, 0xC0, 2, 0x0D, 0x0E, 1, 1, 0, 0x99, b'\\', b'S', 0,
    ];
    check(
        &bytes,
        flags,
        SerialProtocol::Unknown {
            kind: 0xC0,
            flags: 0x0E0D,
        },
        &[0x99],
    );
}

#[test]
fn older_revisions_survive() {
    let bytes = [
        0x8E, 18, 0, 1, 0, 1, 2, 0, 0, 1, 6, 0, 0xA0, 0x86, 1, 0, 0x50, 0, b'\\', b'S', 0,
    ];
    let Descriptor::SerialBus(bus) = assert_round_trip::<Descriptor<'_>>(&bytes) else {
        panic!("this is a serial bus");
    };
    assert_eq!((bus.revision, bus.protocol_revision), (1, 1));
}

#[test]
fn short_protocol_data_is_refused() {
    let bytes = [0x8E, 14, 0, 1, 0, 1, 0, 0, 0, 1, 5, 0, 0, 0, 0, 0, 0];
    let outcome = Reader::new(&bytes).read::<Descriptor<'_>>();
    assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 16 }));
    let bytes = [0x8E, 9, 0, 1, 0, 4, 0, 0, 0, 1, 1, 0];
    let outcome = Reader::new(&bytes).read::<Descriptor<'_>>();
    assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 12 }));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        FlowControl: u8 {
            Disabled = 0,
            Hardware = 1,
            Software = 2,
        }
        StopBits: u8 {
            Zero = 0,
            One = 1,
            OneAndHalf = 2,
            Two = 3,
        }
        DataBits: u8 {
            Five = 0,
            Six = 1,
            Seven = 2,
            Eight = 3,
            Nine = 4,
        }
        Parity: u8 {
            Absent = 0,
            Even = 1,
            Odd = 2,
            Mark = 3,
            Space = 4,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        LineSignals {
            carrier_detect = 2,
            ring_indicator = 3,
            data_set_ready = 4,
            data_terminal_ready = 5,
            clear_to_send = 6,
            request_to_send = 7,
        }
        CameraInterface {
            physical_layer = 0..=1,
            port = 2..=7,
        }
    }
}
