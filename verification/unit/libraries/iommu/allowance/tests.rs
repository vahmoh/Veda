// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `iommu::allowance`.

use super::*;

#[test]
fn so_many_are_taken_in_a_time() {
    let mut allowance = Allowance::default();
    let start = 5 * PERIOD_NS;
    let taken = |allowance: &mut Allowance, now: u64| (0..10 * RECORDS).filter(|_| allowance.take(now)).count();
    assert_eq!(taken(&mut allowance, start), RECORDS as usize);
    assert_eq!(allowance.renewed_at(), start + PERIOD_NS);
    assert_eq!(taken(&mut allowance, start + PERIOD_NS - 1), 0);
    assert_eq!(taken(&mut allowance, start + PERIOD_NS), RECORDS as usize);
    // After a quiet while the time begins with the first one.
    assert_eq!(taken(&mut allowance, start + 100 * PERIOD_NS), RECORDS as usize);
    assert_eq!(allowance.renewed_at(), start + 101 * PERIOD_NS);
}
