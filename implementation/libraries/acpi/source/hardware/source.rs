// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Error sources that report through memory: every finding is copied, cleared, acknowledged.

use crate::foundation::address::GenericAddress;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::size;
use crate::foundation::platform::{Location, Platform, Width};
use crate::foundation::reader::Reader;
use crate::hardware::memory;
use crate::hardware::register::Register;
use crate::table::diagnosis::record::BootErrorRecord;
use crate::table::diagnosis::source::{AcknowledgedGenericSource, ErrorSource, GenericSource};
use crate::table::diagnosis::status::{ErrorStatus, HEADER_LENGTH, measure_status};

#[derive(Clone, Copy, Debug)]
struct Acknowledgement {
    register: Register,
    preserved_bits: u64,
    written_bits: u64,
}

impl Acknowledgement {
    fn send(self, platform: &mut dyn Platform) -> Result<()> {
        let preserved = self.register.read(platform)? & self.preserved_bits;
        let value = preserved | self.written_bits;
        self.register.write(platform, value)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ErrorReporter {
    pointer: Register,
    capacity: u64,
    acknowledgement: Option<Acknowledgement>,
}

impl ErrorReporter {
    pub fn new(source: &ErrorSource<'_>) -> Result<Self> {
        match source {
            ErrorSource::Generic(source) => Self::silent(source),
            ErrorSource::AcknowledgedGeneric(source) => Self::acknowledging(source),
            _ => Err(Error::Unsupported),
        }
    }

    fn silent(source: &GenericSource) -> Result<Self> {
        if source.status_address == GenericAddress::ABSENT {
            return Err(Error::Unsupported);
        }
        Ok(Self {
            pointer: Register::new(&source.status_address)?,
            capacity: source.status_length.into(),
            acknowledgement: None,
        })
    }

    fn acknowledging(source: &AcknowledgedGenericSource) -> Result<Self> {
        let mut reporter = Self::silent(&source.source)?;
        if source.acknowledgement != GenericAddress::ABSENT {
            reporter.acknowledgement = Some(Acknowledgement {
                register: Register::new(&source.acknowledgement)?,
                preserved_bits: source.preserved_bits,
                written_bits: source.written_bits,
            });
        }
        Ok(reporter)
    }

    #[must_use]
    pub const fn capacity(&self) -> u64 {
        self.capacity
    }

    pub fn take<'memory>(
        &self,
        platform: &mut dyn Platform,
        memory: &'memory mut [u8],
    ) -> Result<Option<ErrorStatus<'memory>>> {
        let address = self.pointer.read(platform)?;
        if address == 0 {
            return Ok(None);
        }
        let Some(report) = take_report(platform, address, self.capacity, memory)? else {
            return Ok(None);
        };
        if let Some(acknowledgement) = self.acknowledgement {
            acknowledgement.send(platform)?;
        }
        Reader::new(report.bytes).read().map(Some)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BootErrors {
    address: u64,
    remaining: u64,
}

impl BootErrors {
    #[must_use]
    pub fn new(table: &BootErrorRecord) -> Self {
        Self {
            address: table.address,
            remaining: table.length.into(),
        }
    }

    pub fn take<'memory>(
        &mut self,
        platform: &mut dyn Platform,
        memory: &'memory mut [u8],
    ) -> Result<Option<ErrorStatus<'memory>>> {
        let Some(report) = take_report(platform, self.address, self.remaining, memory)? else {
            return Ok(None);
        };
        self.address = self.address.saturating_add(report.length);
        self.remaining = self.remaining.saturating_sub(report.length);
        Reader::new(report.bytes).read().map(Some)
    }
}

#[derive(Clone, Copy, Debug)]
struct Report<'memory> {
    bytes: &'memory [u8],
    length: u64,
}

fn take_report<'memory>(
    platform: &mut dyn Platform,
    address: u64,
    capacity: u64,
    memory: &'memory mut [u8],
) -> Result<Option<Report<'memory>>> {
    let mut header = [0; HEADER_LENGTH];
    if size(capacity) < header.len() {
        return Ok(None);
    }
    memory::read(platform, address, &mut header)?;
    let Some(length) = measure_status(&header)? else {
        return Ok(None);
    };
    let bytes: &[u8] = if length <= capacity {
        let target = memory.get_mut(..size(length));
        let target = target.ok_or(Error::InsufficientSpace)?;
        memory::read(platform, address, target)?;
        target
    } else {
        &[]
    };
    platform.write(Location::Memory { address }, Width::DoubleWord, 0)?;
    Ok(Some(Report { bytes, length }))
}
