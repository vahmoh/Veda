// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The firmware inventory: the firmware images of the platform by the moment they serve.

use crate::device::configuration::function::FunctionInterface;
use crate::foundation::bits::enumeration;
use crate::foundation::error::Result;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::text::Text;
use crate::machine::host::Host;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::package;
use crate::machine::state::Machine;

enumeration! {
    pub enum InventoryNotification: u64 {
        Change = 0x80,
    }
}

enumeration! {
    pub enum InventoryMoment: u32 {
        LatestBoot = 1,
        Present = 2,
        NextBoot = 3,
    }
}

package! {
    pub struct FirmwareImage<'data> {
        handle: u32,
        component: Text<'data>,
        version: Text<'data>,
        release_date: Text<'data>,
        lowest_supported_version: Text<'data>,
        length: u64,
    }
}

package! {
    pub struct FirmwareImages<'data> {
        _: u8 = 0,
        images: Sequence<'data, FirmwareImage<'data>> [..],
    }
}

interface! {
    pub struct FirmwareInventory {}
}

impl FirmwareInventory {
    pub const INTERFACE: FunctionInterface = FunctionInterface {
        identifier: UniversallyUniqueIdentifier::new(0x7001_0EE4_BB7B_48E2_99C6_F520_2927_16D1),
        revision: 1,
    };

    pub fn images<'machine>(
        self,
        machine: &'machine mut Machine<'_>,
        host: &mut dyn Host,
        moment: InventoryMoment,
    ) -> Result<Option<FirmwareImages<'machine>>> {
        let function = moment.into();
        let arguments = [Object::Integer(u64::from(function))];
        Device::new(self.node()).invoke(machine, host, &Self::INTERFACE, function, &arguments)
    }
}
