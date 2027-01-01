// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Management buses behind control methods, and the way to one behind a controller.

use crate::foundation::bits::bits;
use crate::foundation::error::Result;
use crate::foundation::name::Segment;
use crate::machine::host::Host;
use crate::machine::object::Object;
use crate::machine::query::interface;
use crate::machine::sequence::Sequence;
use crate::machine::shape::package;
use crate::machine::state::Machine;

const READ: Segment = Segment::literal(*b"_SBR");
const WRITE: Segment = Segment::literal(*b"_SBW");
const TRANSFER: Segment = Segment::literal(*b"_SBT");

bits! {
    pub struct ControllerPlacement: u32 {
        query: u8 = 0..=7,
        offset: u8 = 8..=15,
    }
}

package! {
    pub struct BusInformation<'data> {
        version: u32,
        description: &'data [u8],
    }
}

package! {
    pub struct BusAnswer<'data> {
        status: u32,
        length: u32 = 0,
        data: Object<'data> = Object::Uninitialized,
    }
}

interface! {
    pub struct ControllerBus {
        placement() -> ControllerPlacement = b"_EC_",
    }
}

interface! {
    pub struct MethodBus {
        information<'machine>() -> BusInformation<'machine> = b"_SBI",
        alert<'machine>() -> Sequence<'machine, u32> = b"_SBA",
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BusRequest {
    pub protocol: u8,
    pub target: u8,
    pub command: u8,
}

impl BusRequest {
    fn objects(self) -> [Object<'static>; 3] {
        [self.protocol, self.target, self.command].map(|value| Object::Integer(value.into()))
    }
}

impl MethodBus {
    pub fn read<'machine>(
        self,
        machine: &'machine mut Machine<'_>,
        host: &mut dyn Host,
        request: BusRequest,
    ) -> Result<Option<BusAnswer<'machine>>> {
        machine.query(host, self.node(), READ, &request.objects())
    }

    pub fn write<'machine>(
        self,
        machine: &'machine mut Machine<'_>,
        host: &mut dyn Host,
        request: BusRequest,
        length: u8,
        data: Object<'_>,
    ) -> Result<Option<BusAnswer<'machine>>> {
        let [protocol, target, command] = request.objects();
        let arguments = [
            protocol,
            target,
            command,
            Object::Integer(length.into()),
            data,
        ];
        machine.query(host, self.node(), WRITE, &arguments)
    }

    pub fn transfer<'machine>(
        self,
        machine: &'machine mut Machine<'_>,
        host: &mut dyn Host,
        request: BusRequest,
        data: Object<'_>,
    ) -> Result<Option<BusAnswer<'machine>>> {
        let [protocol, target, command] = request.objects();
        let arguments = [protocol, target, command, data];
        machine.query(host, self.node(), TRANSFER, &arguments)
    }
}
