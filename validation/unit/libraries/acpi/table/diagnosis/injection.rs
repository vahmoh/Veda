// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the error injection table and of the structures its registers point to.

use acpi::foundation::address::GenericAddress;
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::diagnosis::action::StepFlags;
use acpi::table::diagnosis::injection::{
    ComponentError, ComponentErrors, ComponentKinds, ErrorInjection, ExpressLocation,
    InjectableErrors, InjectionAction, InjectionInstruction, InjectionStatus, InjectionStep,
    InjectionTarget, InjectionTrigger, TargetValidity, VendorErrors,
};

use crate::{assert_encoding, assert_table, codes, positions, register, seal, wire};

fn steps() -> [InjectionStep; 2] {
    [
        InjectionStep {
            action: InjectionAction::BeginOperation,
            instruction: InjectionInstruction::WriteRegisterValue,
            flags: StepFlags {
                is_register_preserved: true,
            },
            register: GenericAddress {
                width: 32,
                address: 0x5000,
                ..GenericAddress::default()
            },
            value: 1,
            mask: 0xFFFF,
        },
        InjectionStep {
            action: InjectionAction::TriggerError,
            instruction: InjectionInstruction::Unknown(0x77),
            ..InjectionStep::default()
        },
    ]
}

fn encoded_steps() -> Vec<u8> {
    wire![
        [0_u8, 3, 1, 0],
        register(0, 32, 0, 0, 0x5000),
        1_u64,
        0xFFFF_u64,
        [0xFF_u8, 0x77, 0, 0],
        [0_u8; 28],
    ]
}

#[test]
fn the_table_counts_its_steps() {
    let content = wire![48_u32, 0_u32, 2_u32, encoded_steps()];
    let table = seal(*b"EINJ", 2, &content);
    let steps = steps();
    let expected = ErrorInjection {
        steps: List::new(&steps),
    };
    assert_table(&expected, &table);
}

#[test]
fn a_trigger_table_measures_itself() {
    let bytes = wire![16_u32, 5_u32, 80_u32, 2_u32, encoded_steps()];
    let steps = steps();
    let trigger = InjectionTrigger {
        revision: 5,
        steps: List::new(&steps),
    };
    assert_encoding(&trigger, &bytes);
}

#[test]
fn a_missing_step_is_reported_after_the_others() {
    let bytes = wire![16_u32, 5_u32, 80_u32, 3_u32, encoded_steps()];
    let trigger: InjectionTrigger<'_> = Reader::new(&bytes).read().unwrap();
    let steps: Vec<_> = trigger.steps.iter().collect();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[2], Err(Error::UnexpectedEnd { position: 80 }));
}

#[test]
fn a_target_combines_every_kind_of_error() {
    let target = InjectionTarget {
        errors: InjectableErrors {
            processor_uncorrectable: true,
            link_memory_fatal: true,
            has_component_errors: true,
            vendor_defined: true,
            ..InjectableErrors::default()
        }
        .to_bits()
        .unwrap(),
        vendor_offset: 0x24,
        validity: TargetValidity {
            has_express: true,
            has_components: true,
            ..TargetValidity::default()
        },
        processor: 9,
        memory_address: 0x1_0000,
        memory_mask: 0xFFFF_F000,
        express_location: ExpressLocation {
            function: 7,
            device: 0x1F,
            bus: 0x42,
            segment: 0x21,
        },
    };
    let bytes = wire![
        0xC002_0002_u32,
        0x24_u32,
        0b1100_u32,
        9_u32,
        0x1_0000_u64,
        0xFFFF_F000_u64,
        0x2142_FF00_u32,
    ];
    assert_encoding(&target, &bytes);
}

#[test]
fn components_have_kinds_of_their_own() {
    let kinds = ComponentKinds::from_bits(0x8000_0006);
    let expected = ComponentKinds {
        processor: false,
        memory: true,
        express: true,
        vendor_defined: true,
    };
    assert_eq!(kinds, expected);
    assert_eq!(kinds.to_bits(), Ok(0x8000_0006));
    assert_eq!(u8::from(InjectionAction::SetComponentErrorKind), 0x10);
    assert_eq!(u8::from(InjectionAction::GetComponentErrorKinds), 0x11);
}

#[test]
fn extensions_measure_themselves() {
    let errors = [ComponentError {
        identifier: [1; 16],
        syndrome: [2; 16],
    }];
    let components = ComponentErrors {
        revision: 1,
        components: List::new(&errors),
    };
    let bytes = wire![40_u32, 1_u16, 1_u16, [1_u8; 16], [2_u8; 16]];
    assert_encoding(&components, &bytes);
    let vendor = VendorErrors {
        location: ExpressLocation {
            bus: 1,
            ..ExpressLocation::default()
        },
        vendor: 0x8086,
        device: 0x1234,
        revision: 3,
        data: b"details",
    };
    let bytes = wire![
        23_u32,
        0x0001_0000_u32,
        0x8086_u16,
        0x1234_u16,
        [3_u8, 0, 0, 0],
        b"details",
    ];
    assert_encoding(&vendor, &bytes);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        InjectionAction: u8 {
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
        InjectionInstruction: u8 {
            ReadRegister = 0,
            ReadRegisterValue = 1,
            WriteRegister = 2,
            WriteRegisterValue = 3,
            NoOperation = 4,
            FlushCacheLine = 5,
        }
        InjectionStatus: u8 {
            Success = 0,
            Failure = 1,
            InvalidAccess = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        InjectableErrors {
            processor_correctable = 0,
            processor_uncorrectable = 1,
            processor_fatal = 2,
            memory_correctable = 3,
            memory_uncorrectable = 4,
            memory_fatal = 5,
            express_correctable = 6,
            express_uncorrectable = 7,
            express_fatal = 8,
            platform_correctable = 9,
            platform_uncorrectable = 10,
            platform_fatal = 11,
            link_cache_correctable = 12,
            link_cache_uncorrectable = 13,
            link_cache_fatal = 14,
            link_memory_correctable = 15,
            link_memory_uncorrectable = 16,
            link_memory_fatal = 17,
            has_component_errors = 30,
            vendor_defined = 31,
        }
        TargetValidity {
            has_processor = 0,
            has_memory = 1,
            has_express = 2,
            has_components = 3,
        }
        ExpressLocation {
            function = 8..=10,
            device = 11..=15,
            bus = 16..=23,
            segment = 24..=31,
        }
    }
}
