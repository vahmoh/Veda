// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `device_manager::acpi::host`: what the firmware's code reads
//! back of what it wrote, none of which reaches the board (which panics if
//! it is written).

use alloc::vec;
use core::time::Duration;

use super::super::tests::Board;
use super::super::ticks;
use super::*;

const REGISTERS: Location = Location::Memory { address: 0x6000 };

/// A shadow of `board` that is asked something, without an end.
fn shadow(board: &Board) -> Shadow<&Board> {
    let mut shadow = Shadow::new(board);
    shadow.begin(u64::MAX);
    shadow
}

#[test]
fn what_is_written_is_read_back() {
    let board = Board::default();
    board.put(0x6000, &[0x11, 0x22, 0x33, 0x44]);
    let mut shadow = shadow(&board);
    assert_eq!(shadow.read(REGISTERS, Width::DoubleWord), Ok(0x4433_2211));
    assert_eq!(shadow.write(REGISTERS, Width::Word, 0xABCD), Ok(()));
    assert_eq!(shadow.read(REGISTERS, Width::DoubleWord), Ok(0x4433_ABCD));
    assert_eq!(shadow.read(Location::Memory { address: 0x6001 }, Width::Word), Ok(0x33AB));
    // The rest is as the board has it, now too.
    board.put(0x6000, &[0, 0, 0x55, 0x66]);
    assert_eq!(shadow.read(REGISTERS, Width::DoubleWord), Ok(0x6655_ABCD));
}

#[test]
fn only_what_a_field_changes_of_a_register_is_kept() {
    let board = Board::default();
    board.put(0x6000, &[0b1010_0000]);
    let mut shadow = shadow(&board);
    // A field of the low two bits is set: the register is read, and
    // written with the field in it.
    let before = shadow.read(REGISTERS, Width::Byte).unwrap();
    shadow.write(REGISTERS, Width::Byte, before | 0b11).unwrap();
    assert_eq!(shadow.read(REGISTERS, Width::Byte), Ok(0b1010_0011));
    // What else is in it still changes as the board has it.
    board.put(0x6000, &[0b0100_0000]);
    assert_eq!(shadow.read(REGISTERS, Width::Byte), Ok(0b0100_0011));
    // The field is cleared again, and stays so.
    let before = shadow.read(REGISTERS, Width::Byte).unwrap();
    shadow.write(REGISTERS, Width::Byte, before & !0b11).unwrap();
    board.put(0x6000, &[0b1111_1111]);
    assert_eq!(shadow.read(REGISTERS, Width::Byte), Ok(0b1111_1100));
    // A whole register, written twice after one look at it.
    shadow.write(REGISTERS, Width::Byte, 0b1111_1100).unwrap();
    shadow.write(REGISTERS, Width::Byte, 0b1111_1100).unwrap();
    board.put(0x6000, &[0]);
    assert_eq!(shadow.read(REGISTERS, Width::Byte), Ok(0b1111_1100));
}

#[test]
fn each_functions_configuration_space_is_its_own() {
    let board = Board::default();
    board.put_pci((2, 0), 0x40, &[1, 2]);
    board.put_pci((2, 1), 0x40, &[3, 4]);
    board.put(0x40, &[5, 6]);
    let mut shadow = shadow(&board);
    let register = |function| Location::Configuration {
        function: Function { device: 2, function, ..Function::default() },
        offset: 0x40,
    };
    shadow.write(register(0), Width::Byte, 0xFF).unwrap();
    assert_eq!(shadow.read(register(0), Width::Word), Ok(0x02FF));
    assert_eq!(shadow.read(register(1), Width::Word), Ok(0x0403));
    assert_eq!(shadow.read(Location::Memory { address: 0x40 }, Width::Word), Ok(0x0605));
    // A function the board does not have.
    assert_eq!(shadow.read(register(2), Width::Word), Err(Error::DeviceFailure));
}

#[test]
fn other_spaces_take_everything_and_give_nothing() {
    let board = Board::default();
    let mut shadow = shadow(&board);
    // The board panics if either reaches it.
    let port = Location::Port { address: 0xB2 };
    assert_eq!(shadow.write(port, Width::Byte, 0x5A), Ok(()));
    assert_eq!(shadow.read(port, Width::Byte), Err(Error::Unsupported));
}

#[test]
fn a_loop_that_writes_everywhere_ends() {
    let board = Board::default();
    let mut shadow = shadow(&board);
    let mut write = |i: u64| shadow.write(Location::Memory { address: i * 8 }, Width::QuadWord, i);
    let written = (0..1 << 20).take_while(|&i| write(i).is_ok()).count();
    assert_eq!(written, WRITTEN / 8);
    assert_eq!(write(0), Err(Error::InsufficientSpace));
    // At the end of memory, where the addresses begin again.
    let mut shadow = self::shadow(&board);
    assert_eq!(shadow.write(Location::Memory { address: u64::MAX }, Width::Word, 0x1234), Ok(()));
}

#[test]
fn time_passes_as_it_sleeps_and_stops_at_the_end() {
    let board = Board::default();
    let mut shadow = Shadow::new(&board);
    let second = ticks(Duration::from_secs(1));
    shadow.begin(second);
    let start = shadow.time();
    shadow.idle(start + 3 * second);
    shadow.stall(1_000_000);
    let slept = shadow.time() - start;
    assert!((4 * second..4 * second + 100_000).contains(&slept), "{slept}");
    // It is the board's time that ends it.
    board.slow(Duration::from_secs(1));
    assert_eq!(shadow.time(), u64::MAX);
    shadow.idle(u64::MAX);
    shadow.end();
    // The next has its own time, on a clock that does not go back.
    board.slow(Duration::ZERO);
    shadow.begin(second);
    assert!(shadow.time() >= start + slept);
}

#[test]
fn faults_are_counted_and_the_first_kept() {
    let board = Board::default();
    let mut shadow = shadow(&board);
    let fault = |offset| Fault { error: Error::UndefinedName, method: None, definition: None, offset };
    (0..100).for_each(|i| shadow.diagnose(fault(i)));
    assert_eq!((shadow.count, shadow.faults.len()), (100, FAULTS));
    assert_eq!(shadow.faults.last(), Some(&(fault(FAULTS - 1), 1)));
    // One that is met again takes no more room.
    shadow.diagnose(fault(3));
    assert_eq!((shadow.count, shadow.faults.len(), shadow.faults[3]), (101, FAULTS, (fault(3), 2)));
    shadow.begin(1);
    assert_eq!((shadow.count, shadow.faults.clone()), (0, vec![]));
}
