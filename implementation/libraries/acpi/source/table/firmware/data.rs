// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The firmware data table (BDAT), which locates the training results of the memory controller.

use crate::foundation::address::GenericAddress;
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct FirmwareData {
        address: GenericAddress,
    }
}

impl Description<'_> for FirmwareData {
    const SIGNATURE: [u8; 4] = *b"BDAT";
    const REVISION: u8 = 1;
}
