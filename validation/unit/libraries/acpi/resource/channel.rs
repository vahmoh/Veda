// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of direct memory access channel descriptors.

use acpi::resource::channel::{
    ChannelMode, ChannelTiming, ChannelWidth, Channels, FixedChannel, TransferSize,
};
use acpi::resource::descriptor::Descriptor;

use crate::{assert_round_trip, codes, positions};

#[test]
fn legacy_channels_are_a_set() {
    let channels = Channels {
        lines: 0x8B,
        mode: ChannelMode {
            transfer: TransferSize::Word,
            is_bus_master: true,
            timing: ChannelTiming::TypeF,
        },
    };
    let descriptor = assert_round_trip::<Descriptor<'_>>(&[0x2A, 0x8B, 0x66]);
    assert_eq!(descriptor, Descriptor::Channels(channels));
    assert_eq!(channels.numbers().collect::<Vec<_>>(), [0, 1, 3, 7]);
}

#[test]
fn fixed_channels_name_their_request_line() {
    let descriptor = assert_round_trip::<Descriptor<'_>>(&[0x55, 0x34, 0x12, 0x05, 0x00, 0x02]);
    let expected = FixedChannel {
        request_line: 0x1234,
        channel: 5,
        width: ChannelWidth::Bits32,
    };
    assert_eq!(descriptor, Descriptor::FixedChannel(expected));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        TransferSize: u8 {
            Byte = 0,
            ByteAndWord = 1,
            Word = 2,
        }
        ChannelTiming: u8 {
            Compatible = 0,
            TypeA = 1,
            TypeB = 2,
            TypeF = 3,
        }
        ChannelWidth: u8 {
            Bits8 = 0,
            Bits16 = 1,
            Bits32 = 2,
            Bits64 = 3,
            Bits128 = 4,
            Bits256 = 5,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ChannelMode {
            transfer = 0..=1,
            is_bus_master = 2,
            timing = 5..=6,
        }
    }
}
