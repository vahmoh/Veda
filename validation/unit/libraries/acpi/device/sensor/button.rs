// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of buttons and lids: described buttons inside device properties, and the lid position.

use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::configuration::property::PropertySection;
use acpi::device::sensor::button::{
    ButtonDescription, ButtonEntry, ButtonNotification, Lid, LidNotification,
};
use acpi::machine::sequence::Sequence;

use crate::{Laboratory, answers, codes, declares, locate, name};

#[test]
fn lids_are_open_or_closed() {
    answers! {
        Lid, name("_LID", 1_u8),
        is_open() => true,
    }
    assert_eq!(
        PropertySection::BUTTONS.to_string(),
        "fa6bd625-9ce8-470d-a2c7-b3ca36c4282e"
    );
    assert_eq!(ButtonNotification::from(0x02), ButtonNotification::Wake);
}

#[test]
fn buttons_are_described_by_properties() {
    let collection = ButtonDescription {
        entry: ButtonEntry::Collection,
        identifier: 1,
        parent: 0,
        usage_page: 0x01,
        usage: 0x0D,
    };
    let power = ButtonDescription {
        entry: ButtonEntry::Control,
        identifier: 0,
        parent: 1,
        usage_page: 0x01,
        usage: 0x81,
    };
    let content = Package((collection, power));
    let mut laboratory =
        Laboratory::with_device(&name("_DSD", Package((PropertySection::BUTTONS, content))));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let sections = device.properties(&mut machine, host).unwrap().unwrap();
    let section = sections.get(0).unwrap().unwrap();
    assert_eq!(section.identifier, PropertySection::BUTTONS);
    assert_eq!(section.buttons(), Ok(Sequence::new(&[collection, power])));
    declares! {
        ButtonDescription: power,
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        ButtonNotification: u64 {
            Wake = 0x02,
            Press = 0x80,
        }
        LidNotification: u64 {
            StatusChange = 0x80,
        }
    }
}
