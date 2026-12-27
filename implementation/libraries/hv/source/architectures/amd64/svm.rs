// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! What AMD's virtual machines (SVM with nested paging) need that touches
//! no hardware: the format of nested page table entries, of the MSR
//! permission map, of segments' attributes and of the exits' information,
//! the few instructions a hypervisor steps over, and the walk of a guest's
//! page tables to read them.
//!
//! References are to the AMD64 Architecture Programmer's Manual, volume 2.

/// The bits of a page table or nested page table entry that hold a frame.
pub const ADDRESS_MASK: u64 = 0x000F_FFFF_FFFF_F000;

const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
/// Every access of a guest is a user access to the nested page tables
/// (§15.25.5): each entry of each level must allow it.
const USER: u64 = 1 << 2;
const PWT: u64 = 1 << 3;
const PCD: u64 = 1 << 4;
const LARGE: u64 = 1 << 7;
const NO_EXECUTE: u64 = 1 << 63;

/// The memory type of a mapping, as the host maps the memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryType {
    WriteBack,
    WriteCombining,
    Uncached,
}

/// The bits of a nested leaf that pick its memory type in the host's PAT,
/// which the kernel sets up as PAT0 write-back, PAT1 write-combining and
/// PAT3 uncached. The guest's own page attributes combine with it.
pub const fn npt_memory_bits(memory: MemoryType) -> u64 {
    match memory {
        MemoryType::WriteBack => 0,
        MemoryType::WriteCombining => PWT,
        MemoryType::Uncached => PCD | PWT,
    }
}

/// An entry of a nested page table that names the next table.
pub const fn npt_table(frame: u64) -> u64 {
    (frame & ADDRESS_MASK) | PRESENT | WRITABLE | USER
}

/// The leaf of a 4 KiB page at `frame`: 0 (not present) if nothing may be
/// done with it, as there is no page that may be written or executed but
/// not read.
pub const fn npt_leaf(frame: u64, read: bool, write: bool, execute: bool, memory: MemoryType) -> u64 {
    if !read && !write && !execute {
        return 0;
    }
    let mut e = (frame & ADDRESS_MASK) | PRESENT | USER | npt_memory_bits(memory);
    if write {
        e |= WRITABLE;
    }
    if !execute {
        e |= NO_EXECUTE;
    }
    e
}

/// Whether a nested or guest page table entry is present.
pub const fn is_present(entry: u64) -> bool {
    entry & PRESENT != 0
}

/// The guest-physical address that `linear` is at, through the four levels
/// of 64-bit mode's page tables whose root `cr3` names (`None`: it is not
/// mapped). `read` reads an eight-byte entry of guest-physical memory.
pub fn translate(cr3: u64, linear: u64, read: impl Fn(u64) -> Option<u64>) -> Option<u64> {
    // Canonical: bits 63-47 alike.
    if ((linear as i64) << 16) >> 16 != linear as i64 {
        return None;
    }
    let mut table = cr3 & ADDRESS_MASK;
    for level in (0..4).rev() {
        let shift = 12 + 9 * level;
        let entry = read(table + 8 * ((linear >> shift) & 0x1FF))?;
        if !is_present(entry) {
            return None;
        }
        // 1 GiB and 2 MiB pages.
        if level == 0 || (level < 3 && entry & LARGE != 0) {
            let offset = (1u64 << shift) - 1;
            return Some((entry & ADDRESS_MASK & !offset) | (linear & offset));
        }
        table = entry & ADDRESS_MASK;
    }
    None
}

/// The segment attributes of a virtual machine control block (§15.5.1),
/// twelve bits, from the access rights as `abi::amd64::VcpuSegment` has
/// them (VMX's: the same bits, with AVL, L, D/B and G four bits higher,
/// and bit 16 for an unusable segment).
pub const fn attributes_from_access(access: u32) -> u16 {
    if access & (1 << 16) != 0 {
        return 0;
    }
    ((access & 0x00FF) | ((access >> 4) & 0x0F00)) as u16
}

/// The access rights of [`attributes_from_access`]'s segment attributes:
/// attributes of 0 (not present) are an unusable segment.
pub const fn access_from_attributes(attributes: u16) -> u32 {
    if attributes == 0 {
        return 1 << 16;
    }
    (attributes as u32 & 0x00FF) | ((attributes as u32 & 0x0F00) << 4)
}

/// Where the MSR permission map (8 KiB, §15.11) says whether accesses to
/// `msr` exit: the byte, and the bits for reading and for writing (`None`:
/// the map does not cover `msr`, whose accesses always exit).
pub const fn msrpm_location(msr: u32) -> Option<(usize, u8, u8)> {
    let (base, index) = match msr {
        0..=0x1FFF => (0x0000, msr),
        0xC000_0000..=0xC000_1FFF => (0x0800, msr - 0xC000_0000),
        0xC001_0000..=0xC001_1FFF => (0x1000, msr - 0xC001_0000),
        _ => return None,
    };
    let shift = (index % 4) * 2;
    Some((base + (index / 4) as usize, 1 << shift, 2 << shift))
}

/// Whether `value` may be the PAT: each of its eight bytes a memory type
/// (0, 1, 4, 5, 6 or 7).
pub const fn pat_is_valid(value: u64) -> bool {
    let mut i = 0;
    while i < 8 {
        let t = (value >> (8 * i)) & 0xFF;
        if t == 2 || t == 3 || t > 7 {
            return false;
        }
        i += 1;
    }
    true
}

/// What the first exit information of an I/O port's exit says (§15.10.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortAccess {
    pub port: u16,
    /// Bytes: 1, 2 or 4.
    pub size: u8,
    /// `in`, rather than `out`.
    pub input: bool,
    /// `ins`, `outs`, or a repeated instruction.
    pub string: bool,
}

/// Reads the information of an I/O port's exit.
pub const fn port_access(info: u64) -> PortAccess {
    let size = if info & (1 << 4) != 0 {
        1
    } else if info & (1 << 5) != 0 {
        2
    } else {
        4
    };
    PortAccess { port: (info >> 16) as u16, size, input: info & 1 != 0, string: info & ((1 << 2) | (1 << 3)) != 0 }
}

/// What a nested page fault was doing, from its error code (§15.25.6), as
/// `abi::vcpu_exit::MEMORY` says it: 1 reading, 2 writing, 4 fetching an
/// instruction.
pub const fn fault_access(error: u64) -> u64 {
    if error & (1 << 4) != 0 {
        4
    } else if error & (1 << 1) != 0 {
        2
    } else {
        1
    }
}

/// An instruction a hypervisor steps over once it has done it for the
/// guest. `gpr` numbers the general register as instructions do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Cpuid,
    Rdmsr,
    Wrmsr,
    Hlt,
    Vmcall,
    Vmmcall,
    Xsetbv,
    Invd,
    Wbinvd,
    MoveFromControl {
        control: u8,
        gpr: u8,
    },
    MoveToControl {
        control: u8,
        gpr: u8,
    },
    MoveFromDebug {
        debug: u8,
        gpr: u8,
    },
    MoveToDebug {
        debug: u8,
        gpr: u8,
    },
    Clts,
    /// `lmsw` from a register (the form that names memory is not decoded).
    Lmsw {
        gpr: u8,
    },
}

/// An instruction and its length in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instruction {
    pub length: u8,
    pub operation: Operation,
}

/// The longest instruction the processor takes.
pub const MAX_INSTRUCTION: usize = 15;

/// Decodes the instruction `bytes` start with, if it is one of
/// [`Operation`]'s. `long` says the code is 64-bit, where 40h to 4Fh are
/// REX prefixes rather than instructions of their own.
///
/// A processor without decode assists and next-RIP saving (as QEMU's
/// emulation is) says neither how long the instruction that exited is nor
/// which register it names, so the hypervisor reads it.
pub fn decode(bytes: &[u8], long: bool) -> Option<Instruction> {
    let bytes = &bytes[..bytes.len().min(MAX_INSTRUCTION)];
    let mut at = 0;
    // Legacy prefixes, then REX (which only counts just before the opcode).
    let mut rex = 0u8;
    while let Some(&b) = bytes.get(at) {
        match b {
            0x26 | 0x2E | 0x36 | 0x3E | 0x64..=0x67 | 0xF0 | 0xF2 | 0xF3 => rex = 0,
            0x40..=0x4F if long => rex = b,
            _ => break,
        }
        at += 1;
    }
    let done = |length: usize, operation| Some(Instruction { length: length as u8, operation });
    match *bytes.get(at)? {
        0xF4 => done(at + 1, Operation::Hlt),
        0x0F => match *bytes.get(at + 1)? {
            0x01 => {
                let operation = match *bytes.get(at + 2)? {
                    0xC1 => Operation::Vmcall,
                    0xD1 => Operation::Xsetbv,
                    0xD9 => Operation::Vmmcall,
                    modrm @ 0xF0..=0xF7 => Operation::Lmsw { gpr: (modrm & 7) | ((rex & 1) << 3) },
                    _ => return None,
                };
                done(at + 3, operation)
            }
            0x06 => done(at + 2, Operation::Clts),
            0x08 => done(at + 2, Operation::Invd),
            0x09 => done(at + 2, Operation::Wbinvd),
            0x30 => done(at + 2, Operation::Wrmsr),
            0x32 => done(at + 2, Operation::Rdmsr),
            0xA2 => done(at + 2, Operation::Cpuid),
            op @ 0x20..=0x23 => {
                // The ModRM byte is taken as naming two registers, whatever
                // its mode says.
                let modrm = *bytes.get(at + 2)?;
                let gpr = (modrm & 7) | ((rex & 1) << 3);
                let number = ((modrm >> 3) & 7) | ((rex & 4) << 1);
                let operation = match op {
                    0x20 => Operation::MoveFromControl { control: number, gpr },
                    0x21 => Operation::MoveFromDebug { debug: number, gpr },
                    0x22 => Operation::MoveToControl { control: number, gpr },
                    _ => Operation::MoveToDebug { debug: number, gpr },
                };
                done(at + 3, operation)
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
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
}
