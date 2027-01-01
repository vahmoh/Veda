// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The key programming table (KEYP), which locates the units that hold the keys of encrypted links.

use crate::foundation::address::PeripheralFunction;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

record! {
    pub struct KeyProgramming<'data> {
        _: 4,
        structures: List<'data, KeyStructure<'data>>,
    }
}

impl<'data> Description<'data> for KeyProgramming<'data> {
    const SIGNATURE: [u8; 4] = *b"KEYP";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum KeyStructure<'data> in Frame<u8, 1, u16> {
        Unit(KeyUnit<'data>) = 0,
    }
}

record! {
    pub struct KeyUnit<'data> {
        _: 4,
        protocol: KeyProtocol,
        version: u8,
        let count: u8 = ports,
        flags: KeyUnitFlags,
        address: u64,
        ports: List<'data, KeyRootPort>[count],
    }
}

enumeration! {
    pub enum KeyProtocol: u8 {
        Express = 1,
        ComputeExpressLink = 2,
    }
}

bits! {
    pub struct KeyUnitFlags: u8 {
        is_usable_by_trusted_guests: bool = 0,
    }
}

record! {
    pub struct KeyRootPort {
        segment: u16,
        bus: u8,
        function: PeripheralFunction,
    }
}
