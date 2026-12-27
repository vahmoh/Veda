// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! AMD SVM: what the processor offers, how a CPU is set up for it, and what
//! the guests' translations cached by the CPUs need.
//!
//! SVM is turned on (`EFER.SVME` and a host save area) on a processor the
//! first time a virtual processor runs there ([`enable_here`]) and never
//! turned off. What the hypervisor relies on is checked once ([`caps`]):
//! SVM that the firmware allows, nested paging and an address space
//! identifier (ASID) to give guests. Saving the next instruction's address
//! (NRipSave), flushing by ASID and decode assists are used where they are,
//! and done without where they are not (QEMU's emulation has none of them).
//!
//! No instruction makes a CPU forget a guest's translations outside `VMRUN`,
//! as `invept` does for Intel's: a CPU forgets them as it enters the guest
//! (`tlb_control`), when the tables changed since ([`generation`]), when the
//! virtual processor comes from another CPU, or when its ASID was another's
//! there ([`claim_asid`]).

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::architecture::amd64::cpu::{self, cpuid, rdmsr, wrmsr};
use crate::architecture::amd64::percpu;
use crate::memory::phys;
use crate::scheduler::percpu::MAX_CPUS;
use crate::synchronization::Once;

pub const EFER_SVME: u64 = 1 << 12;

const MSR_VM_CR: u32 = 0xC001_0114;
const VM_CR_SVMDIS: u64 = 1 << 4;
const VM_CR_LOCK: u64 = 1 << 3;
const MSR_VM_HSAVE_PA: u32 = 0xC001_0117;

/// What the processor's SVM offers the hypervisor, checked once.
pub struct Caps {
    pub revision: u8,
    /// How many address space identifiers there are (0 is the host's).
    pub asids: u32,
    /// An exit says where the next instruction is.
    pub nrip_save: bool,
    /// A guest's translations can be flushed without the host's.
    pub flush_by_asid: bool,
    /// An exit says which register a `mov` with a control or debug
    /// register names.
    pub decode_assists: bool,
}

static CAPS: Once<Result<Caps, &'static str>> = Once::new();

fn probe() -> Result<Caps, &'static str> {
    if cpuid(0x8000_0000, 0).eax < 0x8000_000A || cpuid(0x8000_0001, 0).ecx & (1 << 2) == 0 {
        return Err("the processor has no SVM");
    }
    // Reading VM_CR faults without SVM, checked above.
    let vm_cr = rdmsr(MSR_VM_CR);
    if vm_cr & VM_CR_SVMDIS != 0 {
        return Err(if vm_cr & VM_CR_LOCK != 0 {
            "the firmware locked SVM off"
        } else {
            "the firmware turned SVM off"
        });
    }
    let features = cpuid(0x8000_000A, 0);
    if features.edx & (1 << 0) == 0 {
        return Err("SVM lacks nested paging");
    }
    if features.ebx < 2 {
        return Err("SVM has no address space identifier for guests");
    }
    Ok(Caps {
        revision: features.eax as u8,
        asids: features.ebx,
        nrip_save: features.edx & (1 << 3) != 0,
        flush_by_asid: features.edx & (1 << 6) != 0,
        decode_assists: features.edx & (1 << 7) != 0,
    })
}

/// The SVM capabilities, or why the processor cannot run guests.
pub fn caps() -> Result<&'static Caps, &'static str> {
    if CAPS.get().is_none() {
        // Under the BKL: one probe.
        CAPS.set(probe());
    }
    CAPS.expect().as_ref().map_err(|e| *e)
}

/// Turns SVM on for this processor, unless it is on.
pub fn enable_here() -> Result<(), &'static str> {
    let p = percpu::current();
    if p.virt_on.load(Ordering::Relaxed) {
        return Ok(());
    }
    caps()?;
    let save_area = phys::alloc_zeroed().ok_or("out of memory for the host save area")?;
    // SAFETY: SVM is supported and allowed (checked by `caps`), so EFER.SVME
    // only enables it; the save area is a fresh page of the processor's own,
    // never freed, as the processor keeps it from now on.
    unsafe {
        wrmsr(cpu::MSR_EFER, rdmsr(cpu::MSR_EFER) | EFER_SVME);
        wrmsr(MSR_VM_HSAVE_PA, save_area);
    }
    p.virt_on.store(true, Ordering::Relaxed);
    Ok(())
}

/// Counts the changes to guests' tables that CPUs must forget translations
/// for.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// Says guests' tables changed: each virtual processor forgets its
/// translations before it runs again. A CPU in a guest is made to leave it
/// by the shootdown's interrupt, which comes after this.
pub fn bump_generation() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// ASIDs are handed out in turn, so two virtual processors may share one
/// (a processor may have only a few, as a hypervisor's guest has).
static NEXT_ASID: AtomicU32 = AtomicU32::new(0);

pub fn next_asid() -> u32 {
    let n = NEXT_ASID.fetch_add(1, Ordering::Relaxed);
    let asids = caps().map_or(2, |c| c.asids);
    1 + n % (asids - 1)
}

/// How many ASIDs each CPU remembers the last user of. ASIDs that share a
/// place flush each other's translations more often than they need.
const SLOTS: usize = 64;

/// The virtual processor (its koid) that last ran on each CPU with each
/// ASID.
static OWNERS: [[AtomicU64; SLOTS]; MAX_CPUS] = [const { [const { AtomicU64::new(0) }; SLOTS] }; MAX_CPUS];

/// Says virtual processor `owner` runs on `cpu` with `asid`: whether
/// another one did last, whose translations are then still tagged with it.
pub fn claim_asid(cpu: u32, asid: u32, owner: u64) -> bool {
    OWNERS[cpu as usize][asid as usize % SLOTS].swap(owner, Ordering::Relaxed) != owner
}
