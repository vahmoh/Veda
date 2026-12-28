// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `nvidia::chip`.

use std::string::ToString;

use super::*;

/// A register value for an architecture and a chip of it, revision A1.
fn boot_42(architecture: u32, implementation: u32) -> u32 {
    (architecture << 24) | (implementation << 20) | (0xA << 16) | (0x1 << 12)
}

#[test]
fn a_card_names_its_chip() {
    // A GeForce RTX 3060 (GA106).
    let chip = Chip::new(boot_42(0x17, 0x6)).unwrap_or_else(|| panic!("a chip"));
    assert_eq!(chip.number(), 0x176);
    assert_eq!(chip.revision(), 0xA1);
    assert_eq!(chip.generation(), Some(Generation::Ampere));
    assert_eq!(chip.to_string(), "chip 176 (Ampere), revision A1");
}

#[test]
fn a_sleeping_or_absent_card_names_no_chip() {
    assert_eq!(Chip::new(u32::MAX), None);
    assert_eq!(Chip::new(0), None);
}

#[test]
fn the_driver_drives_turing_and_later() {
    let support = |architecture, implementation| Chip::new(boot_42(architecture, implementation)).map(Chip::support);
    // GeForce GTX 980 (GM204), GTX 1080 (GP104), Titan V (GV100).
    assert_eq!(support(0x12, 0x4), Some(Support::TooOld));
    assert_eq!(support(0x13, 0x4), Some(Support::TooOld));
    assert_eq!(support(0x14, 0x0), Some(Support::TooOld));
    // RTX 2080 (TU104), GTX 1660 (TU116), A100 (GA100).
    assert_eq!(support(0x16, 0x4), Some(Support::Driven(Firmware::Tu10x)));
    assert_eq!(support(0x16, 0x8), Some(Support::Driven(Firmware::Tu10x)));
    assert_eq!(support(0x17, 0x0), Some(Support::Driven(Firmware::Tu10x)));
    // RTX 3060 (GA106), H100, RTX 4090 (AD102), RTX 5090 (GB202).
    assert_eq!(support(0x17, 0x6), Some(Support::Driven(Firmware::Ga10x)));
    assert_eq!(support(0x18, 0x0), Some(Support::Driven(Firmware::Ga10x)));
    assert_eq!(support(0x19, 0x2), Some(Support::Driven(Firmware::Ga10x)));
    assert_eq!(support(0x1B, 0x2), Some(Support::Driven(Firmware::Ga10x)));
    assert_eq!(support(0x1C, 0x0), Some(Support::Driven(Firmware::Ga10x)));
    // An architecture after the last the release knows.
    assert_eq!(support(0x1D, 0x0), Some(Support::TooNew));
    assert!(!Support::TooNew.driven() && !Support::TooOld.driven());
    assert!(Support::Driven(Firmware::Ga10x).driven());
    assert_eq!(Firmware::Ga10x.files(), ["gsp_ga10x.bin", "ucodes_ga10x.bin"]);
    assert!(Firmware::ALL.iter().all(|f| f.files().iter().chain([&f.log()]).all(|name| name.ends_with(".bin"))));
}

#[test]
fn a_chip_with_no_name_still_prints() {
    let chip = Chip::new(boot_42(0x1D, 0x3)).unwrap_or_else(|| panic!("a chip"));
    assert_eq!(chip.generation(), None);
    assert_eq!(chip.to_string(), "chip 1D3, revision A1");
}
