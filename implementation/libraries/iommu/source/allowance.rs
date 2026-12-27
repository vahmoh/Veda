// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How much of the kernel's time what devices are refused may take.
//!
//! An IOMMU records each access it refuses, and raises an interrupt when it
//! holds a record after it held none. A device can go on for ever with what
//! is refused, as fast as the kernel takes the records: one whose guest
//! ended in the middle of its work, or whose guest means to. So the kernel
//! takes only so many in a time. The others stay where they are, which
//! keeps the IOMMU quiet: it raises no interrupt while it holds a record,
//! and what it has no room for it forgets. Once the time is over the kernel
//! looks again.

/// How many records are taken in [`PERIOD_NS`], at most.
pub const RECORDS: u32 = 256;
/// The time that [`RECORDS`] are for.
pub const PERIOD_NS: u64 = 1_000_000_000;

/// How many more of one IOMMU's records may be taken.
#[derive(Debug, Default)]
pub struct Allowance {
    /// When the time began, and how many were taken since.
    since: u64,
    taken: u32,
}

impl Allowance {
    /// Whether one more may be taken at `now`; it is counted if so.
    pub fn take(&mut self, now: u64) -> bool {
        if now.saturating_sub(self.since) >= PERIOD_NS {
            *self = Allowance { since: now, taken: 0 };
        }
        let may = self.taken < RECORDS;
        self.taken += may as u32;
        may
    }

    /// When those that were left may be taken.
    pub fn renewed_at(&self) -> u64 {
        self.since + PERIOD_NS
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/iommu/allowance/tests.rs"]
mod tests;
