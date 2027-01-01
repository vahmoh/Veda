// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of copies in physical memory at every alignment, length and overlap.

use acpi::foundation::error::Error;
use acpi::hardware::memory;

use crate::machine::host::{Gremlin, Simulator};

fn pattern(length: usize) -> Vec<u8> {
    (0..length)
        .map(|position| u8::try_from(position % 251).unwrap())
        .collect()
}

#[test]
fn every_alignment_and_length_is_copied() {
    for start in 0..9 {
        for length in 0..40 {
            let bytes = pattern(length);
            let mut host = Simulator::default();
            memory::write(&mut host, 0x1000 + start, &bytes).unwrap();
            let size = u64::try_from(length).unwrap();
            assert_eq!(host.load(0x1000 + start, size), bytes);
            assert_eq!(host.memory.len(), length);
            let mut buffer = vec![0xEE; length];
            memory::read(&mut host, 0x1000 + start, &mut buffer).unwrap();
            assert_eq!(buffer, bytes);
        }
    }
}

#[test]
fn accesses_are_as_wide_as_alignment_allows() {
    let mut host = Simulator {
        is_recording: true,
        ..Simulator::default()
    };
    memory::write(&mut host, 0x1001, &pattern(23)).unwrap();
    let widths: Vec<_> = host
        .journal
        .iter()
        .map(|entry| entry.split_whitespace().rev().nth(2).unwrap())
        .collect();
    assert_eq!(
        widths,
        ["Byte", "Word", "DoubleWord", "QuadWord", "QuadWord"]
    );
}

#[test]
fn transfers_survive_overlap() {
    for (source, target) in [
        (0x1000, 0x3000),
        (0x1000, 0x1001),
        (0x1001, 0x1000),
        (0x1000, 0x1100),
        (0x1000, 0x1000),
        (0x1200, 0x1000),
    ] {
        for length in [0, 1, 255, 256, 257, 1000] {
            let bytes = pattern(length);
            let mut host = Simulator::default();
            host.store(source, &bytes);
            let size = u64::try_from(length).unwrap();
            let end = target + size;
            host.memory.entry(end).or_insert(0xEE);
            let beyond = host.load(end, 1);
            memory::transfer(&mut host, source, target, size).unwrap();
            assert_eq!(
                host.load(target, size),
                bytes,
                "{source:#X} {target:#X} {length}"
            );
            assert_eq!(host.load(end, 1), beyond);
        }
    }
}

#[test]
fn absurd_transfers_are_refused() {
    let mut host = Simulator::default();
    assert_eq!(
        memory::transfer(&mut host, 0, 0x1000, u64::MAX),
        Err(Error::ValueOutOfRange)
    );
    host.failure = Some(Error::DeviceFailure);
    for (length, error) in [
        (1, Error::DeviceFailure),
        (1 << 30, Error::DeviceFailure),
        ((1 << 30) + 1, Error::ValueOutOfRange),
    ] {
        let outcome = memory::transfer(&mut host, 0, 1 << 40, length);
        assert_eq!(outcome, Err(error), "{length}");
    }
    assert_eq!(
        memory::read(&mut host, 0x1000, &mut [0; 9]),
        Err(Error::DeviceFailure)
    );
    assert_eq!(
        memory::write(&mut host, 0x1000, &[0; 9]),
        Err(Error::DeviceFailure)
    );
}

#[test]
fn memory_has_an_end() {
    let mut host = Simulator::default();
    let last = u64::MAX - 9;
    memory::write(&mut host, last, &pattern(9)).unwrap();
    let mut buffer = [0; 9];
    memory::read(&mut host, last, &mut buffer).unwrap();
    assert_eq!(buffer[..], pattern(9));
    let untouched = host.memory.clone();
    let refused = Err(Error::ValueOutOfRange);
    assert_eq!(memory::write(&mut host, last, &[0xEE; 10]), refused);
    assert_eq!(memory::read(&mut host, last, &mut [0; 10]), refused);
    assert_eq!(memory::transfer(&mut host, last, 0x1000, 10), refused);
    assert_eq!(memory::transfer(&mut host, 0x1000, last, 10), refused);
    let near = u64::MAX - 1000;
    assert_eq!(memory::transfer(&mut host, 0x1000, near, 1001), refused);
    assert_eq!(memory::transfer(&mut host, near, 0x1000, 1001), refused);
    assert_eq!(host.memory, untouched);
}

#[test]
fn gremlins_break_off_a_transfer() {
    Gremlin::torment(|gremlin| {
        let mut buffer = [0; 100];
        memory::read(gremlin, 1, &mut buffer).ok();
        memory::write(gremlin, u64::MAX - 100, &buffer).ok();
        memory::transfer(gremlin, 3, 0x1000, 1 << 20).ok();
    });
}
