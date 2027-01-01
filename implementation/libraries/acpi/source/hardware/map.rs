// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The system address map: every range of memory and its purpose, one range per call.

use core::iter::FusedIterator;

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::size;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::writer::Writer;

pub const INTERRUPT: u8 = 0x15;
pub const LONGEST_RANGE: usize = 24;

const CAPACITY: u32 = 24;
const FUNCTION: u32 = 0xE820;
const SIGNATURE: u32 = u32::from_be_bytes(*b"SMAP");
const MOST_RANGES: u16 = 1 << 12;

record! {
    pub struct MemoryRange {
        address: u64,
        length: u64,
        kind: MemoryRangeKind,
        attributes: Option<MemoryRangeAttributes>,
    }
}

enumeration! {
    pub enum MemoryRangeKind: u32 {
        Usable = 1,
        Reserved = 2,
        DescriptionTables = 3,
        NonVolatileStorage = 4,
        Defective = 5,
        Disabled = 6,
        Persistent = 7,
        Unaccepted = 8,
    }
}

bits! {
    pub struct MemoryRangeAttributes: u32 {
        is_enabled: bool = 0,
        is_error_log: bool = 3,
    }
}

enumeration! {
    pub enum FirmwareMemoryKind: u32 {
        Reserved = 0,
        LoaderCode = 1,
        LoaderData = 2,
        BootServicesCode = 3,
        BootServicesData = 4,
        RuntimeServicesCode = 5,
        RuntimeServicesData = 6,
        Conventional = 7,
        Unusable = 8,
        DescriptionTables = 9,
        NonVolatileStorage = 10,
        DeviceMemory = 11,
        DevicePorts = 12,
        ProcessorCode = 13,
        Persistent = 14,
        Unaccepted = 15,
    }
}

impl From<FirmwareMemoryKind> for MemoryRangeKind {
    fn from(kind: FirmwareMemoryKind) -> Self {
        match kind {
            FirmwareMemoryKind::LoaderCode
            | FirmwareMemoryKind::LoaderData
            | FirmwareMemoryKind::BootServicesCode
            | FirmwareMemoryKind::BootServicesData
            | FirmwareMemoryKind::Conventional => Self::Usable,
            FirmwareMemoryKind::DescriptionTables => Self::DescriptionTables,
            FirmwareMemoryKind::NonVolatileStorage => Self::NonVolatileStorage,
            FirmwareMemoryKind::Persistent => Self::Persistent,
            FirmwareMemoryKind::Unaccepted => Self::Unaccepted,
            _ => Self::Reserved,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registers {
    pub accumulator: u32,
    pub base: u32,
    pub counter: u32,
    pub data: u32,
    pub has_carry: bool,
}

impl Registers {
    pub fn answer(&mut self, ranges: &[MemoryRange], memory: &mut [u8]) {
        let answer = self.find(ranges, memory);
        self.has_carry = answer.is_none();
        if let Some((length, continuation)) = answer {
            self.accumulator = SIGNATURE;
            self.base = continuation;
            self.counter = length;
        }
    }

    fn find(&self, ranges: &[MemoryRange], memory: &mut [u8]) -> Option<(u32, u32)> {
        if self.accumulator != FUNCTION || self.data != SIGNATURE {
            return None;
        }
        let mut rest = ranges.get(size(self.base)..)?.iter();
        let mut range = *rest.next()?;
        let capacity = size(self.counter).min(memory.len());
        range.attributes = range.attributes.filter(|_| capacity >= LONGEST_RANGE);
        let mut writer = Writer::new(memory.get_mut(..capacity)?);
        writer.write(&range).ok()?;
        let length = u32::try_from(writer.position()).ok()?;
        let continuation = rest.next().and_then(|_| self.base.checked_add(1));
        Some((length, continuation.unwrap_or_default()))
    }
}

#[derive(Clone, Debug)]
pub struct MemoryMap<Call> {
    call: Call,
    continuation: Option<u32>,
    remaining: u16,
}

impl<Call: FnMut(&mut Registers, &mut [u8; LONGEST_RANGE])> MemoryMap<Call> {
    pub const fn new(call: Call) -> Self {
        Self {
            call,
            continuation: Some(0),
            remaining: MOST_RANGES,
        }
    }

    fn ask(&mut self, continuation: u32) -> Result<Option<MemoryRange>> {
        let mut registers = Registers {
            accumulator: FUNCTION,
            base: continuation,
            counter: CAPACITY,
            data: SIGNATURE,
            has_carry: false,
        };
        let mut memory = [0; LONGEST_RANGE];
        (self.call)(&mut registers, &mut memory);
        if registers.has_carry {
            let is_first = continuation == 0;
            return if is_first {
                Err(Error::Unsupported)
            } else {
                Ok(None)
            };
        }
        if registers.accumulator != SIGNATURE {
            return Err(Error::SignatureMismatch);
        }
        let answer = memory.get(..size(registers.counter));
        let range = Reader::new(answer.ok_or(Error::ValueOutOfRange)?).read()?;
        let remaining = self.remaining.checked_sub(1);
        self.remaining = remaining.ok_or(Error::OperationsExhausted)?;
        self.continuation = Some(registers.base).filter(|base| *base != 0);
        Ok(Some(range))
    }
}

impl<Call: FnMut(&mut Registers, &mut [u8; LONGEST_RANGE])> Iterator for MemoryMap<Call> {
    type Item = Result<MemoryRange>;

    fn next(&mut self) -> Option<Self::Item> {
        let continuation = self.continuation.take()?;
        self.ask(continuation).transpose()
    }
}

impl<Call: FnMut(&mut Registers, &mut [u8; LONGEST_RANGE])> FusedIterator for MemoryMap<Call> {}
