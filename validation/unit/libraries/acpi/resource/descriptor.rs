// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of descriptor tags, and of descriptors that are damaged at random.

use acpi::Error;
use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::reader::Reader;
use acpi::resource::address::AddressRange;
use acpi::resource::descriptor::{Descriptor, Preference, Priority};
use acpi::resource::interrupt::{ExtendedInterrupts, Interrupts};
use acpi::resource::pin::{
    PinConfiguration, PinConnection, PinFunction, PinGroup, PinGroupFunction,
};
use acpi::resource::range::{MemoryRange, PortRange};

use crate::{Randomness, assert_round_trip, encode, refuse};

const SAMPLES: [(&str, &[u8]); 26] = [
    ("Interrupts", &[0x23, 0x00, 0x0A, 0x18]),
    ("Channels", &[0x2A, 0x0A, 0x66]),
    ("StartDependent", &[0x31, 0x05]),
    ("EndDependent", &[0x38]),
    ("Ports", &[0x47, 0x01, 0xF8, 0x03, 0xE8, 0x03, 0x08, 0x07]),
    ("Ports", &[0x4B, 0x60, 0x00, 0x01]),
    ("FixedChannel", &[0x55, 0x34, 0x12, 0x05, 0x00, 0x02]),
    ("SmallVendor", &[0x72, 1, 2]),
    (
        "Memory",
        &[
            0x81, 9, 0, 1, 0x00, 0x0C, 0x00, 0x0E, 0x00, 0x00, 0x80, 0x00,
        ],
    ),
    (
        "Register",
        &[0x82, 12, 0, 0x7F, 64, 0, 0, 0x10, 0, 0, 0, 0, 0, 0, 0],
    ),
    ("Vendor", &[0x84, 1, 0, 9]),
    (
        "Memory",
        &[
            0x85, 17, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0x10, 0, 0, 0, 0x20, 0, 0,
        ],
    ),
    (
        "Memory",
        &[
            0x86, 9, 0, 1, 0x00, 0x00, 0xC0, 0xFE, 0x00, 0x10, 0x00, 0x00,
        ],
    ),
    (
        "Addresses",
        &[
            0x87, 23, 0, 1, 0x0C, 0x33, 0, 0, 0, 0, 0, 0, 0, 1, 0xFF, 0xFF, 0, 1, 0, 0, 0, 0, 0, 0,
            1, 0,
        ],
    ),
    (
        "Addresses",
        &[
            0x88, 16, 0, 2, 0x0C, 0, 0, 0, 0, 0, 0xFF, 0, 0, 0, 0, 1, 0, b'P', 0,
        ],
    ),
    (
        "ExtendedInterrupts",
        &[0x89, 12, 0, 0x0D, 2, 0x21, 0, 0, 0, 0x22, 0, 0, 0, 0, 0],
    ),
    (
        "Addresses",
        &[
            0x8A, 43, 0, 0, 0x0D, 0x3D, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0xFF, 0xFF,
            0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0,
        ],
    ),
    (
        "Addresses",
        &[
            0x8B, 53, 0, 0, 0x0C, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0xFF,
            0xFF, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 8, 0, 0, 0, 0,
            0, 0, 0,
        ],
    ),
    (
        "PinConnection",
        &[
            0x8C, 27, 0, 1, 0, 1, 0, 0x15, 0, 1, 0x34, 0x12, 0x78, 0x56, 23, 0, 0, 27, 0, 30, 0, 0,
            0, 0x40, 0, 0x41, 0, b'\\', b'G', 0,
        ],
    ),
    (
        "PinFunction",
        &[
            0x8D, 22, 0, 1, 1, 0, 2, 0x22, 0x11, 18, 0, 0, 20, 0, 23, 0, 2, 0, 9, 0, b'\\', b'G',
            0, 1, 2,
        ],
    ),
    (
        "SerialBus",
        &[
            0x8E, 20, 0, 1, 0, 1, 6, 1, 0x42, 1, 8, 0, 0x80, 0x1A, 6, 0, 0x2C, 0, 0xAA, 0xBB,
            b'\\', b'S', 0,
        ],
    ),
    (
        "PinConfiguration",
        &[
            0x8F, 22, 0, 1, 2, 0, 0x0A, 1, 2, 3, 4, 20, 0, 0, 22, 0, 25, 0, 0, 0, 9, 0, b'\\',
            b'G', 0,
        ],
    ),
    (
        "PinGroup",
        &[
            0x90, 18, 0, 1, 1, 0, 14, 0, 18, 0, 20, 0, 1, 0, 1, 0, 2, 0, b'L', 0, 0xEE,
        ],
    ),
    (
        "PinGroupFunction",
        &[
            0x91, 19, 0, 1, 3, 0, 5, 0, 0, 17, 0, 20, 0, 22, 0, 0, 0, b'\\', b'G', 0, b'L', 0,
        ],
    ),
    (
        "PinGroupConfiguration",
        &[
            0x92, 22, 0, 1, 0, 0, 1, 9, 0, 0, 0, 0, 20, 0, 23, 0, 25, 0, 0, 0, b'\\', b'G', 0,
            b'L', 0,
        ],
    ),
    (
        "ClockInput",
        &[0x93, 12, 0, 1, 0x03, 0, 3, 0, 100, 0, 0, 0, 0, b'C', 0],
    ),
];

#[test]
fn every_tag_has_its_descriptor() {
    for (kind, bytes) in SAMPLES {
        let descriptor = format!("{:?}", assert_round_trip::<Descriptor<'_>>(bytes));
        assert_eq!(descriptor.split('(').next(), Some(kind));
    }
}

#[test]
fn dependent_functions_state_their_preference() {
    let brief = Preference {
        compatibility: Priority::Acceptable,
        performance: Priority::Acceptable,
        is_brief: true,
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&[0x30]),
        Descriptor::StartDependent(brief)
    );
    let complete = Preference {
        compatibility: Priority::Good,
        performance: Priority::Poor,
        is_brief: false,
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&[0x31, 0x08]),
        Descriptor::StartDependent(complete)
    );
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&[0x38]),
        Descriptor::EndDependent
    );
    let hidden = Preference {
        is_brief: true,
        ..complete
    };
    assert_eq!(
        refuse(&Descriptor::StartDependent(hidden)),
        Error::ValueOutOfRange
    );
    for invalid in [
        Preference {
            performance: Priority::Unknown(4),
            ..complete
        },
        Preference {
            compatibility: Priority::Unknown(4),
            ..complete
        },
    ] {
        assert_eq!(
            refuse(&Descriptor::StartDependent(invalid)),
            Error::ValueOutOfRange
        );
    }
}

#[test]
fn contradictions_are_noticed() {
    let preference = |compatibility, performance| {
        Descriptor::StartDependent(Preference {
            compatibility,
            performance,
            is_brief: false,
        })
    };
    let register = |space, access| {
        Descriptor::Register(GenericAddress {
            space,
            access,
            ..GenericAddress::ABSENT
        })
    };
    let ports = PortRange {
        minimum: 1,
        ..PortRange::default()
    };
    let memory = MemoryRange {
        minimum: 1,
        ..MemoryRange::default()
    };
    let addresses = AddressRange {
        minimum: 1,
        ..AddressRange::default()
    };
    let channel = AddressSpace::PlatformCommunicationsChannel;
    for (descriptor, expected) in [
        (preference(Priority::Good, Priority::Poor), true),
        (preference(Priority::Unknown(3), Priority::Good), false),
        (preference(Priority::Good, Priority::Unknown(3)), false),
        (
            register(AddressSpace::SystemMemory, AccessSize::QuadWord),
            true,
        ),
        (
            register(AddressSpace::SystemMemory, AccessSize::Unknown(5)),
            false,
        ),
        (register(channel, AccessSize::Unknown(5)), true),
        (Descriptor::Ports(PortRange::default()), true),
        (Descriptor::Ports(ports), false),
        (Descriptor::Memory(MemoryRange::default()), true),
        (Descriptor::Memory(memory), false),
        (Descriptor::Addresses(AddressRange::default()), true),
        (Descriptor::Addresses(addresses), false),
        (Descriptor::Interrupts(Interrupts::default()), true),
        (
            Descriptor::ExtendedInterrupts(ExtendedInterrupts::default()),
            false,
        ),
        (Descriptor::PinConnection(PinConnection::default()), false),
        (Descriptor::PinFunction(PinFunction::default()), false),
        (
            Descriptor::PinConfiguration(PinConfiguration::default()),
            false,
        ),
        (Descriptor::PinGroup(PinGroup::default()), false),
        (
            Descriptor::PinGroupFunction(PinGroupFunction::default()),
            true,
        ),
        (Descriptor::EndDependent, true),
        (Descriptor::Vendor(&[]), true),
    ] {
        assert_eq!(descriptor.is_consistent(), expected, "{descriptor:?}");
    }
}

#[test]
fn registers_and_vendor_data_are_descriptors() {
    let bytes = [0x82, 12, 0, 0x7F, 64, 0, 0, 0x10, 0, 0, 0, 0, 0, 0, 0];
    let register = GenericAddress {
        space: AddressSpace::FixedHardware,
        width: 64,
        offset: 0,
        access: AccessSize::Undefined,
        address: 0x10,
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Register(register)
    );
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&[0x72, 1, 2]),
        Descriptor::SmallVendor(&[1, 2])
    );
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&[0x84, 1, 0, 9]),
        Descriptor::Vendor(&[9])
    );
    assert_eq!(
        refuse(&Descriptor::SmallVendor(&[0; 8])),
        Error::ValueOutOfRange
    );
    let oversized = vec![0; 0x1_0000];
    assert_eq!(
        refuse(&Descriptor::Vendor(&oversized)),
        Error::ValueOutOfRange
    );
}

#[test]
fn unknown_tags_are_preserved() {
    for tag in 0..=u8::MAX {
        let bytes = if tag & 0x80 == 0 {
            vec![tag & 0xF8]
        } else {
            vec![tag, 0, 0]
        };
        let mut reader = Reader::new(&bytes);
        if let Ok(descriptor @ Descriptor::Unknown { .. }) = reader.read::<Descriptor<'_>>() {
            assert_eq!(encode(&descriptor), bytes);
        }
        assert!(reader.is_empty());
    }
    let invalid = Descriptor::Unknown {
        tag: 0x10,
        data: &[],
    };
    assert_eq!(refuse(&invalid), Error::ValueOutOfRange);
}

#[test]
fn damaged_descriptors_are_errors_or_survive_the_round_trip() {
    let mut randomness = Randomness::new(17);
    let mut survivors = 0;
    for _ in 0..60_000 {
        let mut bytes = SAMPLES[randomness.below(SAMPLES.len())].1.to_vec();
        for _ in 0..=randomness.below(3) {
            let position = randomness.below(bytes.len());
            bytes[position] = randomness.byte();
        }
        let mut reader = Reader::new(&bytes);
        let Ok(descriptor) = reader.read::<Descriptor<'_>>() else {
            continue;
        };
        let encoded = encode(&descriptor);
        let again: Descriptor<'_> = Reader::new(&encoded).read().unwrap();
        if !format!("{descriptor:?}").contains("Err(") {
            assert_eq!(again, descriptor, "{bytes:?}");
        }
        survivors += 1;
    }
    assert!(survivors > 20_000);
}
