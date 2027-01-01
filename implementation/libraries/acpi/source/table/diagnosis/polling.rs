// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The corrected platform error polling table (CPEP), which names processors to ask.

use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

record! {
    pub struct ErrorPolling<'data> {
        _: 8,
        processors: List<'data, PolledProcessor<'data>>,
    }
}

impl<'data> Description<'data> for ErrorPolling<'data> {
    const SIGNATURE: [u8; 4] = *b"CPEP";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum PolledProcessor<'data> in Frame<u8, 0, u8> {
        Streamlined(StreamlinedProcessor) = 0,
    }
}

record! {
    pub struct StreamlinedProcessor {
        _: 2,
        identifier: u8,
        extended_identifier: u8,
        interval_milliseconds: u32,
    }
}
