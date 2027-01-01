// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The smart battery table (SBST), the energy levels of warnings and of sleep.

use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct BatteryLevels {
        warning_milliwatt_hours: u32,
        low_milliwatt_hours: u32,
        critical_milliwatt_hours: u32,
    }
}

impl Description<'_> for BatteryLevels {
    const SIGNATURE: [u8; 4] = *b"SBST";
    const REVISION: u8 = 1;
}
