// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Removal: locking, ejecting and docking devices, and the devices that have to leave with them.

use crate::foundation::error::{Error, Result};
use crate::foundation::name::Segment;
use crate::machine::host::Host;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::Named;
use crate::machine::state::Machine;

const LAST_SLEEPING_STATE: u8 = 4;

interface! {
    Device {
        is_removable() -> bool = b"_RMV",
        set_lock(is_locked: bool) = b"_LCK",
        ejection_dependency<'machine>() -> Named<'machine> = b"_EJD",
        ejection_dependents<'machine>() -> Sequence<'machine, Named<'machine>> = b"_EDL",
        dock(is_docking: bool) -> bool = b"_DCK",
        dock_identifier() -> u32 = b"_BDN",
    }
}

impl Device {
    pub fn eject(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        sleeping_state: u8,
    ) -> Result<Option<()>> {
        if sleeping_state > LAST_SLEEPING_STATE {
            return Err(Error::ValueOutOfRange);
        }
        let digit = b'0'.wrapping_add(sleeping_state);
        let name = Segment::literal([b'_', b'E', b'J', digit]);
        machine.query(host, self.node(), name, &[1.into()])
    }
}
