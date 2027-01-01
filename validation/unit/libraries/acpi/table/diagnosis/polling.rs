// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the corrected platform error polling table.

use acpi::foundation::list::List;
use acpi::table::diagnosis::polling::{ErrorPolling, PolledProcessor, StreamlinedProcessor};

use crate::{assert_table, seal, wire};

#[test]
fn the_table_names_processors() {
    let processors = [
        PolledProcessor::Streamlined(StreamlinedProcessor {
            identifier: 1,
            extended_identifier: 2,
            interval_milliseconds: 60_000,
        }),
        PolledProcessor::Unknown {
            kind: 9,
            data: &[9, 3, 0xAA],
        },
    ];
    let content = wire![0_u64, [0_u8, 8, 1, 2], 60_000_u32, [9_u8, 3, 0xAA]];
    let expected = ErrorPolling {
        processors: List::new(&processors),
    };
    assert_table(&expected, &seal(*b"CPEP", 1, &content));
    assert_table(&ErrorPolling::default(), &seal(*b"CPEP", 1, &[0; 8]));
}
