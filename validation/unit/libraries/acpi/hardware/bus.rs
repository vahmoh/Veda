// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the management bus behind an embedded controller, with a battery at its end.

use acpi::bytecode::attribute::AccessAttribute;
use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::{Error, Result};
use acpi::foundation::platform::{Location, Platform, Width};
use acpi::hardware::bus::{Alarm, BusProtocol, BusRequest, BusStatus, ManagementBus};
use acpi::machine::host::{Direction, Transaction};
use acpi::machine::namespace::Node;

use crate::codes;
use crate::hardware::controller::{MEMORY, controller, react};
use crate::machine::host::{Gremlin, Simulator};

const BASE: u64 = MEMORY + 0x20;
const BATTERY: u8 = 0x0B;
const LAST_PROTOCOL: u64 = 0x9000;

fn perform(host: &mut Simulator, location: Location, written: Option<u64>) {
    react(host, location, written);
    let registers = host.load(BASE, 0x28);
    let (protocol, address, command) = (registers[0], registers[2], registers[3]);
    if protocol == 0 || written.is_none() {
        return;
    }
    host.store(LAST_PROTOCOL, &[protocol]);
    let store = 0x10_0000 + u64::from(command) * 0x40;
    let mut status = 0;
    match protocol & 0x7F {
        _ if address != BATTERY << 1 => status = 0x10,
        0x02..=0x05 => host.store(BASE + 4, &[0x42]),
        0x06 => host.store(store, &registers[4..5]),
        0x08 => host.store(store, &registers[4..6]),
        0x0A => {
            let count = usize::from(registers[0x24]);
            host.store(store, &registers[4..4 + count]);
            host.store(store + 0x3F, &[registers[0x24]]);
        }
        0x07 | 0x09 => host.store(BASE + 4, &host.load(store, 2)),
        0x0B => {
            host.store(BASE + 4, &host.load(store, 32));
            host.store(BASE + 0x24, &host.load(store + 0x3F, 1));
        }
        0x0C => host.store(BASE + 4, &[registers[5], registers[4]]),
        0x0D => {
            let count = usize::from(registers[0x24]);
            let reversed: Vec<u8> = registers[4..4 + count].iter().rev().copied().collect();
            host.store(BASE + 4, &reversed);
        }
        _ => status = 0x19,
    }
    let alarm = registers[1] & 0x40;
    host.store(BASE + 1, &[0x80 | alarm | status]);
    host.store(BASE, &[0]);
}

fn bus() -> (ManagementBus, Simulator) {
    let host = Simulator {
        react: Some(perform),
        ..Simulator::default()
    };
    (ManagementBus::new(controller(), 0x2017, false), host)
}

const fn request(protocol: BusProtocol, command: u8, length: usize) -> BusRequest {
    BusRequest {
        protocol,
        address: BATTERY,
        command,
        length,
    }
}

#[test]
fn every_protocol_reaches_the_device() {
    let (bus, mut host) = bus();
    assert_eq!(bus.query(), 0x17);
    let mut data = [0; 32];
    data[..3].copy_from_slice(&[1, 2, 3]);
    let done = |length| Ok((BusStatus::Success, length));
    for (protocol, sent, received) in [
        (BusProtocol::WriteQuick, 0, 0),
        (BusProtocol::ReadQuick, 0, 0),
        (BusProtocol::SendByte, 1, 0),
        (BusProtocol::WriteByte, 1, 0),
        (BusProtocol::WriteWord, 2, 0),
        (BusProtocol::WriteBlock, 40, 0),
        (BusProtocol::WriteBlock, 3, 0),
    ] {
        let request = request(protocol, u8::from(protocol), sent);
        assert_eq!(bus.execute(&mut host, request, &mut data), done(received));
        assert_eq!(host.load(LAST_PROTOCOL, 1), [protocol.into()]);
        let count = u8::try_from(sent.min(32)).unwrap();
        assert!([count, 0].contains(&host.load(BASE + 0x24, 1)[0]));
    }
    assert_eq!(host.load(0x10_0000 + 6 * 0x40, 2), [1, 0]);
    assert_eq!(host.load(0x10_0000 + 8 * 0x40, 3), [1, 2, 0]);
    let mut answer = [0xEE; 32];
    host.store(BASE + 4, &[0xAA; 0x21]);
    let byte = request(BusProtocol::ReadByte, 6, 32);
    assert_eq!(bus.execute(&mut host, byte, &mut answer), done(1));
    assert_eq!(host.load(BASE + 6, 0x1F), [0xAA; 0x1F]);
    let mut answer = [0xEE; 32];
    let block = request(BusProtocol::ReadBlock, 0x0A, 0);
    assert_eq!(bus.execute(&mut host, block, &mut answer), done(3));
    assert_eq!(answer[..4], [1, 2, 3, 0xEE]);
    host.store(0x10_0000 + 9 * 0x40 + 0x3F, &[0xFF]);
    let block = request(BusProtocol::ReadBlock, 9, 0);
    assert_eq!(bus.execute(&mut host, block, &mut [0; 32]), done(32));
    let word = request(BusProtocol::ReadWord, 8, 0);
    assert_eq!(bus.execute(&mut host, word, &mut answer), done(2));
    assert_eq!(answer[..3], [1, 2, 3]);
    let byte = request(BusProtocol::ReceiveByte, 0, 0);
    assert_eq!(bus.execute(&mut host, byte, &mut answer), done(1));
    assert_eq!(answer[0], 0x42);
    let call = request(BusProtocol::CallProcess, 0, 2);
    assert_eq!(bus.execute(&mut host, call, &mut answer), done(2));
    assert_eq!(answer[..2], [2, 0x42]);
}

#[test]
fn failures_are_reported_by_status() {
    let (bus, mut host) = bus();
    let stranger = BusRequest {
        address: 9,
        ..request(BusProtocol::ReadByte, 0, 0)
    };
    let mut data = [0; 32];
    assert_eq!(
        bus.execute(&mut host, stranger, &mut data),
        Ok((BusStatus::AddressNotAcknowledged, 0))
    );
    let strange = request(BusProtocol::Unknown(0x55), 0, 64);
    assert_eq!(
        bus.execute(&mut host, strange, &mut data),
        Ok((BusStatus::UnsupportedProtocol, 0))
    );
}

#[test]
fn packet_checks_are_requested_by_the_highest_bit() {
    let (_, mut host) = bus();
    let bus = ManagementBus::new(controller(), 0x2017, true);
    host.react = Some(|host, location, written| {
        react(host, location, written);
        let protocol = host.load(BASE, 1)[0];
        if written.is_some() && protocol != 0 {
            host.store(LAST_PROTOCOL, &[protocol]);
            host.store(BASE, &[0]);
        }
    });
    for (protocol, expected) in [
        (BusProtocol::ReadByte, 0x87),
        (BusProtocol::WriteQuick, 0x82),
    ] {
        let request = request(protocol, 0, 0);
        bus.execute(&mut host, request, &mut [0; 32]).unwrap();
        assert_eq!(host.load(LAST_PROTOCOL, 1), [expected]);
    }
}

#[test]
fn a_stuck_bus_is_given_up() {
    let (bus, mut host) = bus();
    host.react = Some(react);
    let mut data = [0; 32];
    let request = request(BusProtocol::ReadByte, 0, 0);
    let outcome = bus.execute(&mut host, request, &mut data);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    let before = host.load(BASE, 0x28);
    assert_eq!(before[..4], [0x07, 0, BATTERY << 1, 0]);
    host.store(BASE + 1, &[0x5A]);
    let another = BusRequest {
        command: 0x33,
        ..request
    };
    let outcome = bus.execute(&mut host, another, &mut data);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert_eq!(host.load(BASE, 4), [0x07, 0x5A, BATTERY << 1, 0]);
}

#[derive(Default)]
struct Frozen {
    looks: u32,
    reads: u32,
}

impl Platform for Frozen {
    fn read(&mut self, _: Location, _: Width) -> Result<u64> {
        self.reads += 1;
        Ok(if self.reads.is_multiple_of(50) { 1 } else { 2 })
    }

    fn write(&mut self, _: Location, _: Width, _: u64) -> Result<()> {
        Ok(())
    }

    fn time(&mut self) -> u64 {
        self.looks += 1;
        0
    }

    fn stall(&mut self, _: u64) {}
}

#[test]
fn waits_within_waits_share_their_patience_with_a_frozen_clock() {
    let mut frozen = Frozen::default();
    let bus = ManagementBus::new(controller(), 0x2017, false);
    let request = request(BusProtocol::ReadByte, 0, 0);
    let outcome = bus.execute(&mut frozen, request, &mut [0; 32]);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert!(frozen.looks < (1 << 20) + 100, "{} looks", frozen.looks);
}

fn exchange(
    host: &mut Simulator,
    (attribute, direction): (AccessAttribute, Direction),
    command: u64,
    buffer: &mut [u8],
) -> Result<()> {
    let bus = ManagementBus::new(controller(), 0x2017, false);
    let mut transaction = Transaction {
        region: Node::ROOT,
        space: AddressSpace::SystemManagementBus,
        direction,
        address: u64::from(BATTERY) << 8 | command,
        offset: 0,
        bits: 8,
        attribute,
        access_length: 0,
        connection: &[],
        buffer,
    };
    bus.exchange(host, &mut transaction)
}

#[test]
fn methods_reach_the_bus_through_regions() {
    let (_, mut host) = bus();
    let mut buffer = [0; 34];
    buffer[..6].copy_from_slice(&[0, 4, 9, 8, 7, 6]);
    let write = (AccessAttribute::Block, Direction::Write);
    exchange(&mut host, write, 3, &mut buffer).unwrap();
    assert_eq!(buffer[..2], [0, 0]);
    let mut buffer = [0xEE; 34];
    let read = (AccessAttribute::Block, Direction::Read);
    exchange(&mut host, read, 3, &mut buffer).unwrap();
    assert_eq!(buffer[..7], [0, 4, 9, 8, 7, 6, 0xEE]);
    let mut buffer = [0; 34];
    buffer[..5].copy_from_slice(&[0, 3, 1, 2, 3]);
    let call = (AccessAttribute::BlockProcessCall, Direction::Write);
    exchange(&mut host, call, 0, &mut buffer).unwrap();
    assert_eq!(buffer[..5], [0, 3, 3, 2, 1]);
    for (attribute, command, value) in [
        (AccessAttribute::Byte, 4, [7, 0]),
        (AccessAttribute::Word, 5, [7, 8]),
    ] {
        let mut buffer = [0; 34];
        buffer[2..4].copy_from_slice(&[7, 8]);
        host.store(BASE + 4, &[0xEE; 4]);
        exchange(
            &mut host,
            (attribute, Direction::Write),
            command,
            &mut buffer,
        )
        .unwrap();
        let sent = value.map(|byte| if byte == 0 { 0xEE } else { byte });
        assert_eq!(host.load(BASE + 4, 4), [sent, [0xEE; 2]].concat());
        let mut buffer = [0; 34];
        exchange(
            &mut host,
            (attribute, Direction::Read),
            command,
            &mut buffer,
        )
        .unwrap();
        assert_eq!(buffer[2..4], value);
    }
    for (attribute, count) in [
        (AccessAttribute::Quick, 0),
        (AccessAttribute::SendReceive, 1),
        (AccessAttribute::ProcessCall, 2),
    ] {
        for direction in [Direction::Read, Direction::Write] {
            host.store(BASE + 4, &[0xEE; 4]);
            exchange(&mut host, (attribute, direction), 0, &mut [0; 34]).unwrap();
        }
        assert_eq!(host.load(BASE + 0x24, 1), [count], "{attribute:?}");
        let rest = host.load(BASE + 4 + u64::from(count.max(1)), 1);
        assert_eq!(rest, [0xEE], "{attribute:?}");
    }
    let odd = (AccessAttribute::RawBytes, Direction::Read);
    let outcome = exchange(&mut host, odd, 0, &mut [0; 34]);
    assert_eq!(outcome, Err(Error::Unsupported));
    let outcome = exchange(&mut host, read, 0, &mut [0; 1]);
    assert_eq!(outcome, Err(Error::InsufficientSpace));
}

#[test]
fn alarms_are_taken_once() {
    let (bus, mut host) = bus();
    host.store(BASE + 1, &[0xBF]);
    assert_eq!(bus.take_alarm(&mut host), Ok(None));
    host.store(BASE + 0x25, &[BATTERY << 1, 0x34, 0x12]);
    host.store(BASE + 1, &[0xFF]);
    let alarm = Alarm {
        address: BATTERY,
        data: 0x1234,
    };
    assert_eq!(bus.take_alarm(&mut host), Ok(Some(alarm)));
    assert_eq!(host.load(BASE + 1, 1), [0]);
    assert_eq!(bus.take_alarm(&mut host), Ok(None));
    host.store(BASE + 1, &[0x40]);
    let request = request(BusProtocol::ReadByte, 0, 0);
    let outcome = bus.execute(&mut host, request, &mut [0; 32]);
    assert_eq!(outcome, Ok((BusStatus::Success, 1)));
    assert_eq!(bus.take_alarm(&mut host), Ok(Some(alarm)));
}

#[test]
fn gremlins_cannot_hold_the_bus() {
    let (bus, _) = bus();
    let request = request(BusProtocol::CallBlockProcess, 1, 40);
    Gremlin::torment(|gremlin| {
        bus.take_alarm(gremlin).ok();
        let outcome = bus.execute(gremlin, request, &mut [0; 32]);
        assert!(outcome.is_err() || outcome.is_ok_and(|(_, length)| length <= 32));
    });
}

#[test]
fn every_name_has_its_code() {
    codes! {
        BusProtocol: u8 {
            WriteQuick = 0x02,
            ReadQuick = 0x03,
            SendByte = 0x04,
            ReceiveByte = 0x05,
            WriteByte = 0x06,
            ReadByte = 0x07,
            WriteWord = 0x08,
            ReadWord = 0x09,
            WriteBlock = 0x0A,
            ReadBlock = 0x0B,
            CallProcess = 0x0C,
            CallBlockProcess = 0x0D,
        }
        BusStatus: u8 {
            Success = 0x00,
            UnspecifiedFailure = 0x07,
            AddressNotAcknowledged = 0x10,
            DeviceError = 0x11,
            CommandDenied = 0x12,
            UnknownError = 0x13,
            DeviceDenied = 0x17,
            Timeout = 0x18,
            UnsupportedProtocol = 0x19,
            Busy = 0x1A,
            PacketError = 0x1F,
        }
    }
}
