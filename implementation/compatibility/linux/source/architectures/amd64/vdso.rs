// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The vDSO's code on x86-64 (`crate::vdso`): the functions of Linux's
//! x86-64 vDSO, of version `LINUX_2.6`, which read the clocks as
//! `runtime::time` reads them, from the TSC (read once every earlier load
//! has completed, so that a time read after another thread's that this one
//! has seen is never earlier) and the scale on the data page below the
//! image, and make the system call for what they cannot read.
//!
//! Each follows the System V ABI, and touches none of the registers its
//! caller keeps, nor the vector registers. Their frames are the calls'
//! alone: the stack pointer moves only for a call of their own helper, so
//! one rule finds the caller at every instruction ([`FRAME`]).

use core::mem::offset_of;

use abi::ClockInfo;
use linux_raw_sys::general::{__NR_clock_getres, __NR_clock_gettime, __NR_getcpu, __NR_gettimeofday, __NR_time};

use crate::vdso::{Code, Frame, Function};

/// `(ns >> 9) * PER_SECOND >> 75` is `ns / 10⁹` for every `ns` (`10⁹` is
/// `2⁹ * 1953125`, and the multiplier is `2⁷⁵ / 1953125` rounded up).
const PER_SECOND: u64 = (1u128 << 75).div_ceil(1_953_125) as u64;
/// `ns * PER_MICROSECOND >> 38` is `ns / 1000` for nanoseconds of a second.
const PER_MICROSECOND: u64 = (1u64 << 38).div_ceil(1000);

core::arch::global_asm!(
    r#"
    .pushsection .rodata.linux_compatibility_vdso, "a", @progbits

    // The code's size, then each function's offset in it and size, in
    // `FUNCTIONS`' order.
    .p2align 2
    .globl linux_compatibility_vdso_table
    .hidden linux_compatibility_vdso_table
linux_compatibility_vdso_table:
    .long .Lend - .Ltext
    .long .Lclock_gettime - .Ltext, .Lclock_gettime_end - .Lclock_gettime
    .long .Lgettimeofday - .Ltext, .Lgettimeofday_end - .Lgettimeofday
    .long .Ltime - .Ltext, .Ltime_end - .Ltime
    .long .Lclock_getres - .Ltext, .Lclock_getres_end - .Lclock_getres
    .long .Lgetcpu - .Ltext, .Lgetcpu_end - .Lgetcpu

    // The code, which runs where the image puts it: `{text}` bytes into the
    // image, the data page right below the image; between its functions,
    // `int3`, which stops a stray jump there.
    .p2align 4
    .globl linux_compatibility_vdso_text
    .hidden linux_compatibility_vdso_text
linux_compatibility_vdso_text:
.Ltext:
    .set .Ldata, .Ltext - {text} - {data}

    // int __vdso_clock_gettime(clockid_t clock, struct timespec *ts)
.Lclock_gettime:
    cmp edi, 31
    ja .Lclock_gettime_call
    mov eax, {clocks}
    bt eax, edi
    jnc .Lclock_gettime_call
    mov rcx, qword ptr [rip + .Ldata + {scale}]
    test rcx, rcx
    jz .Lclock_gettime_call
    xor r8d, r8d
    mov eax, {utc_clocks}
    bt eax, edi
    cmovc r8, qword ptr [rip + .Ldata + {utc_at_zero}]
    call .Lnow
    mov rcx, rax
    shr rax, 9
    mov rdx, {per_second}
    mul rdx
    shr rdx, 11
    mov qword ptr [rsi], rdx
    imul rdx, rdx, 1000000000
    sub rcx, rdx
    mov qword ptr [rsi + 8], rcx
    xor eax, eax
    ret
.Lclock_gettime_call:
    mov eax, {nr_clock_gettime}
    syscall
    ret
.Lclock_gettime_end:

    // int __vdso_gettimeofday(struct timeval *tv, struct timezone *tz): a
    // time zone is the system call's to give.
    .p2align 4, 0xcc
.Lgettimeofday:
    test rsi, rsi
    jnz .Lgettimeofday_call
    test rdi, rdi
    jz .Lgettimeofday_done
    mov rcx, qword ptr [rip + .Ldata + {scale}]
    test rcx, rcx
    jz .Lgettimeofday_call
    mov r8, qword ptr [rip + .Ldata + {utc_at_zero}]
    call .Lnow
    mov rcx, rax
    shr rax, 9
    mov rdx, {per_second}
    mul rdx
    shr rdx, 11
    mov qword ptr [rdi], rdx
    imul rdx, rdx, 1000000000
    sub rcx, rdx
    imul rcx, rcx, {per_microsecond}
    shr rcx, 38
    mov qword ptr [rdi + 8], rcx
.Lgettimeofday_done:
    xor eax, eax
    ret
.Lgettimeofday_call:
    mov eax, {nr_gettimeofday}
    syscall
    ret
.Lgettimeofday_end:

    // time_t __vdso_time(time_t *t)
    .p2align 4, 0xcc
.Ltime:
    mov rcx, qword ptr [rip + .Ldata + {scale}]
    test rcx, rcx
    jz .Ltime_call
    mov r8, qword ptr [rip + .Ldata + {utc_at_zero}]
    call .Lnow
    shr rax, 9
    mov rdx, {per_second}
    mul rdx
    shr rdx, 11
    mov rax, rdx
    test rdi, rdi
    jz .Ltime_done
    mov qword ptr [rdi], rax
.Ltime_done:
    ret
.Ltime_call:
    mov eax, {nr_time}
    syscall
    ret
.Ltime_end:

    // int __vdso_clock_getres(clockid_t clock, struct timespec *res)
    .p2align 4, 0xcc
.Lclock_getres:
    cmp edi, 31
    ja .Lclock_getres_call
    mov eax, {clocks}
    bt eax, edi
    jnc .Lclock_getres_call
    test rsi, rsi
    jz .Lclock_getres_done
    mov qword ptr [rsi], {resolution_s}
    mov qword ptr [rsi + 8], {resolution_ns}
.Lclock_getres_done:
    xor eax, eax
    ret
.Lclock_getres_call:
    mov eax, {nr_clock_getres}
    syscall
    ret
.Lclock_getres_end:

    // int __vdso_getcpu(unsigned *cpu, unsigned *node, void *cache): the
    // processor's number is the kernel's, which keeps it nowhere user code
    // reads.
    .p2align 4, 0xcc
.Lgetcpu:
    mov eax, {nr_getcpu}
    syscall
    ret
.Lgetcpu_end:

    // rax: a clock that is the monotonic one plus r8 (the real time at
    // boot, or 0), in nanoseconds, as `runtime::time` reads it: the TSC,
    // read once every earlier load has completed, less its reading at boot
    // (0 before it), by the scale in rcx (nanoseconds per tick, 32.32), the
    // product's high bits dropped and the sum saturated as the kernel's
    // are. Clobbers rdx.
    .p2align 4, 0xcc
.Lnow:
    lfence
    rdtsc
    shl rdx, 32
    or rax, rdx
    sub rax, qword ptr [rip + .Ldata + {ticks_at_zero}]
    sbb rdx, rdx
    not rdx
    and rax, rdx
    mul rcx
    shrd rax, rdx, 32
    add rax, r8
    sbb rdx, rdx
    or rax, rdx
    ret
.Lend:

    .popsection
    "#,
    text = const crate::vdso::TEXT,
    data = const crate::vdso::DATA,
    clocks = const crate::vdso::UTC_CLOCKS | crate::vdso::MONOTONIC_CLOCKS,
    utc_clocks = const crate::vdso::UTC_CLOCKS,
    scale = const offset_of!(ClockInfo, ns_per_tick),
    ticks_at_zero = const offset_of!(ClockInfo, ticks_at_zero),
    utc_at_zero = const offset_of!(ClockInfo, utc_at_zero),
    per_second = const PER_SECOND,
    per_microsecond = const PER_MICROSECOND,
    resolution_s = const posix::host::RESOLUTION_NS / 1_000_000_000,
    resolution_ns = const posix::host::RESOLUTION_NS % 1_000_000_000,
    nr_clock_gettime = const __NR_clock_gettime,
    nr_gettimeofday = const __NR_gettimeofday,
    nr_time = const __NR_time,
    nr_clock_getres = const __NR_clock_getres,
    nr_getcpu = const __NR_getcpu,
);

unsafe extern "C" {
    /// The table the assembly above lays out.
    static linux_compatibility_vdso_table: [u32; 1 + 2 * FUNCTIONS.len()];
    /// The code's first byte.
    static linux_compatibility_vdso_text: u8;
}

/// The functions, in the table's order: each by its name, and by Linux's
/// other (weak) name for it.
const FUNCTIONS: [(&str, &str); 5] = [
    ("__vdso_clock_gettime", "clock_gettime"),
    ("__vdso_gettimeofday", "gettimeofday"),
    ("__vdso_time", "time"),
    ("__vdso_clock_getres", "clock_getres"),
    ("__vdso_getcpu", "getcpu"),
];

/// Where a function's caller is, at any of its instructions: the return
/// address (`rip`, DWARF's register 16) on top of the stack, and the
/// caller's stack pointer just above it (`rsp`, register 7): DWARF's
/// `DW_CFA_def_cfa rsp, 8` and `DW_CFA_offset rip, 1` (one word of the
/// data alignment, -8, from the frame's address).
const FRAME: Frame =
    Frame { return_address: 16, data_alignment: -8, signal: false, instructions: &[0x0c, 7, 8, 0x80 | 16, 1] };

/// The vDSO's code, as the image has it.
pub fn code() -> Option<Code> {
    // SAFETY: the table and the code the assembly lays out, read-only data
    // of this program's own; the code is as long as the table's first
    // word says.
    let (table, text) = unsafe {
        let table = &linux_compatibility_vdso_table;
        (table, core::slice::from_raw_parts(&raw const linux_compatibility_vdso_text, table[0] as usize))
    };
    let functions = FUNCTIONS
        .iter()
        .enumerate()
        .map(|(i, &(name, alias))| Function {
            name,
            alias: Some(alias),
            offset: table[1 + 2 * i] as usize,
            size: table[2 + 2 * i] as usize,
        })
        .collect();
    // One rule for all of it; and no restorer, which every handler on
    // x86-64 has of its own (`SA_RESTORER`).
    Some(Code { text, functions, version: "LINUX_2.6", frames: alloc::vec![(0..text.len(), FRAME)], restorer: None })
}

#[cfg(test)]
#[path = "../../../../../../verification/unit/compatibility/linux/architectures/amd64/vdso/tests.rs"]
mod tests;
