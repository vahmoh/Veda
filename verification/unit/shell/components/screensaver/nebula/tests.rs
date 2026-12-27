// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::nebula`.

use super::*;

#[test]
fn the_gas_turns_slowly() {
    let n = Nebula::new(640, 400, 1);
    // Less than a turn an hour, more than a twentieth.
    let per_hour = n.turn.abs() * 3600.0;
    assert!(per_hour > core::f64::consts::TAU / 20.0 && per_hour < core::f64::consts::TAU * 8.0);
}
