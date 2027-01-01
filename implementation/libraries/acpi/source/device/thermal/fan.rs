// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Fans: their speeds, the noise and power each speed costs, and the control over them.

use crate::foundation::bits::enumeration;
use crate::machine::query::interface;
use crate::machine::sequence::Sequence;
use crate::machine::shape::package;

enumeration! {
    pub enum FanNotification: u64 {
        LowSpeed = 0x80,
    }
}

package! {
    pub struct FanInformation {
        _: u8 = 0,
        has_fine_control: bool,
        step_percent: u32,
        reports_low_speed: bool,
    }
}

package! {
    pub struct FanStates<'data> {
        _: u8 = 0,
        states: Sequence<'data, FanState> [..],
    }
}

package! {
    pub struct FanState {
        control: u32,
        active_level: Option<u32>,
        revolutions_per_minute: Option<u32>,
        tenths_of_decibels: Option<u32>,
        milliwatts: Option<u32>,
    }
}

package! {
    pub struct FanStatus {
        _: u8 = 0,
        control: u32,
        revolutions_per_minute: Option<u32>,
    }
}

interface! {
    pub struct Fan {
        information() -> FanInformation = b"_FIF",
        states<'machine>() -> FanStates<'machine> = b"_FPS",
        set_level(control: u32) = b"_FSL",
        status() -> FanStatus = b"_FST",
    }
}
