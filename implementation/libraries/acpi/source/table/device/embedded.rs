// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The embedded controller boot table (ECDT), which serves before the namespace exists.

use crate::foundation::address::GenericAddress;
use crate::foundation::record::record;
use crate::foundation::text::Text;
use crate::table::system::header::Description;

record! {
    pub struct EmbeddedControllerBoot<'data> {
        control: GenericAddress,
        data: GenericAddress,
        identifier: u32,
        event: u8,
        path: Text<'data>,
    }
}

impl<'data> Description<'data> for EmbeddedControllerBoot<'data> {
    const SIGNATURE: [u8; 4] = *b"ECDT";
    const REVISION: u8 = 1;
}
