// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The clock that drives a device, as a rational frequency supplied by another device.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;
use crate::resource::source::Source;

record! {
    pub struct ClockInput<'data> {
        revision: u8 = 1,
        mode: ClockMode,
        divisor: u16,
        numerator: u32,
        source: Option<Source<'data>>,
    }
}

bits! {
    pub struct ClockMode: u16 {
        is_variable: bool = 0,
        scale: FrequencyScale = 1..=2,
    }
}

enumeration! {
    pub enum FrequencyScale: u8 {
        Hertz = 0,
        Kilohertz = 1,
        Megahertz = 2,
    }
}

impl ClockInput<'_> {
    #[must_use]
    pub fn hertz(&self) -> Option<u64> {
        let scale = match self.mode.scale {
            FrequencyScale::Hertz => 1,
            FrequencyScale::Kilohertz => 1_000,
            FrequencyScale::Megahertz => 1_000_000,
            FrequencyScale::Unknown(_) => return None,
        };
        u64::from(self.numerator)
            .checked_mul(scale)?
            .checked_div(self.divisor.into())
    }
}
