// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the writer: it never leaves its memory, and measuring agrees with writing.

use std::fmt::Write;

use acpi::foundation::error::Error;
use acpi::foundation::writer::Writer;

use crate::used_memory;

fn exercise(writer: &mut Writer<'_>) -> Result<(), Error> {
    writer.append(&[1, 2, 3])?;
    writer.fill(9, 2)?;
    writer.insert(1, &[7, 7])?;
    writer.overwrite(0, &[5])?;
    writer.insert(7, &[8])?;
    writer.write(&0x0201_u16)
}

#[test]
fn measuring_agrees_with_writing() {
    let mut memory = [0; 16];
    let mut writer = Writer::new(&mut memory);
    exercise(&mut writer).unwrap();
    assert_eq!(writer.written(), [5, 7, 7, 2, 3, 9, 9, 8, 1, 2]);
    let mut measuring = Writer::measuring();
    exercise(&mut measuring).unwrap();
    assert_eq!(measuring.position(), writer.position());
    assert_eq!(writer.finish(), [5, 7, 7, 2, 3, 9, 9, 8, 1, 2]);
    assert_eq!(measuring.written(), []);
}

#[test]
fn every_shortage_is_reported() {
    for length in 0..10 {
        let mut memory = used_memory(length);
        assert_eq!(
            exercise(&mut Writer::new(&mut memory)),
            Err(Error::InsufficientSpace)
        );
    }
    let mut writer = Writer::new(&mut []);
    assert_eq!(writer.fill(0, usize::MAX), Err(Error::InsufficientSpace));
    assert!(write!(writer, "text").is_err());
}

#[test]
fn refused_writes_change_nothing() {
    let mut memory = [9; 4];
    let mut writer = Writer::new(&mut memory);
    writer.append(&[1, 2, 3]).unwrap();
    for outcome in [
        writer.append(&[4, 5]),
        writer.fill(4, 2),
        writer.insert(0, &[4, 5]),
        writer.write(&0x0504_u16),
        writer.nest(1, |nested| nested.append(&[4, 5])),
    ] {
        assert_eq!(outcome, Err(Error::InsufficientSpace));
    }
    assert_eq!(writer.position(), 3);
    assert_eq!(writer.written(), [1, 2, 3]);
    assert_eq!(memory, [1, 2, 3, 9]);
}

#[test]
fn a_nested_writer_counts_from_its_own_start() {
    let mut memory = [0; 8];
    let mut writer = Writer::new(&mut memory);
    writer.append(&[1, 2, 3]).unwrap();
    let outcome = writer.nest(1, |nested| {
        assert_eq!(nested.position(), 2);
        assert_eq!(nested.written(), [2, 3]);
        nested.overwrite(0, &[9])?;
        nested.append(&[4])
    });
    assert_eq!(outcome, Ok(()));
    assert_eq!(writer.written(), [1, 9, 3, 4]);
    let outcome = writer.nest(4, |nested| nested.fill(5, 5));
    assert_eq!(outcome, Err(Error::InsufficientSpace));
    let outcome = writer.nest(5, |nested| nested.append(&[]));
    assert_eq!(outcome, Err(Error::ValueOutOfRange));
    assert_eq!(writer.finish(), [1, 9, 3, 4]);
    let mut measuring = Writer::measuring();
    measuring.fill(0, 3).unwrap();
    measuring.nest(2, |nested| nested.fill(0, 4)).unwrap();
    assert_eq!(measuring.position(), 7);
}

#[test]
fn only_written_bytes_can_be_changed() {
    let mut memory = [0; 8];
    for (mut writer, expected) in [
        (Writer::new(&mut memory), &[0, 1, 2][..]),
        (Writer::measuring(), &[]),
    ] {
        writer.append(&[1, 2]).unwrap();
        for (position, bytes) in [(1, &[9, 9][..]), (2, &[9]), (3, &[]), (usize::MAX, &[9])] {
            let outcome = writer.overwrite(position, bytes);
            assert_eq!(outcome, Err(Error::ValueOutOfRange), "{position}");
        }
        assert_eq!(writer.insert(3, &[9]), Err(Error::ValueOutOfRange));
        assert_eq!(writer.position(), 2);
        writer.overwrite(2, &[]).unwrap();
        writer.insert(0, &[0]).unwrap();
        assert_eq!(writer.position(), 3);
        assert_eq!(writer.finish(), expected);
    }
}
