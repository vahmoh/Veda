// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The firmware performance data table (FPDT) and its tables of boot and sleep timings.

use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::foundation::text::{FixedText, Text};
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

pub const BOOT_SIGNATURE: FixedText<4> = FixedText::new(*b"FBPT");
pub const SLEEP_SIGNATURE: FixedText<4> = FixedText::new(*b"S3PT");
const MICROCONTROLLER_SIGNATURE: [u8; 4] = *b"MBPT";

record! {
    pub struct FirmwarePerformance<'data> {
        pointers: List<'data, PerformancePointer<'data>>,
    }
}

impl<'data> Description<'data> for FirmwarePerformance<'data> {
    const SIGNATURE: [u8; 4] = *b"FPDT";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum PerformancePointer<'data> in Frame<u16, 0, u8> {
        Boot(PerformanceAddress) = 0,
        Sleep(PerformanceAddress) = 1,
        Microcontroller(PerformanceAddress) = 2,
        TimestampDelta(TimestampDelta) = 3,
    }
}

record! {
    pub struct PerformanceAddress {
        _: 3,
        revision: u8 = 1,
        _: 4,
        address: u64,
    }
}

record! {
    pub struct TimestampDelta {
        _: 3,
        revision: u8 = 1,
        _: 4,
        domain: u64,
        nanoseconds: u64,
    }
}

record! {
    pub struct PerformanceTable<'data> in Span<u32, 4> {
        signature: FixedText<4> = BOOT_SIGNATURE,
        _: 4,
        records: List<'data, PerformanceRecord<'data>>,
    }
}

record! {
    pub struct MicrocontrollerPerformance<'data> in Span<u32, 4> {
        _: [u8; 4] where MICROCONTROLLER_SIGNATURE,
        _: 4,
        controller: u64,
        domain: u64,
        records: List<'data, PerformanceRecord<'data>>,
    }
}

tagged! {
    pub enum PerformanceRecord<'data> in Frame<u16, 0, u8> {
        Resume(ResumeTimes) = 0,
        Suspend(SuspendTimes) = 1,
        Boot(BootTimes) = 2,
        Event(PerformanceEvent<'data>) = 4,
    }
}

record! {
    pub struct ResumeTimes {
        _: 3,
        revision: u8 = 1,
        count: u32,
        full_nanoseconds: u64,
        average_nanoseconds: u64,
    }
}

record! {
    pub struct SuspendTimes {
        _: 3,
        revision: u8 = 1,
        start_nanoseconds: u64,
        end_nanoseconds: u64,
    }
}

record! {
    pub struct BootTimes {
        _: 3,
        revision: u8 = 2,
        _: 4,
        reset_end_nanoseconds: u64,
        loader_load_nanoseconds: u64,
        loader_start_nanoseconds: u64,
        exit_entry_nanoseconds: u64,
        exit_return_nanoseconds: u64,
    }
}

record! {
    pub struct PerformanceEvent<'data> {
        _: 3,
        revision: u8 = 1,
        controller: u64,
        domain: u64,
        nanoseconds: u64,
        identifier: UniversallyUniqueIdentifier,
        padded_name: &'data [u8],
    }
}

impl<'data> PerformanceEvent<'data> {
    #[must_use]
    pub fn name(&self) -> Text<'data> {
        Text::new(self.padded_name).until_terminator()
    }
}
