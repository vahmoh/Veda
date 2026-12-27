// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What guests see of the processor.
//!
//! An operating system believes the processor's ID registers, and turns on
//! what they show. Much of that needs a hypervisor's part too, such as
//! registers to swap between virtual processors, or traps to turn off, and
//! each new processor shows more. So guests' reads of these registers trap,
//! and they see what is named here and nothing else: a field that is not
//! kept reads 0, as on a processor without it, whatever comes to be there.

/// The field of an ID register at bit `at`, 4 bits wide as they all are.
const fn field(at: u32) -> u64 {
    0xF << at
}

/// Several fields of an ID register.
const fn fields(at: &[u32]) -> u64 {
    let mut mask = 0;
    let mut i = 0;
    while i < at.len() {
        mask |= field(at[i]);
        i += 1;
    }
    mask
}

/// `ID_AA64PFR0_EL1`: floating point and SIMD, `DIT`, `CSV2` and `CSV3`;
/// 64-bit EL0 and EL1 only, and the GIC's system registers.
const PFR0_KEPT: u64 = fields(&[16, 20, 48, 56, 60]);
const PFR0_GUEST: u64 = 1 | 1 << 4 | 1 << 24;
/// `ID_AA64PFR1_EL1`: `BT`, `SSBS` and `CSV2_frac`.
const PFR1_KEPT: u64 = fields(&[0, 4, 32]);
/// `ID_AA64DFR0_EL1`: Armv8.0's debug, two breakpoints and two watchpoints
/// as the least there is (the registers are nothing: see the kernel's
/// `system_register`), no `PMU`, and double lock not implemented.
const DFR0_GUEST: u64 = 6 | 1 << 12 | 1 << 20 | 0xF << 36;
/// `ID_AA64ISAR0_EL1`: all instructions but `TME`.
const ISAR0_KEPT: u64 = !field(24);
/// `ID_AA64ISAR1_EL1`: `DPB`, `JSCVT`, `FCMA`, `LRCPC`, `FRINTTS`, `SB`,
/// `BF16`, `DGH` and `I8MM`, without pointer authentication.
const ISAR1_KEPT: u64 = fields(&[0, 12, 16, 20, 32, 36, 44, 48, 52]);
/// `ID_AA64ISAR2_EL1`: `RPRES`, `BC` and `CLRBHB`.
const ISAR2_KEPT: u64 = fields(&[4, 20, 28]);
/// `ID_AA64MMFR0_EL1`: the sizes of addresses and granules, what endianness
/// there is, `SNSMem` and `ExS`.
const MMFR0_KEPT: u64 = fields(&[0, 4, 8, 12, 16, 20, 24, 28, 44]);
/// `PARange`, of `ID_AA64MMFR0_EL1`, at most: 48-bit addresses, what stage 2
/// translates.
const PARANGE_MOST: u64 = 5;
/// `ID_AA64MMFR1_EL1`: `HAFDBS`, `HPDS`, `PAN`, `ETS`, `nTLBPA` and
/// `ECBHB`.
const MMFR1_KEPT: u64 = fields(&[0, 12, 20, 36, 48, 60]);
/// `ID_AA64MMFR2_EL1`: `UAO`, `CCIDX`, `AT`, `TTL`, `BBM` and `E0PD`.
const MMFR2_KEPT: u64 = fields(&[4, 20, 32, 48, 52, 60]);

/// What a guest reads in the ID register `S3_0_C0_C<crm>_<op2>`, where the
/// processor has `value`.
pub fn id_register(crm: u8, op2: u8, value: u64) -> u64 {
    match (crm, op2) {
        (4, 0) => value & PFR0_KEPT | PFR0_GUEST,
        (4, 1) => value & PFR1_KEPT,
        (5, 0) => DFR0_GUEST,
        (6, 0) => value & ISAR0_KEPT,
        (6, 1) => value & ISAR1_KEPT,
        (6, 2) => value & ISAR2_KEPT,
        (7, 0) => value & MMFR0_KEPT & !field(0) | (value & field(0)).min(PARANGE_MOST),
        (7, 1) => value & MMFR1_KEPT,
        (7, 2) => value & MMFR2_KEPT,
        _ => 0,
    }
}

#[cfg(test)]
#[path = "../../../../../../verification/unit/libraries/hv/architectures/arm64/features/tests.rs"]
mod tests;
