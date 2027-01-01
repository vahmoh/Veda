// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Error records that survive a reset, kept through the serialization table.

use crate::foundation::error::{Error, Result};
use crate::foundation::list::{Elements, List};
use crate::foundation::platform::{Location, MICROSECONDS_PER_MILLISECOND, Platform, Width};
use crate::hardware::action::{Access, Phases};
use crate::hardware::memory;
use crate::hardware::register::Register;
use crate::table::diagnosis::serialization::{
    ErrorSerialization, LogAttributes, SerializationAction, SerializationInstruction,
    SerializationStatus, SerializationStep,
};

const NO_RECORD: u64 = u64::MAX;
const FIRST_RECORD: u64 = 0;
const RECORD_LENGTH: u64 = 20;

const LONGEST_LOOP: u32 = 1 << 20;
const LONGEST_DELAY: u64 = 1_000 * MICROSECONDS_PER_MILLISECOND;
const LONGEST_MOVE: u64 = 1 << 26;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogRange {
    pub address: u64,
    pub length: u64,
    pub attributes: LogAttributes,
}

#[derive(Clone, Copy, Debug, Default)]
struct Variables {
    value: u64,
    first: u64,
    second: u64,
    source: u64,
    destination: u64,
    stalled: u64,
    moved: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Continuation {
    Next,
    Skip,
    Jump(u64),
}

#[derive(Clone, Copy, Debug)]
pub struct RecordStore<'data> {
    steps: List<'data, SerializationStep>,
}

impl<'data> RecordStore<'data> {
    #[must_use]
    pub const fn new(table: &ErrorSerialization<'data>) -> Self {
        Self { steps: table.steps }
    }

    pub fn range(&self, platform: &mut dyn Platform) -> Result<LogRange> {
        let address = self.request(platform, SerializationAction::GetLogAddress, 0)?;
        let length = self.request(platform, SerializationAction::GetLogLength, 0)?;
        let attributes = self.request(platform, SerializationAction::GetLogAttributes, 0)?;
        Ok(LogRange {
            address,
            length,
            attributes: LogAttributes::from_bits(attributes),
        })
    }

    pub fn count(&self, platform: &mut dyn Platform) -> Result<u64> {
        self.request(platform, SerializationAction::GetRecordCount, 0)
    }

    pub fn next_identifier(&self, platform: &mut dyn Platform) -> Result<Option<u64>> {
        let action = SerializationAction::GetRecordIdentifier;
        let identifier = self.request(platform, action, 0)?;
        Ok((identifier != NO_RECORD).then_some(identifier))
    }

    pub fn write(&self, platform: &mut dyn Platform, record: &[u8]) -> Result<()> {
        let range = self.range(platform)?;
        let length = u64::try_from(record.len())?;
        if length > range.length {
            return Err(Error::InsufficientSpace);
        }
        memory::write(platform, range.address, record)?;
        let status = self.operate(platform, SerializationAction::BeginWrite, |platform| {
            self.request(platform, SerializationAction::SetRecordOffset, 0)
        })?;
        match status {
            SerializationStatus::Success => Ok(()),
            SerializationStatus::NotEnoughSpace => Err(Error::InsufficientSpace),
            status => Err(failure(status)),
        }
    }

    pub fn read(
        &self,
        platform: &mut dyn Platform,
        identifier: Option<u64>,
        buffer: &mut [u8],
    ) -> Result<Option<usize>> {
        let range = self.range(platform)?;
        let identifier = identifier.unwrap_or(FIRST_RECORD);
        let status = self.operate(platform, SerializationAction::BeginRead, |platform| {
            self.request(platform, SerializationAction::SetRecordOffset, 0)?;
            let action = SerializationAction::SetRecordIdentifier;
            self.request(platform, action, identifier)
        })?;
        if !is_found(status)? {
            return Ok(None);
        }
        let address = range.address.checked_add(RECORD_LENGTH);
        let address = address.ok_or(Error::ValueOutOfRange)?;
        let field = Register::at(Location::Memory { address }, Width::DoubleWord);
        let length = field.read(platform)?;
        if length > range.length {
            return Err(Error::InvalidStructure { position: 0 });
        }
        let length = usize::try_from(length)?;
        let target = buffer.get_mut(..length).ok_or(Error::InsufficientSpace)?;
        memory::read(platform, range.address, target)?;
        Ok(Some(length))
    }

    pub fn clear(&self, platform: &mut dyn Platform, identifier: u64) -> Result<bool> {
        let status = self.operate(platform, SerializationAction::BeginClear, |platform| {
            let action = SerializationAction::SetRecordIdentifier;
            self.request(platform, action, identifier)
        })?;
        is_found(status)
    }

    fn operate(
        &self,
        platform: &mut dyn Platform,
        beginning: SerializationAction,
        prepare: impl FnOnce(&mut dyn Platform) -> Result<u64>,
    ) -> Result<SerializationStatus> {
        self.perform(platform, beginning, 0)?;
        let status = prepare(platform).and_then(|_| self.execute(platform));
        let action = SerializationAction::EndOperation;
        let end = self.perform(platform, action, 0);
        let status = status?;
        end.map(|_| status)
    }

    fn execute(&self, platform: &mut dyn Platform) -> Result<SerializationStatus> {
        let phases = Phases {
            timings: SerializationAction::GetOperationTimings,
            execution: SerializationAction::ExecuteOperation,
            progress: SerializationAction::CheckBusyStatus,
            status: SerializationAction::GetCommandStatus,
        };
        let status = phases.complete(platform, |platform, action| {
            self.perform(platform, action, 0)
        })?;
        Ok(status.into())
    }

    pub fn perform(
        &self,
        platform: &mut dyn Platform,
        action: SerializationAction,
        input: u64,
    ) -> Result<Option<u64>> {
        let mut program = Program::new(self.steps, action);
        let mut variables = Variables {
            value: input,
            ..Variables::default()
        };
        let mut has_steps = false;
        while let Some(step) = program.advance()? {
            has_steps = true;
            match variables.follow(platform, &step)? {
                Continuation::Next => {}
                Continuation::Skip => drop(program.advance()?),
                Continuation::Jump(position) => program.jump(position)?,
            }
        }
        Ok(has_steps.then_some(variables.value))
    }

    fn request(
        &self,
        platform: &mut dyn Platform,
        action: SerializationAction,
        input: u64,
    ) -> Result<u64> {
        self.perform(platform, action, input)?
            .ok_or(Error::Unsupported)
    }
}

#[derive(Clone, Debug)]
struct Program<'data> {
    steps: List<'data, SerializationStep>,
    remaining: Elements<'data, SerializationStep>,
    action: SerializationAction,
    effort: u32,
}

impl<'data> Program<'data> {
    const fn new(steps: List<'data, SerializationStep>, action: SerializationAction) -> Self {
        Self {
            steps,
            remaining: steps.iter(),
            action,
            effort: 0,
        }
    }

    fn advance(&mut self) -> Result<Option<SerializationStep>> {
        for step in self.remaining.by_ref() {
            self.effort = self.effort.saturating_add(1);
            let step = step?;
            if step.action == self.action {
                return Ok(Some(step));
            }
        }
        Ok(None)
    }

    fn jump(&mut self, position: u64) -> Result<()> {
        if self.effort > LONGEST_LOOP {
            return Err(Error::OperationsExhausted);
        }
        self.remaining = self.steps.iter();
        for _ in 0..position {
            self.advance()?.ok_or(Error::IndexOutOfBounds)?;
        }
        Ok(())
    }
}

impl Variables {
    fn follow(
        &mut self,
        platform: &mut dyn Platform,
        step: &SerializationStep,
    ) -> Result<Continuation> {
        let access = Access::of(step);
        match step.instruction {
            SerializationInstruction::ReadRegister => self.value = access?.read(platform)?,
            SerializationInstruction::ReadRegisterValue => {
                self.value = (access?.read(platform)? == step.value).into();
            }
            SerializationInstruction::WriteRegister => access?.write(platform, self.value)?,
            SerializationInstruction::WriteRegisterValue => access?.write(platform, step.value)?,
            SerializationInstruction::NoOperation => {}
            SerializationInstruction::LoadFirstVariable => self.first = access?.read(platform)?,
            SerializationInstruction::LoadSecondVariable => self.second = access?.read(platform)?,
            SerializationInstruction::StoreFirstVariable => access?.write(platform, self.first)?,
            SerializationInstruction::Add => self.first = self.first.wrapping_add(self.second),
            SerializationInstruction::Subtract => {
                self.first = self.second.wrapping_sub(self.first);
            }
            SerializationInstruction::AddValue => {
                let access = access?;
                let value = access.read(platform)?.wrapping_add(step.value);
                access.write(platform, value)?;
            }
            SerializationInstruction::SubtractValue => {
                let access = access?;
                let value = access.read(platform)?.wrapping_sub(step.value);
                access.write(platform, value)?;
            }
            SerializationInstruction::Stall => self.stall(platform, step.value)?,
            SerializationInstruction::StallWhileTrue => {
                let access = access?;
                while access.read(platform)? == step.value {
                    self.stall(platform, self.first)?;
                }
            }
            SerializationInstruction::SkipNextIfTrue => {
                if access?.read(platform)? == step.value {
                    return Ok(Continuation::Skip);
                }
            }
            SerializationInstruction::GoTo => return Ok(Continuation::Jump(step.value)),
            SerializationInstruction::SetSourceBase => self.source = access?.read(platform)?,
            SerializationInstruction::SetDestinationBase => {
                self.destination = access?.read(platform)?;
            }
            SerializationInstruction::MoveData => {
                let offset = access?.read(platform)?;
                self.move_data(platform, offset)?;
            }
            SerializationInstruction::Unknown(_) => return Err(Error::InvalidInstruction),
        }
        Ok(Continuation::Next)
    }

    fn stall(&mut self, platform: &mut dyn Platform, microseconds: u64) -> Result<()> {
        let duration = microseconds.max(1);
        self.stalled = self.stalled.saturating_add(duration);
        if self.stalled > LONGEST_DELAY {
            return Err(Error::TimeExhausted);
        }
        platform.stall(duration);
        Ok(())
    }

    fn move_data(&mut self, platform: &mut dyn Platform, offset: u64) -> Result<()> {
        let source = self.source.wrapping_add(offset);
        let target = self.destination.wrapping_add(offset);
        self.moved = self.moved.saturating_add(self.second);
        if self.moved > LONGEST_MOVE {
            return Err(Error::ValueOutOfRange);
        }
        memory::transfer(platform, source, target, self.second)
    }
}

const fn is_found(status: SerializationStatus) -> Result<bool> {
    match status {
        SerializationStatus::Success => Ok(true),
        SerializationStatus::RecordStoreEmpty | SerializationStatus::RecordNotFound => Ok(false),
        status => Err(failure(status)),
    }
}

const fn failure(status: SerializationStatus) -> Error {
    match status {
        SerializationStatus::HardwareUnavailable => Error::Unsupported,
        _ => Error::DeviceFailure,
    }
}
