// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The error injection table (EINJ), whose actions plant hardware errors for testing.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::table::diagnosis::action::Step;
use crate::table::system::header::{Content, Description};

record! {
    pub struct ErrorInjection<'data> in Content {
        _: u32 = 48,
        _: 4,
        let count: u32 = steps,
        steps: List<'data, InjectionStep>[count ..],
    }
}

impl<'data> Description<'data> for ErrorInjection<'data> {
    const SIGNATURE: [u8; 4] = *b"EINJ";
    const REVISION: u8 = 2;
}

pub type InjectionStep = Step<InjectionAction, InjectionInstruction>;

enumeration! {
    pub enum InjectionAction: u8 {
        BeginOperation = 0x00,
        GetTriggerTable = 0x01,
        SetErrorKind = 0x02,
        GetErrorKinds = 0x03,
        EndOperation = 0x04,
        ExecuteOperation = 0x05,
        CheckBusyStatus = 0x06,
        GetCommandStatus = 0x07,
        SetErrorKindWithAddress = 0x08,
        GetOperationTimings = 0x09,
        SetComponentErrorKind = 0x10,
        GetComponentErrorKinds = 0x11,
        TriggerError = 0xFF,
    }
}

enumeration! {
    pub enum InjectionInstruction: u8 {
        ReadRegister = 0,
        ReadRegisterValue = 1,
        WriteRegister = 2,
        WriteRegisterValue = 3,
        NoOperation = 4,
        FlushCacheLine = 5,
    }
}

enumeration! {
    pub enum InjectionStatus: u8 {
        Success = 0,
        Failure = 1,
        InvalidAccess = 2,
    }
}

bits! {
    pub struct InjectableErrors: u32 {
        processor_correctable: bool = 0,
        processor_uncorrectable: bool = 1,
        processor_fatal: bool = 2,
        memory_correctable: bool = 3,
        memory_uncorrectable: bool = 4,
        memory_fatal: bool = 5,
        express_correctable: bool = 6,
        express_uncorrectable: bool = 7,
        express_fatal: bool = 8,
        platform_correctable: bool = 9,
        platform_uncorrectable: bool = 10,
        platform_fatal: bool = 11,
        link_cache_correctable: bool = 12,
        link_cache_uncorrectable: bool = 13,
        link_cache_fatal: bool = 14,
        link_memory_correctable: bool = 15,
        link_memory_uncorrectable: bool = 16,
        link_memory_fatal: bool = 17,
        has_component_errors: bool = 30,
        vendor_defined: bool = 31,
    }
}

record! {
    pub struct InjectionTrigger<'data> in Span<u32, 8> {
        _: u32 = 16,
        revision: u32,
        _: 4,
        let count: u32 = steps,
        steps: List<'data, InjectionStep>[count ..],
    }
}

record! {
    pub struct InjectionTarget {
        errors: u32,
        vendor_offset: u32,
        validity: TargetValidity,
        processor: u32,
        memory_address: u64,
        memory_mask: u64,
        express_location: ExpressLocation,
    }
}

bits! {
    pub struct TargetValidity: u32 {
        has_processor: bool = 0,
        has_memory: bool = 1,
        has_express: bool = 2,
        has_components: bool = 3,
    }
}

bits! {
    pub struct ExpressLocation: u32 {
        function: u8 = 8..=10,
        device: u8 = 11..=15,
        bus: u8 = 16..=23,
        segment: u8 = 24..=31,
    }
}

bits! {
    pub struct ComponentKinds: u32 {
        processor: bool = 0,
        memory: bool = 1,
        express: bool = 2,
        vendor_defined: bool = 31,
    }
}

record! {
    pub struct ComponentErrors<'data> in Span<u32, 0> {
        _: 4,
        revision: u16,
        let count: u16 = components,
        components: List<'data, ComponentError>[count ..],
    }
}

record! {
    pub struct ComponentError {
        identifier: [u8; 16],
        syndrome: [u8; 16],
    }
}

record! {
    pub struct VendorErrors<'data> in Span<u32, 0> {
        _: 4,
        location: ExpressLocation,
        vendor: u16,
        device: u16,
        revision: u8,
        _: 3,
        data: &'data [u8],
    }
}
