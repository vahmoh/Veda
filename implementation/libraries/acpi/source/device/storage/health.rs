// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Persistent memory health: replies of functions, states of a module and rehearsed failures.

use crate::bytecode::assembly::Term;
use crate::bytecode::operation::Argument;
use crate::device::storage::label::PersistentModule;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::name::Segment;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::writer::Writer;
use crate::machine::host::Host;
use crate::machine::object::Object;
use crate::machine::query::interface;
use crate::machine::shape::{Shape, assemble, buffers, encode_content};
use crate::machine::state::Machine;

const INJECT: Segment = Segment::literal(*b"_NIH");
const INJECTION_LENGTH: usize = 64;
const SUCCESS: u16 = 0;

enumeration! {
    pub enum PersistentModuleNotification: u64 {
        HealthChange = 0x81,
    }
}

enumeration! {
    pub enum FailureKind: u16 {
        Unsupported = 1,
        InvalidArgument = 2,
        HardwareError = 3,
        RetrySuggested = 4,
        UnknownError = 5,
        FunctionSpecific = 6,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply<Content> {
    Success(Content),
    Failure { kind: FailureKind, detail: u16 },
}

impl<'data, Content: Layout<'data>> Layout<'data> for Reply<Content> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        Ok(match reader.read()? {
            SUCCESS => Self::Success(reader.read()?),
            code => Self::Failure {
                kind: FailureKind::from(code),
                detail: reader.read()?,
            },
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Success(content) => {
                writer.write(&SUCCESS)?;
                writer.write(content)
            }
            Self::Failure {
                kind: FailureKind::Unknown(SUCCESS),
                ..
            } => Err(Error::ValueOutOfRange),
            Self::Failure { kind, detail } => {
                writer.write(kind)?;
                writer.write(detail)
            }
        }
    }
}

impl<'data, Content: Layout<'data>> Shape<'data> for Reply<Content> {
    const HOLDS_BYTES: bool = true;

    fn from_object(object: Object<'data>) -> Result<Self> {
        Reader::new(object.buffer()?).read()
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        encode_content(self, writer)
    }
}

impl<'data, Content: Layout<'data>> Term for Reply<Content> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        assemble(self, place, writer)
    }
}

record! {
    pub struct Acknowledgment {
        _: 2,
    }
}

bits! {
    pub struct HealthFlags: u32 {
        needs_maintenance: bool = 0,
        has_degraded_performance: bool = 1,
        loses_writes_at_power_loss: bool = 8,
        loses_writes_at_shutdown: bool = 9,
        loses_writes_soon: bool = 10,
        loses_data_at_power_loss: bool = 16,
        loses_data_at_shutdown: bool = 17,
        loses_data_soon: bool = 18,
    }
}

bits! {
    pub struct HealthAttributes: u32 {
        is_permanent: bool = 0,
    }
}

bits! {
    pub struct HealthValidity: u16 {
        has_flags: bool = 0,
        has_attributes: bool = 1,
    }
}

bits! {
    pub struct StartupValidity: u16 {
        has_loss_count: bool = 0,
    }
}

record! {
    pub struct ModuleHealth {
        _: 2,
        validity: HealthValidity,
        flags: HealthFlags,
        attributes: HealthAttributes,
        _: 50,
    }
}

record! {
    pub struct ModuleStartup {
        _: 2,
        validity: StartupValidity,
        data_loss_count: u32,
        _: 54,
    }
}

record! {
    pub struct InjectionCapabilities {
        _: 2,
        flags: HealthFlags,
        attributes: HealthAttributes,
        _: 52,
    }
}

enumeration! {
    pub enum InjectionRequest: u8 {
        Inject = 1,
        Clear = 2,
    }
}

record! {
    pub struct HealthInjection {
        request: InjectionRequest,
        _: 3,
        flags: HealthFlags,
        attributes: HealthAttributes,
        _: 52,
    }
}

buffers!(HealthInjection,);

interface! {
    PersistentModule {
        health() -> Reply<ModuleHealth> = b"_NCH",
        startup() -> Reply<ModuleStartup> = b"_NBS",
        injection_capabilities() -> Reply<InjectionCapabilities> = b"_NIC",
        injected_health() -> Reply<ModuleHealth> = b"_NIG",
    }
}

impl PersistentModule {
    pub fn inject(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        injection: &HealthInjection,
    ) -> Result<Option<Reply<Acknowledgment>>> {
        let mut memory = [0; INJECTION_LENGTH];
        let mut writer = Writer::new(&mut memory);
        writer.write(injection)?;
        let argument = Object::Buffer(writer.finish());
        machine.query(host, self.node(), INJECT, &[argument])
    }
}
