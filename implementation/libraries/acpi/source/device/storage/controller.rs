// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Parallel storage channels: the transfer timings the firmware chose and those the system wants.

use crate::foundation::bits::bits;
use crate::foundation::error::Result;
use crate::foundation::name::Segment;
use crate::foundation::record::record;
use crate::foundation::writer::Writer;
use crate::machine::host::Host;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::shape::buffers;
use crate::machine::state::Machine;

const SET_TIMING: Segment = Segment::literal(*b"_STM");
const TIMING_LENGTH: usize = 20;

bits! {
    pub struct TransferFlags: u32 {
        has_first_ultra: bool = 0,
        has_first_ready: bool = 1,
        has_second_ultra: bool = 2,
        has_second_ready: bool = 3,
        has_independent_timing: bool = 4,
    }
}

record! {
    pub struct TransferTiming {
        first_programmed_nanoseconds: u32,
        first_direct_nanoseconds: u32,
        second_programmed_nanoseconds: u32,
        second_direct_nanoseconds: u32,
        flags: TransferFlags,
    }
}

impl TransferTiming {
    pub const UNSUPPORTED: u32 = u32::MAX;
}

buffers!(TransferTiming,);

interface! {
    Device {
        transfer_timing() -> TransferTiming = b"_GTM",
    }
}

impl Device {
    pub fn set_transfer_timing(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        timing: &TransferTiming,
        first_drive: &[u8],
        second_drive: &[u8],
    ) -> Result<Option<()>> {
        let mut memory = [0; TIMING_LENGTH];
        let mut writer = Writer::new(&mut memory);
        writer.write(timing)?;
        let arguments = [
            Object::Buffer(writer.finish()),
            first_drive.into(),
            second_drive.into(),
        ];
        machine.query(host, self.node(), SET_TIMING, &arguments)
    }
}
