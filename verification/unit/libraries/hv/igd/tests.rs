// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::igd`.

use super::*;

/// Where a test guest has its copy.
const OPREGION_AT: u64 = 0xC_0000;

/// An OpRegion of version `major.minor` with the ACPI, SWSCI and ASLE
/// mailboxes, its raw VBT at `rvda` (`rvds` bytes).
fn opregion(major: u8, minor: u8, rvda: u64, rvds: u32) -> Vec<u8> {
    let mut o = alloc::vec![0u8; OPREGION_SIZE];
    o[..16].copy_from_slice(SIGNATURE);
    o[MINOR] = minor;
    o[MAJOR] = major;
    o[MBOXES..MBOXES + 4].copy_from_slice(&(1 | MBOX_SWSCI | MBOX_ASLE).to_le_bytes());
    o[RVDA..RVDA + 8].copy_from_slice(&rvda.to_le_bytes());
    o[RVDS..RVDS + 4].copy_from_slice(&rvds.to_le_bytes());
    o
}

#[test]
fn the_raw_vbt_is_where_the_version_says() {
    // 2.1 on: relative to the OpRegion; 2.0: physical.
    assert_eq!(raw_vbt(&opregion(2, 1, 0x2000, 0x1800), 0x5000_0000), Some((0x5000_2000, 0x1800)));
    assert_eq!(raw_vbt(&opregion(3, 0, 0x2000, 0x1800), 0x5000_0000), Some((0x5000_2000, 0x1800)));
    assert_eq!(raw_vbt(&opregion(2, 0, 0x6000_0000, 0x1800), 0x5000_0000), Some((0x6000_0000, 0x1800)));
    // None outside: in mailbox 4.
    assert_eq!(raw_vbt(&opregion(2, 1, 0, 0), 0x5000_0000), None);
    assert_eq!(raw_vbt(&opregion(1, 0, 0x2000, 0x1800), 0x5000_0000), None);
    let mut not = opregion(2, 1, 0x2000, 0x1800);
    not[0] = b'X';
    assert_eq!(raw_vbt(&not, 0x5000_0000), None);
}

#[test]
fn the_guests_copy_has_its_vbt_after_it_and_no_swsci() {
    let vbt = [0x24u8; 0x1800];
    let copy = for_guest(&opregion(2, 1, 0x2000, 0x1800), Some(&vbt), OPREGION_AT).unwrap();
    assert_eq!(copy.len(), OPREGION_SIZE + vbt.len());
    assert_eq!(u32_at(&copy, MBOXES) & MBOX_SWSCI, 0);
    assert_eq!(raw_vbt(&copy, OPREGION_AT), Some((OPREGION_AT + 0x2000, 0x1800)));
    assert_eq!(&copy[OPREGION_SIZE..], &vbt[..]);
    // 2.0's address is the guest's.
    let copy = for_guest(&opregion(2, 0, 0x6000_0000, 0x1800), Some(&vbt), OPREGION_AT).unwrap();
    assert_eq!(raw_vbt(&copy, OPREGION_AT), Some((OPREGION_AT + 0x2000, 0x1800)));
    // Without it, the driver reads mailbox 4's.
    let copy = for_guest(&opregion(2, 1, 0x2000, 0x1800), None, OPREGION_AT).unwrap();
    assert_eq!((copy.len(), raw_vbt(&copy, OPREGION_AT)), (OPREGION_SIZE, None));
    // Too big, or no OpRegion.
    assert!(for_guest(&opregion(2, 1, 0x2000, 0), Some(&[0; OPREGION_ROOM]), OPREGION_AT).is_none());
    assert!(for_guest(&[0; OPREGION_SIZE], None, OPREGION_AT).is_none());
}
