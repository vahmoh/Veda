// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of system indicators: their fixed place in the namespace and the message count.

use acpi::bytecode::assembly::Package;
use acpi::bytecode::operation::Operation;
use acpi::device::platform::indicator::SystemIndicators;

use crate::{Laboratory, answers, locate, name, recorded, recording};

#[test]
fn indicators_show_waiting_messages() {
    answers! {
        SystemIndicators, recording("_MSG", 1, 0_u8),
        show_message_count(3) => (); "0x3",
    }
}

#[test]
fn indicators_live_below_the_root() {
    let indicators = Operation::Scope.of(("\\_SI_", recording("_MSG", 1, 0_u8)));
    let mut laboratory = Laboratory::new((name("SEEN", Package(())), indicators));
    let (mut machine, host) = laboratory.boot();
    let indicators = SystemIndicators::find(&machine).unwrap();
    assert_eq!(indicators.node(), locate(&machine, "\\_SI_"));
    let shown = indicators.show_message_count(&mut machine, host, 1);
    assert_eq!(shown, Ok(Some(())));
    assert_eq!(recorded(&machine), "0x1");
}
