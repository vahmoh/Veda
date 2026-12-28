// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `acpi::aml::init`.

use super::*;

#[test]
fn devices_are_initialised_parents_first_in_the_order_they_were_defined() {
    let path = |p: &str| Path::parse(p).unwrap();
    let mut ns = Namespace::new();
    let method = || Object::Method { args: 0, code: super::super::Code { table: 0, start: 0, end: 0 } };
    // Devices defined in this order: B, A, A.Y, B.X, A.Y.Z, C; with an
    // _INI: B.X, A.Y.Z and A.
    for (i, p) in ["\\_SB.B", "\\_SB.A", "\\_SB.A.Y", "\\_SB.B.X", "\\_SB.A.Y.Z", "\\_SB.C"].iter().enumerate() {
        ns.define(path(p), Object::Device);
        assert_eq!(ns.order[&path(p)], 2 + i as u32);
    }
    for p in ["\\_SB.B.X._INI", "\\_SB.A.Y.Z._INI", "\\_SB.A._INI"] {
        ns.define(path(p), method());
    }
    let order: Vec<Path> = ns.initialization_order().into_iter().cloned().collect();
    // C has no _INI below it; \_SB is first, as each device's parent.
    let expected = ["\\_SB", "\\_SB.B", "\\_SB.B.X", "\\_SB.A", "\\_SB.A.Y", "\\_SB.A.Y.Z"];
    assert_eq!(order, expected.map(path));
}
