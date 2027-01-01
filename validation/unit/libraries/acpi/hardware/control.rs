// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the firmware control structure in memory, in every version of its layout.

use acpi::foundation::error::Error;
use acpi::hardware::control::{ControlStructure, WakingVector};
use acpi::table::system::fixed::{ExtendedBlocks, FixedDescription};

use crate::machine::host::{Gremlin, Simulator};
use crate::wire;

const ADDRESS: u64 = 0x2000;

fn structure(length: u32, version: u8, features: u32) -> (ControlStructure, Simulator) {
    let bytes = wire![
        b"FACS",
        length,
        0x1234_5678_u32,
        0xAAAA_AAAA_u32,
        0_u32,
        features,
        0xBBBB_BBBB_BBBB_BBBB_u64,
        version,
        [0_u8; 3],
        0xFFFF_FFFF_u32,
        [0_u8; 24]
    ];
    let mut host = Simulator::default();
    host.store(ADDRESS, &bytes[..length.try_into().unwrap()]);
    let description = FixedDescription {
        control_structure: 0x2000,
        ..FixedDescription::default()
    };
    (ControlStructure::new(&description).unwrap(), host)
}

fn vectors(host: &Simulator) -> (u32, u64, u32) {
    let read = |position, length| host.load(ADDRESS + position, length);
    (
        u32::from_le_bytes(read(12, 4).try_into().unwrap()),
        u64::from_le_bytes(read(24, 8).try_into().unwrap()),
        u32::from_le_bytes(read(36, 4).try_into().unwrap()),
    )
}

#[test]
fn the_structure_is_found_and_read() {
    let (structure, mut host) = structure(64, 2, 3);
    assert_eq!(structure.global_lock_address(), ADDRESS + 16);
    assert_eq!(structure.hardware_signature(&mut host), Ok(0x1234_5678));
    let features = structure.features(&mut host).unwrap();
    assert!(features.has_firmware_hibernation && features.has_wide_waking_vector);
    let extended = FixedDescription {
        control_structure: 1,
        extended: Some(ExtendedBlocks {
            control_structure: 0x9000,
            ..ExtendedBlocks::default()
        }),
        ..FixedDescription::default()
    };
    let structure = ControlStructure::new(&extended).unwrap();
    assert_eq!(structure.global_lock_address(), 0x9010);
    let absent = ControlStructure::new(&FixedDescription::default());
    assert_eq!(absent.unwrap_err(), Error::Unsupported);
}

#[test]
fn structures_beyond_the_end_of_memory_are_refused() {
    for (control_structure, is_possible) in [(u64::MAX - 64, true), (u64::MAX - 63, false)] {
        let description = FixedDescription {
            extended: Some(ExtendedBlocks {
                control_structure,
                ..ExtendedBlocks::default()
            }),
            ..FixedDescription::default()
        };
        assert_eq!(ControlStructure::new(&description).is_ok(), is_possible);
    }
}

#[test]
fn modern_structures_take_every_vector() {
    let (structure, mut host) = structure(64, 2, 2);
    for (vector, expected) in [
        (WakingVector::Real(0x9_0000), (0x9_0000, 0, 0)),
        (
            WakingVector::Protected(0x1_0000_0000),
            (0, 0x1_0000_0000, 0),
        ),
        (WakingVector::Long(0x2_0000_0000), (0, 0x2_0000_0000, 1)),
    ] {
        structure.set_waking_vector(&mut host, vector).unwrap();
        assert_eq!(vectors(&host), expected);
    }
}

#[test]
fn older_structures_refuse_what_they_cannot_hold() {
    let (old, mut host) = structure(32, 0, 0);
    let vector = WakingVector::Real(0x9_0000);
    old.set_waking_vector(&mut host, vector).unwrap();
    assert_eq!(vectors(&host), (0x9_0000, 0xBBBB_BBBB_BBBB_BBBB, 0));
    assert!(!host.memory.contains_key(&(ADDRESS + 36)));
    host.store(ADDRESS + 32, &[2, 0, 0, 0, 0xEE]);
    old.set_waking_vector(&mut host, vector).unwrap();
    assert_eq!(host.load(ADDRESS + 36, 1), [0xEE]);
    for vector in [WakingVector::Protected(1), WakingVector::Long(1)] {
        let outcome = old.set_waking_vector(&mut host, vector);
        assert_eq!(outcome, Err(Error::Unsupported));
    }
    let (first, mut host) = structure(64, 1, 2);
    let vector = WakingVector::Protected(0x1_0000_0000);
    first.set_waking_vector(&mut host, vector).unwrap();
    assert_eq!(vectors(&host), (0, 0x1_0000_0000, 0xFFFF_FFFF));
    let outcome = first.set_waking_vector(&mut host, WakingVector::Long(1));
    assert_eq!(outcome, Err(Error::Unsupported));
    let (unable, mut host) = structure(64, 2, 0);
    let outcome = unable.set_waking_vector(&mut host, WakingVector::Long(1));
    assert_eq!(outcome, Err(Error::Unsupported));
}

#[test]
fn gremlins_cannot_break_the_structure() {
    let (structure, _) = structure(64, 2, 0);
    Gremlin::torment(|gremlin| {
        structure.hardware_signature(gremlin).ok();
        structure.features(gremlin).ok();
        for vector in [
            WakingVector::Real(1),
            WakingVector::Protected(2),
            WakingVector::Long(3),
        ] {
            structure.set_waking_vector(gremlin, vector).ok();
        }
    });
}
