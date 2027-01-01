// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of communications channels of every kind against a platform that answers.

use acpi::bytecode::attribute::AccessAttribute;
use acpi::foundation::address::{AddressSpace, GenericAddress};
use acpi::foundation::error::Error;
use acpi::foundation::platform::Location;
use acpi::hardware::channel::{Command, Communication};
use acpi::machine::host::{Direction, Transaction};
use acpi::machine::namespace::Node;
use acpi::table::device::channel::{
    AcknowledgedReducedChannel, Channel, ExtendedChannel, GenericChannel, ReducedChannel,
    RegisterChannel, RegisterCheck, RegisterUpdate,
};
use acpi::table::memory::power::{MemoryPowerCommand, MemoryPowerMessage, MemoryPowerStatus};
use acpi::table::memory::scrubbing::MemoryCommandOutcome;

use crate::hardware::fixed::address;
use crate::machine::host::{Gremlin, Simulator};

use crate::used_memory;

const SHARED: u64 = 0x5000;
const DOORBELL: u64 = 0x70;
const ACKNOWLEDGEMENT: u64 = 0x74;
const COMPLETION: u64 = 0x78;
const ERROR: u64 = 0x7C;

fn port(number: u64) -> GenericAddress {
    address(AddressSpace::SystemPort, 32, number)
}

fn update(number: u64, preserve: u64, write: u64) -> RegisterUpdate {
    RegisterUpdate {
        register: port(number),
        preserve,
        write,
    }
}

fn check(number: u64, mask: u64) -> RegisterCheck {
    RegisterCheck {
        register: port(number),
        mask,
    }
}

fn generic() -> GenericChannel {
    GenericChannel {
        address: SHARED,
        length: 0x40,
        doorbell: update(DOORBELL, 0xF0, 1),
        latency_microseconds: 10,
        ..GenericChannel::default()
    }
}

fn extended() -> ExtendedChannel {
    ExtendedChannel {
        address: SHARED,
        length: 0x40,
        doorbell: update(DOORBELL, 0, 1),
        acknowledgement: update(ACKNOWLEDGEMENT, 0, 1),
        completion: check(COMPLETION, 4),
        completion_update: update(COMPLETION, !4, 0),
        error: check(ERROR, 2),
        ..ExtendedChannel::default()
    }
}

fn word(host: &Simulator, position: u64) -> u16 {
    u16::from_le_bytes(host.load(SHARED + position, 2).try_into().unwrap())
}

fn double_word(host: &Simulator, position: u64) -> u32 {
    u32::from_le_bytes(host.load(SHARED + position, 4).try_into().unwrap())
}

fn answer_generic(host: &mut Simulator, location: Location, written: Option<u64>) {
    if location != (Location::Port { address: DOORBELL }) || written.is_none() {
        return;
    }
    assert_eq!(host.load(SHARED, 4), [3, 0x43, 0x43, 0x50]);
    assert_eq!(word(host, 6), 0, "completion was not cleared");
    let command = word(host, 4) & 0xFF;
    let status = if command == 0xEE { 5_u16 } else { 1 };
    let doubled: Vec<u8> = host
        .load(SHARED + 8, 8)
        .iter()
        .map(|byte| byte.wrapping_mul(2))
        .collect();
    host.store(SHARED + 8, &doubled);
    host.store(SHARED + 6, &status.to_le_bytes());
}

fn ready(react: crate::machine::host::Reaction) -> Simulator {
    let mut host = Simulator {
        react: Some(react),
        ..Simulator::default()
    };
    host.store(SHARED + 6, &[1, 0]);
    *host.port(COMPLETION) = 4;
    *host.port(DOORBELL) = 0xFF;
    host
}

#[test]
fn generic_channels_double_what_they_are_told() {
    let reduced = ReducedChannel {
        address: SHARED,
        length: 0x40,
        doorbell: update(DOORBELL, 0xF0, 1),
        ..ReducedChannel::default()
    };
    let acknowledged = AcknowledgedReducedChannel {
        address: SHARED,
        length: 0x40,
        doorbell: update(DOORBELL, 0xF0, 1),
        acknowledgement: update(ACKNOWLEDGEMENT, 0, 9),
        ..AcknowledgedReducedChannel::default()
    };
    for channel in [
        Channel::Generic(generic()),
        Channel::Reduced(reduced),
        Channel::AcknowledgedReduced(acknowledged),
    ] {
        let mut host = ready(answer_generic);
        let mut port = Communication::new(&channel, 3).unwrap();
        assert_eq!(port.capacity(), 0x38);
        let command = Command {
            code: 7,
            announces_completion: true,
        };
        let mut response = [0; 4];
        let length = port.execute(&mut host, command, &[1, 2, 3, 4], &mut response);
        assert_eq!(length, Ok(4));
        assert_eq!(response, [2, 4, 6, 8]);
        assert_eq!(word(&host, 4), 0x8007);
        assert_eq!(*host.port(DOORBELL), 0xF1);
        port.acknowledge(&mut host).unwrap();
        let expected = matches!(channel, Channel::AcknowledgedReduced(_));
        assert_eq!(*host.port(ACKNOWLEDGEMENT), u64::from(expected) * 9);
    }
}

#[test]
fn registers_are_read_only_to_preserve_something() {
    let doorbells = [((0, 6), 6, 1), ((0xF0, 6), 0xF6, 2)];
    for ((preserve, write), expected, accesses) in doorbells {
        let channel = Channel::Generic(GenericChannel {
            doorbell: update(DOORBELL, preserve, write),
            ..generic()
        });
        let mut host = ready(|_, _, _| {});
        host.is_recording = true;
        let mut port = Communication::new(&channel, 3).unwrap();
        assert_eq!(port.send(&mut host, Command::default(), &[]), Ok(()));
        assert_eq!(*host.port(DOORBELL), expected);
        let is_doorbell = |entry: &&String| entry.contains("Port");
        assert_eq!(host.journal.iter().filter(is_doorbell).count(), accesses);
    }
}

#[test]
fn commands_may_fill_the_whole_channel() {
    let mut host = ready(answer_generic);
    let mut port = Communication::new(&Channel::Generic(generic()), 3).unwrap();
    let mut response = [0; 0x38];
    let length = port.execute(&mut host, Command::default(), &[1; 0x38], &mut response);
    assert_eq!(length, Ok(0x38));
    assert_eq!(response[..8], [2; 8]);
    assert_eq!(response[8..], [1; 0x30]);
    let smallest = GenericChannel {
        length: 8,
        ..generic()
    };
    let mut port = Communication::new(&Channel::Generic(smallest), 3).unwrap();
    assert_eq!(port.capacity(), 0);
    assert_eq!(port.send(&mut host, Command::default(), &[]), Ok(()));
}

fn answer_memory_power(host: &mut Simulator, location: Location, written: Option<u64>) {
    if location != (Location::Port { address: DOORBELL }) || written.is_none() {
        return;
    }
    assert_eq!(word(host, 4), 3);
    assert_eq!(double_word(host, 8), MemoryPowerCommand::GetState.into());
    let outcome = if double_word(host, 20) == 2 {
        0x10_u32
    } else {
        6
    };
    host.store(SHARED + 12, &outcome.to_le_bytes());
    host.store(SHARED + 16, &7_u32.to_le_bytes());
    host.store(SHARED + 6, &1_u16.to_le_bytes());
}

#[test]
fn typed_messages_are_answered_in_kind() {
    let mut host = ready(answer_memory_power);
    let mut port = Communication::new(&Channel::Generic(generic()), 3).unwrap();
    let request = MemoryPowerMessage {
        command: MemoryPowerCommand::GetState,
        node: 2,
        ..MemoryPowerMessage::default()
    };
    let expected = MemoryPowerMessage {
        status: MemoryPowerStatus {
            outcome: MemoryCommandOutcome::Success,
            has_background_activity: true,
        },
        state: 7,
        ..request
    };
    let mut memory = [0; 64];
    let answer = port.converse(&mut host, &request, &mut memory);
    assert_eq!(answer, Ok(expected));
    let unknown = MemoryPowerMessage { node: 3, ..request };
    let answer = port.converse(&mut host, &unknown, &mut memory).unwrap();
    assert_eq!(answer.status.outcome, MemoryCommandOutcome::InvalidData);
    assert_eq!(
        port.converse(&mut host, &request, &mut [0; 31]),
        Err(Error::InsufficientSpace)
    );
}

#[test]
fn failed_commands_are_reported() {
    let mut host = ready(answer_generic);
    let mut port = Communication::new(&Channel::Generic(generic()), 3).unwrap();
    let command = Command {
        code: 0xEE,
        announces_completion: false,
    };
    let outcome = port.execute(&mut host, command, &[], &mut []);
    assert_eq!(outcome, Err(Error::DeviceFailure));
    let command = Command {
        code: 0x100,
        ..command
    };
    let outcome = port.send(&mut host, command, &[]);
    assert_eq!(outcome, Err(Error::ValueOutOfRange));
    let outcome = port.send(&mut host, Command::default(), &[0; 0x39]);
    assert_eq!(outcome, Err(Error::InsufficientSpace));
    let outcome = port.execute(&mut host, Command::default(), &[0; 0x39], &mut []);
    assert_eq!(outcome, Err(Error::InsufficientSpace));
}

#[test]
fn silent_platforms_are_given_up() {
    let mut host = ready(|_, _, _| {});
    let mut port = Communication::new(&Channel::Generic(generic()), 3).unwrap();
    let outcome = port.execute(&mut host, Command::default(), &[], &mut []);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    let outcome = port.send(&mut host, Command::default(), &[]);
    assert_eq!(outcome, Err(Error::Pending));
    assert_eq!(port.receive(&mut host, &mut []), Err(Error::Pending));
}

#[test]
fn channels_rest_between_commands() {
    let mut host = ready(answer_generic);
    let channel = Channel::Generic(GenericChannel {
        minimum_turnaround_microseconds: 50_000,
        maximum_rate: 3,
        ..generic()
    });
    let mut port = Communication::new(&channel, 3).unwrap();
    let mut times = Vec::new();
    for _ in 0..3 {
        port.execute(&mut host, Command::default(), &[], &mut [])
            .unwrap();
        times.push(host.clock);
    }
    assert!(times.windows(2).all(|pair| pair[1] - pair[0] >= 500_000));
    host.clock += 500_000;
    let outcome = port.send(&mut host, Command::default(), &[]);
    assert_eq!(outcome, Err(Error::Pending));
    host.clock += 600_000_000;
    assert_eq!(port.send(&mut host, Command::default(), &[]), Ok(()));
}

#[test]
fn commands_are_counted_by_the_minute() {
    const MINUTE: u64 = 600_000_000;
    let mut host = ready(|_, _, _| {});
    host.is_frozen = true;
    let channel = Channel::Generic(GenericChannel {
        maximum_rate: 2,
        ..generic()
    });
    let mut port = Communication::new(&channel, 3).unwrap();
    for (time, expected) in [
        (5 * MINUTE, Ok(())),
        (5 * MINUTE + 9, Ok(())),
        (5 * MINUTE + 10, Err(Error::Pending)),
        (6 * MINUTE - 1, Err(Error::Pending)),
        (6 * MINUTE, Ok(())),
        (6 * MINUTE + 9, Ok(())),
        (6 * MINUTE + 10, Err(Error::Pending)),
        (7 * MINUTE - 1, Err(Error::Pending)),
        (7 * MINUTE + 1, Ok(())),
    ] {
        host.clock = time;
        host.store(SHARED + 6, &[1, 0]);
        let outcome = port.send(&mut host, Command::default(), &[]);
        assert_eq!(outcome, expected, "{time}");
    }
}

fn answer_extended(host: &mut Simulator, location: Location, written: Option<u64>) {
    if location != (Location::Port { address: DOORBELL }) || written.is_none() {
        return;
    }
    assert_eq!(*host.port(COMPLETION) & 4, 0, "completion was not cleared");
    let length = double_word(host, 8);
    let bytes = host.load(SHARED + 16, u64::from(length - 4));
    let reversed: Vec<u8> = bytes.iter().rev().copied().collect();
    host.store(SHARED + 16, &reversed);
    host.store(SHARED + 8, &(length - 1).to_le_bytes());
    *host.port(ERROR) = u64::from(double_word(host, 12) == 0xBAD) << 1;
    *host.port(COMPLETION) |= 4;
}

#[test]
fn extended_channels_carry_their_length() {
    let mut host = ready(answer_extended);
    let mut port = Communication::new(&Channel::Initiator(extended()), 3).unwrap();
    assert_eq!(port.capacity(), 0x30);
    let command = Command {
        code: 0x1234_5678,
        announces_completion: true,
    };
    let mut response = [0; 32];
    let length = port.execute(&mut host, command, &[1, 2, 3, 4, 5], &mut response);
    assert_eq!(length, Ok(4));
    assert_eq!(response[..5], [5, 4, 3, 2, 0]);
    assert_eq!(double_word(&host, 4), 1);
    assert_eq!(double_word(&host, 12), 0x1234_5678);
    let failing = Command {
        code: 0xBAD,
        ..command
    };
    let outcome = port.execute(&mut host, failing, &[], &mut response);
    assert_eq!(outcome, Err(Error::DeviceFailure));
}

#[test]
fn responders_answer_the_platform() {
    let mut host = Simulator::default();
    let responder = ExtendedChannel {
        completion_update: update(COMPLETION, !4, 4),
        ..extended()
    };
    let port = Communication::new(&Channel::Responder(responder), 3).unwrap();
    *host.port(COMPLETION) = 4;
    let mut buffer = [0; 8];
    assert_eq!(port.accept(&mut host, &mut buffer), Ok(None));
    assert_eq!(*host.port(ACKNOWLEDGEMENT), 1);
    *host.port(COMPLETION) = 0;
    host.store(
        SHARED + 4,
        &[1, 0, 0, 0, 7, 0, 0, 0, 0x42, 0, 0, 0, 1, 2, 3],
    );
    let (command, length) = port.accept(&mut host, &mut buffer).unwrap().unwrap();
    assert_eq!((command.code, length), (0x42, 3));
    assert!(command.announces_completion);
    assert_eq!(buffer[..4], [1, 2, 3, 0]);
    let silent = Command {
        announces_completion: false,
        ..command
    };
    port.respond(&mut host, silent, &[7; 0x30]).unwrap();
    assert_eq!((*host.port(DOORBELL), *host.port(COMPLETION)), (0, 4));
    assert_eq!(
        host.load(SHARED + 16, 0x31),
        [vec![7; 0x30], vec![0]].concat()
    );
    port.respond(&mut host, command, &[9, 8]).unwrap();
    assert_eq!(host.load(SHARED + 16, 3), [9, 8, 7]);
    assert_eq!(double_word(&host, 8), 6);
    assert_eq!(*host.port(DOORBELL), 1);
    let outcome = port.respond(&mut host, command, &[0; 0x31]);
    assert_eq!(outcome, Err(Error::InsufficientSpace));
    let mut port = port;
    let outcome = port.send(&mut host, command, &[]);
    assert_eq!(outcome, Err(Error::Unsupported));
    let initiator = Communication::new(&Channel::Initiator(extended()), 3).unwrap();
    let outcome = initiator.accept(&mut host, &mut buffer);
    assert_eq!(outcome, Err(Error::Unsupported));
    let outcome = initiator.respond(&mut host, command, &[]);
    assert_eq!(outcome, Err(Error::Unsupported));
}

#[test]
fn register_channels_have_no_command_field() {
    let channel = Channel::Register(RegisterChannel {
        address: SHARED,
        length: 0x20,
        doorbell: update(DOORBELL, 0, 1),
        completion: check(COMPLETION, 4),
        error: check(ERROR, 2),
        ..RegisterChannel::default()
    });
    let mut host = ready(|_, _, _| {});
    let mut port = Communication::new(&channel, 3).unwrap();
    assert_eq!(port.capacity(), 0x1C);
    let mut response = [0; 2];
    let length = port.execute(&mut host, Command::default(), &[7, 8], &mut response);
    assert_eq!(length, Ok(2));
    assert_eq!(response, [7, 8]);
    assert_eq!(host.load(SHARED, 6), [3, 0x43, 0x43, 0x50, 7, 8]);
}

#[test]
fn broken_descriptions_are_refused() {
    let short = GenericChannel {
        length: 7,
        ..generic()
    };
    let endless = GenericChannel {
        address: u64::MAX,
        ..generic()
    };
    for channel in [short, endless] {
        let outcome = Communication::new(&Channel::Generic(channel), 0);
        let error = outcome.unwrap_err();
        assert_eq!(error, Error::InvalidStructure { position: 0 });
    }
    let unknown = Channel::Unknown {
        kind: 77,
        data: &[],
    };
    let outcome = Communication::new(&unknown, 0);
    assert_eq!(outcome.unwrap_err(), Error::Unsupported);
}

fn exchange(
    host: &mut Simulator,
    port: &mut Communication,
    (direction, offset, bits): (Direction, u32, u32),
    buffer: &mut [u8],
) -> acpi::Result<()> {
    let mut transaction = Transaction {
        region: Node::ROOT,
        space: AddressSpace::PlatformCommunicationsChannel,
        direction,
        address: 3,
        offset,
        bits,
        attribute: AccessAttribute::Normal,
        access_length: 0,
        connection: &[],
        buffer,
    };
    port.exchange(host, &mut transaction)
}

#[test]
fn methods_ring_by_writing_the_command() {
    let mut host = ready(answer_extended);
    let mut port = Communication::new(&Channel::Initiator(extended()), 3).unwrap();
    let mut buffer = [0; 0x40];
    buffer[8] = 8;
    buffer[12] = 1;
    buffer[16..20].copy_from_slice(&[1, 2, 3, 4]);
    let payload = (Direction::Write, 16, 32);
    exchange(&mut host, &mut port, payload, &mut buffer).unwrap();
    assert_eq!(host.load(SHARED + 16, 4), [0; 4]);
    let reading = (Direction::Read, 12, 32);
    exchange(&mut host, &mut port, reading, &mut buffer).unwrap();
    let command = (Direction::Write, 12, 32);
    exchange(&mut host, &mut port, command, &mut buffer).unwrap();
    assert_eq!(buffer[16..20], [4, 3, 2, 1]);
    assert_eq!(buffer[8], 7);
    let mut generic_host = ready(answer_generic);
    let mut generic = Communication::new(&Channel::Generic(generic()), 3).unwrap();
    let mut buffer = [0; 0x40];
    buffer[..4].copy_from_slice(&[3, 0x43, 0x43, 0x50]);
    buffer[8] = 21;
    let command = (Direction::Write, 4, 16);
    exchange(&mut generic_host, &mut generic, command, &mut buffer).unwrap();
    assert_eq!(buffer[8], 42);
    assert_eq!(buffer[6], 1);
}

#[test]
fn every_write_that_touches_the_command_rings() {
    let doubles = |channel, (offset, bits), length| {
        let mut host = ready(answer_generic);
        let mut port = Communication::new(&channel, 3).unwrap();
        let mut buffer = used_memory(length);
        buffer[..9].copy_from_slice(&[3, 0x43, 0x43, 0x50, 0, 0, 0, 0, 21]);
        let write = (Direction::Write, offset, bits);
        exchange(&mut host, &mut port, write, &mut buffer).unwrap();
        buffer[8] == 42
    };
    let channel = Channel::Generic(generic());
    for (extent, expected) in [
        ((0, 32), false),
        ((0, 33), true),
        ((0, 512), true),
        ((4, 1), true),
        ((5, 8), false),
    ] {
        assert_eq!(doubles(channel, extent, 0x40), expected, "{extent:?}");
    }
    assert!(doubles(channel, (4, 16), 0x20));
    assert!(doubles(channel, (4, 16), 0x80));
    let mut host = ready(answer_extended);
    let mut port = Communication::new(&Channel::Initiator(extended()), 3).unwrap();
    let mut buffer = [0; 0x40];
    buffer[8] = 8;
    buffer[16..20].copy_from_slice(&[1, 2, 3, 4]);
    let write = (Direction::Write, 4, 72);
    exchange(&mut host, &mut port, write, &mut buffer).unwrap();
    assert_eq!(buffer[16..20], [4, 3, 2, 1]);
}

#[test]
fn methods_wait_for_their_turn() {
    let command = (Direction::Write, 4, 16);
    let channel = Channel::Generic(GenericChannel {
        minimum_turnaround_microseconds: 1_000,
        ..generic()
    });
    let mut buffer = [0; 0x40];
    buffer[..4].copy_from_slice(&[3, 0x43, 0x43, 0x50]);
    let mut host = ready(answer_generic);
    host.store(SHARED + 6, &[0, 0]);
    let mut port = Communication::new(&channel, 3).unwrap();
    let outcome = exchange(&mut host, &mut port, command, &mut buffer);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert_eq!(host.load(SHARED, 4), [0; 4]);
    let mut host = ready(|_, _, _| {});
    let outcome = exchange(&mut host, &mut port, command, &mut buffer);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert_eq!(host.load(SHARED, 4), [3, 0x43, 0x43, 0x50]);
    let mut host = ready(answer_generic);
    exchange(&mut host, &mut port, command, &mut buffer).unwrap();
    let outcome = port.send(&mut host, Command::default(), &[]);
    assert_eq!(outcome, Err(Error::Pending));
    host.clock += 10_000;
    assert_eq!(port.send(&mut host, Command::default(), &[]), Ok(()));
}

#[test]
fn channels_without_registers_are_always_ready() {
    let bare = ExtendedChannel {
        address: SHARED,
        length: 0x40,
        ..ExtendedChannel::default()
    };
    let mut host = Simulator {
        is_recording: true,
        ..Simulator::default()
    };
    let mut port = Communication::new(&Channel::Initiator(bare), 3).unwrap();
    let mut response = [0; 2];
    let length = port.execute(&mut host, Command::default(), &[7, 8], &mut response);
    assert_eq!((length, response), (Ok(2), [7, 8]));
    let port = Communication::new(&Channel::Responder(bare), 3).unwrap();
    assert_eq!(port.accept(&mut host, &mut response), Ok(None));
    port.respond(&mut host, Command::default(), &[1, 2, 3])
        .unwrap();
    assert_eq!(host.load(SHARED + 16, 3), [1, 2, 3]);
    assert_eq!(double_word(&host, 8), 7);
    let is_shared = |entry: &String| entry.contains("Memory { address: 204");
    assert!(host.journal.iter().all(is_shared), "{:?}", host.journal);
}

#[test]
fn register_channels_cannot_be_driven_by_methods() {
    let channel = Channel::Register(RegisterChannel {
        address: SHARED,
        length: 0x20,
        ..RegisterChannel::default()
    });
    let mut port = Communication::new(&channel, 3).unwrap();
    let command = (Direction::Write, 0, 32);
    let outcome = exchange(
        &mut Simulator::default(),
        &mut port,
        command,
        &mut [0; 0x20],
    );
    assert_eq!(outcome, Err(Error::Unsupported));
}

#[test]
fn gremlins_cannot_hold_a_channel() {
    let reduced = ReducedChannel {
        address: SHARED,
        length: 0x40,
        doorbell: update(DOORBELL, 0, 1),
        ..ReducedChannel::default()
    };
    for description in [
        Channel::Generic(generic()),
        Channel::Reduced(reduced),
        Channel::Initiator(extended()),
        Channel::Responder(extended()),
    ] {
        Gremlin::torment(|gremlin| {
            let mut channel = Communication::new(&description, 3).unwrap();
            let command = Command {
                code: 1,
                announces_completion: true,
            };
            let mut buffer = [0; 0x20];
            channel.acknowledge(gremlin).ok();
            channel.send(gremlin, command, b"question").ok();
            let length = channel.receive(gremlin, &mut buffer);
            assert!(length.is_err() || length.is_ok_and(|length| length <= 0x40));
            channel.respond(gremlin, command, b"answer").ok();
            channel.accept(gremlin, &mut buffer).ok();
            let question = [0xAA; 0x20];
            channel
                .execute(gremlin, command, &question, &mut buffer)
                .ok();
        });
    }
}
