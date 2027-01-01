// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// What terms evaluate to and what operators accept, as far as it is known beforehand.

use crate::bytecode::operation::{Argument, Operation};
use crate::language::syntax::tree::{Cell, Kind, Node, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Types(u32);

impl Types {
    pub(crate) const NOTHING: Self = Self(0);
    pub(crate) const ANYTHING: Self = Self(u32::MAX);
    pub(crate) const INTEGER: Self = Self::single(1);
    pub(crate) const STRING: Self = Self::single(2);
    pub(crate) const BUFFER: Self = Self::single(3);
    pub(crate) const PACKAGE: Self = Self::single(4);
    pub(crate) const FIELD_UNIT: Self = Self::single(5);
    const DEVICE: Self = Self::single(6);
    const EVENT: Self = Self::single(7);
    const MUTEX: Self = Self::single(9);
    const REGION: Self = Self::single(10);
    const POWER_RESOURCE: Self = Self::single(11);
    const PROCESSOR: Self = Self::single(12);
    const THERMAL_ZONE: Self = Self::single(13);
    const BUFFER_FIELD: Self = Self::single(14);
    const HANDLE: Self = Self::single(15);
    const DEBUG: Self = Self::single(16);
    const REFERENCE: Self = Self::single(20);

    const FIELD: Self = Self::FIELD_UNIT
        .or(Self::BUFFER_FIELD)
        .or(Self::INTEGER)
        .or(Self::BUFFER);
    const SEQUENCE: Self = Self::STRING
        .or(Self::BUFFER)
        .or(Self::PACKAGE)
        .or(Self::REFERENCE);
    const COMPUTABLE: Self = Self::INTEGER
        .or(Self::STRING)
        .or(Self::BUFFER)
        .or(Self::REFERENCE);
    const NOTIFIABLE: Self = Self::DEVICE.or(Self::PROCESSOR).or(Self::THERMAL_ZONE);
    pub(crate) const OBJECT: Self = Self::NOTIFIABLE
        .or(Self::POWER_RESOURCE)
        .or(Self::REFERENCE);
    pub(crate) const ASSIGNABLE: Self = Self::FIELD
        .or(Self::STRING)
        .or(Self::PACKAGE)
        .or(Self::HANDLE)
        .or(Self::DEBUG)
        .or(Self::REFERENCE);

    const fn single(code: u32) -> Self {
        Self(1_u32.wrapping_shl(code))
    }

    pub(crate) const fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(crate) const fn meets(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    fn of_code(code: u64) -> Self {
        match code {
            5 | 14 => Self::FIELD,
            1..=7 | 9..=15 => code.try_into().map_or(Self::ANYTHING, Self::single),
            _ => Self::ANYTHING,
        }
    }
}

const fn result(operation: Operation) -> Types {
    match operation {
        Operation::Buffer | Operation::ToBuffer | Operation::ConcatenateResources => Types::BUFFER,
        Operation::Package | Operation::VariablePackage => Types::PACKAGE,
        Operation::ToString | Operation::ToDecimalString | Operation::ToHexadecimalString => {
            Types::STRING
        }
        Operation::Concatenate | Operation::Middle => Types::STRING.or(Types::BUFFER),
        Operation::ReferenceOf | Operation::Index => Types::REFERENCE,
        Operation::Dereference | Operation::Store | Operation::CopyObject => Types::ANYTHING,
        _ => Types::INTEGER,
    }
}

pub(crate) const fn expected(operation: Operation, index: usize, place: Argument) -> Types {
    match (operation, index) {
        (Operation::Acquire | Operation::Release, 0) => Types::MUTEX,
        (Operation::Signal | Operation::Reset | Operation::Wait, 0) => Types::EVENT,
        (Operation::Notify, 0) => Types::NOTIFIABLE.or(Types::REFERENCE),
        (Operation::Scope, 0) => Types::OBJECT,
        (Operation::Field | Operation::BankField, 0) => Types::REGION,
        (Operation::IndexField, 0 | 1) | (Operation::BankField, 1) => Types::FIELD_UNIT,
        (Operation::SizeOf | Operation::Index, 0) => Types::SEQUENCE,
        (Operation::Match, 0) => Types::PACKAGE.or(Types::REFERENCE),
        (
            Operation::CreateBitField
            | Operation::CreateByteField
            | Operation::CreateWordField
            | Operation::CreateDoubleWordField
            | Operation::CreateQuadWordField
            | Operation::CreateField
            | Operation::ConcatenateResources,
            0,
        )
        | (Operation::ConcatenateResources, 1) => Types::BUFFER.or(Types::REFERENCE),
        (Operation::Increment | Operation::Decrement, 0) => Types::COMPUTABLE,
        (
            Operation::Store
            | Operation::CopyObject
            | Operation::Concatenate
            | Operation::Return
            | Operation::Name
            | Operation::Dereference
            | Operation::LoadTable,
            _,
        ) => Types::ANYTHING,
        _ if matches!(place, Argument::Term) => Types::COMPUTABLE,
        _ => Types::ANYTHING,
    }
}

impl<Cells: AsRef<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn types(&self, node: Node) -> Types {
        match self.kind(node) {
            Kind::Integer | Kind::Revision => Types::INTEGER,
            Kind::Text => Types::STRING,
            Kind::Debug => Types::DEBUG,
            Kind::Operation(operation) => result(operation),
            Kind::Name | Kind::Segment => {
                let symbol = self.link(node);
                let declaration = symbol.and_then(|symbol| self.declaration(symbol));
                declaration.map_or(Types::ANYTHING, |node| self.declared_types(node))
            }
            _ => Types::ANYTHING,
        }
    }

    fn declared_types(&self, declaration: Node) -> Types {
        let operation = match self.kind(declaration) {
            Kind::Operation(operation) => operation,
            Kind::Unit => return Types::FIELD,
            _ => return Types::ANYTHING,
        };
        let detail = self.child(declaration, 1);
        match operation {
            Operation::Name => match detail.map(|value| (value, self.kind(value))) {
                Some((_, Kind::Name | Kind::Segment)) | None => Types::ANYTHING,
                Some((value, _)) => self.types(value),
            },
            Operation::External => {
                let code = detail.map_or(0, |kind| self.value(kind));
                Types::of_code(code)
            }
            Operation::Device => Types::DEVICE,
            Operation::Event => Types::EVENT,
            Operation::Mutex => Types::MUTEX,
            Operation::OperationRegion | Operation::DataTableRegion => Types::REGION,
            Operation::PowerResource => Types::POWER_RESOURCE,
            Operation::Processor => Types::PROCESSOR,
            Operation::ThermalZone => Types::THERMAL_ZONE,
            Operation::CreateBitField
            | Operation::CreateByteField
            | Operation::CreateWordField
            | Operation::CreateDoubleWordField
            | Operation::CreateQuadWordField
            | Operation::CreateField => Types::FIELD,
            _ => Types::ANYTHING,
        }
    }
}
