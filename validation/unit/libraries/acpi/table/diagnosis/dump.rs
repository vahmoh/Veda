// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the Arm diagnostic dump and reset interface.

use acpi::table::diagnosis::dump::{DiagnosticDump, DumpFlags, DumpSignal};

use crate::{assert_table, positions, seal, wire};

#[test]
fn every_signal_is_known() {
    let signals = [
        (0_u8, DumpSignal::DelegatedException),
        (1, DumpSignal::Interrupt),
        (2, DumpSignal::Both),
        (3, DumpSignal::Unknown(3)),
    ];
    for (code, signal) in signals {
        let bytes = seal(*b"AGDI", 0, &wire![[code, 0, 0, 0], 40_u32, 50_u32]);
        let expected = DiagnosticDump {
            flags: DumpFlags { signal },
            delegated_event: 40,
            interrupt: 50,
        };
        assert_table(&expected, &bytes);
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        DumpFlags {
            signal = 0..=1,
        }
    }
}
