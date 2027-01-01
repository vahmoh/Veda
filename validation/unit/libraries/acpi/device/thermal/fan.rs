// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of fans: fine control, performance states and measured speed.

use acpi::bytecode::assembly::Package;
use acpi::device::thermal::fan::{
    Fan, FanInformation, FanNotification, FanState, FanStates, FanStatus,
};
use acpi::machine::sequence::Sequence;

use crate::{answers, codes, declares, name, recording};

#[test]
fn fans_have_speeds() {
    let states = [
        FanState {
            control: 100,
            active_level: Some(0),
            revolutions_per_minute: Some(5_000),
            tenths_of_decibels: Some(400),
            milliwatts: Some(1_500),
        },
        FanState {
            control: 0,
            active_level: None,
            revolutions_per_minute: None,
            tenths_of_decibels: None,
            milliwatts: None,
        },
    ];
    let states = FanStates {
        states: Sequence::new(&states),
    };
    let information = FanInformation {
        has_fine_control: true,
        step_percent: 5,
        reports_low_speed: false,
    };
    let reading = FanStatus {
        control: 40,
        revolutions_per_minute: Some(2_100),
    };
    answers! {
        Fan,
        (
            name("_FIF", Package((0_u8, 1_u8, 5_u8, 0_u8))),
            name("_FPS", states),
            recording("_FSL", 1, 0_u8),
            name("_FST", Package((0_u8, 40_u8, 2_100_u16))),
        ),
        information() => information,
        states() => states,
        set_level(60) => (); "0x3C",
        status() => reading,
    }
    declares! {
        FanInformation: information => Package([0_u8, 1, 5, 0]),
        FanStates<'_>: states => Package((
            0_u8,
            Package([100_u16, 0, 5_000, 400, 1_500]),
            Package([0, u32::MAX, u32::MAX, u32::MAX, u32::MAX]),
        )),
        FanStatus: reading => Package([0_u16, 40, 2_100]),
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        FanNotification: u64 {
            LowSpeed = 0x80,
        }
    }
}
