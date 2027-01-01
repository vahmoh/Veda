// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The low power idle table (LPIT), which lists idle states and their residency counters.

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::bits;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

record! {
    pub struct IdleStates<'data> {
        states: List<'data, IdleState<'data>>,
    }
}

impl<'data> Description<'data> for IdleStates<'data> {
    const SIGNATURE: [u8; 4] = *b"LPIT";
    const REVISION: u8 = 0;
}

tagged! {
    pub enum IdleState<'data> in Frame<u32, 0, u32> {
        Native(NativeIdleState) = 0,
    }
}

record! {
    pub struct NativeIdleState {
        _: 8,
        identifier: u16,
        _: 2,
        flags: IdleFlags,
        entry_trigger: GenericAddress,
        residency_microseconds: u32,
        latency_microseconds: u32,
        residency_counter: GenericAddress,
        counter_hertz: u64,
    }
}

bits! {
    pub struct IdleFlags: u32 {
        is_disabled: bool = 0,
        lacks_counter: bool = 1,
    }
}
