// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The serial port console redirection table (SPCR), which describes the console port.

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::{Body, record};
use crate::foundation::text::Text;
use crate::table::system::header::Description;

record! {
    pub struct ConsoleRedirection<'data> {
        interface: SerialInterface,
        _: 3,
        register: GenericAddress,
        interrupt_kinds: InterruptKinds,
        legacy_interrupt: u8,
        global_interrupt: u32,
        rate: LineRate,
        parity: u8,
        stop_bits: u8 = 1,
        flow_control: FlowControl,
        terminal: TerminalKind,
        language: u8,
        device_identifier: u16 = 0xFFFF,
        vendor_identifier: u16 = 0xFFFF,
        bus: u8,
        device: u8,
        function: u8,
        flags: ConsoleFlags,
        segment: u8,
        clock_hertz: u32,
        naming: Option<ConsoleNaming<'data>>,
    }
}

impl<'data> Description<'data> for ConsoleRedirection<'data> {
    const SIGNATURE: [u8; 4] = *b"SPCR";
    const REVISION: u8 = 4;
}

record! {
    pub struct ConsoleNaming<'data> in Body<80> {
        precise_rate: u32,
        let length: u16 = device,
        let offset: u16 = at device,
        device: Text<'data>[length at offset],
    }
}

enumeration! {
    pub enum SerialInterface: u8 {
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
}

bits! {
    pub struct InterruptKinds: u8 {
        legacy: bool = 0,
        advanced: bool = 1,
        streamlined: bool = 2,
        arm_generic: bool = 3,
        platform_level: bool = 4,
    }
}

enumeration! {
    pub enum LineRate: u8 {
        AsConfigured = 0,
        Bits9600 = 3,
        Bits19200 = 4,
        Bits57600 = 6,
        Bits115200 = 7,
    }
}

bits! {
    pub struct FlowControl: u8 {
        needs_carrier: bool = 0,
        uses_hardware: bool = 1,
        uses_software: bool = 2,
    }
}

enumeration! {
    pub enum TerminalKind: u8 {
        Vt100 = 0,
        ExtendedVt100 = 1,
        VtUtf8 = 2,
        Ansi = 3,
    }
}

bits! {
    pub struct ConsoleFlags: u32 {
        must_stay_enabled: bool = 0,
    }
}
