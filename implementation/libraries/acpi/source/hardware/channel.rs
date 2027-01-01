// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Platform communications channels: requests in shared memory, announced by a doorbell.

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::size;
use crate::foundation::platform::{
    Location, MICROSECONDS_PER_MILLISECOND, Platform, TICKS_PER_MICROSECOND, TICKS_PER_MILLISECOND,
    Width, wait,
};
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;
use crate::hardware::memory;
use crate::hardware::register::Register;
use crate::machine::host::{Direction, Transaction};
use crate::table::device::channel::{
    Channel, ChannelCommand, ChannelMessage, ChannelStatus, ExtendedChannel, RegisterCheck,
    RegisterUpdate, signature,
};

const COMMAND: u64 = 4;
const STATUS: u64 = 6;
const EXTENDED_FLAGS: u64 = 4;
const EXTENDED_LENGTH: u64 = 8;
const EXTENDED_COMMAND: u64 = 12;
const COMMAND_LENGTH: u64 = 4;

const PATIENCE: u64 = 500;
const SHORTEST_TIMEOUT: u64 = 1_000 * MICROSECONDS_PER_MILLISECOND;
const MINUTE: u64 = 60_000 * TICKS_PER_MILLISECOND;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protocol {
    Generic,
    Extended,
    Register,
}

impl Protocol {
    const fn header_length(self) -> u64 {
        match self {
            Self::Generic => 8,
            Self::Extended => 16,
            Self::Register => 4,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Update {
    register: Register,
    preserved: u64,
    written: u64,
}

impl Update {
    fn new(update: &RegisterUpdate) -> Result<Option<Self>> {
        if !update.register.is_present() {
            return Ok(None);
        }
        Ok(Some(Self {
            register: Register::new(&update.register)?,
            preserved: update.preserve,
            written: update.write,
        }))
    }

    fn perform(self, platform: &mut dyn Platform) -> Result<()> {
        let kept = if self.preserved == 0 {
            0
        } else {
            self.register.read(platform)? & self.preserved
        };
        self.register.write(platform, kept | self.written)
    }
}

#[derive(Clone, Copy, Debug)]
struct Check {
    register: Register,
    mask: u64,
}

impl Check {
    fn new(check: &RegisterCheck) -> Result<Option<Self>> {
        if !check.register.is_present() {
            return Ok(None);
        }
        Ok(Some(Self {
            register: Register::new(&check.register)?,
            mask: check.mask,
        }))
    }

    fn is_set(self, platform: &mut dyn Platform) -> Result<bool> {
        Ok(self.register.read(platform)? & self.mask != 0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Command {
    pub code: u32,
    pub announces_completion: bool,
}

#[derive(Clone, Debug)]
pub struct Communication {
    number: u8,
    protocol: Protocol,
    is_responder: bool,
    address: u64,
    length: u64,
    doorbell: Option<Update>,
    acknowledgement: Option<Update>,
    completion: Option<Check>,
    completion_update: Option<Update>,
    error: Option<Check>,
    latency: u32,
    turnaround: u32,
    maximum_rate: u32,
    completed_at: Option<u64>,
    minute: u64,
    sent: u32,
}

impl Communication {
    pub fn new(channel: &Channel<'_>, number: u8) -> Result<Self> {
        let channel = match channel {
            Channel::Generic(channel) => Self {
                address: channel.address,
                length: channel.length,
                doorbell: Update::new(&channel.doorbell)?,
                latency: channel.latency_microseconds,
                turnaround: channel.minimum_turnaround_microseconds.into(),
                maximum_rate: channel.maximum_rate,
                ..Self::empty(number, Protocol::Generic)
            },
            Channel::Reduced(channel) => Self {
                address: channel.address,
                length: channel.length,
                doorbell: Update::new(&channel.doorbell)?,
                latency: channel.latency_microseconds,
                turnaround: channel.minimum_turnaround_microseconds.into(),
                maximum_rate: channel.maximum_rate,
                ..Self::empty(number, Protocol::Generic)
            },
            Channel::AcknowledgedReduced(channel) => Self {
                address: channel.address,
                length: channel.length,
                doorbell: Update::new(&channel.doorbell)?,
                acknowledgement: Update::new(&channel.acknowledgement)?,
                latency: channel.latency_microseconds,
                turnaround: channel.minimum_turnaround_microseconds.into(),
                maximum_rate: channel.maximum_rate,
                ..Self::empty(number, Protocol::Generic)
            },
            Channel::Initiator(channel) => Self::extended(channel, number, false)?,
            Channel::Responder(channel) => Self::extended(channel, number, true)?,
            Channel::Register(channel) => Self {
                address: channel.address,
                length: channel.length,
                doorbell: Update::new(&channel.doorbell)?,
                completion: Check::new(&channel.completion)?,
                error: Check::new(&channel.error)?,
                latency: channel.latency_microseconds,
                turnaround: channel.minimum_turnaround_microseconds,
                ..Self::empty(number, Protocol::Register)
            },
            Channel::Unknown { .. } => return Err(Error::Unsupported),
        };
        let end = channel.address.checked_add(channel.length);
        if end.is_none() || channel.length < channel.protocol.header_length() {
            return Err(Error::InvalidStructure { position: 0 });
        }
        Ok(channel)
    }

    fn extended(channel: &ExtendedChannel, number: u8, is_responder: bool) -> Result<Self> {
        Ok(Self {
            is_responder,
            address: channel.address,
            length: channel.length.into(),
            doorbell: Update::new(&channel.doorbell)?,
            acknowledgement: Update::new(&channel.acknowledgement)?,
            completion: Check::new(&channel.completion)?,
            completion_update: Update::new(&channel.completion_update)?,
            error: Check::new(&channel.error)?,
            latency: channel.latency_microseconds,
            turnaround: channel.minimum_turnaround_microseconds,
            maximum_rate: channel.maximum_rate,
            ..Self::empty(number, Protocol::Extended)
        })
    }

    const fn empty(number: u8, protocol: Protocol) -> Self {
        Self {
            number,
            protocol,
            is_responder: false,
            address: 0,
            length: 0,
            doorbell: None,
            acknowledgement: None,
            completion: None,
            completion_update: None,
            error: None,
            latency: 0,
            turnaround: 0,
            maximum_rate: 0,
            completed_at: None,
            minute: 0,
            sent: 0,
        }
    }

    #[must_use]
    pub const fn capacity(&self) -> u64 {
        self.length.saturating_sub(self.protocol.header_length())
    }

    pub fn is_complete(&self, platform: &mut dyn Platform) -> Result<bool> {
        match (self.protocol, self.completion) {
            (Protocol::Generic, _) => Ok(self.status(platform)?.is_complete),
            (_, Some(check)) => check.is_set(platform),
            (_, None) => Ok(true),
        }
    }

    pub fn acknowledge(&self, platform: &mut dyn Platform) -> Result<()> {
        self.acknowledgement
            .map_or(Ok(()), |update| update.perform(platform))
    }

    pub fn send(
        &mut self,
        platform: &mut dyn Platform,
        command: Command,
        data: &[u8],
    ) -> Result<()> {
        let length = u64::try_from(data.len())?;
        if self.is_responder {
            return Err(Error::Unsupported);
        }
        if length > self.capacity() {
            return Err(Error::InsufficientSpace);
        }
        if !self.is_complete(platform)? {
            return Err(Error::Pending);
        }
        self.admit(platform.time())?;
        let signature = signature(self.number);
        self.write_header(platform, 0, Width::DoubleWord, signature.into())?;
        memory::write(platform, self.data_address(), data)?;
        self.write_command(platform, command, length)?;
        self.ring(platform)
    }

    pub fn receive(&mut self, platform: &mut dyn Platform, buffer: &mut [u8]) -> Result<usize> {
        if !self.is_complete(platform)? {
            return Err(Error::Pending);
        }
        self.completed_at = Some(platform.time());
        let has_failed = match (self.protocol, self.error) {
            (Protocol::Generic, _) => self.status(platform)?.has_failed,
            (_, Some(check)) => check.is_set(platform)?,
            (_, None) => false,
        };
        if has_failed {
            return Err(Error::DeviceFailure);
        }
        self.read_data(platform, buffer)
    }

    pub fn execute(
        &mut self,
        platform: &mut dyn Platform,
        command: Command,
        request: &[u8],
        response: &mut [u8],
    ) -> Result<usize> {
        self.submit(platform, command, request)?;
        self.receive(platform, response)
    }

    pub fn converse<'memory, Message: ChannelMessage<'memory>>(
        &mut self,
        platform: &mut dyn Platform,
        message: &Message,
        memory: &'memory mut [u8],
    ) -> Result<Message> {
        let mut writer = Writer::new(memory);
        writer.write(message)?;
        let command = Command {
            code: Message::COMMAND,
            announces_completion: false,
        };
        self.submit(platform, command, writer.written())?;
        let length = self.receive(platform, memory)?;
        Reader::new(memory.get(..length).unwrap_or_default()).read()
    }

    pub fn accept(
        &self,
        platform: &mut dyn Platform,
        buffer: &mut [u8],
    ) -> Result<Option<(Command, usize)>> {
        if !self.is_responder {
            return Err(Error::Unsupported);
        }
        self.acknowledge(platform)?;
        if self.is_complete(platform)? {
            return Ok(None);
        }
        let flags = self.read_header(platform, EXTENDED_FLAGS, Width::DoubleWord)?;
        let code = self.read_header(platform, EXTENDED_COMMAND, Width::DoubleWord)?;
        let command = Command {
            code: u32::try_from(code)?,
            announces_completion: flags & 1 != 0,
        };
        Ok(Some((command, self.read_data(platform, buffer)?)))
    }

    pub fn respond(
        &self,
        platform: &mut dyn Platform,
        command: Command,
        data: &[u8],
    ) -> Result<()> {
        let length = u64::try_from(data.len())?;
        if !self.is_responder {
            return Err(Error::Unsupported);
        }
        if length > self.capacity() {
            return Err(Error::InsufficientSpace);
        }
        memory::write(platform, self.data_address(), data)?;
        let length = length.saturating_add(COMMAND_LENGTH);
        self.write_header(platform, EXTENDED_LENGTH, Width::DoubleWord, length)?;
        if let Some(update) = self.completion_update {
            update.perform(platform)?;
        }
        if command.announces_completion {
            self.ring(platform)?;
        }
        Ok(())
    }

    pub fn exchange(
        &mut self,
        platform: &mut dyn Platform,
        transaction: &mut Transaction<'_>,
    ) -> Result<()> {
        let position = match self.protocol {
            Protocol::Generic => COMMAND,
            Protocol::Extended => EXTENDED_COMMAND,
            Protocol::Register => return Err(Error::Unsupported),
        };
        let start = u64::from(transaction.offset);
        let end = start.saturating_add(transaction.bits.div_ceil(8).into());
        if transaction.direction == Direction::Read || !(start..end).contains(&position) {
            return Ok(());
        }
        let length = size(self.length).min(transaction.buffer.len());
        let region = transaction.buffer.get_mut(..length).unwrap_or_default();
        let timeout = self.timeout();
        wait(platform, timeout, |platform| self.is_complete(platform))?;
        memory::write(platform, self.address, region)?;
        self.clear_completion(platform)?;
        self.ring(platform)?;
        wait(platform, timeout, |platform| self.is_complete(platform))?;
        self.completed_at = Some(platform.time());
        memory::read(platform, self.address, region)
    }

    fn submit(
        &mut self,
        platform: &mut dyn Platform,
        command: Command,
        request: &[u8],
    ) -> Result<()> {
        let timeout = self.timeout();
        wait(platform, timeout, |platform| {
            self.send(platform, command, request).map(|()| true)
        })?;
        wait(platform, timeout, |platform| self.is_complete(platform))
    }

    fn timeout(&self) -> u64 {
        u64::from(self.latency)
            .saturating_mul(PATIENCE)
            .max(SHORTEST_TIMEOUT)
    }

    fn admit(&mut self, now: u64) -> Result<()> {
        let turnaround = u64::from(self.turnaround).saturating_mul(TICKS_PER_MICROSECOND);
        let is_resting = self
            .completed_at
            .is_some_and(|completed| now.saturating_sub(completed) < turnaround);
        if now.saturating_sub(self.minute) >= MINUTE {
            self.minute = now;
            self.sent = 0;
        }
        let is_exhausted = self.maximum_rate != 0 && self.sent >= self.maximum_rate;
        if is_resting || is_exhausted {
            return Err(Error::Pending);
        }
        self.sent = self.sent.saturating_add(1);
        Ok(())
    }

    fn write_command(
        &self,
        platform: &mut dyn Platform,
        command: Command,
        length: u64,
    ) -> Result<()> {
        match self.protocol {
            Protocol::Generic => {
                let command = ChannelCommand {
                    code: u8::try_from(command.code)?,
                    announces_completion: command.announces_completion,
                };
                self.write_header(platform, COMMAND, Width::Word, command.to_bits()?.into())?;
            }
            Protocol::Extended => {
                let flags = command.announces_completion.into();
                let length = length.saturating_add(COMMAND_LENGTH);
                self.write_header(platform, EXTENDED_FLAGS, Width::DoubleWord, flags)?;
                self.write_header(platform, EXTENDED_LENGTH, Width::DoubleWord, length)?;
                let code = command.code.into();
                self.write_header(platform, EXTENDED_COMMAND, Width::DoubleWord, code)?;
            }
            Protocol::Register => {}
        }
        self.clear_completion(platform)
    }

    fn clear_completion(&self, platform: &mut dyn Platform) -> Result<()> {
        if self.protocol == Protocol::Generic {
            return self.write_header(platform, STATUS, Width::Word, 0);
        }
        self.completion_update
            .map_or(Ok(()), |update| update.perform(platform))
    }

    fn ring(&self, platform: &mut dyn Platform) -> Result<()> {
        self.doorbell
            .map_or(Ok(()), |update| update.perform(platform))
    }

    fn status(&self, platform: &mut dyn Platform) -> Result<ChannelStatus> {
        let status = self.read_header(platform, STATUS, Width::Word)?;
        let status = u16::try_from(status)?;
        Ok(ChannelStatus::from_bits(status))
    }

    fn read_data(&self, platform: &mut dyn Platform, buffer: &mut [u8]) -> Result<usize> {
        let available = if self.protocol == Protocol::Extended {
            self.read_header(platform, EXTENDED_LENGTH, Width::DoubleWord)?
                .saturating_sub(COMMAND_LENGTH)
                .min(self.capacity())
        } else {
            self.capacity()
        };
        let length = size(available).min(buffer.len());
        let target = buffer.get_mut(..length).unwrap_or_default();
        memory::read(platform, self.data_address(), target)?;
        Ok(length)
    }

    const fn data_address(&self) -> u64 {
        self.address.wrapping_add(self.protocol.header_length())
    }

    fn read_header(&self, platform: &mut dyn Platform, position: u64, width: Width) -> Result<u64> {
        let address = self.address.wrapping_add(position);
        platform.read(Location::Memory { address }, width)
    }

    fn write_header(
        &self,
        platform: &mut dyn Platform,
        position: u64,
        width: Width,
        value: u64,
    ) -> Result<()> {
        let address = self.address.wrapping_add(position);
        platform.write(Location::Memory { address }, width, value)
    }
}
