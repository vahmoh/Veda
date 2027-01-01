// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Buttons and lids: the fixed kinds with their notifications, and buttons described by their usage.

use crate::device::configuration::property::PropertySection;
use crate::foundation::bits::{choice, enumeration};
use crate::foundation::error::Result;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::machine::query::interface;
use crate::machine::sequence::Sequence;
use crate::machine::shape::package;

enumeration! {
    pub enum ButtonNotification: u64 {
        Wake = 0x02,
        Press = 0x80,
    }
}

enumeration! {
    pub enum LidNotification: u64 {
        StatusChange = 0x80,
    }
}

choice! {
    pub enum ButtonEntry {
        Collection,
        Control,
    }
}

package! {
    pub struct ButtonDescription {
        entry: ButtonEntry,
        identifier: u32,
        parent: u32,
        usage_page: u32,
        usage: u32,
    }
}

impl<'data> PropertySection<'data> {
    pub const BUTTONS: UniversallyUniqueIdentifier =
        UniversallyUniqueIdentifier::new(0xFA6B_D625_9CE8_470D_A2C7_B3CA_36C4_282E);

    pub fn buttons(&self) -> Result<Sequence<'data, ButtonDescription>> {
        self.content.read()
    }
}

interface! {
    pub struct Lid {
        is_open() -> bool = b"_LID",
    }
}
