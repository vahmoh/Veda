// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The SoundWire file table (SWFT), which carries the firmware files of audio devices.

use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::table::system::header::Description;

record! {
    pub struct SoundFiles<'data> {
        files: List<'data, SoundFile<'data>>,
    }
}

impl<'data> Description<'data> for SoundFiles<'data> {
    const SIGNATURE: [u8; 4] = *b"SWFT";
    const REVISION: u8 = 1;
}

record! {
    pub struct SoundFile<'data> in Span<u32, 8> {
        vendor: u16,
        identifier: u32,
        version: u16,
        _: 4,
        data: &'data [u8],
    }
}
