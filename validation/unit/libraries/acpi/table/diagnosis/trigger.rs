// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the platform debug trigger table.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::table::diagnosis::trigger::{DebugTrigger, DebugTriggers, TriggerCommand, TriggerFlags};
use acpi::table::system::header::Table;

use crate::{assert_table, codes, seal, wire};

const TRIGGERS: [DebugTrigger; 2] = [
    DebugTrigger {
        channel: 4,
        flags: TriggerFlags {
            is_for_running_system: true,
            awaits_completion: false,
            precedes_crash_dump: false,
        },
    },
    DebugTrigger {
        channel: 5,
        flags: TriggerFlags {
            is_for_running_system: false,
            awaits_completion: true,
            precedes_crash_dump: true,
        },
    },
];

#[test]
fn triggers_are_found_through_their_offset() {
    let expected = DebugTriggers {
        triggers: List::new(&TRIGGERS),
    };
    let content = wire![[2_u8, 0, 0, 0], 44_u32, [4_u8, 0b001, 5, 0b110]];
    assert_table(&expected, &seal(*b"PDTT", 0, &content));
    let displaced = wire![[2_u8, 0, 0, 0], 46_u32, [9_u8, 9, 4, 0b001, 5, 0b110]];
    let bytes = seal(*b"PDTT", 0, &displaced);
    let table = Table::<DebugTriggers<'_>>::parse(&bytes).unwrap();
    assert_eq!(table.content, expected);
}

#[test]
fn offsets_into_the_header_are_errors() {
    for offset in [1_u32, 35] {
        let bytes = seal(*b"PDTT", 0, &wire![[1_u8, 0, 0, 0], offset, [4_u8, 0]]);
        let outcome = Table::<DebugTriggers<'_>>::parse(&bytes);
        assert_eq!(outcome, Err(Error::InvalidStructure { position: 36 }));
    }
    assert_table(&DebugTriggers::default(), &seal(*b"PDTT", 0, &[0; 8]));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        TriggerCommand: u32 {
            Execute = 0,
            ExecuteWithData = 1,
        }
    }
}
