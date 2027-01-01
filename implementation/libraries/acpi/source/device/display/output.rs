// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Display outputs: connectors and panels, their state, their brightness and what they show.

use crate::foundation::bits::{bits, choice, enumeration};
use crate::machine::query::interface;
use crate::machine::sequence::Sequence;
use crate::machine::shape::package;

enumeration! {
    pub enum DisplayNotification: u64 {
        OutputSwitchRequest = 0x80,
        OutputStatusChange = 0x81,
        CycleOutput = 0x82,
        NextOutput = 0x83,
        PreviousOutput = 0x84,
        CycleBrightness = 0x85,
        IncreaseBrightness = 0x86,
        DecreaseBrightness = 0x87,
        ZeroBrightness = 0x88,
        DisplayOff = 0x89,
    }
}

enumeration! {
    pub enum OutputKind: u8 {
        Other = 0,
        Analog = 1,
        Television = 2,
        ExternalDigital = 3,
        InternalPanel = 4,
    }
}

bits! {
    pub struct OutputIdentifier: u32 {
        index: u8 = 0..=3,
        port: u8 = 4..=7,
        kind: OutputKind = 8..=11,
        vendor_specific: u8 = 12..=15,
        is_detected_by_firmware: bool = 16,
        is_not_analog: bool = 17,
        pipe: u8 = 18..=20,
        follows_standard: bool = 31,
    }
}

bits! {
    pub struct OutputStatus: u32 {
        exists: bool = 0,
        is_active: bool = 1,
        is_ready: bool = 2,
        is_functioning: bool = 3,
        is_attached: bool = 4,
    }
}

bits! {
    pub struct OutputState: u32 {
        is_active: bool = 0,
        is_deferred: bool = 30,
        is_final: bool = 31,
    }
}

choice! {
    pub enum DesiredOutput {
        Inactive,
        Active,
    }
}

package! {
    pub struct BrightnessLevels<'data> {
        on_line_power: u32,
        on_battery: u32,
        levels: Sequence<'data, u32> [..],
    }
}

interface! {
    pub struct DisplayOutput {
        brightness_levels<'machine>() -> BrightnessLevels<'machine> = b"_BCL",
        set_brightness(percent: u32) = b"_BCM",
        brightness() -> u32 = b"_BQC",
        identification<'machine>(blocks: u32) -> Option<&'machine [u8]> = b"_DDC",
        status() -> OutputStatus = b"_DCS",
        desired_state() -> DesiredOutput = b"_DGS",
        set_state(state: OutputState) = b"_DSS",
    }
}
