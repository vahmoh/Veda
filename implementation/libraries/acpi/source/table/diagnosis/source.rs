// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The hardware error source table (HEST), which describes how errors are announced.

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::layout::patch;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::variant::{close_span, tagged};
use crate::foundation::writer::Writer;
use crate::table::system::header::{Content, Description};

const BANK_LENGTH: usize = 28;
const FIRST_SIZED_KIND: u16 = 12;

record! {
    pub struct ErrorSources<'data> in Content {
        let count: u32 = sources,
        sources: List<'data, ErrorSource<'data>>[count ..],
    }
}

impl<'data> Description<'data> for ErrorSources<'data> {
    const SIGNATURE: [u8; 4] = *b"HEST";
    const REVISION: u8 = 2;
}

tagged! {
    pub enum ErrorSource<'data> in SourceFrame {
        MachineCheckException(MachineCheckException<'data>) = 0,
        CorrectedMachineCheck(MachineCheck<'data>) = 1,
        NonMaskableInterrupt(NonMaskableInterrupt) = 2,
        ExpressRootPort(ExpressRootPort) = 6,
        ExpressEndpoint(ExpressEndpoint) = 7,
        ExpressBridge(ExpressBridge) = 8,
        Generic(GenericSource) = 9,
        AcknowledgedGeneric(AcknowledgedGenericSource) = 10,
        DeferredMachineCheck(MachineCheck<'data>) = 11,
    }
}

struct SourceFrame;

impl SourceFrame {
    fn open<'data>(reader: &mut Reader<'data>) -> Result<(u64, Reader<'data>)> {
        let mut header = reader.clone();
        let kind: u16 = header.read()?;
        let banked = |position: usize| -> Result<usize> {
            let mut reader = reader.clone();
            reader.skip(position)?;
            let banks = usize::from(reader.read::<u8>()?).saturating_mul(BANK_LENGTH);
            Ok(banks.saturating_add(position))
        };
        let length = match kind {
            0 => banked(32)?.saturating_add(8),
            1 | 11 => banked(44)?.saturating_add(4),
            2 => 20,
            6 => 48,
            7 => 44,
            8 => 56,
            9 => 64,
            10 => 92,
            FIRST_SIZED_KIND.. => header.read::<u16>()?.into(),
            _ => 0,
        };
        if length < size_of::<u32>() {
            return Err(reader.invalid_structure());
        }
        Ok((kind.into(), reader.split(length)?))
    }

    fn close(writer: &mut Writer<'_>, start: usize, kind: u64) -> Result<()> {
        let kind = u16::try_from(kind)?;
        patch(writer, start, &kind)?;
        if kind < FIRST_SIZED_KIND {
            return Ok(());
        }
        close_span::<u16>(writer, start, size_of::<u16>())
    }
}

bits! {
    pub struct SourceFlags: u8 {
        is_firmware_first: bool = 0,
        is_global: bool = 1,
        has_firmware_assistance: bool = 2,
    }
}

record! {
    pub struct MachineCheckException<'data> {
        _: 2,
        identifier: u16,
        _: 2,
        flags: SourceFlags,
        is_enabled: bool,
        preallocated_records: u32,
        sections_per_record: u32,
        global_capability: u64,
        global_control: u64,
        let count: u8 = banks,
        _: 7,
        banks: List<'data, MachineCheckBank>[count],
    }
}

record! {
    pub struct MachineCheck<'data> {
        _: 2,
        identifier: u16,
        _: 2,
        flags: SourceFlags,
        is_enabled: bool,
        preallocated_records: u32,
        sections_per_record: u32,
        notification: Notification,
        let count: u8 = banks,
        _: 3,
        banks: List<'data, MachineCheckBank>[count],
    }
}

record! {
    pub struct MachineCheckBank {
        number: u8,
        keeps_status: bool,
        format: BankFormat,
        _: 1,
        control_register: u32,
        control_data: u64,
        status_register: u32,
        address_register: u32,
        detail_register: u32,
    }
}

enumeration! {
    pub enum BankFormat: u8 {
        Legacy = 0,
        Intel = 1,
        AdvancedMicroDevices = 2,
    }
}

record! {
    pub struct NonMaskableInterrupt {
        _: 2,
        identifier: u16,
        _: 4,
        preallocated_records: u32,
        sections_per_record: u32,
        raw_data_length: u32,
    }
}

record! {
    pub struct ExpressEndpoint {
        _: 2,
        identifier: u16,
        _: 2,
        flags: SourceFlags,
        is_enabled: bool,
        preallocated_records: u32,
        sections_per_record: u32,
        bus: u8,
        segment: u16,
        _: 1,
        device: u16,
        function: u16,
        device_control: u16,
        _: 2,
        uncorrectable_mask: u32,
        uncorrectable_severity: u32,
        correctable_mask: u32,
        advanced_control: u32,
    }
}

record! {
    pub struct ExpressRootPort {
        port: ExpressEndpoint,
        root_command: u32,
    }
}

record! {
    pub struct ExpressBridge {
        bridge: ExpressEndpoint,
        secondary_uncorrectable_mask: u32,
        secondary_uncorrectable_severity: u32,
        secondary_advanced_control: u32,
    }
}

record! {
    pub struct GenericSource {
        _: 2,
        identifier: u16,
        related_source: u16,
        _: 1,
        is_enabled: bool,
        preallocated_records: u32,
        sections_per_record: u32,
        raw_data_length: u32,
        status_address: GenericAddress,
        notification: Notification,
        status_length: u32,
    }
}

record! {
    pub struct AcknowledgedGenericSource {
        source: GenericSource,
        acknowledgement: GenericAddress,
        preserved_bits: u64,
        written_bits: u64,
    }
}

record! {
    pub struct Notification {
        kind: NotificationKind,
        _: u8 = 28,
        writable: WritableSettings,
        poll_interval: u32,
        vector: u32,
        polling_threshold: u32,
        polling_window: u32,
        error_threshold: u32,
        error_window: u32,
    }
}

enumeration! {
    pub enum NotificationKind: u8 {
        Polled = 0,
        ExternalInterrupt = 1,
        LocalInterrupt = 2,
        SystemControlInterrupt = 3,
        NonMaskableInterrupt = 4,
        CorrectedMachineCheckInterrupt = 5,
        MachineCheckException = 6,
        GeneralPurposeSignal = 7,
        SynchronousExternalAbort = 8,
        SystemErrorInterrupt = 9,
        GlobalSystemInterrupt = 10,
        SoftwareDelegatedException = 11,
    }
}

bits! {
    pub struct WritableSettings: u16 {
        kind: bool = 0,
        poll_interval: bool = 1,
        polling_threshold: bool = 2,
        polling_window: bool = 3,
        error_threshold: bool = 4,
        error_window: bool = 5,
    }
}
