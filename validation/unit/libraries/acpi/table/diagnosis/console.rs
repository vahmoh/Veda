// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the serial port console redirection table in its old and new forms.

use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::text::Text;
use acpi::table::diagnosis::console::{
    ConsoleFlags, ConsoleNaming, ConsoleRedirection, FlowControl, InterruptKinds, LineRate,
    SerialInterface, TerminalKind,
};
use acpi::table::system::header::Table;

use crate::{assert_table, codes, positions, register, seal, wire};

fn console() -> ConsoleRedirection<'static> {
    ConsoleRedirection {
        interface: SerialInterface::ArmGeneric,
        register: GenericAddress {
            space: AddressSpace::SystemMemory,
            width: 32,
            offset: 0,
            access: AccessSize::DoubleWord,
            address: 0x0900_0000,
        },
        interrupt_kinds: InterruptKinds {
            legacy: true,
            arm_generic: true,
            ..InterruptKinds::default()
        },
        legacy_interrupt: 4,
        global_interrupt: 33,
        rate: LineRate::Bits115200,
        flow_control: FlowControl {
            uses_software: true,
            ..FlowControl::default()
        },
        terminal: TerminalKind::VtUtf8,
        bus: 1,
        device: 2,
        function: 3,
        flags: ConsoleFlags {
            must_stay_enabled: true,
        },
        segment: 4,
        clock_hertz: 24_000_000,
        ..ConsoleRedirection::default()
    }
}

fn encoded_console() -> Vec<u8> {
    wire![
        [0x0E_u8, 0, 0, 0],
        register(0, 32, 0, 3, 0x0900_0000),
        [0b1001_u8, 4],
        33_u32,
        [7_u8, 0, 1, 0b100, 2, 0],
        0xFFFF_u16,
        0xFFFF_u16,
        [1_u8, 2, 3],
        1_u32,
        4_u8,
        24_000_000_u32,
    ]
}

#[test]
fn older_tables_end_before_the_name() {
    let bytes = seal(*b"SPCR", 2, &encoded_console());
    assert_eq!(bytes.len(), 80);
    let table = Table::<ConsoleRedirection<'_>>::parse(&bytes).unwrap();
    assert_eq!(table.revision, 2);
    assert_eq!(table.content, console());
}

#[test]
fn newer_tables_name_the_device() {
    let expected = ConsoleRedirection {
        naming: Some(ConsoleNaming {
            precise_rate: 1_500_000,
            device: Text::from("\\_SB.UAR0"),
        }),
        ..console()
    };
    let content = wire![
        encoded_console(),
        1_500_000_u32,
        10_u16,
        88_u16,
        b"\\_SB.UAR0\0",
    ];
    assert_table(&expected, &seal(*b"SPCR", 4, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        SerialInterface: u8 {
            Full16550 = 0x00,
            Subset16550 = 0x01,
            Max311xe = 0x02,
            ArmPl011 = 0x03,
            Msm8x60 = 0x04,
            Nvidia16550 = 0x05,
            TexasInstrumentsOmap = 0x06,
            Apm88xxxx = 0x08,
            Msm8974 = 0x09,
            Sam5250 = 0x0A,
            IntelUsif = 0x0B,
            Imx6 = 0x0C,
            ArmGenericWide = 0x0D,
            ArmGeneric = 0x0E,
            ArmDebugChannel = 0x0F,
            Bcm2835 = 0x10,
            Sdm845Slow = 0x11,
            Described16550 = 0x12,
            Sdm845Fast = 0x13,
            IntelLowPower = 0x14,
            SupervisorConsole = 0x15,
        }
        LineRate: u8 {
            AsConfigured = 0,
            Bits9600 = 3,
            Bits19200 = 4,
            Bits57600 = 6,
            Bits115200 = 7,
        }
        TerminalKind: u8 {
            Vt100 = 0,
            ExtendedVt100 = 1,
            VtUtf8 = 2,
            Ansi = 3,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        InterruptKinds {
            legacy = 0,
            advanced = 1,
            streamlined = 2,
            arm_generic = 3,
            platform_level = 4,
        }
        FlowControl {
            needs_carrier = 0,
            uses_hardware = 1,
            uses_software = 2,
        }
    }
}
