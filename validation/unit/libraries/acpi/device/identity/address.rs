// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of bus addresses: every encoding taken apart and put together again.

use acpi::Error;
use acpi::device::Device;
use acpi::device::display::output::{OutputIdentifier, OutputKind};
use acpi::device::identity::address::{
    AudioAddress, DriveAddress, SensorAddress, SlotAddress, SoundWireAddress,
};
use acpi::machine::shape::Shape;
use acpi::table::memory::persistent::ModuleHandle;

use crate::{Laboratory, locate, name, positions};

fn address<Address: for<'data> Shape<'data>>(value: u64) -> Option<Address> {
    let mut laboratory = Laboratory::with_device(&name("_ADR", value));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    device.address(&mut machine, host).unwrap()
}

#[test]
fn slots_and_drives_split_into_halves() {
    let slot = SlotAddress {
        slot: 3,
        function: 2,
    };
    assert_eq!(address(0x0003_0002), Some(slot));
    assert_eq!(slot.to_bits(), Ok(0x0003_0002));
    let every = SlotAddress {
        slot: 31,
        function: SlotAddress::EVERY_FUNCTION,
    };
    assert_eq!(address(0x001F_FFFF), Some(every));
    let drive = DriveAddress {
        port: 2,
        multiplied_port: DriveAddress::NO_MULTIPLIER,
    };
    assert_eq!(address(0x0002_FFFF), Some(drive));
    assert_eq!(drive.to_bits(), Ok(0x0002_FFFF));
    let audio = AudioAddress {
        codec: 1,
        function_group: 4,
    };
    assert_eq!(address(0x0001_0004), Some(audio));
    assert_eq!(audio.to_bits(), Ok(0x0001_0004));
}

#[test]
fn wide_addresses_use_all_their_bits() {
    let sensor = SensorAddress {
        identifier: 0x0123_4567_89AB,
        controller: 3,
    };
    assert_eq!(address(0x0003_0123_4567_89AB), Some(sensor));
    assert_eq!(sensor.to_bits(), Ok(0x0003_0123_4567_89AB));
    let sound = SoundWireAddress {
        class: 0x01,
        part: 0x0711,
        manufacturer: 0x025D,
        instance: 0,
        version: 2,
        link: 1,
    };
    assert_eq!(address(0x0001_2002_5D07_1101), Some(sound));
    assert_eq!(sound.to_bits(), Ok(0x0001_2002_5D07_1101));
    let overflowing = SensorAddress {
        identifier: 1 << 48,
        controller: 0,
    };
    assert_eq!(overflowing.to_bits(), Err(Error::ValueOutOfRange));
}

#[test]
fn other_layers_bring_their_own_encodings() {
    assert_eq!(address(7), Some(7_u64));
    let output = OutputIdentifier {
        kind: OutputKind::InternalPanel,
        follows_standard: true,
        ..OutputIdentifier::default()
    };
    assert_eq!(address(0x8000_0400), Some(output));
    let module = ModuleHandle {
        module: 1,
        channel: 2,
        controller: 3,
        socket: 4,
        node: 5,
    };
    assert_eq!(address(0x0005_4321), Some(module));
}

#[test]
fn every_field_has_its_place() {
    positions! {
        SlotAddress {
            function = 0..=15,
            slot = 16..=31,
        }
        DriveAddress {
            multiplied_port = 0..=15,
            port = 16..=31,
        }
        AudioAddress {
            function_group = 0..=15,
            codec = 16..=31,
        }
        SensorAddress {
            identifier = 0..=47,
            controller = 48..=51,
        }
        SoundWireAddress {
            class = 0..=7,
            part = 8..=23,
            manufacturer = 24..=39,
            instance = 40..=43,
            version = 44..=47,
            link = 48..=51,
        }
    }
}
