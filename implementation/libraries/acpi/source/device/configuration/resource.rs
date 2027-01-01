// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Resources a device decodes, those it could decode instead, and the choice between them.

use crate::foundation::error::Result;
use crate::foundation::identifier::CompressedIdentifier;
use crate::foundation::writer::Writer;
use crate::machine::host::Host;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::state::Machine;
use crate::resource::template::Template;

interface! {
    Device {
        resources<'machine>() -> Template<'machine> = b"_CRS",
        possible_resources<'machine>() -> Template<'machine> = b"_PRS",
        set_encoded_resources(template: &[u8]) = b"_SRS",
        disable() = b"_DIS",
        direct_memory_access<'machine>() -> Template<'machine> = b"_DMA",
        fixed_registers<'machine>() -> Sequence<'machine, CompressedIdentifier> = b"_FIX",
    }
}

impl Device {
    pub fn set_resources(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        resources: &Template<'_>,
        memory: &mut [u8],
    ) -> Result<Option<()>> {
        let mut writer = Writer::new(memory);
        writer.write(resources)?;
        self.set_encoded_resources(machine, host, writer.finish())
    }
}
