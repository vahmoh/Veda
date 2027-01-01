// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Thermal relations: how strongly one device heats another and which fans cool which devices.

use crate::machine::sequence::Sequence;
use crate::machine::shape::{Named, package};

pub const ACTIVE_LEVELS: usize = 10;

package! {
    pub struct ThermalRelation<'data> {
        source: Named<'data>,
        target: Named<'data>,
        influence: u32,
        sampling_tenths_of_seconds: u32,
        _: u8 = 0,
        _: u8 = 0,
        _: u8 = 0,
        _: u8 = 0,
    }
}

package! {
    pub struct ActiveRelation<'data> {
        source: Named<'data>,
        target: Named<'data>,
        weight_percent: u32,
        level_percents: [Option<u32>; ACTIVE_LEVELS] [row],
    }
}

package! {
    pub struct ActiveRelations<'data> {
        _: u8 = 0,
        relations: Sequence<'data, ActiveRelation<'data>> [..],
    }
}
