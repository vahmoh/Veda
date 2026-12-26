// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! Virtual machines on AMD64: Intel VMX with EPT, or AMD SVM with nested
//! paging, whichever the processor has.
//!
//! A guest's physical address space is translated by extended page tables
//! (`ept`) or nested ones (`npt`); its processors run in VMX non-root
//! operation (`vcpu`, with what the processor offers for it, `vmx`) or
//! SVM's guest mode (`vcpu_svm`, `svm`, with control blocks, `vmcb`). The
//! rest of the kernel sees one [`GuestTables`] and one [`Vcpu`].

mod ept;
mod npt;
mod svm;
mod vcpu;
mod vcpu_svm;
mod vmcb;
pub(in crate::architecture) mod vmx;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU8, Ordering};

use abi::{Error, VcpuExit, VcpuState};

use super::cpu::cpuid;
use super::percpu;
use crate::interrupt::Interrupt;
use crate::memory::paging::Cache;
use crate::virtualization::{Access, Guest};

/// The virtualization the processor has.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Vmx,
    Svm,
}

/// Which of the two the processor has, found once: VMX if `cpuid` says so,
/// else SVM if it says so or the processor is AMD's (to say why not), else
/// VMX (to say why not).
fn kind() -> Kind {
    static KIND: AtomicU8 = AtomicU8::new(0);
    match KIND.load(Ordering::Relaxed) {
        1 => return Kind::Vmx,
        2 => return Kind::Svm,
        _ => {}
    }
    let vendor = cpuid(0, 0);
    let amd = [vendor.ebx, vendor.edx, vendor.ecx] == [0x6874_7541, 0x6974_6E65, 0x444D_4163];
    let svm = cpuid(0x8000_0000, 0).eax >= 0x8000_0001 && cpuid(0x8000_0001, 0).ecx & (1 << 2) != 0;
    let kind = if cpuid(1, 0).ecx & (1 << 5) == 0 && (svm || amd) { Kind::Svm } else { Kind::Vmx };
    KIND.store(if kind == Kind::Vmx { 1 } else { 2 }, Ordering::Relaxed);
    kind
}

/// Whether this machine can run guests, and why not.
pub fn available() -> Result<(), &'static str> {
    match kind() {
        Kind::Vmx => vmx::caps().map(|_| ()),
        Kind::Svm => svm::caps().map(|_| ()),
    }
}

/// The vector of an interrupt a virtual processor takes, if `vector` is
/// one: 32 to 255 (those below are the processor's exceptions).
pub fn interrupt_vector(vector: usize) -> Option<u8> {
    u8::try_from(vector).ok().filter(|&v| v >= 32)
}

/// Logs whether this machine can run guests, once at boot.
pub fn report() {
    let why = match kind() {
        Kind::Vmx => match vmx::caps() {
            Ok(c) => {
                return crate::kinfo!(
                    "virtualization: VMX with EPT{}; preemption timer at TSC/{}",
                    if c.vpid { " and VPIDs" } else { "" },
                    1u32 << c.preemption_rate
                );
            }
            Err(why) => why,
        },
        Kind::Svm => match svm::caps() {
            Ok(c) => {
                return crate::kinfo!(
                    "virtualization: SVM with nested paging (revision {}, {} ASIDs{}{}{})",
                    c.revision,
                    c.asids,
                    if c.nrip_save { ", NRipSave" } else { "" },
                    if c.flush_by_asid { ", FlushByAsid" } else { "" },
                    if c.decode_assists { ", DecodeAssists" } else { "" },
                );
            }
            Err(why) => why,
        },
    };
    crate::kinfo!("virtualization: no virtual machines ({})", why);
}

/// Has every processor forget the guests' translations it caches, as far as
/// that is said before the CPUs are interrupted (`tlb`): SVM's entries are
/// told apart by a count of the changes.
pub(in crate::architecture) fn guest_memory_changed() {
    if kind() == Kind::Svm {
        svm::bump_generation();
    }
}

/// Forgets the guests' translations this CPU caches (VMX; SVM forgets them
/// as it next enters a guest).
pub(in crate::architecture) fn forget_guest_memory_here() {
    if percpu::current().virt_on.load(Ordering::Relaxed) && kind() == Kind::Vmx {
        vmx::invept_all();
    }
}

/// The tables that translate a guest's physical addresses.
pub enum GuestTables {
    Ept(ept::Ept),
    Npt(npt::Npt),
}

impl GuestTables {
    /// Guest-physical addresses are below this (four-level tables).
    pub const LIMIT: u64 = ept::Ept::LIMIT;

    pub fn new() -> Option<GuestTables> {
        match kind() {
            Kind::Vmx => ept::Ept::new().map(GuestTables::Ept),
            Kind::Svm => npt::Npt::new().map(GuestTables::Npt),
        }
    }

    /// What the processor is told of the tables: the EPT pointer, or the
    /// nested CR3.
    pub fn pointer(&self) -> u64 {
        match self {
            GuestTables::Ept(t) => t.pointer(),
            GuestTables::Npt(t) => t.pointer(),
        }
    }

    /// Maps the 4 KiB page at `gpa` to `frame` (`cache`: how the host maps
    /// the memory).
    pub fn map(&mut self, gpa: u64, frame: u64, access: Access, cache: Cache) -> Result<(), ()> {
        match self {
            GuestTables::Ept(t) => t.map(gpa, frame, access, cache),
            GuestTables::Npt(t) => t.map(gpa, frame, access, cache),
        }
    }

    /// Removes the mapping of the page at `gpa`, if any. The caller makes
    /// every processor forget it before the page is reused.
    pub fn unmap(&mut self, gpa: u64) {
        match self {
            GuestTables::Ept(t) => t.unmap(gpa),
            GuestTables::Npt(t) => t.unmap(gpa),
        }
    }

    /// The host's physical address of `gpa`, if the guest has it (SVM's
    /// reading of a guest's instructions).
    fn lookup(&self, gpa: u64) -> Option<u64> {
        match self {
            GuestTables::Ept(_) => None,
            GuestTables::Npt(t) => t.lookup(gpa),
        }
    }
}

/// A guest's virtual processor.
pub struct Vcpu {
    pub koid: u64,
    /// The local APIC id.
    pub id: u32,
    backend: Backend,
}

// One kind for the life of a machine, and each in an `Arc` of its own: the
// smaller wastes a few hundred bytes.
#[allow(clippy::large_enum_variant)]
enum Backend {
    Vmx(vcpu::Vcpu),
    Svm(vcpu_svm::Vcpu),
}

impl Vcpu {
    pub fn new(guest: Arc<Guest>, id: u32, state: VcpuState) -> Result<Arc<Vcpu>, Error> {
        let koid = crate::capability::new_koid();
        let backend = match kind() {
            Kind::Vmx => Backend::Vmx(vcpu::Vcpu::new(guest.clone(), id, state)?),
            Kind::Svm => Backend::Svm(vcpu_svm::Vcpu::new(guest.clone(), id, koid, state)?),
        };
        let vcpu = Arc::new(Vcpu { koid, id, backend });
        if !guest.add_vcpu(&vcpu) {
            return Err(Error::AlreadyExists);
        }
        Ok(vcpu)
    }

    fn vmx(&self) -> Option<&vcpu::Vcpu> {
        match &self.backend {
            Backend::Vmx(v) => Some(v),
            Backend::Svm(_) => None,
        }
    }

    fn svm(&self) -> Option<&vcpu_svm::Vcpu> {
        match &self.backend {
            Backend::Vmx(_) => None,
            Backend::Svm(v) => Some(v),
        }
    }

    /// Raises interrupt `vector` at the virtual processor's local APIC.
    pub fn interrupt(&self, vector: u8) {
        match &self.backend {
            Backend::Vmx(v) => v.interrupt(vector),
            Backend::Svm(v) => v.interrupt(vector),
        }
    }

    /// Raises level-triggered interrupt `vector` for `line`, which the
    /// guest's end-of-interrupt ends ([`Interrupt::end_of_level`]).
    pub fn interrupt_level(&self, vector: u8, line: &Arc<Interrupt>) {
        match &self.backend {
            Backend::Vmx(v) => v.interrupt_level(vector, line),
            Backend::Svm(v) => v.interrupt_level(vector, line),
        }
    }

    /// The registers, while no thread runs the virtual processor.
    pub fn read_state(&self) -> Result<VcpuState, Error> {
        match &self.backend {
            Backend::Vmx(v) => v.read_state(),
            Backend::Svm(v) => v.read_state(),
        }
    }

    /// Runs the virtual processor until it needs the monitor; `exit`
    /// brings the monitor's answer to the last exit, and takes the next.
    pub fn run(&self, exit: &mut VcpuExit) -> Result<(), Error> {
        match &self.backend {
            Backend::Vmx(v) => v.run(exit),
            Backend::Svm(v) => v.run(exit),
        }
    }
}
