// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The error status block, in which firmware reports hardware errors section by section.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::decimal::CodedDecimal;
use crate::foundation::error::{Error, Result};
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::layout::{Layout, Selected, size, wide};
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::text::FixedText;
use crate::foundation::writer::Writer;

const STAMPED_REVISION: u16 = 0x0300;
pub(crate) const HEADER_LENGTH: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ErrorStatus<'data> {
    pub has_uncorrectable: bool,
    pub has_correctable: bool,
    pub has_several_uncorrectable: bool,
    pub has_several_correctable: bool,
    pub severity: ErrorSeverity,
    pub sections: List<'data, ErrorSection<'data>>,
    pub raw_data: &'data [u8],
}

enumeration! {
    pub enum ErrorSeverity: u32 {
        Recoverable = 0,
        Fatal = 1,
        Corrected = 2,
        Informational = 3,
    }
}

record! {
    struct StatusHeader {
        summary: StatusSummary,
        raw_data_offset: u32,
        raw_data_length: u32,
        sections_length: u32,
        severity: ErrorSeverity,
    }
}

bits! {
    struct StatusSummary: u32 {
        has_uncorrectable: bool = 0,
        has_correctable: bool = 1,
        has_several_uncorrectable: bool = 2,
        has_several_correctable: bool = 3,
        section_count: u16 = 4..=13,
    }
}

pub(crate) fn measure_status(header: &[u8; HEADER_LENGTH]) -> Result<Option<u64>> {
    let header: StatusHeader = Reader::new(header).read()?;
    if header.summary == StatusSummary::default() {
        return Ok(None);
    }
    let sections_end = wide(HEADER_LENGTH).saturating_add(header.sections_length.into());
    let raw_data_end = match header.raw_data_length {
        0 => 0,
        length => u64::from(header.raw_data_offset).saturating_add(length.into()),
    };
    Ok(Some(sections_end.max(raw_data_end)))
}

impl<'data> Layout<'data> for ErrorStatus<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let mut ahead = reader.clone();
        let header: StatusHeader = ahead.read()?;
        let sections = ahead.split(size(header.sections_length))?;
        let mut raw_data: &[u8] = &[];
        if header.raw_data_length != 0 {
            let mut raw = reader.clone();
            raw.skip(size(header.raw_data_offset))?;
            raw_data = raw.take(size(header.raw_data_length))?;
            if raw.position() > ahead.position() {
                ahead = raw;
            }
        }
        *reader = ahead;
        Ok(Self {
            has_uncorrectable: header.summary.has_uncorrectable,
            has_correctable: header.summary.has_correctable,
            has_several_uncorrectable: header.summary.has_several_uncorrectable,
            has_several_correctable: header.summary.has_several_correctable,
            severity: header.severity,
            sections: List::from_reader(&sections),
            raw_data,
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let mut sections = Writer::measuring();
        sections.write(&self.sections)?;
        let raw_data_offset = if self.raw_data.is_empty() {
            0
        } else {
            sections.position().saturating_add(HEADER_LENGTH)
        };
        writer.write(&StatusHeader {
            summary: StatusSummary {
                has_uncorrectable: self.has_uncorrectable,
                has_correctable: self.has_correctable,
                has_several_uncorrectable: self.has_several_uncorrectable,
                has_several_correctable: self.has_several_correctable,
                section_count: self.sections.selector()?.try_into()?,
            },
            raw_data_offset: raw_data_offset.try_into()?,
            raw_data_length: self.raw_data.len().try_into()?,
            sections_length: sections.position().try_into()?,
            severity: self.severity,
        })?;
        writer.write(&self.sections)?;
        writer.append(self.raw_data)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ErrorSection<'data> {
    pub kind: UniversallyUniqueIdentifier,
    pub severity: ErrorSeverity,
    pub revision: u16,
    pub flags: SectionFlags,
    pub unit: Option<UniversallyUniqueIdentifier>,
    pub unit_text: Option<FixedText<20>>,
    pub time: Option<ErrorTime>,
    pub data: &'data [u8],
}

bits! {
    pub struct SectionFlags: u8 {
        is_primary: bool = 0,
        has_containment_warning: bool = 1,
        has_reset: bool = 2,
        exceeds_threshold: bool = 3,
        is_resource_inaccessible: bool = 4,
        is_latent: bool = 5,
        is_propagated: bool = 6,
        has_overflowed: bool = 7,
    }
}

record! {
    pub struct ErrorTime {
        second: CodedDecimal,
        minute: CodedDecimal,
        hour: CodedDecimal,
        flags: ErrorTimeFlags,
        day: CodedDecimal,
        month: CodedDecimal,
        year: CodedDecimal,
        century: CodedDecimal,
    }
}

bits! {
    pub struct ErrorTimeFlags: u8 {
        is_precise: bool = 0,
    }
}

record! {
    struct SectionHeader {
        kind: UniversallyUniqueIdentifier,
        severity: ErrorSeverity,
        revision: u16,
        validity: SectionValidity,
        flags: SectionFlags,
        length: u32,
        unit: UniversallyUniqueIdentifier,
        unit_text: FixedText<20> = FixedText::new([0; 20]),
    }
}

bits! {
    struct SectionValidity: u8 {
        has_unit: bool = 0,
        has_unit_text: bool = 1,
        has_time: bool = 2,
    }
}

impl<'data> Layout<'data> for ErrorSection<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let mut ahead = reader.clone();
        let header: SectionHeader = ahead.read()?;
        let time = if header.revision >= STAMPED_REVISION {
            Some(ahead.read()?)
        } else {
            None
        };
        let data = ahead.take(size(header.length))?;
        *reader = ahead;
        Ok(Self {
            kind: header.kind,
            severity: header.severity,
            revision: header.revision,
            flags: header.flags,
            unit: header.validity.has_unit.then_some(header.unit),
            unit_text: header.validity.has_unit_text.then_some(header.unit_text),
            time: time.filter(|_| header.validity.has_time),
            data,
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let is_stamped = self.revision >= STAMPED_REVISION;
        if self.time.is_some() && !is_stamped {
            return Err(Error::ValueOutOfRange);
        }
        let empty = SectionHeader::default();
        writer.write(&SectionHeader {
            kind: self.kind,
            severity: self.severity,
            revision: self.revision,
            validity: SectionValidity {
                has_unit: self.unit.is_some(),
                has_unit_text: self.unit_text.is_some(),
                has_time: self.time.is_some(),
            },
            flags: self.flags,
            length: self.data.len().try_into()?,
            unit: self.unit.unwrap_or(empty.unit),
            unit_text: self.unit_text.unwrap_or(empty.unit_text),
        })?;
        if is_stamped {
            writer.write(&self.time.unwrap_or_default())?;
        }
        writer.append(self.data)
    }
}
