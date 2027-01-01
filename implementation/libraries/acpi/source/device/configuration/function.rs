// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Device specific functions: numbered services behind interfaces that vendors identify.

use crate::bytecode::field::encode_buffer;
use crate::foundation::error::Result;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::name::Segment;
use crate::foundation::writer::Writer;
use crate::machine::host::Host;
use crate::machine::object::Object;
use crate::machine::query::Device;
use crate::machine::shape::{Shape, terms};
use crate::machine::state::Machine;

const INVOKE: Segment = Segment::literal(*b"_DSM");
const SUPPORTED: u32 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionInterface {
    pub identifier: UniversallyUniqueIdentifier,
    pub revision: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionSet<'data> {
    Mask(u64),
    Bytes(&'data [u8]),
}

impl FunctionSet<'_> {
    #[must_use]
    pub fn contains(&self, function: u32) -> bool {
        let (byte, bit) = (function.wrapping_shr(3), function & 7);
        let bits = match self {
            Self::Mask(mask) => mask.checked_shr(function & !7).unwrap_or_default(),
            Self::Bytes(bytes) => usize::try_from(byte)
                .ok()
                .and_then(|position| bytes.get(position).copied())
                .unwrap_or_default()
                .into(),
        };
        bits.wrapping_shr(bit) & 1 != 0
    }
}

impl<'data> Shape<'data> for FunctionSet<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::Integer(mask) => Ok(Self::Mask(mask)),
            _ => object.buffer().map(Self::Bytes),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Mask(mask) => mask.declare(writer),
            Self::Bytes(bytes) => encode_buffer(bytes, writer),
        }
    }
}

terms!(FunctionSet<'data>,);

impl Device {
    pub fn functions<'machine>(
        self,
        machine: &'machine mut Machine<'_>,
        host: &mut dyn Host,
        interface: &FunctionInterface,
    ) -> Result<Option<FunctionSet<'machine>>> {
        self.invoke(machine, host, interface, SUPPORTED, &[])
    }

    pub fn invoke<'machine, Answer: Shape<'machine>>(
        self,
        machine: &'machine mut Machine<'_>,
        host: &mut dyn Host,
        interface: &FunctionInterface,
        function: u32,
        arguments: &[Object<'_>],
    ) -> Result<Option<Answer>> {
        let arguments = [
            Object::Buffer(interface.identifier.as_bytes()),
            Object::Integer(interface.revision.into()),
            Object::Integer(function.into()),
            arguments.into(),
        ];
        machine.query(host, self.node(), INVOKE, &arguments)
    }
}
