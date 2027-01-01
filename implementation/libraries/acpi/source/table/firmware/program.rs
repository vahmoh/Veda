// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The platform binary table (WPBT), which hands a program of the firmware to the operating system.

use crate::foundation::bits::enumeration;
use crate::foundation::record::record;
use crate::foundation::text::WideText;
use crate::table::system::header::Description;

record! {
    pub struct PlatformProgram<'data> {
        length: u32,
        address: u64,
        layout: ProgramLayout,
        kind: ProgramKind,
        let arguments_length: u16 = arguments,
        arguments: WideText<'data>[arguments_length],
    }
}

impl<'data> Description<'data> for PlatformProgram<'data> {
    const SIGNATURE: [u8; 4] = *b"WPBT";
    const REVISION: u8 = 1;
}

enumeration! {
    pub enum ProgramLayout: u8 {
        SingleImage = 1,
    }
}

enumeration! {
    pub enum ProgramKind: u8 {
        NativeApplication = 1,
    }
}
