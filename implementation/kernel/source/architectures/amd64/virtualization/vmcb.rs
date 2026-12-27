// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! The virtual machine control block of AMD SVM: its layout (AMD64
//! Architecture Programmer's Manual, volume 2, appendix B), the intercepts
//! it sets and the exit codes (appendix C).

use core::mem::{offset_of, size_of};
use core::ops::{Deref, DerefMut};

use crate::memory::{phys, phys_to_virt};

/// Intercepts of the third vector (offset 00Ch).
pub mod misc1 {
    pub const INTR: u32 = 1 << 0;
    pub const NMI: u32 = 1 << 1;
    pub const VINTR: u32 = 1 << 4;
    /// A write of `CR0` that changes more than `TS` and `MP`.
    pub const CR0_SEL_WRITE: u32 = 1 << 5;
    pub const RDPMC: u32 = 1 << 15;
    pub const CPUID: u32 = 1 << 18;
    pub const IRET: u32 = 1 << 20;
    pub const INVD: u32 = 1 << 22;
    pub const HLT: u32 = 1 << 24;
    pub const INVLPGA: u32 = 1 << 26;
    pub const IOIO_PROT: u32 = 1 << 27;
    pub const MSR_PROT: u32 = 1 << 28;
    pub const SHUTDOWN: u32 = 1 << 31;
}

/// Intercepts of the fourth vector (offset 010h).
pub mod misc2 {
    pub const VMRUN: u32 = 1 << 0;
    pub const VMMCALL: u32 = 1 << 1;
    pub const VMLOAD: u32 = 1 << 2;
    pub const VMSAVE: u32 = 1 << 3;
    pub const STGI: u32 = 1 << 4;
    pub const CLGI: u32 = 1 << 5;
    pub const SKINIT: u32 = 1 << 6;
    pub const WBINVD: u32 = 1 << 9;
    pub const MONITOR: u32 = 1 << 10;
    pub const MWAIT: u32 = 1 << 11;
    pub const XSETBV: u32 = 1 << 13;
    pub const RDPRU: u32 = 1 << 14;
}

/// Exit codes.
pub mod exit {
    pub const CR0_READ: u64 = 0x00;
    pub const CR8_READ: u64 = 0x08;
    pub const CR0_WRITE: u64 = 0x10;
    pub const CR8_WRITE: u64 = 0x18;
    pub const DR_READ: u64 = 0x20;
    pub const DR_WRITE: u64 = 0x30;
    pub const DR_WRITE_LAST: u64 = 0x3F;
    /// The first exception's; vector `v`'s is `EXCEPTION + v`.
    pub const EXCEPTION: u64 = 0x40;
    pub const INTR: u64 = 0x60;
    pub const NMI: u64 = 0x61;
    pub const VINTR: u64 = 0x64;
    pub const CR0_SEL_WRITE: u64 = 0x65;
    pub const RDPMC: u64 = 0x6F;
    pub const CPUID: u64 = 0x72;
    pub const IRET: u64 = 0x74;
    pub const INVD: u64 = 0x76;
    pub const HLT: u64 = 0x78;
    pub const INVLPGA: u64 = 0x7A;
    pub const IOIO: u64 = 0x7B;
    pub const MSR: u64 = 0x7C;
    pub const SHUTDOWN: u64 = 0x7F;
    pub const VMRUN: u64 = 0x80;
    pub const VMMCALL: u64 = 0x81;
    pub const VMLOAD: u64 = 0x82;
    pub const VMSAVE: u64 = 0x83;
    pub const STGI: u64 = 0x84;
    pub const CLGI: u64 = 0x85;
    pub const SKINIT: u64 = 0x86;
    pub const WBINVD: u64 = 0x89;
    pub const MONITOR: u64 = 0x8A;
    pub const MWAIT: u64 = 0x8B;
    pub const XSETBV: u64 = 0x8D;
    pub const RDPRU: u64 = 0x8E;
    pub const NPF: u64 = 0x400;
    /// The processor refused the block's state.
    pub const INVALID: u64 = u64::MAX;
}

/// The virtual interrupt controls (offset 060h).
pub mod int_ctl {
    /// A virtual interrupt waits.
    pub const V_IRQ: u32 = 1 << 8;
    /// It is taken whatever the virtual task priority.
    pub const V_IGN_TPR: u32 = 1 << 20;
    /// The guest's `RFLAGS.IF` and `CR8` mask only virtual interrupts: the
    /// host's `IF` at `VMRUN` masks the physical ones.
    pub const V_INTR_MASKING: u32 = 1 << 24;
}

/// What `VMRUN` flushes (offset 05Ch).
pub mod tlb {
    pub const NOTHING: u8 = 0;
    pub const ALL: u8 = 1;
    /// The guest's ASID, with flush by ASID.
    pub const ASID: u8 = 3;
}

/// A segment register.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Segment {
    pub selector: u16,
    /// Type, S, DPL and P in bits 0-7; AVL, L, D/B and G in bits 8-11.
    pub attributes: u16,
    /// In bytes, as expanded already.
    pub limit: u32,
    pub base: u64,
}

/// The control area.
#[allow(dead_code)]
#[repr(C)]
pub struct Control {
    pub intercept_cr_read: u16,
    pub intercept_cr_write: u16,
    pub intercept_dr_read: u16,
    pub intercept_dr_write: u16,
    pub intercept_exceptions: u32,
    pub intercept_misc1: u32,
    pub intercept_misc2: u32,
    pub intercept_misc3: u32,
    reserved0: [u8; 0x24],
    pub pause_filter_threshold: u16,
    pub pause_filter_count: u16,
    pub iopm_base: u64,
    pub msrpm_base: u64,
    pub tsc_offset: u64,
    pub asid: u32,
    pub tlb_control: u8,
    reserved1: [u8; 3],
    pub int_ctl: u32,
    pub int_vector: u8,
    reserved2: [u8; 3],
    pub interrupt_shadow: u64,
    pub exit_code: u64,
    pub exit_info1: u64,
    pub exit_info2: u64,
    pub exit_int_info: u64,
    pub np_enable: u64,
    pub avic_apic_bar: u64,
    pub ghcb: u64,
    pub event_inj: u64,
    pub n_cr3: u64,
    pub lbr_ctl: u64,
    pub clean: u64,
    pub next_rip: u64,
    pub instruction_count: u8,
    pub instruction_bytes: [u8; 15],
    reserved3: [u8; 0x320],
}

/// The state save area.
#[allow(dead_code)]
#[repr(C)]
pub struct Save {
    pub es: Segment,
    pub cs: Segment,
    pub ss: Segment,
    pub ds: Segment,
    pub fs: Segment,
    pub gs: Segment,
    pub gdtr: Segment,
    pub ldtr: Segment,
    pub idtr: Segment,
    pub tr: Segment,
    reserved0: [u8; 0x2B],
    pub cpl: u8,
    reserved1: [u8; 4],
    pub efer: u64,
    reserved2: [u8; 0x70],
    pub cr4: u64,
    pub cr3: u64,
    pub cr0: u64,
    pub dr7: u64,
    pub dr6: u64,
    pub rflags: u64,
    pub rip: u64,
    reserved3: [u8; 0x58],
    pub rsp: u64,
    pub s_cet: u64,
    pub ssp: u64,
    pub isst: u64,
    pub rax: u64,
    pub star: u64,
    pub lstar: u64,
    pub cstar: u64,
    pub sfmask: u64,
    pub kernel_gs_base: u64,
    pub sysenter_cs: u64,
    pub sysenter_esp: u64,
    pub sysenter_eip: u64,
    pub cr2: u64,
    reserved4: [u8; 0x20],
    pub g_pat: u64,
    pub dbgctl: u64,
    pub br_from: u64,
    pub br_to: u64,
    pub last_excp_from: u64,
    pub last_excp_to: u64,
    reserved5: [u8; 0x968],
}

#[repr(C, align(4096))]
pub struct Vmcb {
    pub control: Control,
    pub save: Save,
}

const _: () = {
    assert!(size_of::<Segment>() == 16);
    assert!(size_of::<Control>() == 0x400);
    assert!(size_of::<Save>() == 0xC00);
    assert!(size_of::<Vmcb>() == 0x1000);
    assert!(offset_of!(Vmcb, control.intercept_cr_read) == 0x000);
    assert!(offset_of!(Vmcb, control.intercept_dr_read) == 0x004);
    assert!(offset_of!(Vmcb, control.intercept_exceptions) == 0x008);
    assert!(offset_of!(Vmcb, control.intercept_misc1) == 0x00C);
    assert!(offset_of!(Vmcb, control.intercept_misc2) == 0x010);
    assert!(offset_of!(Vmcb, control.pause_filter_threshold) == 0x03C);
    assert!(offset_of!(Vmcb, control.iopm_base) == 0x040);
    assert!(offset_of!(Vmcb, control.msrpm_base) == 0x048);
    assert!(offset_of!(Vmcb, control.tsc_offset) == 0x050);
    assert!(offset_of!(Vmcb, control.asid) == 0x058);
    assert!(offset_of!(Vmcb, control.tlb_control) == 0x05C);
    assert!(offset_of!(Vmcb, control.int_ctl) == 0x060);
    assert!(offset_of!(Vmcb, control.int_vector) == 0x064);
    assert!(offset_of!(Vmcb, control.interrupt_shadow) == 0x068);
    assert!(offset_of!(Vmcb, control.exit_code) == 0x070);
    assert!(offset_of!(Vmcb, control.exit_info1) == 0x078);
    assert!(offset_of!(Vmcb, control.exit_info2) == 0x080);
    assert!(offset_of!(Vmcb, control.exit_int_info) == 0x088);
    assert!(offset_of!(Vmcb, control.np_enable) == 0x090);
    assert!(offset_of!(Vmcb, control.event_inj) == 0x0A8);
    assert!(offset_of!(Vmcb, control.n_cr3) == 0x0B0);
    assert!(offset_of!(Vmcb, control.clean) == 0x0C0);
    assert!(offset_of!(Vmcb, control.next_rip) == 0x0C8);
    assert!(offset_of!(Vmcb, control.instruction_count) == 0x0D0);
    assert!(offset_of!(Vmcb, save.es) == 0x400);
    assert!(offset_of!(Vmcb, save.cs) == 0x410);
    assert!(offset_of!(Vmcb, save.ss) == 0x420);
    assert!(offset_of!(Vmcb, save.ds) == 0x430);
    assert!(offset_of!(Vmcb, save.fs) == 0x440);
    assert!(offset_of!(Vmcb, save.gs) == 0x450);
    assert!(offset_of!(Vmcb, save.gdtr) == 0x460);
    assert!(offset_of!(Vmcb, save.ldtr) == 0x470);
    assert!(offset_of!(Vmcb, save.idtr) == 0x480);
    assert!(offset_of!(Vmcb, save.tr) == 0x490);
    assert!(offset_of!(Vmcb, save.cpl) == 0x4CB);
    assert!(offset_of!(Vmcb, save.efer) == 0x4D0);
    assert!(offset_of!(Vmcb, save.cr4) == 0x548);
    assert!(offset_of!(Vmcb, save.cr3) == 0x550);
    assert!(offset_of!(Vmcb, save.cr0) == 0x558);
    assert!(offset_of!(Vmcb, save.dr7) == 0x560);
    assert!(offset_of!(Vmcb, save.dr6) == 0x568);
    assert!(offset_of!(Vmcb, save.rflags) == 0x570);
    assert!(offset_of!(Vmcb, save.rip) == 0x578);
    assert!(offset_of!(Vmcb, save.rsp) == 0x5D8);
    assert!(offset_of!(Vmcb, save.rax) == 0x5F8);
    assert!(offset_of!(Vmcb, save.star) == 0x600);
    assert!(offset_of!(Vmcb, save.kernel_gs_base) == 0x620);
    assert!(offset_of!(Vmcb, save.sysenter_cs) == 0x628);
    assert!(offset_of!(Vmcb, save.cr2) == 0x640);
    assert!(offset_of!(Vmcb, save.g_pat) == 0x668);
    assert!(offset_of!(Vmcb, save.last_excp_to) == 0x690);
};

/// A control block's page: zeroed when made, freed when dropped. Also the
/// page `VMSAVE` keeps the host's state in.
pub struct VmcbPage(u64);

impl VmcbPage {
    pub fn new() -> Option<VmcbPage> {
        Some(VmcbPage(phys::alloc_zeroed()?))
    }

    /// The page's physical address, as `VMRUN` wants it.
    pub fn address(&self) -> u64 {
        self.0
    }
}

impl Deref for VmcbPage {
    type Target = Vmcb;

    fn deref(&self) -> &Vmcb {
        // SAFETY: our own page, direct-mapped and aligned; a `Vmcb` is
        // integers only, so any bytes are one. The processor writes it only
        // in `VMRUN`, `VMSAVE` and `VMLOAD`, which no reference spans.
        unsafe { &*(phys_to_virt(self.0) as *const Vmcb) }
    }
}

impl DerefMut for VmcbPage {
    fn deref_mut(&mut self) -> &mut Vmcb {
        // SAFETY: as above, and this borrows the page's only owner.
        unsafe { &mut *(phys_to_virt(self.0) as *mut Vmcb) }
    }
}

impl Drop for VmcbPage {
    fn drop(&mut self) {
        phys::free(self.0);
    }
}
