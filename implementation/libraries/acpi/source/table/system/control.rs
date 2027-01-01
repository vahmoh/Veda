// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The firmware control structure (FACS), which system and firmware share during sleep.

use crate::foundation::bits::bits;
use crate::foundation::record::{Span, record};

pub const WAKING_VECTOR_POSITION: u64 = 12;
pub const GLOBAL_LOCK_POSITION: u64 = 16;
pub const EXTENDED_WAKING_VECTOR_POSITION: u64 = 24;
pub const ENVIRONMENT_POSITION: u64 = 36;

record! {
    pub struct FirmwareControl in Span<u32, 4> {
        _: [u8; 4] where *b"FACS",
        _: 4,
        hardware_signature: u32,
        waking_vector: u32,
        global_lock: u32,
        features: ControlFeatures,
        extended_waking_vector: u64,
        version: u8 = 2,
        _: 3,
        environment: WakingEnvironment,
        _: 24,
    }
}

bits! {
    pub struct ControlFeatures: u32 {
        has_firmware_hibernation: bool = 0,
        has_wide_waking_vector: bool = 1,
    }
}

bits! {
    pub struct WakingEnvironment: u32 {
        is_wide: bool = 0,
    }
}
