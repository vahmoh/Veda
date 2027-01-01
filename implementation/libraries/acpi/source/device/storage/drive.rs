// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Drives: the commands that restore their settings, and their identification.

use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::machine::query::{Device, interface};
use crate::machine::shape::buffers;

record! {
    pub struct TaskFile {
        features: u8,
        sector_count: u8,
        sector_number: u8,
        lower_cylinder: u8,
        upper_cylinder: u8,
        device: u8,
        command: u8,
    }
}

buffers!(TaskFile,);

interface! {
    Device {
        restoring_commands<'machine>() -> List<'machine, TaskFile> = b"_GTF",
        set_identification(identification: &[u8]) = b"_SDD",
    }
}
