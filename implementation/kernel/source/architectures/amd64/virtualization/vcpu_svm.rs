// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! Virtual processors run on AMD SVM: what `vcpu` does on Intel VMX, the
//! same way towards the monitor and the guest.
//!
//! The control block ([`vmcb`](super::vmcb)) is plain memory, filled in as
//! the virtual processor is made and always up to date while it is not
//! running. The host runs `VMRUN` with `RFLAGS.IF` set and `GIF` clear, and
//! the guest has virtual interrupt masking, so the host's interrupts make
//! the guest exit whatever its own `IF`; they are taken right after. An
//! interrupt the guest cannot take yet waits for its window: a virtual
//! interrupt that is intercepted as the guest could take it.
//!
//! SVM has no preemption timer: for a guest's timer that ends before the
//! kernel's, this CPU's timer is armed earlier, on a vector that only makes
//! the guest exit, and given back after (`timer`).
//!
//! `CR0`, `CR3` and `CR4` are the guest's own: with nested paging the
//! processor keeps them, and forgets translations as they change, as it
//! does natively. Only the cache stays on whatever the guest writes to
//! `CR0`, which it reads back as it wrote it (`hv::amd64::control`). A
//! hypercall is `vmmcall` here; `vmcall`, which Intel's is
//! and which Linux calls until it has chosen, raises `#UD` on AMD, which is
//! intercepted and taken as the same hypercall.

use alloc::sync::Arc;
use core::arch::global_asm;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use abi::amd64::VcpuSegment;
use abi::{Error, VcpuExit, VcpuState, vcpu_exit};
use hv::amd64::control;
use hv::amd64::lapic::{self, Delivery, Ipi};
use hv::amd64::svm::{self as format, Instruction, Operation};

use super::svm::{self, Caps, EFER_SVME};
use super::vcpu::{
    APIC_BASE, Awaiting, CR0_PE, CR0_PG, EFER_LMA, EFER_LME, EFER_NXE, EFER_SCE, EVENT_ERROR_CODE, EVENT_VALID,
    MSR_APIC_BASE, MSR_BIOS_SIGN_ID, MSR_CSTAR, MSR_DEBUGCTL, MSR_MISC_ENABLE, MSR_MTRR_CAP, MSR_MTRR_DEF_TYPE,
    MSR_PAT, MSR_SYSENTER_CS, MSR_TSC, MSR_TSC_AUX, MTRR_CAP, MTRR_DEF_TYPE, Next, PAT_DEFAULT, RFLAGS_IF, RSP, Shared,
    TYPE_EXTERNAL, TYPE_HARDWARE_EXCEPTION, TYPE_NMI, mask,
};
use super::vmcb::{Vmcb, VmcbPage, exit as code, int_ctl, misc1, misc2, tlb};
use super::vmx;
use crate::architecture::amd64::cpu::{self, rdmsr, wrmsr};
use crate::architecture::amd64::thread::FpuArea;
use crate::architecture::amd64::{apic, idt, percpu, timer};
use crate::interrupt::Interrupt;
use crate::memory::{PAGE_SIZE, phys, phys_to_virt};
use crate::scheduler::{self, WakeReason};
use crate::synchronization::{SpinLock, bkl};
use crate::virtualization::Guest;

const INTERRUPT_SHADOW: u64 = 1 << 0;
/// `CR0`.`TS`, which `clts` clears.
const CR0_TS: u64 = 1 << 3;
/// `CR0`.`ET`, which is 1 whatever is written.
const CR0_ET: u64 = 1 << 4;
const CR0_NW: u64 = 1 << 29;
const CR0_CD: u64 = 1 << 30;
/// An exit of a `mov` with a control register, whose register the low bits
/// name (decode assists).
const MOV_CR: u64 = 1 << 63;
const CR4_OSXSAVE: u64 = 1 << 18;
const CS_LONG: u16 = 1 << 9;
const UD: u64 = 6;

const MSR_AMD_SYSCFG: u32 = 0xC001_0010;
const MSR_AMD_HWCR: u32 = 0xC001_0015;
const MSR_AMD_NB_CFG: u32 = 0xC001_001F;
const MSR_AMD_VM_CR: u32 = 0xC001_0114;
const MSR_AMD_DE_CFG: u32 = 0xC001_1029;
/// `VM_CR` as the guest reads it: SVM off, and locked off.
const VM_CR_OFF: u64 = (1 << 4) | (1 << 3);
/// `NB_CFG` as the guest reads it: configuration ports already reach the
/// extended registers, so Linux has nothing to set (there is no northbridge).
const NB_CFG_EXTENDED_CONFIG: u64 = 1 << 46;
/// `HWCR`: the TSC counts at the processor's base frequency (`TscFreqSel`),
/// as firmware sets it on the processors Linux expects it of.
const HWCR_TSC_FREQ_SEL: u64 = 1 << 24;
/// `DE_CFG`: `lfence` waits for what precedes it, as Linux makes it.
const DE_CFG_LFENCE: u64 = 1 << 1;

/// The MSRs the guest reads and writes as it likes: kept in the control
/// block (`VMLOAD` and `VMSAVE` move them), or `TSC_AUX`, swapped with the
/// host's as the virtual processor comes and goes. Not `EFER`, whose `SVME`
/// is the hypervisor's, nor `PAT`, whose guest value is the control block's.
const PASSTHROUGH_MSRS: [u32; 11] = [
    MSR_SYSENTER_CS,
    MSR_SYSENTER_CS + 1,
    MSR_SYSENTER_CS + 2,
    cpu::MSR_STAR,
    cpu::MSR_LSTAR,
    MSR_CSTAR,
    cpu::MSR_SFMASK,
    cpu::MSR_FS_BASE,
    cpu::MSR_GS_BASE,
    cpu::MSR_KERNEL_GS_BASE,
    MSR_TSC_AUX,
];

/// The maps that say which MSRs (8 KiB) and I/O ports (12 KiB) exit: the
/// same for every virtual processor, never changed or freed.
#[derive(Clone, Copy)]
struct Maps {
    msr: u64,
    ports: u64,
}

static MAPS: SpinLock<Option<Maps>> = SpinLock::new(None);

/// The permission maps, made on the first call (`None`: out of memory).
/// Every MSR but [`PASSTHROUGH_MSRS`] exits, and every port.
fn permission_maps() -> Option<Maps> {
    let mut maps = MAPS.lock();
    if maps.is_none() {
        let msr = phys::alloc_contiguous(2, PAGE_SIZE, u64::MAX)?;
        let Some(ports) = phys::alloc_contiguous(3, PAGE_SIZE, u64::MAX) else {
            phys::free_contiguous(msr, 2);
            return None;
        };
        // SAFETY: our own contiguous pages, through the direct map.
        let (map, io) = unsafe {
            (
                core::slice::from_raw_parts_mut(phys_to_virt(msr) as *mut u8, 2 * PAGE_SIZE as usize),
                core::slice::from_raw_parts_mut(phys_to_virt(ports) as *mut u8, 3 * PAGE_SIZE as usize),
            )
        };
        map.fill(0xFF);
        for msr in PASSTHROUGH_MSRS {
            if let Some((byte, read, write)) = format::msrpm_location(msr) {
                map[byte] &= !(read | write);
            }
        }
        io.fill(0xFF);
        *maps = Some(Maps { msr, ports });
    }
    *maps
}

/// The guest's general registers, `rax` to `r15` in the order instructions
/// number them. `rax`'s and `rsp`'s live in the control block while the
/// guest runs.
type Registers = [u64; 16];

unsafe extern "sysv64" {
    /// Runs the guest of the control block at `guest` with `regs` until it
    /// exits, keeping the host's `VMSAVE` state in the page at `host`.
    fn vk_svm_run(regs: *mut Registers, guest: u64, host: u64);
}

// Called with interrupts off. `clgi` holds every interrupt, NMI included,
// back while the CPU has the guest's state, `sti` then makes `VMRUN` keep
// `IF` set for the guest's run (which with virtual interrupt masking is what
// lets the host's interrupts make it exit), and `cli` before `stgi` brings
// the host's state back with `IF` clear. A pending NMI is taken at `stgi`.
global_asm!(
    r#"
    .section .text
    .balign 16
    .globl vk_svm_run
vk_svm_run:
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov rax, cr2
    push rax
    push rdx
    push rsi
    push rdi

    clgi
    sti
    mov rax, rdx
    vmsave rax
    mov rax, rsi
    vmload rax

    mov rcx, [rdi + 8]
    mov rdx, [rdi + 16]
    mov rbx, [rdi + 24]
    mov rbp, [rdi + 40]
    mov rsi, [rdi + 48]
    mov r8, [rdi + 64]
    mov r9, [rdi + 72]
    mov r10, [rdi + 80]
    mov r11, [rdi + 88]
    mov r12, [rdi + 96]
    mov r13, [rdi + 104]
    mov r14, [rdi + 112]
    mov r15, [rdi + 120]
    mov rdi, [rdi + 56]

    vmrun rax

    // rax and rsp are the host's again, the rest the guest's.
    push rdi
    mov rdi, [rsp + 8]
    mov [rdi + 8], rcx
    mov [rdi + 16], rdx
    mov [rdi + 24], rbx
    mov [rdi + 40], rbp
    mov [rdi + 48], rsi
    mov [rdi + 64], r8
    mov [rdi + 72], r9
    mov [rdi + 80], r10
    mov [rdi + 88], r11
    mov [rdi + 96], r12
    mov [rdi + 104], r13
    mov [rdi + 112], r14
    mov [rdi + 120], r15
    pop rax
    mov [rdi + 56], rax

    add rsp, 8
    pop rax
    vmsave rax
    pop rax
    vmload rax
    pop rax
    mov cr2, rax
    cli
    stgi

    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    ret
"#
);

/// Where the guest is in handling an NMI: SVM keeps no record of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Nmi {
    /// It takes NMIs.
    Open,
    /// It was given one: the next waits for its `iret`.
    Masked,
    /// The `iret` at this address is about to run.
    Returning(u64),
}

/// What only the thread running the virtual processor touches.
struct Context {
    vmcb: VmcbPage,
    /// Where `VMSAVE` keeps the host's state.
    host: VmcbPage,
    regs: Registers,
    /// The host's `TSC_AUX` is away and the guest's in the processor.
    loaded: bool,
    /// The CPU the virtual processor last ran on, and the generation of the
    /// guests' tables then.
    last_cpu: Option<u32>,
    generation: u64,
    awaiting: Awaiting,
    nmi: Nmi,
    fpu: FpuArea,
    xcr0: u64,
    /// `TSC_AUX`: the guest's while it is away, the host's while it runs.
    tsc_aux: u64,
    /// Debug registers DR0-DR3, DR6 and DR7, which the guest may set and
    /// read but which do nothing.
    dr: [u64; 8],
    mtrr_def_type: u64,
    /// What the guest wrote of `CR0`'s bits that turn the cache off, which
    /// the processor's `CR0` never has ([`set_cr0`]).
    cr0_cache: u64,
}

pub(super) struct Vcpu {
    /// The façade's: who owns this CPU's translations of an ASID.
    koid: u64,
    guest: Arc<Guest>,
    /// The local APIC id.
    id: u32,
    asid: u32,
    /// A thread runs the virtual processor.
    running: AtomicBool,
    /// The CPU (its id + 1) the virtual processor is in guest mode on; 0
    /// if none.
    in_guest: AtomicU32,
    shared: SpinLock<Shared>,
    ctx: UnsafeCell<Context>,
}

// SAFETY: `ctx` is only reached by the thread that holds `running`;
// `shared` is behind a lock.
unsafe impl Sync for Vcpu {}
// SAFETY: as above.
unsafe impl Send for Vcpu {}

fn capabilities() -> Result<&'static Caps, Error> {
    svm::caps().map_err(|_| Error::NotSupported)
}

impl Vcpu {
    pub fn new(guest: Arc<Guest>, id: u32, koid: u64, state: VcpuState) -> Result<Vcpu, Error> {
        capabilities()?;
        let maps = permission_maps().ok_or(Error::NoMemory)?;
        let fpu = FpuArea::new().ok_or(Error::NoMemory)?;
        let asid = svm::next_asid();
        let mut vmcb = VmcbPage::new().ok_or(Error::NoMemory)?;
        let host = VmcbPage::new().ok_or(Error::NoMemory)?;
        let tables = guest.tables().pointer();

        let c = &mut vmcb.control;
        // CR8 is the local APIC's task priority.
        c.intercept_cr_read = 1 << 8;
        c.intercept_cr_write = 1 << 8;
        c.intercept_dr_read = 0xFFFF;
        c.intercept_dr_write = 0xFFFF;
        c.intercept_exceptions = 1 << UD;
        c.intercept_misc1 = misc1::INTR
            | misc1::NMI
            | misc1::CR0_SEL_WRITE
            | misc1::RDPMC
            | misc1::CPUID
            | misc1::INVD
            | misc1::HLT
            | misc1::INVLPGA
            | misc1::IOIO_PROT
            | misc1::MSR_PROT
            | misc1::SHUTDOWN;
        c.intercept_misc2 = misc2::VMRUN
            | misc2::VMMCALL
            | misc2::VMLOAD
            | misc2::VMSAVE
            | misc2::STGI
            | misc2::CLGI
            | misc2::SKINIT
            | misc2::WBINVD
            | misc2::MONITOR
            | misc2::MWAIT
            | misc2::XSETBV
            | misc2::RDPRU;
        c.iopm_base = maps.ports;
        c.msrpm_base = maps.msr;
        c.asid = asid;
        c.np_enable = 1;
        c.n_cr3 = tables;
        c.int_ctl = int_ctl::V_INTR_MASKING;

        let s = &mut vmcb.save;
        for (to, from) in [
            (&mut s.es, state.es),
            (&mut s.cs, state.cs),
            (&mut s.ss, state.ss),
            (&mut s.ds, state.ds),
            (&mut s.fs, state.fs),
            (&mut s.gs, state.gs),
            (&mut s.ldtr, state.ldtr),
            (&mut s.tr, state.tr),
        ] {
            to.selector = from.selector;
            to.attributes = format::attributes_from_access(from.access);
            to.limit = from.limit;
            to.base = from.base;
        }
        s.gdtr.base = state.gdt_base;
        s.gdtr.limit = state.gdt_limit;
        s.idtr.base = state.idt_base;
        s.idtr.limit = state.idt_limit;
        s.cpl = if state.cr0 & CR0_PE == 0 { 0 } else { (state.cs.selector & 3) as u8 };
        // `VMRUN` wants SVME on in the guest's EFER; the guest does not see
        // it.
        s.efer = state.efer | EFER_SVME;
        s.cr2 = state.cr2;
        s.cr3 = state.cr3;
        s.cr4 = state.cr4;
        s.dr6 = 0xFFFF_0FF0;
        s.dr7 = 0x400;
        s.rflags = state.rflags | 2;
        s.rip = state.rip;
        s.g_pat = PAT_DEFAULT;
        let cr0_cache = set_cr0(&mut vmcb, state.cr0);

        Ok(Vcpu {
            koid,
            guest,
            id,
            asid,
            running: AtomicBool::new(false),
            in_guest: AtomicU32::new(0),
            shared: SpinLock::new(Shared::new(id)),
            ctx: UnsafeCell::new(Context {
                vmcb,
                host,
                regs: state.gprs,
                loaded: false,
                last_cpu: None,
                generation: 0,
                awaiting: Awaiting::Nothing,
                nmi: Nmi::Open,
                fpu,
                xcr0: cpu::features().xcr0,
                tsc_aux: 0,
                dr: [0, 0, 0, 0, 0, 0, 0xFFFF_0FF0, 0x400],
                mtrr_def_type: MTRR_DEF_TYPE,
                cr0_cache,
            }),
        })
    }

    /// Raises interrupt `vector` at the virtual processor's local APIC.
    pub fn interrupt(&self, vector: u8) {
        self.shared.lock().lapic.request(vector);
        self.kick();
    }

    /// Raises level-triggered interrupt `vector` for `line`, which the
    /// guest's end-of-interrupt ends ([`Interrupt::end_of_level`]).
    pub fn interrupt_level(&self, vector: u8, line: &Arc<Interrupt>) {
        let mut shared = self.shared.lock();
        shared.lapic.request_level(vector);
        shared.level[vector as usize] = Some(Arc::downgrade(line));
        drop(shared);
        self.kick();
    }

    /// Makes the virtual processor look at its interrupts: wakes it if it
    /// is halted, makes its CPU leave the guest if it is in it.
    pub fn kick(&self) {
        if let Some(t) = self.shared.lock().halted.clone() {
            scheduler::wake(&t, WakeReason::Signaled);
        }
        let on = self.in_guest.load(Ordering::Acquire);
        if on != 0 && on - 1 != percpu::cpu_id_or_boot() {
            apic::send_ipi(percpu::get(on as usize - 1).apic_id, idt::KICK_VECTOR as u32);
        }
    }

    /// The registers, while no thread runs the virtual processor.
    pub fn read_state(&self) -> Result<VcpuState, Error> {
        if self.running.swap(true, Ordering::AcqRel) {
            return Err(Error::Busy);
        }
        // SAFETY: `running` gives this thread the context.
        let ctx = unsafe { &*self.ctx.get() };
        let s = &ctx.vmcb.save;
        let segment = |from: &super::vmcb::Segment| VcpuSegment {
            base: from.base,
            limit: from.limit,
            access: format::access_from_attributes(from.attributes),
            selector: from.selector,
            _reserved: [0; 3],
        };
        let state = VcpuState {
            gprs: ctx.regs,
            rip: s.rip,
            rflags: s.rflags,
            cr0: s.cr0 | ctx.cr0_cache,
            cr2: s.cr2,
            cr3: s.cr3,
            cr4: s.cr4,
            efer: s.efer & !EFER_SVME,
            cs: segment(&s.cs),
            ds: segment(&s.ds),
            es: segment(&s.es),
            fs: segment(&s.fs),
            gs: segment(&s.gs),
            ss: segment(&s.ss),
            tr: segment(&s.tr),
            ldtr: segment(&s.ldtr),
            gdt_base: s.gdtr.base,
            idt_base: s.idtr.base,
            gdt_limit: s.gdtr.limit,
            idt_limit: s.idtr.limit,
        };
        self.running.store(false, Ordering::Release);
        Ok(state)
    }

    /// Runs the virtual processor until it needs the monitor; `exit`
    /// brings the monitor's answer to the last exit, and takes the next.
    pub fn run(&self, exit: &mut VcpuExit) -> Result<(), Error> {
        if self.running.swap(true, Ordering::AcqRel) {
            return Err(Error::Busy);
        }
        // SAFETY: `running` gives this thread the context.
        let ctx = unsafe { &mut *self.ctx.get() };
        self.answer(ctx, exit);
        let result = self.load(ctx).and_then(|_| self.run_loop(ctx, exit));
        self.put(ctx);
        self.running.store(false, Ordering::Release);
        result
    }

    /// Gives the guest the monitor's answer to the last exit.
    fn answer(&self, ctx: &mut Context, exit: &VcpuExit) {
        match ctx.awaiting {
            Awaiting::Nothing => {}
            Awaiting::HypercallResult => ctx.regs[0] = exit.data[0],
            Awaiting::PortRead(size) => {
                let rax = &mut ctx.regs[0];
                *rax = match size {
                    1 => (*rax & !0xFF) | (exit.data[3] & 0xFF),
                    2 => (*rax & !0xFFFF) | (exit.data[3] & 0xFFFF),
                    // A 32-bit result clears the upper half, as on hardware.
                    _ => exit.data[3] & 0xFFFF_FFFF,
                };
            }
        }
        ctx.awaiting = Awaiting::Nothing;
    }

    /// Turns SVM on here if the thread came to a CPU that has it off, and
    /// swaps the guest's FPU and `TSC_AUX` in.
    fn load(&self, ctx: &mut Context) -> Result<(), Error> {
        svm::enable_here().map_err(|_| Error::NotSupported)?;
        // SAFETY: the running thread's own context.
        unsafe { (*scheduler::current().ctx_ptr()).save_fpu() };
        ctx.fpu.restore();
        let host = rdmsr(MSR_TSC_AUX);
        // SAFETY: the guest's value, which only its `rdtscp` and `rdpid`
        // and user mode read; the host's is given back in `put`.
        unsafe { wrmsr(MSR_TSC_AUX, ctx.tsc_aux) };
        ctx.tsc_aux = host;
        ctx.loaded = true;
        Ok(())
    }

    /// Gives the host its FPU and `TSC_AUX` back (if `load` swapped them).
    fn put(&self, ctx: &mut Context) {
        if core::mem::replace(&mut ctx.loaded, false) {
            let guest = rdmsr(MSR_TSC_AUX);
            // SAFETY: the host's own value, taken in `load`.
            unsafe { wrmsr(MSR_TSC_AUX, ctx.tsc_aux) };
            ctx.tsc_aux = guest;
            ctx.fpu.save();
            // SAFETY: the running thread's own context.
            unsafe { (*scheduler::current().ctx_ptr()).restore_fpu() };
        }
    }

    /// Has `VMRUN` on `cpu` forget what translations of the guest's it must.
    fn flush_stale(&self, ctx: &mut Context, caps: &Caps, cpu: u32) {
        let generation = svm::generation();
        let shared = svm::claim_asid(cpu, self.asid, self.koid);
        let stale = shared || ctx.last_cpu != Some(cpu) || ctx.generation != generation;
        ctx.vmcb.control.tlb_control = match (stale, caps.flush_by_asid) {
            (false, _) => tlb::NOTHING,
            (true, true) => tlb::ASID,
            (true, false) => tlb::ALL,
        };
        ctx.last_cpu = Some(cpu);
        ctx.generation = generation;
    }

    fn run_loop(&self, ctx: &mut Context, exit: &mut VcpuExit) -> Result<(), Error> {
        let caps = capabilities()?;
        let host_xcr0 = cpu::features().xcr0;
        loop {
            let thread = scheduler::current();
            if thread.kill_pending.load(Ordering::Acquire) {
                return Err(Error::Canceled);
            }
            if scheduler::need_resched() {
                self.put(ctx);
                scheduler::schedule();
                self.load(ctx)?;
                continue;
            }
            drop(thread);
            let now = cpu::rdtsc();
            self.shared.lock().lapic.expire_timer(now);
            self.inject(ctx);
            let cpu = percpu::cpu_id_or_boot();
            self.flush_stale(ctx, caps, cpu);
            ctx.vmcb.save.rax = ctx.regs[0];
            ctx.vmcb.save.rsp = ctx.regs[RSP];
            if ctx.xcr0 != host_xcr0 {
                // SAFETY: a value `xsetbv` checked against the host's.
                unsafe { vmx::xsetbv(ctx.xcr0) };
            }
            // Brings the guest back for its own timer, once that has an
            // interrupt for it: a guest that came back for one it cannot
            // take, whose time has always come, would never run an
            // instruction.
            let deadline = self.shared.lock().lapic.timer_wakes_at();
            let armed = deadline.is_some_and(timer::arm_for_guest);
            self.in_guest.store(cpu + 1, Ordering::Release);
            bkl::release();
            // SAFETY: interrupts are off; SVM is on here; the control block
            // is complete, the registers are `ctx.regs`, and both pages are
            // this virtual processor's.
            unsafe { vk_svm_run(&mut ctx.regs, ctx.vmcb.address(), ctx.host.address()) };
            self.in_guest.store(0, Ordering::Release);
            if ctx.xcr0 != host_xcr0 {
                // SAFETY: the host's own value.
                unsafe { vmx::xsetbv(host_xcr0) };
            }
            if armed {
                timer::restore();
            }
            let why = ctx.vmcb.control.exit_code;
            // The host's interrupts are taken whatever made the guest exit:
            // one that waits would make the next entry exit at once.
            if why != code::INVALID {
                cpu::take_pending_interrupts();
            }
            bkl::acquire();
            ctx.regs[0] = ctx.vmcb.save.rax;
            ctx.regs[RSP] = ctx.vmcb.save.rsp;
            if why == code::INVALID {
                // The processor refused the control block.
                let s = &ctx.vmcb.save;
                crate::kwarn!(
                    "svm: VMRUN refused efer {:#x}, cr0 {:#x}, cr3 {:#x}, cr4 {:#x}",
                    s.efer,
                    s.cr0,
                    s.cr3,
                    s.cr4
                );
                self.fail(ctx, exit);
                return Ok(());
            }
            // An event whose delivery the exit interrupted is delivered
            // again; any other that was injected has been.
            let interrupted = ctx.vmcb.control.exit_int_info;
            // Not a software interrupt without the next `rip` saved: the
            // guest would be pushed the address of its `int` again. Only the
            // bits `EVENTINJ` defines are kept.
            let reinject = interrupted & EVENT_VALID != 0 && (caps.nrip_save || ((interrupted >> 8) & 7) != 4);
            ctx.vmcb.control.event_inj = if reinject { interrupted & 0xFFFF_FFFF_8000_0FFF } else { 0 };
            match self.handle_exit(ctx, caps, exit)? {
                Next::Resume => {}
                Next::Monitor => return Ok(()),
            }
        }
    }

    /// The exit failed the guest: the monitor learns why.
    fn fail(&self, ctx: &Context, exit: &mut VcpuExit) {
        let c = &ctx.vmcb.control;
        let (why, detail, more, rip) = (c.exit_code, c.exit_info1, c.exit_info2, ctx.vmcb.save.rip);
        crate::kwarn!("vcpu {}: exit {:#x} ({:#x}, {:#x}) at rip {:#x}", self.id, why, detail, more, rip);
        *exit = VcpuExit { reason: vcpu_exit::FAILED, _reserved: 0, data: [why, detail, rip, 0, 0, 0, 0] };
    }

    /// Delivers the NMI or the interrupt the guest can take now, if no
    /// event is on its way already, and asks to come back once the guest
    /// can take the next.
    fn inject(&self, ctx: &mut Context) {
        if let Nmi::Returning(iret) = ctx.nmi
            && ctx.vmcb.save.rip != iret
        {
            ctx.nmi = Nmi::Open;
        }
        let mut s = self.shared.lock();
        let busy = ctx.vmcb.control.event_inj & EVENT_VALID != 0;
        let shadow = ctx.vmcb.control.interrupt_shadow & INTERRUPT_SHADOW != 0;
        if !busy {
            if s.nmi && !shadow && ctx.nmi == Nmi::Open {
                s.nmi = false;
                ctx.vmcb.control.event_inj = EVENT_VALID | TYPE_NMI | 2;
                ctx.vmcb.control.intercept_misc1 |= misc1::IRET;
                ctx.nmi = Nmi::Masked;
            } else if s.lapic.pending().is_some()
                && ctx.vmcb.save.rflags & RFLAGS_IF != 0
                && !shadow
                && let Some(v) = s.lapic.acknowledge()
            {
                ctx.vmcb.control.event_inj = EVENT_VALID | TYPE_EXTERNAL | v as u64;
            }
        }
        // One more waits: come back once the guest takes interrupts again
        // (a masked NMI's `iret` exits by itself). Not for an NMI behind an
        // `iret` about to run with interrupts on: the window would open
        // before the `iret` does, again and again.
        let nmi_waits = s.nmi
            && match ctx.nmi {
                Nmi::Open => true,
                Nmi::Masked => false,
                Nmi::Returning(_) => ctx.vmcb.save.rflags & RFLAGS_IF == 0,
            };
        let window = s.lapic.pending().is_some() || nmi_waits;
        drop(s);
        let c = &mut ctx.vmcb.control;
        c.int_vector = 0;
        if window {
            // The virtual interrupt is never taken: taking it is what is
            // intercepted.
            c.intercept_misc1 |= misc1::VINTR;
            c.int_ctl = int_ctl::V_INTR_MASKING | int_ctl::V_IRQ | int_ctl::V_IGN_TPR;
        } else {
            c.intercept_misc1 &= !misc1::VINTR;
            c.int_ctl = int_ctl::V_INTR_MASKING;
        }
    }

    /// The instruction at the guest's `rip`, read through its page tables
    /// (64-bit mode's, which every guest here has). The processor's decode
    /// assists give the bytes only for page faults.
    fn instruction(&self, ctx: &Context) -> Option<Instruction> {
        let s = &ctx.vmcb.save;
        if s.efer & EFER_LMA == 0 {
            return None;
        }
        let long = s.cs.attributes & CS_LONG != 0;
        let linear = if long { s.rip } else { s.cs.base.wrapping_add(s.rip) & 0xFFFF_FFFF };
        let tables = self.guest.tables();
        // Only RAM is in the direct map: not every page mapped to the guest.
        let ram = |gpa: u64| tables.lookup(gpa).filter(|&hpa| phys::overlaps_ram(hpa & !(PAGE_SIZE - 1), PAGE_SIZE));
        let read = |gpa: u64| {
            let at = ram(gpa)?;
            // SAFETY: a mapped page of the guest's in RAM, which stays while
            // the BKL is held; the guest's other processors may change it.
            Some(unsafe { core::ptr::read_volatile(phys_to_virt(at) as *const u64) })
        };
        let mut bytes = [0u8; format::MAX_INSTRUCTION];
        let mut n = 0;
        while n < bytes.len() {
            let at = linear.wrapping_add(n as u64);
            let Some(hpa) = format::translate(s.cr3, at, read).and_then(ram) else {
                break;
            };
            let in_page = (PAGE_SIZE - (at & (PAGE_SIZE - 1))) as usize;
            for i in 0..in_page.min(bytes.len() - n) {
                // SAFETY: as above, within the page.
                bytes[n] = unsafe { core::ptr::read_volatile((phys_to_virt(hpa) as *const u8).add(i)) };
                n += 1;
            }
        }
        format::decode(&bytes[..n], long)
    }

    /// Moves the guest past the instruction that exited; an interrupt shadow
    /// it was in (after `sti` or `mov ss`) ends with it. `false`: where the
    /// next one is cannot be told.
    #[must_use]
    fn skip(&self, ctx: &mut Context, caps: &Caps) -> bool {
        let saved = if caps.nrip_save { ctx.vmcb.control.next_rip } else { 0 };
        let next = if saved != 0 {
            saved
        } else {
            let Some(i) = self.instruction(ctx) else { return false };
            ctx.vmcb.save.rip.wrapping_add(i.length as u64)
        };
        move_to(ctx, next);
        true
    }

    /// The general register a `mov` with a control or debug register names.
    fn named_register(&self, ctx: &Context, caps: &Caps) -> Option<usize> {
        if caps.decode_assists {
            return Some((ctx.vmcb.control.exit_info1 & 0xF) as usize);
        }
        match self.instruction(ctx)?.operation {
            Operation::MoveFromControl { gpr, .. }
            | Operation::MoveToControl { gpr, .. }
            | Operation::MoveFromDebug { gpr, .. }
            | Operation::MoveToDebug { gpr, .. } => Some(gpr as usize),
            _ => None,
        }
    }

    /// An access to `CR0` that exits: a write that changes more than `TS`
    /// and `MP` (the cache's bits, say) or, while the guest has its cache
    /// off, any read or write. Whether the guest goes on past it (`false`:
    /// it got a `#GP`); `None` for what this platform does not do (leaving
    /// protected mode or paging, and `smsw` and `lmsw` with memory).
    fn cr0_access(&self, ctx: &mut Context, caps: &Caps) -> Option<bool> {
        let (why, info) = (ctx.vmcb.control.exit_code, ctx.vmcb.control.exit_info1);
        let operation = if caps.decode_assists && info & MOV_CR != 0 {
            let gpr = (info & 0xF) as u8;
            if why == code::CR0_READ {
                Operation::MoveFromControl { control: 0, gpr }
            } else {
                Operation::MoveToControl { control: 0, gpr }
            }
        } else {
            self.instruction(ctx)?.operation
        };
        let cr0 = ctx.vmcb.save.cr0 | ctx.cr0_cache;
        let value = match operation {
            // QEMU, where it emulates the processor, takes a read of any
            // control register for one of `CR0`.
            Operation::MoveFromControl { control, gpr } => {
                let s = &ctx.vmcb.save;
                ctx.regs[gpr as usize] = match control {
                    0 => cr0,
                    2 => s.cr2,
                    3 => s.cr3,
                    4 => s.cr4,
                    _ => return None,
                };
                return Some(true);
            }
            Operation::MoveToControl { control: 0, gpr } => ctx.regs[gpr as usize],
            Operation::Clts => cr0 & !CR0_TS,
            // The low four bits; PE cannot be cleared by it.
            Operation::Lmsw { gpr } => (cr0 & !0xE) | (ctx.regs[gpr as usize] & 0xF) | (cr0 & CR0_PE),
            _ => return None,
        };
        // As the processor refuses it.
        if value >> 32 != 0 || value & (CR0_CD | CR0_NW) == CR0_NW {
            inject_exception(ctx, 13, Some(0));
            return Some(false);
        }
        if value & (CR0_PE | CR0_PG) != CR0_PE | CR0_PG {
            return None;
        }
        ctx.cr0_cache = set_cr0(&mut ctx.vmcb, value);
        // Forget translations, as the processor does where a write of `CR0`
        // changes what they allow (`WP`): as if it came from another CPU.
        ctx.last_cpu = None;
        Some(true)
    }

    /// A hypercall: the monitor's.
    fn hypercall(&self, ctx: &mut Context, exit: &mut VcpuExit) -> Next {
        let g = &ctx.regs;
        *exit = VcpuExit { reason: vcpu_exit::HYPERCALL, _reserved: 0, data: [g[0], g[3], g[1], g[2], g[6], g[7], 0] };
        ctx.awaiting = Awaiting::HypercallResult;
        Next::Monitor
    }

    fn handle_exit(&self, ctx: &mut Context, caps: &Caps, exit: &mut VcpuExit) -> Result<Next, Error> {
        let why = ctx.vmcb.control.exit_code;
        // Whether the guest goes on past the instruction that exited.
        let mut skip = false;
        // SVM intercepts before the processor checks privilege: that check is
        // made here.
        let cpl0 = ctx.vmcb.save.cpl == 0;
        match why {
            code::MSR
            | code::HLT
            | code::VMMCALL
            | code::CR0_READ
            | code::CR0_WRITE
            | code::CR0_SEL_WRITE
            | code::CR8_READ
            | code::CR8_WRITE
            | code::DR_READ..=code::DR_WRITE_LAST
            | code::INVD
            | code::WBINVD
                if !cpl0 =>
            {
                inject_exception(ctx, 13, Some(0))
            }
            // The window is looked at again before the next entry.
            code::INTR | code::NMI | code::VINTR => {}
            code::IRET => {
                ctx.vmcb.control.intercept_misc1 &= !misc1::IRET;
                ctx.nmi = Nmi::Returning(ctx.vmcb.save.rip);
            }
            code::CPUID => {
                let (leaf, subleaf) = (ctx.regs[0] as u32, ctx.regs[1] as u32);
                let c = hv::amd64::cpuid::Context {
                    apic_id: self.id,
                    cpus: self.guest.cpus,
                    tsc_khz: (crate::time::ticks_hz() / 1000) as u32,
                    osxsave: ctx.vmcb.save.cr4 & CR4_OSXSAVE != 0,
                    xcr0: cpu::features().xcr0,
                };
                let r = hv::amd64::cpuid::guest(leaf, subleaf, &c, |l, s| {
                    let r = cpu::cpuid(l, s);
                    [r.eax, r.ebx, r.ecx, r.edx]
                });
                for (i, v) in [0, 3, 1, 2].into_iter().zip(r) {
                    ctx.regs[i] = v as u64;
                }
                skip = true;
            }
            code::MSR => {
                let msr = ctx.regs[1] as u32;
                if ctx.vmcb.control.exit_info1 == 0 {
                    match self.read_msr(ctx, msr) {
                        Some(v) => {
                            ctx.regs[0] = v & 0xFFFF_FFFF;
                            ctx.regs[2] = v >> 32;
                            skip = true;
                        }
                        None => inject_exception(ctx, 13, Some(0)),
                    }
                } else {
                    let value = (ctx.regs[2] << 32) | (ctx.regs[0] & 0xFFFF_FFFF);
                    if self.write_msr(ctx, msr, value) {
                        skip = true;
                    } else {
                        inject_exception(ctx, 13, Some(0));
                    }
                }
            }
            code::HLT => {
                if !self.skip(ctx, caps) {
                    self.fail(ctx, exit);
                    return Ok(Next::Monitor);
                }
                self.halt(ctx)?;
            }
            code::VMMCALL => {
                if !self.skip(ctx, caps) {
                    self.fail(ctx, exit);
                    return Ok(Next::Monitor);
                }
                return Ok(self.hypercall(ctx, exit));
            }
            // `vmcall`, or a `#UD` of the guest's own.
            v if v == code::EXCEPTION + UD => match self.instruction(ctx) {
                Some(Instruction { operation: Operation::Vmcall, length }) if cpl0 => {
                    let next = ctx.vmcb.save.rip.wrapping_add(length as u64);
                    move_to(ctx, next);
                    return Ok(self.hypercall(ctx, exit));
                }
                _ => inject_exception(ctx, UD as u8, None),
            },
            code::IOIO => {
                let access = format::port_access(ctx.vmcb.control.exit_info1);
                // String instructions (`ins`, `outs`) are not for this
                // platform.
                if access.string {
                    self.fail(ctx, exit);
                    return Ok(Next::Monitor);
                }
                // Where the next instruction is, with or without NRipSave.
                let next = ctx.vmcb.control.exit_info2;
                move_to(ctx, next);
                let size = access.size as u64;
                let value = if access.input { 0 } else { ctx.regs[0] & mask(size) };
                *exit = VcpuExit {
                    reason: vcpu_exit::IO,
                    _reserved: 0,
                    data: [access.port as u64, size, (!access.input) as u64, value, 0, 0, 0],
                };
                if access.input {
                    ctx.awaiting = Awaiting::PortRead(access.size);
                }
                return Ok(Next::Monitor);
            }
            code::NPF => {
                let c = &ctx.vmcb.control;
                *exit = VcpuExit {
                    reason: vcpu_exit::MEMORY,
                    _reserved: 0,
                    data: [c.exit_info2, format::fault_access(c.exit_info1), ctx.vmcb.save.rip, 0, 0, 0, 0],
                };
                return Ok(Next::Monitor);
            }
            code::SHUTDOWN => {
                *exit = VcpuExit { reason: vcpu_exit::SHUTDOWN, ..VcpuExit::default() };
                return Ok(Next::Monitor);
            }
            code::CR0_READ | code::CR0_WRITE | code::CR0_SEL_WRITE => match self.cr0_access(ctx, caps) {
                Some(past) => skip = past,
                None => {
                    self.fail(ctx, exit);
                    return Ok(Next::Monitor);
                }
            },
            // CR8 is the local APIC's task priority.
            code::CR8_READ | code::CR8_WRITE => {
                let Some(gpr) = self.named_register(ctx, caps) else {
                    self.fail(ctx, exit);
                    return Ok(Next::Monitor);
                };
                if why == code::CR8_WRITE {
                    let tpr = (ctx.regs[gpr] & 0xF) << 4;
                    let _ = self.shared.lock().lapic.write(0x808, tpr, cpu::rdtsc());
                } else {
                    let tpr = self.shared.lock().lapic.read(0x808, 0).unwrap_or(0);
                    ctx.regs[gpr] = tpr >> 4;
                }
                skip = true;
            }
            code::DR_READ..=code::DR_WRITE_LAST => {
                let write = why >= code::DR_WRITE;
                let dr = (why & 0xF) as usize;
                if dr >= ctx.dr.len() {
                    inject_exception(ctx, UD as u8, None);
                } else {
                    let Some(gpr) = self.named_register(ctx, caps) else {
                        self.fail(ctx, exit);
                        return Ok(Next::Monitor);
                    };
                    if write {
                        ctx.dr[dr] = ctx.regs[gpr];
                    } else {
                        ctx.regs[gpr] = ctx.dr[dr];
                    }
                    skip = true;
                }
            }
            code::XSETBV => {
                let value = (ctx.regs[2] << 32) | (ctx.regs[0] & 0xFFFF_FFFF);
                let host = cpu::features().xcr0;
                // x87 always; AVX needs SSE; nothing the host lacks.
                let valid = ctx.regs[1] as u32 == 0
                    && value & 1 != 0
                    && value & !host == 0
                    && (value & 4 == 0 || value & 2 != 0);
                if ctx.vmcb.save.cr4 & CR4_OSXSAVE == 0 {
                    inject_exception(ctx, UD as u8, None);
                } else if cpl0 && valid {
                    ctx.xcr0 = value;
                    skip = true;
                } else {
                    inject_exception(ctx, 13, Some(0));
                }
            }
            code::INVD | code::WBINVD => skip = true,
            code::RDPMC => inject_exception(ctx, 13, Some(0)),
            code::MWAIT
            | code::MONITOR
            | code::INVLPGA
            | code::VMRUN
            | code::VMLOAD
            | code::VMSAVE
            | code::STGI
            | code::CLGI
            | code::SKINIT
            | code::RDPRU => inject_exception(ctx, UD as u8, None),
            _ => {
                self.fail(ctx, exit);
                return Ok(Next::Monitor);
            }
        }
        if skip && !self.skip(ctx, caps) {
            self.fail(ctx, exit);
            return Ok(Next::Monitor);
        }
        Ok(Next::Resume)
    }

    /// `hlt`: waits off the CPU until the guest has an interrupt it can
    /// take (or an NMI), its timer's too.
    fn halt(&self, ctx: &mut Context) -> Result<(), Error> {
        let interrupts_on = ctx.vmcb.save.rflags & RFLAGS_IF != 0;
        loop {
            let now = cpu::rdtsc();
            let deadline = {
                let mut s = self.shared.lock();
                s.lapic.expire_timer(now);
                if s.nmi || (interrupts_on && s.lapic.pending().is_some()) {
                    return Ok(());
                }
                // A timer that cannot wake the guest is not waited for.
                s.lapic.timer_wakes_at().filter(|_| interrupts_on)
            };
            let thread = scheduler::current();
            self.put(ctx);
            self.shared.lock().halted = Some(thread);
            let woke = scheduler::block(deadline.map(crate::time::monotonic_ns_at));
            self.shared.lock().halted = None;
            self.load(ctx)?;
            if woke == WakeReason::Killed {
                return Err(Error::Canceled);
            }
        }
    }

    fn read_msr(&self, ctx: &Context, msr: u32) -> Option<u64> {
        if lapic::is_lapic_msr(msr) {
            let now = cpu::rdtsc();
            let mut s = self.shared.lock();
            // Its time may have come unseen, if it does not wake the guest.
            s.lapic.expire_timer(now);
            return s.lapic.read(msr, now);
        }
        Some(match msr {
            MSR_TSC => cpu::rdtsc(),
            MSR_APIC_BASE => APIC_BASE | if self.id == 0 { 1 << 8 } else { 0 },
            MSR_BIOS_SIGN_ID => 0,
            MSR_MTRR_CAP => MTRR_CAP,
            MSR_MTRR_DEF_TYPE => ctx.mtrr_def_type,
            // Fast strings.
            MSR_MISC_ENABLE => 1,
            MSR_DEBUGCTL => 0,
            MSR_PAT => ctx.vmcb.save.g_pat,
            cpu::MSR_EFER => ctx.vmcb.save.efer & !EFER_SVME,
            // No memory encryption or fixed MTRRs.
            MSR_AMD_SYSCFG => 0,
            MSR_AMD_HWCR => HWCR_TSC_FREQ_SEL,
            MSR_AMD_VM_CR => VM_CR_OFF,
            MSR_AMD_NB_CFG => NB_CFG_EXTENDED_CONFIG,
            MSR_AMD_DE_CFG => DE_CFG_LFENCE,
            _ => return None,
        })
    }

    /// Writes an MSR (`false`: the guest may not).
    fn write_msr(&self, ctx: &mut Context, msr: u32, value: u64) -> bool {
        if lapic::is_lapic_msr(msr) {
            let written = self.shared.lock().lapic.write(msr, value, cpu::rdtsc());
            return match written {
                lapic::Write::Done => true,
                lapic::Write::Refused => false,
                lapic::Write::Ipi(ipi) => {
                    self.send_ipi(ipi);
                    true
                }
                lapic::Write::EndOfLevel(vector) => {
                    let line = self.shared.lock().level[vector as usize].take();
                    if let Some(line) = line.and_then(|l| l.upgrade()) {
                        line.end_of_level();
                    }
                    true
                }
            };
        }
        match msr {
            // The local APIC stays enabled, in x2APIC mode.
            MSR_APIC_BASE => value & !(1 << 8) == APIC_BASE,
            MSR_MTRR_DEF_TYPE => {
                ctx.mtrr_def_type = value & 0xCFF;
                true
            }
            MSR_PAT => {
                let valid = format::pat_is_valid(value);
                if valid {
                    ctx.vmcb.save.g_pat = value;
                }
                valid
            }
            // Nothing to change: the TSC is the host's, there is no
            // microcode to update, debug controls stay off, and the
            // processor's settings stay the host's.
            MSR_TSC | MSR_BIOS_SIGN_ID | MSR_MISC_ENABLE => true,
            MSR_AMD_HWCR | MSR_AMD_NB_CFG | MSR_AMD_DE_CFG => true,
            MSR_DEBUGCTL => value == 0,
            cpu::MSR_EFER => {
                let current = ctx.vmcb.save.efer;
                // System calls and no-execute may change; long mode may not,
                // nor SVM be turned on.
                if value & !(EFER_SCE | EFER_LME | EFER_LMA | EFER_NXE) != 0
                    || (value ^ current) & (EFER_LME | EFER_LMA) != 0
                {
                    return false;
                }
                ctx.vmcb.save.efer = value | EFER_SVME;
                true
            }
            _ => false,
        }
    }

    /// Delivers an inter-processor interrupt to the guest's processors it
    /// names.
    fn send_ipi(&self, ipi: Ipi) {
        for v in self.guest.vcpus() {
            let Some(other) = v.svm() else { continue };
            let me = v.id == self.id;
            let mut s = other.shared.lock();
            if !s.lapic.is_destination(ipi.destination, me) {
                continue;
            }
            match ipi.delivery {
                Delivery::Fixed(vector) => s.lapic.request(vector),
                Delivery::Nmi => s.nmi = true,
                // Processors start through the platform's hypercall.
                Delivery::Unsupported(_) => continue,
            }
            drop(s);
            if !me {
                other.kick();
            }
        }
    }
}

/// Gives the guest the `CR0` it wrote, `value`, and returns what of it the
/// processor does not have: its cache stays on. While the guest wrote
/// otherwise, every access to `CR0` exits, so that it reads what it wrote.
fn set_cr0(vmcb: &mut Vmcb, value: u64) -> u64 {
    vmcb.save.cr0 = control::cr0(value, CR0_ET, u32::MAX.into());
    let cache = value & control::cr0_mask(0);
    let every = u16::from(cache != 0);
    let c = &mut vmcb.control;
    c.intercept_cr_read = c.intercept_cr_read & !1 | every;
    c.intercept_cr_write = c.intercept_cr_write & !1 | every;
    cache
}

/// Moves the guest to `rip`, past the instruction that exited.
fn move_to(ctx: &mut Context, rip: u64) {
    ctx.vmcb.save.rip = rip;
    ctx.vmcb.control.interrupt_shadow &= !INTERRUPT_SHADOW;
}

/// Raises exception `vector` in the guest at its next entry.
fn inject_exception(ctx: &mut Context, vector: u8, error_code: Option<u32>) {
    let mut event = EVENT_VALID | TYPE_HARDWARE_EXCEPTION | vector as u64;
    if let Some(e) = error_code {
        event |= EVENT_ERROR_CODE | ((e as u64) << 32);
    }
    ctx.vmcb.control.event_inj = event;
}
