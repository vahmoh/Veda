// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of processors that wait in firmware until a mailbox sends them somewhere else.

use acpi::foundation::error::Error;
use acpi::foundation::platform::Location;
use acpi::hardware::mailbox::{ParkedProcessor, WakeupChannel};
use acpi::table::processor::interrupt::{GenericProcessor, MultiprocessorWakeup};

use crate::machine::host::{Gremlin, Reaction, Simulator};

const MAILBOX: u64 = 0x7000;
const VECTOR: u64 = 0x0012_3456_789A_BCDE;

fn host(react: Option<Reaction>) -> Simulator {
    Simulator {
        react,
        is_recording: true,
        ..Simulator::default()
    }
}

fn channel() -> WakeupChannel {
    WakeupChannel::new(&MultiprocessorWakeup {
        mailbox_address: MAILBOX,
        ..MultiprocessorWakeup::default()
    })
    .unwrap()
}

fn acknowledge(host: &mut Simulator, location: Location, written: Option<u64>) {
    if location == (Location::Memory { address: MAILBOX }) && written.is_some() {
        let request = host.load(MAILBOX, 16);
        host.store(0x9000, &request);
        host.store(MAILBOX, &[0; 2]);
    }
}

#[test]
fn processors_start_where_they_are_told() {
    let mut host = host(Some(acknowledge));
    channel().wake(&mut host, 7, VECTOR).unwrap();
    let mut request = vec![1, 0, 0, 0, 7, 0, 0, 0];
    request.extend(VECTOR.to_le_bytes());
    assert_eq!(host.load(0x9000, 16), request);
    let written: Vec<_> = host
        .journal
        .iter()
        .filter(|entry| entry.starts_with("write"))
        .collect();
    assert_eq!(written.len(), 3);
    assert!(
        written[2].contains("Word = 0x1"),
        "the command was not last"
    );
}

#[test]
fn returned_processors_answer_a_test() {
    let mut host = host(Some(acknowledge));
    channel().confirm_return(&mut host, 9).unwrap();
    assert_eq!(host.load(0x9000, 8), [2, 0, 0, 0, 9, 0, 0, 0]);
    let mut busy = self::host(None);
    busy.store(MAILBOX, &[1]);
    let outcome = channel().confirm_return(&mut busy, 9);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert_eq!(busy.load(MAILBOX, 8), [1, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn silent_processors_are_given_up() {
    let mut host = host(None);
    let outcome = channel().wake(&mut host, 7, VECTOR);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert_eq!(host.load(MAILBOX, 1), [1]);
    host.store(MAILBOX + 4, &[0; 4]);
    let outcome = channel().wake(&mut host, 8, 1);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert_eq!(
        host.load(MAILBOX + 4, 4),
        [0; 4],
        "a pending request was overwritten"
    );
}

#[test]
fn parked_processors_leave_once() {
    let mut host = host(None);
    let processor = ParkedProcessor::new(&GenericProcessor {
        interface: 3,
        parking_version: 1,
        parked_address: MAILBOX,
        ..GenericProcessor::default()
    })
    .unwrap();
    assert_eq!(processor.is_parked(&mut host), Ok(false));
    assert_eq!(processor.release(&mut host, VECTOR), Err(Error::Pending));
    host.store(MAILBOX, &[0xFF; 4]);
    assert_eq!(processor.is_parked(&mut host), Ok(true));
    processor.release(&mut host, VECTOR).unwrap();
    assert_eq!(host.load(MAILBOX, 8), [3, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(host.load(MAILBOX + 8, 8), VECTOR.to_le_bytes());
    assert_eq!(processor.has_departed(&mut host), Ok(false));
    host.store(MAILBOX + 8, &[1, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(processor.has_departed(&mut host), Ok(false));
    host.store(MAILBOX + 8, &[0; 8]);
    assert_eq!(processor.has_departed(&mut host), Ok(true));
    assert_eq!(processor.release(&mut host, VECTOR), Err(Error::Pending));
}

#[test]
fn absent_mailboxes_are_refused() {
    for (mailbox_address, is_possible) in
        [(0, false), (u64::MAX - 16, true), (u64::MAX - 15, false)]
    {
        let outcome = WakeupChannel::new(&MultiprocessorWakeup {
            mailbox_address,
            ..MultiprocessorWakeup::default()
        });
        assert_eq!(outcome.is_ok(), is_possible);
    }
    let outcome = ParkedProcessor::new(&GenericProcessor {
        parked_address: MAILBOX,
        ..GenericProcessor::default()
    });
    assert_eq!(outcome.err(), Some(Error::Unsupported));
}

#[test]
fn gremlins_cannot_hold_a_mailbox() {
    let parked = ParkedProcessor::new(&GenericProcessor {
        parking_version: 1,
        parked_address: MAILBOX,
        ..GenericProcessor::default()
    })
    .unwrap();
    Gremlin::torment(|gremlin| {
        channel().wake(gremlin, 3, VECTOR).ok();
        channel().confirm_return(gremlin, 3).ok();
        parked.is_parked(gremlin).ok();
        parked.release(gremlin, VECTOR).ok();
        parked.has_departed(gremlin).ok();
    });
}
