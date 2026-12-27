// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::amd64::svm`.

use super::*;

#[test]
fn nested_entries_are_user_entries() {
    let table = npt_table(0x1234_5000);
    assert_eq!(table, 0x1234_5007);
    for bits in 1..8u8 {
        let leaf = npt_leaf(0x6000, bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, MemoryType::WriteBack);
        assert_ne!(leaf & USER, 0);
        assert!(is_present(leaf));
        assert_eq!(leaf & ADDRESS_MASK, 0x6000);
    }
}

#[test]
fn nested_leaf_permissions() {
    assert_eq!(npt_leaf(0x6000, false, false, false, MemoryType::WriteBack), 0);
    assert_eq!(npt_leaf(0x6000, true, false, false, MemoryType::WriteBack), 0x8000_0000_0000_6005);
    assert_eq!(npt_leaf(0x6000, true, true, true, MemoryType::WriteBack), 0x6007);
    assert_eq!(npt_leaf(0x6000, true, false, true, MemoryType::WriteBack), 0x6005);
}

#[test]
fn nested_memory_types() {
    assert_eq!(npt_memory_bits(MemoryType::WriteBack), 0);
    assert_eq!(npt_memory_bits(MemoryType::WriteCombining), 1 << 3);
    assert_eq!(npt_memory_bits(MemoryType::Uncached), (1 << 4) | (1 << 3));
}

#[test]
fn guest_walk() {
    // PML4 at 0x1000, PDPT at 0x2000, PD at 0x3000, PT at 0x4000.
    let read = |at: u64| {
        Some(match at {
            0x1000 => 0x2003,
            0x1FF8 => 0x2003,
            0x2000 => 0x3003,
            // A 1 GiB page at 4 GiB.
            0x2008 => 0x1_0000_0083,
            0x3000 => 0x4003,
            // A 2 MiB page at 6 MiB, with its PAT bit set.
            0x3008 => 0x60_1083,
            0x4008 => 0x9003,
            _ => 0,
        })
    };
    assert_eq!(translate(0x1000, 0x1234, read), Some(0x9234));
    assert_eq!(translate(0x1000, 0x20_0042, read), Some(0x60_0042));
    assert_eq!(translate(0x1000, 0x4000_0123, read), Some(0x1_0000_0123));
    assert_eq!(translate(0x1000, 0xFFFF_FF80_0000_1234, read), Some(0x9234));
    // Not mapped, and not canonical.
    assert_eq!(translate(0x1000, 0x2000, read), None);
    assert_eq!(translate(0x1000, 0x0000_8000_0000_0000, read), None);
    // The PCID in CR3's low bits.
    assert_eq!(translate(0x1005, 0x1000, read), Some(0x9000));
}

#[test]
fn segment_attributes() {
    // The segments a guest starts with (`linux::long_mode`).
    for (access, attributes) in [(0xA09B, 0x0A9B), (0xC093, 0x0C93), (0x008B, 0x008B), (1 << 16, 0)] {
        assert_eq!(attributes_from_access(access), attributes);
        assert_eq!(access_from_attributes(attributes), access);
    }
    // A 64-bit code segment and a 32-bit data segment of a program's.
    for access in [0xA0FB, 0xC0F3, 0x0082] {
        let attributes = attributes_from_access(access);
        assert_eq!(attributes & 0xF000, 0);
        assert_eq!(access_from_attributes(attributes), access);
    }
}

#[test]
fn msr_permission_map() {
    assert_eq!(msrpm_location(0), Some((0, 1, 2)));
    assert_eq!(msrpm_location(1), Some((0, 4, 8)));
    assert_eq!(msrpm_location(0x1FFF), Some((0x7FF, 0x40, 0x80)));
    assert_eq!(msrpm_location(0xC000_0000), Some((0x800, 1, 2)));
    assert_eq!(msrpm_location(0xC000_0080), Some((0x820, 1, 2)));
    assert_eq!(msrpm_location(0xC000_1FFF), Some((0xFFF, 0x40, 0x80)));
    assert_eq!(msrpm_location(0xC001_0000), Some((0x1000, 1, 2)));
    assert_eq!(msrpm_location(0xC001_0114), Some((0x1045, 1, 2)));
    assert_eq!(msrpm_location(0xC001_1FFF), Some((0x17FF, 0x40, 0x80)));
    for msr in [0x2000, 0xBFFF_FFFF, 0xC000_2000, 0xC001_2000, u32::MAX] {
        assert_eq!(msrpm_location(msr), None);
    }
}

#[test]
fn page_attribute_tables() {
    assert!(pat_is_valid(0x0007_0406_0007_0406));
    assert!(pat_is_valid(0x0407_0005_0007_0106));
    assert!(!pat_is_valid(0x0007_0406_0007_0402));
    assert!(!pat_is_valid(0x0307_0406_0007_0406));
    assert!(!pat_is_valid(0x0007_0406_0008_0406));
}

#[test]
fn port_accesses() {
    let out = port_access((0x64 << 16) | (1 << 4));
    assert_eq!(out, PortAccess { port: 0x64, size: 1, input: false, string: false });
    let input = port_access((0xCFC << 16) | (1 << 6) | 1);
    assert_eq!(input, PortAccess { port: 0xCFC, size: 4, input: true, string: false });
    assert_eq!(port_access(1 << 5).size, 2);
    assert!(port_access(1 << 2).string);
    assert!(port_access(1 << 3).string);
}

#[test]
fn faults() {
    // Present, user; writing; fetching.
    assert_eq!(fault_access(0x4), 1);
    assert_eq!(fault_access(0x1_0000_0006), 2);
    assert_eq!(fault_access(0x14), 4);
}

#[test]
fn instructions() {
    let of = |bytes: &[u8]| decode(bytes, true).map(|i| (i.length, i.operation));
    assert_eq!(of(&[0xF4]), Some((1, Operation::Hlt)));
    assert_eq!(of(&[0x0F, 0xA2, 0x90]), Some((2, Operation::Cpuid)));
    assert_eq!(of(&[0x0F, 0x30]), Some((2, Operation::Wrmsr)));
    assert_eq!(of(&[0x0F, 0x32]), Some((2, Operation::Rdmsr)));
    assert_eq!(of(&[0x0F, 0x01, 0xC1]), Some((3, Operation::Vmcall)));
    assert_eq!(of(&[0x0F, 0x01, 0xD9]), Some((3, Operation::Vmmcall)));
    assert_eq!(of(&[0x0F, 0x01, 0xD1]), Some((3, Operation::Xsetbv)));
    assert_eq!(of(&[0x0F, 0x08]), Some((2, Operation::Invd)));
    assert_eq!(of(&[0x0F, 0x09]), Some((2, Operation::Wbinvd)));
    assert_eq!(of(&[0x0F, 0x06]), Some((2, Operation::Clts)));
    assert_eq!(of(&[0x0F, 0x01, 0xF0]), Some((3, Operation::Lmsw { gpr: 0 })));
    assert_eq!(of(&[0x41, 0x0F, 0x01, 0xF1]), Some((4, Operation::Lmsw { gpr: 9 })));
    assert_eq!(of(&[0xF3, 0x0F, 0x09]), Some((3, Operation::Wbinvd)));
    assert_eq!(of(&[0x44, 0x0F, 0x20, 0xC0]), Some((4, Operation::MoveFromControl { control: 8, gpr: 0 })));
    assert_eq!(of(&[0x45, 0x0F, 0x22, 0xC4]), Some((4, Operation::MoveToControl { control: 8, gpr: 12 })));
    assert_eq!(of(&[0x41, 0x0F, 0x22, 0xC4]), Some((4, Operation::MoveToControl { control: 0, gpr: 12 })));
    assert_eq!(of(&[0x0F, 0x22, 0xE0]), Some((3, Operation::MoveToControl { control: 4, gpr: 0 })));
    assert_eq!(of(&[0x0F, 0x21, 0xD8]), Some((3, Operation::MoveFromDebug { debug: 3, gpr: 0 })));
    assert_eq!(of(&[0x0F, 0x23, 0xF8]), Some((3, Operation::MoveToDebug { debug: 7, gpr: 0 })));
    // A REX prefix that a legacy prefix follows does not count.
    assert_eq!(of(&[0x41, 0x66, 0x0F, 0x22, 0xC0]), Some((5, Operation::MoveToControl { control: 0, gpr: 0 })));
    // In 32-bit code, 41h is `inc ecx`.
    assert_eq!(decode(&[0x41, 0x0F, 0xA2], false), None);
    // Cut short, unknown, or prefixes alone.
    assert_eq!(of(&[]), None);
    assert_eq!(of(&[0x0F]), None);
    assert_eq!(of(&[0x0F, 0x01]), None);
    assert_eq!(of(&[0x0F, 0x22]), None);
    assert_eq!(of(&[0x90]), None);
    assert_eq!(of(&[0x66; 20]), None);
}
