// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Management controllers: the interface through which the system reaches them.

use crate::foundation::bits::{bits, enumeration};
use crate::machine::query::interface;

enumeration! {
    pub enum ManagementInterface: u32 {
        KeyboardController = 1,
        ManagementChip = 2,
        BlockTransfer = 3,
        ManagementBus = 4,
    }
}

bits! {
    pub struct ManagementRevision: u32 {
        minor: u8 = 0..=7,
        major: u8 = 8..=15,
    }
}

interface! {
    pub struct ManagementController {
        interface() -> ManagementInterface = b"_IFT",
        revision() -> ManagementRevision = b"_SRV",
    }
}
