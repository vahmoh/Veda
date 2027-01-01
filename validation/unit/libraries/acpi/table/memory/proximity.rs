// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the maximum system characteristics table.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::table::memory::proximity::{MaximumCharacteristics, ProximityCapacity};
use acpi::table::system::header::Table;

use crate::{assert_table, seal, wire};

#[test]
fn capacities_are_found_through_their_offset() {
    let capacities = [
        ProximityCapacity {
            first_domain: 0,
            last_domain: 3,
            processors: 64,
            memory: 1 << 40,
            ..ProximityCapacity::default()
        },
        ProximityCapacity {
            first_domain: 4,
            last_domain: 7,
            ..ProximityCapacity::default()
        },
    ];
    let expected = MaximumCharacteristics {
        maximum_proximity_domain: 7,
        maximum_clock_domain: 1,
        maximum_address: u64::MAX,
        capacities: List::new(&capacities),
    };
    let limits = wire![7_u32, 1_u32, u64::MAX];
    let structures = wire![
        [1_u8, 22],
        0_u32,
        3_u32,
        64_u32,
        1_u64 << 40,
        [1_u8, 22],
        4_u32,
        7_u32,
        0_u32,
        0_u64,
    ];
    let content = wire![56_u32, limits, structures];
    assert_table(&expected, &seal(*b"MSCT", 1, &content));
    let content = wire![64_u32, limits, 0_u64, structures];
    let distant = seal(*b"MSCT", 1, &content);
    let table = Table::<MaximumCharacteristics<'_>>::parse(&distant).unwrap();
    assert_eq!(table.content, expected);
    let nowhere = seal(*b"MSCT", 1, &wire![57_u32, limits]);
    let outcome = Table::<MaximumCharacteristics<'_>>::parse(&nowhere);
    assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 36 }));
}
