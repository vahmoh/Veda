// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The modulo 256 byte sum that protects every description table.

use crate::foundation::error::{Error, Result};

#[must_use]
pub fn sum(bytes: &[u8]) -> u8 {
    bytes
        .iter()
        .fold(0, |total, byte| total.wrapping_add(*byte))
}

#[must_use]
pub fn complement(bytes: &[u8]) -> u8 {
    sum(bytes).wrapping_neg()
}

pub fn verify(bytes: &[u8]) -> Result<()> {
    if sum(bytes) == 0 {
        Ok(())
    } else {
        Err(Error::ChecksumMismatch)
    }
}
