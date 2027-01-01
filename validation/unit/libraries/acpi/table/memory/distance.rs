// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the distance matrix: its shape, its lookups and its limits.

use acpi::foundation::error::Error;
use acpi::table::memory::distance::{LOCAL_DISTANCE, LocalityDistances, UNREACHABLE_DISTANCE};
use acpi::table::system::header::Table;

use crate::{assert_table, refuse, seal, wire};

#[test]
fn the_matrix_is_square() {
    let distances = [10, 21, 31, 21, 10, 41, 31, 41, 10];
    let expected = LocalityDistances {
        distances: &distances,
    };
    assert_table(&expected, &seal(*b"SLIT", 1, &wire![3_u64, distances]));
    assert_eq!(expected.localities(), 3);
    assert_eq!(expected.distance(0, 0), Some(LOCAL_DISTANCE));
    assert_eq!(expected.distance(1, 2), Some(41));
    assert_eq!(expected.distance(2, 0), Some(31));
    for (from, to) in [(3, 0), (0, 3), (usize::MAX, 0), (1, usize::MAX)] {
        assert_eq!(expected.distance(from, to), None);
    }
    assert_table(
        &LocalityDistances::default(),
        &seal(*b"SLIT", 1, &wire![0_u64]),
    );
}

#[test]
fn a_matrix_that_is_not_square_is_refused() {
    let distances = LocalityDistances {
        distances: &[UNREACHABLE_DISTANCE; 3],
    };
    assert_eq!(refuse(&distances), Error::ValueOutOfRange);
    assert_eq!((LOCAL_DISTANCE, UNREACHABLE_DISTANCE), (10, 255));
}

#[test]
fn absurd_sizes_are_refused() {
    for localities in [2_u64, 1 << 32, u64::MAX] {
        let bytes = seal(*b"SLIT", 1, &wire![localities, [10_u8; 3]]);
        let outcome = Table::<LocalityDistances<'_>>::parse(&bytes);
        assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 44 }));
    }
}
