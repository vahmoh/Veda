// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Floppy drives: which are present, their geometry and the speed they turn at.

use crate::foundation::bits::enumeration;
use crate::foundation::error::Result;
use crate::foundation::record::record;
use crate::foundation::writer::Writer;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::shape::{Shape, decode_content, encode_content, package, terms};

enumeration! {
    pub enum TapePresence: u32 {
        Undetermined = 0,
        Present = 1,
        NeverPresent = 2,
    }
}

record! {
    pub struct FloppyPresence {
        drives: [u32; 4],
        tape: TapePresence,
    }
}

impl<'data> Shape<'data> for FloppyPresence {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::Buffer(&[first, second, third, fourth, tape]) => Ok(Self {
                drives: [first, second, third, fourth].map(u32::from),
                tape: u32::from(tape).into(),
            }),
            _ => decode_content(object),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        encode_content(self, writer)
    }
}

terms!(FloppyPresence,);

package! {
    pub struct FloppyInformation {
        drive_number: u8,
        kind: u8,
        last_cylinder: u16,
        last_sector: u8,
        last_head: u8,
        first_specification: u8,
        second_specification: u8,
        motor_wait: u8,
        sector_size: u8,
        track_end: u8,
        access_gap: u8,
        data_length: u8,
        format_gap: u8,
        fill_byte: u8,
        head_settle_time: u8,
        motor_start_time: u8,
    }
}

enumeration! {
    pub enum FloppySpeed: u32 {
        RevolutionsPerMinute300 = 0,
        RevolutionsPerMinute360 = 1,
    }
}

interface! {
    Device {
        floppy_presence() -> FloppyPresence = b"_FDE",
        floppy_information() -> FloppyInformation = b"_FDI",
        set_floppy_speed(speed: FloppySpeed) = b"_FDM",
    }
}
