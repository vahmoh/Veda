// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The generic timer table (GTDT), which wires the timers and watchdogs of Arm.

use crate::foundation::bits::bits;
use crate::foundation::list::List;
use crate::foundation::record::{Body, record};
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

pub const NO_ADDRESS: u64 = u64::MAX;

record! {
    pub struct GenericTimers<'data> {
        control_address: u64 = NO_ADDRESS,
        flags: GlobalTimerFlags,
        secure: TimerInterrupt,
        non_secure: TimerInterrupt,
        guest: TimerInterrupt,
        hypervisor: TimerInterrupt,
        extended: Option<ExtendedTimers<'data>> = Some(ExtendedTimers::default()),
    }
}

impl<'data> Description<'data> for GenericTimers<'data> {
    const SIGNATURE: [u8; 4] = *b"GTDT";
    const REVISION: u8 = 3;
}

impl GenericTimers<'_> {
    #[must_use]
    pub fn control_block(&self) -> Option<u64> {
        let is_present = self.extended.is_some() || self.flags.has_control_block;
        Some(self.control_address).filter(|address| is_present && *address != NO_ADDRESS)
    }
}

bits! {
    pub struct GlobalTimerFlags: u32 {
        has_control_block: bool = 0,
        is_edge_triggered: bool = 1,
    }
}

record! {
    pub struct ExtendedTimers<'data> in Body<80> {
        read_address: u64 = NO_ADDRESS,
        let count: u32 = timers,
        let offset: u32 = at timers,
        guest_hypervisor: Option<TimerInterrupt>[until offset],
        timers: List<'data, PlatformTimer<'data>>[count .. at offset],
    }
}

record! {
    pub struct TimerInterrupt {
        interrupt: u32,
        flags: TimerFlags,
    }
}

bits! {
    pub struct TimerFlags: u32 {
        is_edge_triggered: bool = 0,
        is_active_low: bool = 1,
        is_always_on: bool = 2,
    }
}

tagged! {
    pub enum PlatformTimer<'data> in Frame<u8, 0, u16> {
        Block(TimerBlock<'data>) = 0,
        Watchdog(GenericWatchdog) = 1,
    }
}

record! {
    pub struct TimerBlock<'data> in Body {
        _: 4,
        address: u64,
        let count: u32 = frames,
        let offset: u32 = at frames,
        frames: List<'data, TimerFrame>[count at offset],
    }
}

record! {
    pub struct TimerFrame {
        number: u8,
        _: 3,
        address: u64,
        user_address: u64 = NO_ADDRESS,
        physical: TimerInterrupt,
        guest: TimerInterrupt,
        flags: FrameFlags,
    }
}

bits! {
    pub struct FrameFlags: u32 {
        is_secure: bool = 0,
        is_always_on: bool = 1,
    }
}

record! {
    pub struct GenericWatchdog {
        _: 4,
        refresh_address: u64,
        control_address: u64,
        interrupt: u32,
        flags: GenericWatchdogFlags,
    }
}

bits! {
    pub struct GenericWatchdogFlags: u32 {
        is_edge_triggered: bool = 0,
        is_active_low: bool = 1,
        is_secure: bool = 2,
    }
}
