// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of processor aggregators: requests for idle processors and the reported outcome.

use acpi::bytecode::assembly::Package;
use acpi::device::processor::aggregator::{
    AggregatorNotification, IdleOutcome, IdleRequest, ProcessorAggregator,
};

use crate::{answers, codes, declares, name, recording};

#[test]
fn aggregators_ask_for_idle_processors() {
    let request = IdleRequest { processor_count: 6 };
    answers! {
        ProcessorAggregator,
        (name("_PUR", Package((1_u8, 6_u8))), recording("_OST", 3, 0_u8)),
        idle_request() => request,
        report_idle_processors(IdleOutcome::Success, 6) => ();
            "0x80, 0x0, Buffer([06, 00, 00, 00])",
        report_idle_processors(IdleOutcome::NoAction, 0) => ();
            "0x80, 0x1, Buffer([00, 00, 00, 00])",
    }
    declares! {
        IdleRequest: request => Package([1_u8, 6]),
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        AggregatorNotification: u64 {
            UtilizationRequest = 0x80,
        }
    }
}
