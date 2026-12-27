// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! CPU identification, model-specific registers, control registers and
//! per-CPU feature initialisation.

use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub(in crate::architecture) const MSR_EFER: u32 = 0xC000_0080;
pub(in crate::architecture) const MSR_STAR: u32 = 0xC000_0081;
pub(in crate::architecture) const MSR_LSTAR: u32 = 0xC000_0082;
pub(in crate::architecture) const MSR_SFMASK: u32 = 0xC000_0084;
pub(in crate::architecture) const MSR_FS_BASE: u32 = 0xC000_0100;
pub(in crate::architecture) const MSR_GS_BASE: u32 = 0xC000_0101;
pub(in crate::architecture) const MSR_KERNEL_GS_BASE: u32 = 0xC000_0102;
pub(in crate::architecture) const MSR_APIC_BASE: u32 = 0x1B;
pub(in crate::architecture) const MSR_PAT: u32 = 0x277;
pub(in crate::architecture) const MSR_TSC_DEADLINE: u32 = 0x6E0;
/// `IA32_TSC_ADJUST`: this processor's offset of the TSC from the clock all
/// processors share (writing the TSC moves it).
pub(in crate::architecture) const MSR_TSC_ADJUST: u32 = 0x3B;
/// Cycles at the base frequency and at the actual one, while running.
pub(in crate::architecture) const MSR_MPERF: u32 = 0xE7;
pub(in crate::architecture) const MSR_APERF: u32 = 0xE8;
/// Hardware P-states (`IA32_PM_ENABLE`, `IA32_HWP_CAPABILITIES`,
/// `IA32_HWP_REQUEST`).
pub(in crate::architecture) const MSR_PM_ENABLE: u32 = 0x770;
pub(in crate::architecture) const MSR_HWP_CAPABILITIES: u32 = 0x771;
pub(in crate::architecture) const MSR_HWP_REQUEST: u32 = 0x774;
/// AMD's decode configuration (`DE_CFG`), whose bit 1 makes `LFENCE`
/// dispatch serialising: no later instruction starts before it completes.
const MSR_AMD_DE_CFG: u32 = 0xC001_1029;
const DE_CFG_LFENCE_SERIALISING: u64 = 1 << 1;

#[inline]
pub(in crate::architecture) fn rdmsr(msr: u32) -> u64 {
    let (lo, hi): (u32, u32);
    // SAFETY: reading MSRs is side-effect free for the MSRs this kernel uses.
    unsafe { asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags)) };
    (hi as u64) << 32 | lo as u64
}

/// A barrier to the compiler: what an MSR starts (an IPI, a timer) may
/// read memory written before.
///
/// # Safety
/// Writing MSRs changes fundamental CPU behaviour.
#[inline]
pub(in crate::architecture) unsafe fn wrmsr(msr: u32, value: u64) {
    // SAFETY: forwarded to the caller.
    unsafe {
        asm!("wrmsr", in("ecx") msr, in("eax") value as u32, in("edx") (value >> 32) as u32, options(nostack, preserves_flags))
    };
}

/// Result of a CPUID query.
#[derive(Debug, Clone, Copy)]
pub(in crate::architecture) struct CpuidResult {
    pub eax: u32,
    pub ebx: u32,
    pub ecx: u32,
    pub edx: u32,
}

#[inline]
pub(in crate::architecture) fn cpuid(leaf: u32, subleaf: u32) -> CpuidResult {
    let r = core::arch::x86_64::__cpuid_count(leaf, subleaf);
    CpuidResult { eax: r.eax, ebx: r.ebx, ecx: r.ecx, edx: r.edx }
}

#[inline]
pub(in crate::architecture) fn rdtsc() -> u64 {
    // SAFETY: RDTSC is always available on x86-64.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// The TSC, read once every earlier instruction has completed (LFENCE): it
/// orders with the memory accesses around it.
#[inline]
pub(in crate::architecture) fn rdtsc_ordered() -> u64 {
    // SAFETY: LFENCE and RDTSC are always available on x86-64.
    unsafe {
        core::arch::x86_64::_mm_lfence();
        core::arch::x86_64::_rdtsc()
    }
}

#[inline]
pub(in crate::architecture) fn read_cr2() -> u64 {
    let v: u64;
    // SAFETY: reading CR2 has no side effects.
    unsafe { asm!("mov {}, cr2", out(reg) v, options(nomem, nostack, preserves_flags)) };
    v
}

#[inline]
pub(in crate::architecture) fn read_cr3() -> u64 {
    let v: u64;
    // SAFETY: reading CR3 has no side effects.
    unsafe { asm!("mov {}, cr3", out(reg) v, options(nomem, nostack, preserves_flags)) };
    v
}

/// # Safety
/// `pml4` must be a valid top-level page table that maps the running code.
#[inline]
pub(in crate::architecture) unsafe fn write_cr3(pml4: u64) {
    // SAFETY: forwarded to the caller.
    unsafe { asm!("mov cr3, {}", in(reg) pml4, options(nostack, preserves_flags)) };
}

#[inline]
pub(in crate::architecture) fn invlpg(addr: u64) {
    // SAFETY: invalidating a TLB entry is always safe.
    unsafe { asm!("invlpg [{}]", in(reg) addr, options(nostack, preserves_flags)) };
}

/// Flushes all non-global TLB entries.
#[inline]
pub(in crate::architecture) fn flush_tlb() {
    // SAFETY: reloading CR3 with its current value only flushes the TLB.
    unsafe { write_cr3(read_cr3()) };
}

#[inline]
pub(in crate::architecture) fn halt() {
    // SAFETY: HLT waits for the next interrupt.
    unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) };
}

/// Waits for an interrupt: enables interrupts and halts atomically (no
/// wake-up can be lost between the two instructions), then disables
/// interrupts again. The interrupts' handlers change memory meanwhile: a
/// barrier to the compiler.
#[inline]
pub fn wait_for_interrupt() {
    // SAFETY: STI's one-instruction interrupt shadow makes STI;HLT atomic.
    unsafe { asm!("sti", "hlt", "cli", options(nostack)) };
}

/// Takes the interrupts that are pending (enables interrupts for one
/// instruction), then disables them again; their handlers change memory: a
/// barrier to the compiler.
#[inline]
pub fn take_pending_interrupts() {
    // SAFETY: STI's shadow covers the NOP; pending interrupts are taken at
    // the NOP's boundary and their handlers return here.
    unsafe { asm!("sti", "nop", "cli", options(nostack)) };
}

/// A barrier to the compiler: what follows stays where interrupts are off.
#[inline]
pub fn disable_interrupts() {
    // SAFETY: masking interrupts is always safe.
    unsafe { asm!("cli", options(nostack)) };
}

#[inline]
pub fn interrupts_enabled() -> bool {
    let flags: u64;
    // SAFETY: reading RFLAGS has no side effects.
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(nomem, preserves_flags)) };
    flags & (1 << 9) != 0
}

/// Halts this CPU forever.
pub fn halt_forever() -> ! {
    loop {
        disable_interrupts();
        halt();
    }
}

/// CPU features detected on the bootstrap processor.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::architecture) struct Features {
    pub xsave: bool,
    pub avx: bool,
    pub smep: bool,
    pub smap: bool,
    pub fsgsbase: bool,
    pub x2apic: bool,
    pub tsc_deadline: bool,
    pub invariant_tsc: bool,
    pub rdrand: bool,
    pub rdseed: bool,
    pub page_1g: bool,
    pub pat: bool,
    pub umip: bool,
    pub tsc_adjust: bool,
    /// The APERF/MPERF cycle counters; hardware P-states, and their energy
    /// performance preference.
    pub aperf_mperf: bool,
    pub hwp: bool,
    pub hwp_epp: bool,
    /// An AMD processor, not under a hypervisor, on which the kernel makes
    /// `LFENCE` serialising (`DE_CFG`).
    pub amd_lfence_serializing: bool,
    /// Size of the XSAVE area for the features we enable.
    pub xsave_size: u32,
    /// XCR0 value we program.
    pub xcr0: u64,
}

static FEATURES_READY: AtomicBool = AtomicBool::new(false);
static mut FEATURES: Features = Features {
    xsave: false,
    avx: false,
    smep: false,
    smap: false,
    fsgsbase: false,
    x2apic: false,
    tsc_deadline: false,
    invariant_tsc: false,
    rdrand: false,
    rdseed: false,
    page_1g: false,
    pat: false,
    umip: false,
    tsc_adjust: false,
    aperf_mperf: false,
    hwp: false,
    hwp_epp: false,
    amd_lfence_serializing: false,
    xsave_size: 512,
    xcr0: 0,
};

/// Logs the features [`detect_features`] found.
pub fn report() {
    let f = features();
    crate::kinfo!(
        "cpu: xsave={} avx={} x2apic={} tsc-deadline={} invariant-tsc={} smep={} smap={} 1g-pages={}",
        f.xsave,
        f.avx,
        f.x2apic,
        f.tsc_deadline,
        f.invariant_tsc,
        f.smep,
        f.smap,
        f.page_1g
    );
}

/// Returns the features detected by [`detect_features`].
pub(in crate::architecture) fn features() -> Features {
    debug_assert!(FEATURES_READY.load(Ordering::Acquire));
    // SAFETY: written once during early boot before any reader exists.
    unsafe { *core::ptr::addr_of!(FEATURES) }
}

/// Probes CPUID once on the bootstrap processor.
pub(in crate::architecture) fn detect_features() -> Features {
    let id = cpuid(0, 0);
    let max = id.eax;
    let amd = id.ebx == u32::from_le_bytes(*b"Auth")
        && id.edx == u32::from_le_bytes(*b"enti")
        && id.ecx == u32::from_le_bytes(*b"cAMD");
    let l1 = cpuid(1, 0);
    let base_family = (l1.eax >> 8) & 0xF;
    let family = if base_family == 0xF { base_family + ((l1.eax >> 20) & 0xFF) } else { base_family };
    let hypervisor = l1.ecx & (1 << 31) != 0;
    let l6 = if max >= 6 { cpuid(6, 0) } else { CpuidResult { eax: 0, ebx: 0, ecx: 0, edx: 0 } };
    let l7 = cpuid(7, 0);
    let ext = cpuid(0x8000_0001, 0);
    let max_ext = cpuid(0x8000_0000, 0).eax;
    let mut f = Features {
        xsave: l1.ecx & (1 << 26) != 0,
        avx: l1.ecx & (1 << 28) != 0,
        smep: l7.ebx & (1 << 7) != 0,
        smap: l7.ebx & (1 << 20) != 0,
        fsgsbase: l7.ebx & (1 << 0) != 0,
        x2apic: l1.ecx & (1 << 21) != 0,
        tsc_deadline: l1.ecx & (1 << 24) != 0,
        invariant_tsc: max_ext >= 0x8000_0007 && cpuid(0x8000_0007, 0).edx & (1 << 8) != 0,
        rdrand: l1.ecx & (1 << 30) != 0,
        rdseed: l7.ebx & (1 << 18) != 0,
        page_1g: ext.edx & (1 << 26) != 0,
        pat: l1.edx & (1 << 16) != 0,
        umip: l7.ecx & (1 << 2) != 0,
        // A processor's TSC and speed are the host's business under a
        // hypervisor, which may well report these without them.
        tsc_adjust: !hypervisor && l7.ebx & (1 << 1) != 0,
        aperf_mperf: !hypervisor && l6.ecx & (1 << 0) != 0,
        hwp: !hypervisor && l6.eax & (1 << 7) != 0,
        hwp_epp: !hypervisor && l6.eax & (1 << 10) != 0,
        // `DE_CFG` is there from family 10h on, but for family 11h, whose
        // `LFENCE` is serialising as it is. A hypervisor may refuse it.
        amd_lfence_serializing: !hypervisor && amd && family >= 0x10 && family != 0x11,
        xsave_size: 512,
        xcr0: 0,
    };
    if f.xsave {
        // x87 | SSE, plus AVX state when available.
        let supported = {
            let r = cpuid(0xD, 0);
            (r.edx as u64) << 32 | r.eax as u64
        };
        f.xcr0 = 0b11 | if f.avx && supported & 0b100 != 0 { 0b100 } else { 0 };
        // ECX: size needed for every supported component (an upper bound
        // for whatever subset we enable).
        f.xsave_size = cpuid(0xD, 0).ecx.max(576);
    }
    // SAFETY: single writer during early boot.
    unsafe { *core::ptr::addr_of_mut!(FEATURES) = f };
    FEATURES_READY.store(true, Ordering::Release);
    f
}

/// Processors that found their caches off (`CR0.CD`) when they started, and
/// turned them on.
pub(in crate::architecture) static CACHES_WERE_OFF: AtomicU32 = AtomicU32::new(0);

const CR0_NW: u64 = 1 << 29;
const CR0_CD: u64 = 1 << 30;

/// Configures control registers and MSRs on the current CPU: caches on,
/// SSE/XSAVE for user-space floating point, NX, SMEP/SMAP, write-combining
/// PAT entry, the global-page bit, hardware P-states, and on AMD's
/// processors a serialising `LFENCE`.
pub(in crate::architecture) fn init_cpu_features() {
    let f = features();
    // SAFETY: only enables features that CPUID reported as present.
    unsafe {
        // CR0: monitor coprocessor, native FPU errors, write protect; clear
        // emulation and task-switched bits; caches on (`CD` and `NW` clear).
        // A processor started with INIT keeps the cache setting it had,
        // which firmware may have left off: everything it runs would then
        // go to memory uncached.
        let mut cr0: u64;
        asm!("mov {}, cr0", out(reg) cr0);
        let caches_were_off = cr0 & (CR0_CD | CR0_NW) != 0;
        cr0 |= (1 << 1) | (1 << 5) | (1 << 16);
        cr0 &= !((1 << 2) | (1 << 3) | CR0_CD | CR0_NW);
        asm!("mov cr0, {}", in(reg) cr0);
        if caches_were_off {
            // What was cached while the caches did not write through.
            asm!("wbinvd", options(nostack, preserves_flags));
            CACHES_WERE_OFF.fetch_add(1, Ordering::Relaxed);
        }

        let mut cr4: u64;
        asm!("mov {}, cr4", out(reg) cr4);
        cr4 |= (1 << 9) | (1 << 10) | (1 << 7); // OSFXSR, OSXMMEXCPT, PGE
        if f.xsave {
            cr4 |= 1 << 18; // OSXSAVE
        }
        if f.smep {
            cr4 |= 1 << 20;
        }
        if f.smap {
            cr4 |= 1 << 21;
        }
        if f.fsgsbase {
            cr4 |= 1 << 16;
        }
        if f.umip {
            cr4 |= 1 << 11;
        }
        asm!("mov cr4, {}", in(reg) cr4);

        if f.xsave {
            asm!("xsetbv", in("ecx") 0, in("eax") f.xcr0 as u32, in("edx") (f.xcr0 >> 32) as u32);
        }

        // EFER: NXE and SCE (syscall enable).
        wrmsr(MSR_EFER, rdmsr(MSR_EFER) | (1 << 11) | (1 << 0));

        if f.pat {
            // PAT0=WB PAT1=WC PAT2=UC- PAT3=UC PAT4=WB PAT5=WP PAT6=UC- PAT7=WT
            // (PTE flags: WC = PWT, UC = PCD|PWT).
            wrmsr(MSR_PAT, 0x0407_0005_0007_0106);
        }
        asm!("fninit");
    }
    if f.amd_lfence_serializing {
        let de_cfg = rdmsr(MSR_AMD_DE_CFG);
        if de_cfg & DE_CFG_LFENCE_SERIALISING == 0 {
            // SAFETY: an AMD processor that has DE_CFG, on no hypervisor
            // that could refuse the write with #GP (`detect_features`). The
            // bit only makes LFENCE wait for earlier instructions, which
            // `rdtsc_ordered` and `apic::send_ipi` rely on, and which AMD's
            // processors do not all do by themselves.
            unsafe { wrmsr(MSR_AMD_DE_CFG, de_cfg | DE_CFG_LFENCE_SERIALISING) };
        }
    }
    enable_hwp();
}

/// The range of performance levels hardware P-states choose from (lowest,
/// highest) on the boot processor, once they are on.
static HWP_RANGE: AtomicU32 = AtomicU32::new(0);

/// Lets this processor choose its own speed (Intel's hardware P-states),
/// anywhere from its lowest to its highest performance (turbo), leaning
/// towards performance as Linux does by default ("balance performance").
/// Without them a processor keeps whatever speed the firmware left it at,
/// often its base speed. Each processor makes its own request.
fn enable_hwp() {
    let f = features();
    if !f.hwp {
        return;
    }
    // SAFETY: CPUID says hardware P-states are there; turning them on and
    // asking for a range of performance only changes the speed.
    unsafe {
        wrmsr(MSR_PM_ENABLE, rdmsr(MSR_PM_ENABLE) | 1);
        let caps = rdmsr(MSR_HWP_CAPABILITIES);
        let (highest, lowest) = (caps & 0xFF, (caps >> 24) & 0xFF);
        let preference = if f.hwp_epp { 0x80 } else { 0 };
        wrmsr(MSR_HWP_REQUEST, lowest | highest << 8 | preference << 24);
        let _ = HWP_RANGE.compare_exchange(0, (lowest | highest << 8) as u32, Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// The boot processor's range of hardware P-states performance levels
/// (lowest, highest), if they are on.
pub(in crate::architecture) fn hwp_range() -> Option<(u32, u32)> {
    let r = HWP_RANGE.load(Ordering::Relaxed);
    (r != 0).then_some((r & 0xFF, (r >> 8) & 0xFF))
}

/// How fast this processor runs while busy (MHz): its cycles counted at the
/// actual and at the base frequency (APERF, MPERF) over `us` microseconds
/// of spinning, scaled to the TSC's frequency.
pub(in crate::architecture) fn measure_mhz(us: u64) -> Option<u64> {
    if !features().aperf_mperf {
        return None;
    }
    let (a0, m0) = (rdmsr(MSR_APERF), rdmsr(MSR_MPERF));
    crate::time::udelay(us);
    let (a1, m1) = (rdmsr(MSR_APERF), rdmsr(MSR_MPERF));
    let (actual, base) = (a1.wrapping_sub(a0) as u128, m1.wrapping_sub(m0) as u128);
    (base > 0).then(|| (crate::time::ticks_hz() as u128 * actual / base / 1_000_000) as u64)
}

/// The processor's base and highest (turbo) frequencies in MHz, as it
/// reports them (CPUID leaf 0x16), if it does.
pub(in crate::architecture) fn rated_mhz() -> Option<(u32, u32)> {
    if cpuid(0, 0).eax < 0x16 {
        return None;
    }
    let r = cpuid(0x16, 0);
    (r.eax != 0).then_some((r.eax & 0xFFFF, r.ebx & 0xFFFF))
}

/// What programs are told of the processor: nothing, as they ask it
/// themselves (`cpuid`).
pub fn program_features() -> [u64; 2] {
    [0; 2]
}

/// Reads the CPU brand string ("Intel(R) Core(TM) ...").
pub fn brand_string() -> [u8; 48] {
    let mut out = [0u8; 48];
    if cpuid(0x8000_0000, 0).eax < 0x8000_0004 {
        out[..7].copy_from_slice(b"Unknown");
        return out;
    }
    for (i, leaf) in (0x8000_0002u32..=0x8000_0004).enumerate() {
        let r = cpuid(leaf, 0);
        for (j, reg) in [r.eax, r.ebx, r.ecx, r.edx].iter().enumerate() {
            out[i * 16 + j * 4..i * 16 + j * 4 + 4].copy_from_slice(&reg.to_le_bytes());
        }
    }
    // Trim leading spaces.
    let start = out.iter().position(|&b| b != b' ').unwrap_or(0);
    out.copy_within(start.., 0);
    out[48 - start..].fill(0);
    out
}

/// A source of random numbers of the processor's: its name, and how to read
/// 64 bits from it (`None`: the processor has none, or it keeps failing).
pub type RandomSource = (&'static str, fn() -> Option<u64>);

/// The processor's sources of random numbers, conditioned seeds first.
pub const RANDOM_SOURCES: [RandomSource; 2] = [("RDSEED", rdseed), ("RDRAND", rdrand)];

/// Reads one 64-bit value from RDSEED (conditioned hardware entropy), or
/// `None` if the instruction is unsupported or keeps failing.
fn rdseed() -> Option<u64> {
    if !features().rdseed {
        return None;
    }
    for _ in 0..64 {
        let (v, ok): (u64, u8);
        // SAFETY: RDSEED is supported (checked above).
        unsafe { asm!("rdseed {v}", "setc {ok}", v = out(reg) v, ok = out(reg_byte) ok, options(nomem, nostack)) };
        if ok != 0 {
            return Some(v);
        }
        core::hint::spin_loop();
    }
    None
}

/// Reads one 64-bit value from RDRAND (the hardware DRBG), or `None` if the
/// instruction is unsupported or keeps failing.
fn rdrand() -> Option<u64> {
    if !features().rdrand {
        return None;
    }
    for _ in 0..10 {
        let (v, ok): (u64, u8);
        // SAFETY: RDRAND is supported (checked above).
        unsafe { asm!("rdrand {v}", "setc {ok}", v = out(reg) v, ok = out(reg_byte) ok, options(nomem, nostack)) };
        if ok != 0 {
            return Some(v);
        }
    }
    None
}
