// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Interrupt controllers as devices: base numbers, late descriptions and the model in use.

use crate::foundation::bits::enumeration;
use crate::foundation::error::Result;
use crate::foundation::list::List;
use crate::machine::host::Host;
use crate::machine::namespace::Node;
use crate::machine::query::{Device, interface};
use crate::machine::state::Machine;
use crate::resource::template::Template;
use crate::table::processor::interrupt::InterruptController;

enumeration! {
    pub enum InterruptModel: u32 {
        Legacy = 0,
        Advanced = 1,
        Streamlined = 2,
        Generic = 4,
        Core = 5,
        Hart = 6,
    }
}

impl InterruptModel {
    pub fn announce(self, machine: &mut Machine<'_>, host: &mut dyn Host) -> Result<Option<()>> {
        Device::new(Node::ROOT).set_interrupt_model(machine, host, self)
    }
}

interface! {
    Device {
        set_interrupt_model(model: InterruptModel) = b"_PIC",
        interrupt_base() -> u32 = b"_GSB",
        interrupt_controllers<'machine>() -> List<'machine, InterruptController<'machine>>
            = b"_MAT",
        event_interrupts<'machine>() -> Template<'machine> = b"_AEI",
    }
}
