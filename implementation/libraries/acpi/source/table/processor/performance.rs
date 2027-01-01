// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The performance monitoring unit table (APMT) of counters outside the processors.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::table::system::header::Description;

record! {
    pub struct PerformanceMonitors<'data> {
        monitors: List<'data, PerformanceMonitor>,
    }
}

impl<'data> Description<'data> for PerformanceMonitors<'data> {
    const SIGNATURE: [u8; 4] = *b"APMT";
    const REVISION: u8 = 0;
}

record! {
    pub struct PerformanceMonitor in Span<u16, 0> {
        _: 2,
        flags: MonitorFlags,
        kind: MonitorKind,
        identifier: u32,
        primary_instance: u64,
        secondary_instance: u32,
        first_page: u64,
        second_page: u64,
        overflow_interrupt: u32,
        _: 4,
        overflow_flags: OverflowFlags,
        processor_affinity: u32,
        implementation: u32,
    }
}

bits! {
    pub struct MonitorFlags: u8 {
        has_second_page: bool = 0,
        is_affine_to_container: bool = 1,
        has_wide_atomics: bool = 2,
    }
}

enumeration! {
    pub enum MonitorKind: u8 {
        MemoryController = 0,
        MemoryManagementUnit = 1,
        ExpressRootComplex = 2,
        NamespaceDevice = 3,
        Cache = 4,
    }
}

bits! {
    pub struct OverflowFlags: u32 {
        is_edge_triggered: bool = 0,
        is_message_signaled: bool = 1,
    }
}
