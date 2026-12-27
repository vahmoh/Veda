// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What each exception of user code is as a signal on AArch64, as Linux
//! raises it (`arch/arm64/kernel/traps.c`, `mm/fault.c`, `entry-common.c`):
//! by the exception's class in its syndrome (`ESR_EL1.EC`), and for an
//! abort by its status code (`DFSC`, `IFSC`) too. A bad access is
//! `SIGSEGV` (`SEGV_MAPERR` where the program has no area, `SEGV_ACCERR`
//! where it has one that does not allow the access), a misaligned one
//! `SIGBUS`, an invalid instruction (`UDF` among them) `SIGILL`, a
//! breakpoint (`BRK`) `SIGTRAP`, a trapped floating-point exception
//! `SIGFPE`; what Linux cannot recover from either (a walk of the tables
//! that failed) ends the process (`SIGKILL`).
//!
//! It is plain data, so the host's tests check it whatever the host is.

use crate::linux::{si, sig};

/// The exception classes (`ESR_EL1.EC`) of user code that Linux tells
/// apart.
mod class {
    pub const FPAC: u64 = 0x1C;
    pub const INSTRUCTION_ABORT: u64 = 0x20;
    pub const PC_ALIGNMENT: u64 = 0x22;
    pub const DATA_ABORT: u64 = 0x24;
    pub const SP_ALIGNMENT: u64 = 0x26;
    pub const FP_EXCEPTION: u64 = 0x2C;
    pub const BREAKPOINT: u64 = 0x30;
    pub const SOFTWARE_STEP: u64 = 0x32;
    pub const WATCHPOINT: u64 = 0x34;
    pub const BRK: u64 = 0x3C;
}

/// What an exception is as a signal: which, how (`si_code`), where
/// (`si_addr`), and what the frame's context says of it: the syndrome
/// (0: none to report) and the address (`fault_address`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raised {
    pub signal: u32,
    pub code: i32,
    pub addr: u64,
    pub syndrome: u64,
    pub address: u64,
}

/// The signal for the exception of syndrome `syndrome`, at `far` (the
/// fault address register, 0 where it says nothing), taken by code at `pc`
/// with stack pointer `sp`; `held` says whether the program has an area at
/// an address (`crate::memory::holds`), as Linux looks for one.
pub fn raised(syndrome: u64, far: u64, pc: u64, sp: u64, held: impl Fn(u64) -> bool) -> Raised {
    let at = |signal, code, addr| Raised { signal, code, addr, syndrome, address: 0 };
    match (syndrome >> 26) & 0x3F {
        class::DATA_ABORT | class::INSTRUCTION_ABORT => abort(syndrome, far, held),
        class::PC_ALIGNMENT => at(sig::BUS, si::BUS_ADRALN, far),
        class::SP_ALIGNMENT => at(sig::BUS, si::BUS_ADRALN, sp),
        class::BRK => at(sig::TRAP, si::TRAP_BRKPT, pc),
        class::BREAKPOINT => at(sig::TRAP, si::TRAP_HWBKPT, pc),
        class::SOFTWARE_STEP => at(sig::TRAP, si::TRAP_TRACE, pc),
        class::WATCHPOINT => at(sig::TRAP, si::TRAP_HWBKPT, far),
        class::FP_EXCEPTION => at(sig::FPE, floating_point(syndrome), pc),
        // A pointer that failed its authentication.
        class::FPAC => at(sig::ILL, si::ILL_ILLOPN, pc),
        // An undefined instruction (class 0: `UDF`, and every encoding
        // that is none), and what else user code cannot do: waiting for an
        // interrupt, an instruction or register it has no access to, SVE
        // or SME, an illegal state.
        _ => at(sig::ILL, si::ILL_ILLOPC, pc),
    }
}

/// An abort's signal, by its status code: `si_addr` the address it
/// faulted at, which the context reports too. One at an address that is
/// no user code's (the kernel's) is reported as Linux reports it, as a
/// translation fault of level 0 with the rest of its syndrome cleared, so
/// that it says nothing of what is there.
fn abort(syndrome: u64, far: u64, held: impl Fn(u64) -> bool) -> Raised {
    /// The syndrome's class, instruction length, cache maintenance and
    /// write bits, and its status code: a translation fault of level 0.
    const KEPT: u64 = 0x3F << 26 | 1 << 25 | 1 << 8 | 1 << 6;
    const TRANSLATION_LEVEL_0: u64 = 0x04;
    let user = far < abi::arm64::USER_SPACE_END as u64;
    let (signal, code) = match syndrome & 0x3F {
        // Translation, access flag and permission faults of any level:
        // nothing there, or something the access is not for.
        0x04..=0x0F if user && held(far) => (sig::SEGV, si::SEGV_ACCERR),
        0x04..=0x0F => (sig::SEGV, si::SEGV_MAPERR),
        // A synchronous external abort, or a parity or ECC error.
        0x10 | 0x18 => (sig::BUS, si::BUS_OBJERR),
        0x11 => (sig::SEGV, si::SEGV_MTESERR),
        0x21 => (sig::BUS, si::BUS_ADRALN),
        // Sizes of addresses, table walks, conflicts in the TLB.
        _ => (sig::KILL, si::KERNEL),
    };
    let syndrome = if user {
        syndrome
    } else if syndrome >> 26 & 0x3F == class::DATA_ABORT {
        syndrome & KEPT | TRANSLATION_LEVEL_0
    } else {
        syndrome & (0x3F << 26 | 1 << 25) | TRANSLATION_LEVEL_0
    };
    Raised { signal, code, addr: far, syndrome, address: far }
}

/// The `si_code` of a trapped floating-point exception, by what its
/// syndrome says it was (`TFV`, then which: invalid operation, division by
/// zero, overflow, underflow, inexact), `FPE_FLTUNK` where it does not say.
fn floating_point(syndrome: u64) -> i32 {
    const TFV: u64 = 1 << 23;
    if syndrome & TFV == 0 {
        return si::FPE_FLTUNK;
    }
    [si::FPE_FLTINV, si::FPE_FLTDIV, si::FPE_FLTOVF, si::FPE_FLTUND, si::FPE_FLTRES]
        .into_iter()
        .enumerate()
        .find(|&(bit, _)| syndrome & 1 << bit != 0)
        .map_or(si::FPE_FLTUNK, |(_, code)| code)
}

#[cfg(test)]
#[path = "../../../../../../verification/unit/compatibility/linux/architectures/arm64/fault/tests.rs"]
mod tests;
