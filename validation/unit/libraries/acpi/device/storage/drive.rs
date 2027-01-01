// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of drives: the commands that restore a drive, and its identification.

use acpi::Error;
use acpi::bytecode::assembly::Buffer;
use acpi::device::Device;
use acpi::device::storage::drive::TaskFile;
use acpi::foundation::list::List;

use crate::{Laboratory, answers, declares, locate, name, recording};

#[test]
fn drives_are_restored_by_commands() {
    let command = |sector_count, command| TaskFile {
        features: 3,
        sector_count,
        sector_number: 0,
        lower_cylinder: 0,
        upper_cylinder: 0,
        device: 0xA0,
        command,
    };
    let commands = [command(0x46, 0xEF), command(0x0C, 0xEF)];
    let bytes = [3, 0x46, 0, 0, 0, 0xA0, 0xEF, 3, 0x0C, 0, 0, 0, 0xA0, 0xEF];
    answers! {
        Device, (name("_GTF", Buffer(&bytes)), recording("_SDD", 1, 0_u8)),
        restoring_commands() => List::new(&commands),
        set_identification(&[0x5A; 3]) => (); "Buffer([5A, 5A, 5A])",
    }
    declares! {
        TaskFile: commands[0],
    }
}

#[test]
fn partial_commands_are_noticed() {
    let mut laboratory = Laboratory::with_device(&name("_GTF", Buffer(&[1; 10])));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let commands = device
        .restoring_commands(&mut machine, host)
        .unwrap()
        .unwrap();
    let outcomes: Vec<_> = commands.iter().map(Result::err).collect();
    assert_eq!(
        outcomes,
        [None, Some(Error::UnexpectedEnd { position: 10 })]
    );
}
