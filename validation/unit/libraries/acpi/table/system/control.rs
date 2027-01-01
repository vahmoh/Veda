// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the firmware control structure.

use acpi::foundation::error::Error;
use acpi::foundation::reader::Reader;
use acpi::table::system::control::{
    ControlFeatures, ENVIRONMENT_POSITION, EXTENDED_WAKING_VECTOR_POSITION, FirmwareControl,
    GLOBAL_LOCK_POSITION, WAKING_VECTOR_POSITION, WakingEnvironment,
};

use crate::{assert_encoding, wire};

fn structure() -> (FirmwareControl, Vec<u8>) {
    let control = FirmwareControl {
        hardware_signature: 0x1111_1110,
        waking_vector: 0x2222_2221,
        global_lock: 0x3333_3332,
        features: ControlFeatures {
            has_firmware_hibernation: false,
            has_wide_waking_vector: true,
        },
        extended_waking_vector: 0x4444_4444_4444_4443,
        version: 2,
        environment: WakingEnvironment { is_wide: true },
    };
    let bytes = wire![
        b"FACS",
        64_u32,
        0x1111_1110_u32,
        0x2222_2221_u32,
        0x3333_3332_u32,
        2_u32,
        0x4444_4444_4444_4443_u64,
        [2_u8, 0, 0, 0],
        1_u32,
        [0_u8; 24],
    ];
    (control, bytes)
}

#[test]
fn the_structure_survives_the_trip() {
    let (control, bytes) = structure();
    assert_encoding(&control, &bytes);
    assert_eq!(FirmwareControl::default().version, 2);
}

#[test]
fn shared_fields_stand_where_the_constants_say() {
    let (_, bytes) = structure();
    for (position, value) in [
        (WAKING_VECTOR_POSITION, 0x21),
        (GLOBAL_LOCK_POSITION, 0x32),
        (EXTENDED_WAKING_VECTOR_POSITION, 0x43),
        (ENVIRONMENT_POSITION, 1),
    ] {
        assert_eq!(bytes[usize::try_from(position).unwrap()], value);
    }
}

#[test]
fn wrong_structures_are_refused() {
    let (_, sound) = structure();
    let mut bytes = sound.clone();
    bytes[0] = b'X';
    let outcome = Reader::new(&bytes).read::<FirmwareControl>();
    assert_eq!(outcome, Err(Error::SignatureMismatch));
    for length in [0_u32, 7, 39, 65] {
        let mut bytes = sound.clone();
        bytes[4..8].copy_from_slice(&length.to_le_bytes());
        assert!(Reader::new(&bytes).read::<FirmwareControl>().is_err());
    }
}
