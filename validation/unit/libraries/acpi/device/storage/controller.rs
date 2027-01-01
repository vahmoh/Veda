// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of drive controllers: transfer timing read from and written to a channel.

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::device::Device;
use acpi::device::storage::controller::{TransferFlags, TransferTiming};
use acpi::foundation::error::Error;
use acpi::machine::object::Object;

use crate::{answers, declares, name, positions, recording};

#[test]
fn channels_have_transfer_timings() {
    let timing = TransferTiming {
        first_programmed_nanoseconds: 120,
        first_direct_nanoseconds: 15,
        second_programmed_nanoseconds: TransferTiming::UNSUPPORTED,
        second_direct_nanoseconds: TransferTiming::UNSUPPORTED,
        flags: TransferFlags {
            has_first_ultra: true,
            has_first_ready: true,
            has_second_ultra: false,
            has_second_ready: false,
            has_independent_timing: true,
        },
    };
    let bytes = [
        120, 0, 0, 0, 15, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x13, 0, 0, 0,
    ];
    answers! {
        Device, (name("_GTM", Buffer(&bytes)), recording("_STM", 3, 0_u8)),
        transfer_timing() => timing,
        set_transfer_timing(&timing, &[1, 2], &[]) => ();
            "Buffer([78, 00, 00, 00, 0F, 00, 00, 00, FF, FF, FF, FF, FF, FF, FF, FF, 13, 00, 00, 00]), \
             Buffer([01, 02]), Buffer([])",
    }
    declares! {
        TransferTiming: timing,
    }
    let numbers = (120_u8, 15_u8, u32::MAX, u32::MAX, 0x13_u8);
    answers! {
        Device, (name("_GTM", Package(numbers)),),
        transfer_timing() => timing,
    }
}

#[test]
fn listings_consist_of_numbers() {
    let read = |elements: &[Object<'_>]| Object::from(elements).read::<TransferTiming>();
    let mut elements = [Object::Integer(1); 9];
    for length in 5..=9 {
        let timing = read(&elements[..length]).unwrap();
        assert_eq!(timing.second_direct_nanoseconds, 1, "{length}");
    }
    assert_eq!(
        read(&elements[..4]),
        Err(Error::UnexpectedEnd { position: 16 })
    );
    elements[2] = Object::Buffer(&[]);
    assert_eq!(read(&elements[..5]), Err(Error::UnexpectedType));
    assert!(Object::Integer(1).read::<TransferTiming>().is_err());
}

#[test]
fn every_field_has_its_place() {
    positions! {
        TransferFlags {
            has_first_ultra = 0,
            has_first_ready = 1,
            has_second_ultra = 2,
            has_second_ready = 3,
            has_independent_timing = 4,
        }
    }
}
