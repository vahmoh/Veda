// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The system management bus whose host controller lives in the registers of an embedded controller.

use crate::bytecode::attribute::AccessAttribute;
use crate::foundation::bits::enumeration;
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{MICROSECONDS_PER_MILLISECOND, Platform, wait};
use crate::foundation::slice;
use crate::hardware::controller::EmbeddedController;
use crate::machine::host::{Direction, Transaction};

const PROTOCOL: u8 = 0x00;
const STATUS: u8 = 0x01;
const ADDRESS: u8 = 0x02;
const COMMAND: u8 = 0x03;
const DATA: u8 = 0x04;
const BLOCK_COUNT: u8 = 0x24;
const ALARM_ADDRESS: u8 = 0x25;
const ALARM_DATA: u8 = 0x26;

const LONGEST_BLOCK: usize = 32;
const TIMEOUT: u64 = 1_000 * MICROSECONDS_PER_MILLISECOND;
const CHECKS_PACKETS: u8 = 0x80;
const HAS_ALARM: u8 = 0x40;
const RESULT: u8 = 0x1F;

enumeration! {
    pub enum BusProtocol: u8 {
        WriteQuick = 0x02,
        ReadQuick = 0x03,
        SendByte = 0x04,
        ReceiveByte = 0x05,
        WriteByte = 0x06,
        ReadByte = 0x07,
        WriteWord = 0x08,
        ReadWord = 0x09,
        WriteBlock = 0x0A,
        ReadBlock = 0x0B,
        CallProcess = 0x0C,
        CallBlockProcess = 0x0D,
    }
}

enumeration! {
    pub enum BusStatus: u8 {
        Success = 0x00,
        UnspecifiedFailure = 0x07,
        AddressNotAcknowledged = 0x10,
        DeviceError = 0x11,
        CommandDenied = 0x12,
        UnknownError = 0x13,
        DeviceDenied = 0x17,
        Timeout = 0x18,
        UnsupportedProtocol = 0x19,
        Busy = 0x1A,
        PacketError = 0x1F,
    }
}

impl BusProtocol {
    const fn new(attribute: AccessAttribute, direction: Direction) -> Result<Self> {
        Ok(match (attribute, direction) {
            (AccessAttribute::Quick, Direction::Write) => Self::WriteQuick,
            (AccessAttribute::Quick, Direction::Read) => Self::ReadQuick,
            (AccessAttribute::SendReceive, Direction::Write) => Self::SendByte,
            (AccessAttribute::SendReceive, Direction::Read) => Self::ReceiveByte,
            (AccessAttribute::Byte, Direction::Write) => Self::WriteByte,
            (AccessAttribute::Byte, Direction::Read) => Self::ReadByte,
            (AccessAttribute::Word, Direction::Write) => Self::WriteWord,
            (AccessAttribute::Word, Direction::Read) => Self::ReadWord,
            (AccessAttribute::Block, Direction::Write) => Self::WriteBlock,
            (AccessAttribute::Block, Direction::Read) => Self::ReadBlock,
            (AccessAttribute::ProcessCall, _) => Self::CallProcess,
            (AccessAttribute::BlockProcessCall, _) => Self::CallBlockProcess,
            _ => return Err(Error::Unsupported),
        })
    }

    const fn sends(self) -> bool {
        !matches!(
            self,
            Self::ReadQuick | Self::ReceiveByte | Self::ReadByte | Self::ReadWord | Self::ReadBlock
        )
    }

    const fn response_length(self) -> Option<usize> {
        match self {
            Self::ReceiveByte | Self::ReadByte => Some(1),
            Self::ReadWord | Self::CallProcess => Some(2),
            Self::ReadBlock | Self::CallBlockProcess => None,
            _ => Some(0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusRequest {
    pub protocol: BusProtocol,
    pub address: u8,
    pub command: u8,
    pub length: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Alarm {
    pub address: u8,
    pub data: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct ManagementBus {
    controller: EmbeddedController,
    base: u8,
    query: u8,
    checks_packets: bool,
}

impl ManagementBus {
    #[must_use]
    pub const fn new(controller: EmbeddedController, position: u16, checks_packets: bool) -> Self {
        let [query, base] = position.to_le_bytes();
        Self {
            controller,
            base,
            query,
            checks_packets,
        }
    }

    #[must_use]
    pub const fn query(&self) -> u8 {
        self.query
    }

    pub fn execute(
        &self,
        platform: &mut dyn Platform,
        request: BusRequest,
        data: &mut [u8; LONGEST_BLOCK],
    ) -> Result<(BusStatus, usize)> {
        wait(platform, TIMEOUT, |platform| self.is_idle(platform))?;
        self.write(platform, COMMAND, request.command)?;
        if request.protocol.sends() {
            let length = request.length.min(LONGEST_BLOCK);
            let count = u8::try_from(length)?;
            self.write(platform, BLOCK_COUNT, count)?;
            for (position, byte) in (DATA..).zip(data.iter().take(length)) {
                self.write(platform, position, *byte)?;
            }
        }
        let address = request.address.wrapping_shl(1);
        self.write(platform, ADDRESS, address)?;
        let checks = if self.checks_packets {
            CHECKS_PACKETS
        } else {
            0
        };
        let protocol = u8::from(request.protocol) | checks;
        self.write(platform, PROTOCOL, protocol)?;
        wait(platform, TIMEOUT, |platform| self.is_idle(platform))?;
        let status = BusStatus::from(self.read(platform, STATUS)? & RESULT);
        if status != BusStatus::Success {
            return Ok((status, 0));
        }
        let length = match request.protocol.response_length() {
            Some(length) => length,
            None => usize::from(self.read(platform, BLOCK_COUNT)?).min(LONGEST_BLOCK),
        };
        for (position, byte) in (DATA..).zip(data.iter_mut().take(length)) {
            *byte = self.read(platform, position)?;
        }
        Ok((status, length))
    }

    pub fn exchange(
        &self,
        platform: &mut dyn Platform,
        transaction: &mut Transaction<'_>,
    ) -> Result<()> {
        let [command, address, ..] = transaction.address.to_le_bytes();
        let protocol = BusProtocol::new(transaction.attribute, transaction.direction)?;
        let [status, count, bytes @ ..] = &mut *transaction.buffer else {
            return Err(Error::InsufficientSpace);
        };
        let mut data = slice::padded(bytes);
        let request = BusRequest {
            protocol,
            address,
            command,
            length: match protocol {
                BusProtocol::WriteBlock | BusProtocol::CallBlockProcess => usize::from(*count),
                BusProtocol::WriteWord | BusProtocol::CallProcess => 2,
                BusProtocol::WriteByte | BusProtocol::SendByte => 1,
                _ => 0,
            },
        };
        let (outcome, length) = self.execute(platform, request, &mut data)?;
        *status = outcome.into();
        *count = u8::try_from(length)?;
        slice::copy(data.get(..length).unwrap_or_default(), bytes);
        Ok(())
    }

    pub fn take_alarm(&self, platform: &mut dyn Platform) -> Result<Option<Alarm>> {
        if self.read(platform, STATUS)? & HAS_ALARM == 0 {
            return Ok(None);
        }
        let address = self.read(platform, ALARM_ADDRESS)?.wrapping_shr(1);
        let low = self.read(platform, ALARM_DATA)?;
        let high = self.read(platform, ALARM_DATA.wrapping_add(1))?;
        self.write(platform, STATUS, 0)?;
        Ok(Some(Alarm {
            address,
            data: u16::from_le_bytes([low, high]),
        }))
    }

    fn is_idle(&self, platform: &mut dyn Platform) -> Result<bool> {
        Ok(self.read(platform, PROTOCOL)? == 0)
    }

    fn read(&self, platform: &mut dyn Platform, position: u8) -> Result<u8> {
        self.controller
            .read(platform, self.base.wrapping_add(position))
    }

    fn write(&self, platform: &mut dyn Platform, position: u8, value: u8) -> Result<()> {
        self.controller
            .write(platform, self.base.wrapping_add(position), value)
    }
}
