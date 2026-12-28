// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `iommu::arm64::iort`.

use super::*;

/// A table with an ITS group, an SMMUv3 and a root complex that sends
/// its 65536 requester ids to it, as QEMU's `virt` machine has it.
fn table() -> Vec<u8> {
    let mut t = alloc::vec![0u8; 48];
    t[36..40].copy_from_slice(&3u32.to_le_bytes());
    t[40..44].copy_from_slice(&48u32.to_le_bytes());
    // The ITS group.
    let mut its = alloc::vec![0u8; 24];
    its[1] = 24;
    t.extend(&its);
    // The SMMU, at 72.
    let mut smmu = alloc::vec![0u8; 68];
    smmu[0] = NODE_SMMU_V3;
    smmu[1] = 68;
    smmu[16..24].copy_from_slice(&0x0905_0000u64.to_le_bytes());
    smmu[24..28].copy_from_slice(&1u32.to_le_bytes());
    smmu[44..48].copy_from_slice(&106u32.to_le_bytes());
    smmu[52..56].copy_from_slice(&108u32.to_le_bytes());
    t.extend(&smmu);
    // The root complex, with one mapping at 36.
    let mut root = alloc::vec![0u8; 36 + MAPPING];
    root[0] = NODE_ROOT_COMPLEX;
    root[1] = (36 + MAPPING) as u8;
    root[8..12].copy_from_slice(&1u32.to_le_bytes());
    root[12..16].copy_from_slice(&36u32.to_le_bytes());
    root[36 + 4..36 + 8].copy_from_slice(&0xFFFFu32.to_le_bytes());
    root[36 + 8..36 + 12].copy_from_slice(&0x100u32.to_le_bytes());
    root[36 + 12..36 + 16].copy_from_slice(&72u32.to_le_bytes());
    t.extend(&root);
    t
}

#[test]
fn the_smmu_of_the_root_is_found() {
    let iort = parse(&table()).unwrap();
    let smmu = iort.smmu().unwrap();
    assert_eq!(smmu.base, 0x0905_0000);
    assert!(smmu.coherent);
    assert_eq!((smmu.event_interrupt, smmu.error_interrupt), (106, 108));
}

#[test]
fn requester_ids_become_stream_ids() {
    let iort = parse(&table()).unwrap();
    assert_eq!(iort.stream_of(0), Some(0x100));
    assert_eq!(iort.stream_of(0x0208), Some(0x308));
}

#[test]
fn a_root_that_goes_to_no_smmu_has_none() {
    let mut t = table();
    // The mapping names the ITS group, at 48.
    let map = 72 + 68 + 36 + 12;
    t[map..map + 4].copy_from_slice(&48u32.to_le_bytes());
    let iort = parse(&t).unwrap();
    assert_eq!(iort.smmu(), None);
    assert_eq!(iort.stream_of(0), None);
}

#[test]
fn a_table_that_ends_early_is_refused() {
    let t = table();
    assert_eq!(parse(&t[..60]), Err(IortError::Truncated));
    assert_eq!(parse(&[]), Err(IortError::Truncated));
}
