// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the SoundWire file table.

use acpi::foundation::list::List;
use acpi::table::device::sound::{SoundFile, SoundFiles};

use crate::{assert_table, seal, wire};

#[test]
fn files_follow_each_other() {
    let files = [
        SoundFile {
            vendor: 0x01FA,
            identifier: 1,
            version: 2,
            data: b"firmware",
        },
        SoundFile::default(),
    ];
    let content = wire![
        0x01FA_u16,
        1_u32,
        2_u16,
        20_u32,
        b"firmware",
        [0_u8; 8],
        12_u32,
    ];
    let expected = SoundFiles {
        files: List::new(&files),
    };
    assert_table(&expected, &seal(*b"SWFT", 1, &content));
}
