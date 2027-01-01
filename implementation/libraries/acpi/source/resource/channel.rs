// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Direct memory access channels: selectable legacy ones and fixed request lines.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;

record! {
    pub struct Channels {
        lines: u8,
        mode: ChannelMode,
    }
}

impl Channels {
    pub fn numbers(&self) -> impl Iterator<Item = u32> + use<> {
        let lines = u32::from(self.lines);
        (0..u8::BITS).filter(move |number| lines.wrapping_shr(*number) & 1 != 0)
    }
}

bits! {
    pub struct ChannelMode: u8 {
        transfer: TransferSize = 0..=1,
        is_bus_master: bool = 2,
        timing: ChannelTiming = 5..=6,
    }
}

enumeration! {
    pub enum TransferSize: u8 {
        Byte = 0,
        ByteAndWord = 1,
        Word = 2,
    }
}

enumeration! {
    pub enum ChannelTiming: u8 {
        Compatible = 0,
        TypeA = 1,
        TypeB = 2,
        TypeF = 3,
    }
}

record! {
    pub struct FixedChannel {
        request_line: u16,
        channel: u16,
        width: ChannelWidth,
    }
}

enumeration! {
    pub enum ChannelWidth: u8 {
        Bits8 = 0,
        Bits16 = 1,
        Bits32 = 2,
        Bits64 = 3,
        Bits128 = 4,
        Bits256 = 5,
    }
}
