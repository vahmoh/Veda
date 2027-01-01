// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the firmware inventory: which images serve at which moment.

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::device::Device;
use acpi::device::platform::inventory::{
    FirmwareImage, FirmwareImages, FirmwareInventory, InventoryMoment, InventoryNotification,
};
use acpi::foundation::text::Text;
use acpi::machine::sequence::Sequence;

use crate::{Laboratory, answers, codes, declares, locate, recorded, recording};

const IMAGE: FirmwareImage<'_> = FirmwareImage {
    handle: 0x45,
    component: Text::new(b"Embedded Controller"),
    version: Text::new(b"1.2.3"),
    release_date: Text::new(b"2025-05-13"),
    lowest_supported_version: Text::new(b"1.0.0"),
    length: 0x0002_0000,
};

#[test]
fn images_are_listed_by_moment() {
    let images = FirmwareImages {
        images: Sequence::new(&[IMAGE, IMAGE]),
    };
    answers! {
        FirmwareInventory, recording("_DSM", 4, images),
        images(InventoryMoment::NextBoot) => images;
            "Buffer([E4, 0E, 01, 70, 7B, BB, E2, 48, 99, C6, F5, 20, 29, 27, 16, D1]), 0x1, 0x3, \
             Package[0x3]",
    }
    declares! {
        FirmwareImage<'_>: IMAGE,
        FirmwareImages<'_>: images => Package((0_u8, IMAGE, IMAGE)),
    }
}

#[test]
fn moments_can_be_counted_first() {
    let mut laboratory = Laboratory::with_device(&recording("_DSM", 4, Buffer(&[0b1111])));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let functions = device.functions(&mut machine, host, &FirmwareInventory::INTERFACE);
    let functions = functions.unwrap().unwrap();
    assert!((0..=3).all(|function| functions.contains(function)));
    assert!(!functions.contains(4));
    assert_eq!(
        recorded(&machine),
        "Buffer([E4, 0E, 01, 70, 7B, BB, E2, 48, 99, C6, F5, 20, 29, 27, 16, D1]), 0x1, 0x0, \
         Package[]"
    );
}

#[test]
fn refused_moments_list_nothing() {
    let nothing = FirmwareImages {
        images: Sequence::new(&[]),
    };
    answers! {
        FirmwareInventory, recording("_DSM", 4, Package((0_u8,))),
        images(InventoryMoment::Unknown(9)) => nothing;
            "Buffer([E4, 0E, 01, 70, 7B, BB, E2, 48, 99, C6, F5, 20, 29, 27, 16, D1]), 0x1, 0x9, \
             Package[0x9]",
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        InventoryNotification: u64 {
            Change = 0x80,
        }
        InventoryMoment: u32 {
            LatestBoot = 1,
            Present = 2,
            NextBoot = 3,
        }
    }
}
