// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! The IOMMUs of AMD64 machines: Intel VT-d and AMD-Vi.
//!
//! Intel VT-d:
//!
//! * [`dmar`]: the firmware's DMAR table: the remapping units, the devices
//!   each translates, the memory the firmware's devices use.
//! * [`vtd`]: a unit's registers and capabilities, and the structures it
//!   reads from memory: context entries, second-level page tables,
//!   interrupt remapping entries and the invalidation queue's descriptors.
//!
//! AMD-Vi:
//!
//! * [`ivrs`]: the firmware's IVRS table: the units, the devices each
//!   translates and the requester ids they ask under, the memory the
//!   firmware's devices use.
//! * [`amdvi`]: a unit's registers, and the structures it reads from and
//!   writes to memory: the device table, page tables, commands, interrupt
//!   remapping entries and the event log.

pub mod amdvi;
pub mod dmar;
pub mod ivrs;
pub mod vtd;
