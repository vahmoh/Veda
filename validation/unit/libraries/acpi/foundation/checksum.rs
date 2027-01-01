// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the checksum: every single changed bit is noticed.

use acpi::foundation::checksum::{complement, sum, verify};
use acpi::foundation::error::Error;

use crate::Randomness;

#[test]
fn complements_make_the_sum_vanish() {
    let mut randomness = Randomness::new(9);
    for length in 1..200 {
        let mut bytes: Vec<_> = (0..length).map(|_| randomness.byte()).collect();
        bytes[0] = 0;
        bytes[0] = complement(&bytes);
        assert_eq!((sum(&bytes), verify(&bytes)), (0, Ok(())));
        let position = randomness.below(length);
        bytes[position] ^= 1 << randomness.below(8);
        assert_eq!(verify(&bytes), Err(Error::ChecksumMismatch));
    }
    assert_eq!(verify(&[]), Ok(()));
}
