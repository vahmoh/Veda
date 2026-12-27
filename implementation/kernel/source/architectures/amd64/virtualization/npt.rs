// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! Nested page tables: a guest's physical address space, on AMD.
//!
//! Four levels of tables in the processor's own page table format, whose
//! entries all allow user access (`hv::amd64::svm`). Leaves map 4 KiB
//! pages. A table is freed with the address space.

use alloc::vec::Vec;

use hv::amd64::svm::{ADDRESS_MASK, MemoryType, is_present, npt_leaf, npt_table};

use crate::memory::paging::Cache;
use crate::memory::{phys, phys_to_virt};
use crate::virtualization::Access;

pub struct Npt {
    root: u64,
}

fn table(frame: u64) -> &'static mut [u64; 512] {
    // SAFETY: table frames are owned by their `Npt` and direct-mapped.
    unsafe { &mut *(phys_to_virt(frame) as *mut [u64; 512]) }
}

fn index(gpa: u64, level: u32) -> usize {
    ((gpa >> (12 + 9 * level)) & 0x1FF) as usize
}

impl Npt {
    pub fn new() -> Option<Npt> {
        Some(Npt { root: phys::alloc_zeroed()? })
    }

    /// The nested CR3: the root.
    pub fn pointer(&self) -> u64 {
        self.root
    }

    /// The table of level 0 that holds `gpa`'s leaf (`None`: there is none,
    /// so nothing is mapped near `gpa`).
    fn leaf_table(&self, gpa: u64) -> Option<u64> {
        let mut t = self.root;
        for level in (1..=3).rev() {
            let e = table(t)[index(gpa, level)];
            if !is_present(e) {
                return None;
            }
            t = e & ADDRESS_MASK;
        }
        Some(t)
    }

    /// Maps the 4 KiB page at `gpa` to `frame`. The memory type follows
    /// the host's mapping of the memory (`cache`); the guest's own page
    /// attributes combine with it.
    pub fn map(&mut self, gpa: u64, frame: u64, access: Access, cache: Cache) -> Result<(), ()> {
        let mut t = self.root;
        for level in (1..=3).rev() {
            let e = &mut table(t)[index(gpa, level)];
            if !is_present(*e) {
                *e = npt_table(phys::alloc_zeroed().ok_or(())?);
            }
            t = *e & ADDRESS_MASK;
        }
        let memory = match cache {
            Cache::WriteBack => MemoryType::WriteBack,
            Cache::WriteCombining => MemoryType::WriteCombining,
            Cache::Uncached => MemoryType::Uncached,
        };
        table(t)[index(gpa, 0)] = npt_leaf(frame, access.read, access.write, access.execute, memory);
        Ok(())
    }

    /// Removes the mapping of the page at `gpa`, if any. The caller makes
    /// every processor forget it before the page is reused.
    pub fn unmap(&mut self, gpa: u64) {
        if let Some(t) = self.leaf_table(gpa) {
            table(t)[index(gpa, 0)] = 0;
        }
    }

    /// The host's physical address of `gpa`, if it is mapped.
    pub fn lookup(&self, gpa: u64) -> Option<u64> {
        if gpa >= 1 << 48 {
            return None;
        }
        let e = table(self.leaf_table(gpa)?)[index(gpa, 0)];
        is_present(e).then_some((e & ADDRESS_MASK) | (gpa & 0xFFF))
    }
}

impl Drop for Npt {
    fn drop(&mut self) {
        // Every table, leaves' frames excepted (they belong to VMOs).
        let mut tables: Vec<(u64, u32)> = Vec::from([(self.root, 3)]);
        while let Some((frame, level)) = tables.pop() {
            if level > 0 {
                for &e in table(frame).iter() {
                    if is_present(e) {
                        tables.push((e & ADDRESS_MASK, level - 1));
                    }
                }
            }
            phys::free(frame);
        }
    }
}
