// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of floppy drives: presence, geometry and rotation speed.

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::device::Device;
use acpi::device::storage::floppy::{FloppyInformation, FloppyPresence, FloppySpeed, TapePresence};
use acpi::machine::object::Object;

use crate::{answers, codes, declares, name, recording};

#[test]
fn floppy_drives_are_described() {
    let presence = FloppyPresence {
        drives: [1, 0, 0, 0],
        tape: TapePresence::NeverPresent,
    };
    let bytes = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0];
    let information = FloppyInformation {
        drive_number: 0,
        kind: 4,
        last_cylinder: 79,
        last_sector: 18,
        last_head: 1,
        first_specification: 0xAF,
        second_specification: 2,
        motor_wait: 0x25,
        sector_size: 2,
        track_end: 18,
        access_gap: 0x1B,
        data_length: 0xFF,
        format_gap: 0x6C,
        fill_byte: 0xF6,
        head_settle_time: 0x0F,
        motor_start_time: 8,
    };
    let start = (0_u8, 4_u8, 79_u8, 18_u8, 1_u8, 0xAF_u8, 2_u8, 0x25_u8);
    let end = (
        2_u8, 18_u8, 0x1B_u8, 0xFF_u8, 0x6C_u8, 0xF6_u8, 0x0F_u8, 8_u8,
    );
    answers! {
        Device,
        (
            name("_FDE", Buffer(&bytes)),
            name("_FDI", Package((start, end))),
            recording("_FDM", 1, 0_u8),
        ),
        floppy_presence() => presence,
        floppy_information() => information,
        set_floppy_speed(FloppySpeed::RevolutionsPerMinute360) => (); "0x1",
    }
    declares! {
        FloppyInformation: information,
        FloppyPresence: presence,
    }
}

#[test]
fn presence_comes_in_several_forms() {
    let expected = FloppyPresence {
        drives: [1, 0, 1, 0],
        tape: TapePresence::Present,
    };
    let numbers = (1_u8, 0_u8, 1_u8, 0_u8, 1_u8);
    answers! {
        Device, (name("_FDE", Buffer(&[1, 0, 1, 0, 1])),),
        floppy_presence() => expected,
    }
    answers! {
        Device, (name("_FDE", Package(numbers)),),
        floppy_presence() => expected,
    }
    for bytes in [&[1, 0, 1, 0][..], &[1; 6], &[1; 19]] {
        let outcome = Object::Buffer(bytes).read::<FloppyPresence>();
        assert!(outcome.is_err(), "{bytes:?}");
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        TapePresence: u32 {
            Undetermined = 0,
            Present = 1,
            NeverPresent = 2,
        }
        FloppySpeed: u32 {
            RevolutionsPerMinute300 = 0,
            RevolutionsPerMinute360 = 1,
        }
    }
}
