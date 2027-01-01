// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The software delegated exception table (SDEI), whose presence is all it says.

use crate::foundation::error::Result;
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;
use crate::table::system::header::Description;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DelegatedExceptions;

impl Layout<'_> for DelegatedExceptions {
    fn decode(_: &mut Reader<'_>) -> Result<Self> {
        Ok(Self)
    }

    fn encode(&self, _: &mut Writer<'_>) -> Result<()> {
        Ok(())
    }
}

impl Description<'_> for DelegatedExceptions {
    const SIGNATURE: [u8; 4] = *b"SDEI";
    const REVISION: u8 = 1;
}
