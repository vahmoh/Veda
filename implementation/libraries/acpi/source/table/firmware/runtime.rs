// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The platform runtime mechanism table (PRMT), a directory of firmware handlers.

use crate::foundation::bits::enumeration;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::table::system::header::{Content, Description};

const CONTEXT_SIGNATURE: [u8; 4] = *b"PRMC";

record! {
    pub struct RuntimeMechanism<'data> in Content {
        platform: UniversallyUniqueIdentifier,
        let offset: u32 = at modules,
        let count: u32 = modules,
        modules: List<'data, RuntimeModule<'data>>[count .. at offset],
    }
}

impl<'data> Description<'data> for RuntimeMechanism<'data> {
    const SIGNATURE: [u8; 4] = *b"PRMT";
    const REVISION: u8 = 0;
}

impl<'data> RuntimeMechanism<'data> {
    #[must_use]
    pub fn find(
        &self,
        handler: UniversallyUniqueIdentifier,
    ) -> Option<(RuntimeModule<'data>, RuntimeHandler)> {
        self.modules.iter().flatten().find_map(|module| {
            let mut handlers = module.handlers.iter().flatten();
            let found = handlers.find(|candidate| candidate.identifier == handler);
            found.map(|found| (module, found))
        })
    }
}

record! {
    pub struct RuntimeModule<'data> in Span<u16, 2> {
        revision: u16,
        _: 2,
        identifier: UniversallyUniqueIdentifier,
        major_version: u16,
        minor_version: u16,
        let count: u16 = handlers,
        let offset: u32 = at handlers,
        memory_ranges_address: u64,
        handlers: List<'data, RuntimeHandler>[count at offset],
    }
}

record! {
    pub struct RuntimeHandler in Span<u16, 2> {
        revision: u16,
        _: 2,
        identifier: UniversallyUniqueIdentifier,
        address: u64,
        static_data_address: u64,
        parameter_address: u64,
    }
}

record! {
    pub struct RuntimeRequest {
        status: RuntimeStatus,
        firmware_status: u64,
        command: RuntimeCommand,
        handler: UniversallyUniqueIdentifier,
    }
}

enumeration! {
    pub enum RuntimeCommand: u8 {
        RunService = 0,
        StartTransaction = 1,
        EndTransaction = 2,
    }
}

enumeration! {
    pub enum RuntimeStatus: u8 {
        Success = 0,
        HandlerError = 1,
        InvalidCommand = 2,
        HandlerNotFound = 3,
        TransactionRunning = 4,
        TransactionMissing = 5,
    }
}

record! {
    pub struct RuntimeContext {
        _: [u8; 4] where CONTEXT_SIGNATURE,
        revision: u16,
        _: 2,
        handler: UniversallyUniqueIdentifier,
        static_data_address: u64,
        memory_ranges_address: u64,
    }
}

record! {
    pub struct RuntimeMemoryRanges<'data> {
        let count: u64 = ranges,
        ranges: List<'data, RuntimeMemoryRange>[count],
    }
}

record! {
    pub struct RuntimeMemoryRange {
        physical_address: u64,
        virtual_address: u64,
        length: u32,
    }
}
