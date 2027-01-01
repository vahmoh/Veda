// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of error injection against a simulated firmware that plants what it is told to.

use acpi::foundation::address::{AddressSpace, GenericAddress};
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::platform::Location;
use acpi::hardware::injection::{Injector, MemoryTarget, Target};
use acpi::table::diagnosis::action::StepFlags;
use acpi::table::diagnosis::injection::{
    ComponentError, ComponentErrors, ComponentKinds, ErrorInjection, ExpressLocation,
    InjectableErrors, InjectionAction, InjectionInstruction, InjectionStep, InjectionTarget,
    InjectionTrigger, TargetValidity,
};

use crate::encode;
use crate::hardware::fixed::address;
use crate::machine::host::{Gremlin, Simulator};

const COMMAND: u64 = 0x100;
const STATUS: u64 = 0x108;
const PARAMETERS: u64 = 0x8000;
const TRIGGER: u64 = 0x9000;
const VENDOR: u32 = 0x200;

fn memory(position: u64) -> GenericAddress {
    address(AddressSpace::SystemMemory, 64, position)
}

fn step(
    action: InjectionAction,
    instruction: InjectionInstruction,
    position: u64,
    value: u64,
) -> InjectionStep {
    InjectionStep {
        action,
        instruction,
        flags: StepFlags::default(),
        register: memory(position),
        value,
        mask: u64::MAX,
    }
}

fn program(has_address: bool) -> Vec<InjectionStep> {
    use InjectionAction as Action;
    use InjectionInstruction as Instruction;
    let mut steps = vec![
        step(
            Action::BeginOperation,
            Instruction::WriteRegisterValue,
            COMMAND,
            1,
        ),
        step(Action::GetTriggerTable, Instruction::ReadRegister, 0x120, 0),
        step(Action::SetErrorKind, Instruction::WriteRegister, 0x128, 0),
        step(Action::GetErrorKinds, Instruction::ReadRegister, 0x130, 0),
        step(
            Action::EndOperation,
            Instruction::WriteRegisterValue,
            COMMAND,
            0,
        ),
        step(Action::ExecuteOperation, Instruction::NoOperation, 0, 0),
        step(
            Action::ExecuteOperation,
            Instruction::WriteRegisterValue,
            COMMAND,
            2,
        ),
        step(
            Action::CheckBusyStatus,
            Instruction::ReadRegisterValue,
            STATUS,
            1,
        ),
        step(
            Action::GetCommandStatus,
            Instruction::ReadRegister,
            0x138,
            0,
        ),
    ];
    if has_address {
        steps.push(step(
            Action::SetErrorKindWithAddress,
            Instruction::WriteRegister,
            PARAMETERS,
            0,
        ));
        steps.push(step(
            Action::GetComponentErrorKinds,
            Instruction::ReadRegister,
            0x148,
            0,
        ));
    }
    steps
}

fn react(host: &mut Simulator, location: Location, written: Option<u64>) {
    match (location, written) {
        (Location::Memory { address: COMMAND }, Some(2)) => host.store(STATUS, &[1]),
        (Location::Memory { address: STATUS }, None) => {
            let patience = host.registers.entry("patience".to_owned()).or_insert(4);
            *patience = patience.saturating_sub(1);
            if *patience == 0 {
                host.store(STATUS, &[0]);
            }
        }
        _ => {}
    }
}

fn firmware() -> Simulator {
    use InjectionAction as Action;
    use InjectionInstruction as Instruction;
    let mut host = Simulator {
        react: Some(react),
        is_recording: true,
        ..Simulator::default()
    };
    let steps = [
        step(Action::TriggerError, Instruction::ReadRegister, 0xA000, 0),
        step(Action::TriggerError, Instruction::FlushCacheLine, 0xA040, 0),
        step(Action::BeginOperation, Instruction::Unknown(9), 0xA080, 0),
        step(Action::TriggerError, Instruction::ReadRegister, 0xA0C0, 0),
    ];
    let trigger = InjectionTrigger {
        revision: 0,
        steps: List::new(&steps),
    };
    host.store(TRIGGER, &encode(&trigger));
    host.store(0x120, &TRIGGER.to_le_bytes());
    host.store(0x130, &0x8000_0039_u64.to_le_bytes());
    host.store(0x148, &6_u64.to_le_bytes());
    host.store(PARAMETERS + 4, &VENDOR.to_le_bytes());
    host.store(PARAMETERS + 36, &encode(&room(2)));
    host
}

fn injector(steps: &[InjectionStep]) -> Injector<'_> {
    Injector::new(&ErrorInjection {
        steps: List::new(steps),
    })
}

fn room(count: usize) -> ComponentErrors<'static> {
    ComponentErrors {
        revision: 1,
        components: List::new(
            &[ComponentError {
                identifier: [0; 16],
                syndrome: [0; 16],
            }; 2][..count],
        ),
    }
}

fn errors() -> InjectableErrors {
    InjectableErrors {
        memory_uncorrectable: true,
        ..InjectableErrors::default()
    }
}

fn placed() -> Target {
    Target {
        memory: Some(MemoryTarget {
            address: 0x1234_5000,
            mask: !0xFFF,
        }),
        ..Target::default()
    }
}

fn has_bytes(host: &Simulator) -> bool {
    host.journal.iter().any(|entry| entry.contains("} Byte"))
}

#[test]
fn capabilities_are_listed() {
    let steps = program(true);
    let injector = injector(&steps);
    let errors = injector.supported(&mut firmware()).unwrap();
    assert!(errors.processor_correctable && errors.memory_fatal && errors.vendor_defined);
    assert!(!errors.express_fatal);
    let kinds = ComponentKinds {
        memory: true,
        express: true,
        ..ComponentKinds::default()
    };
    assert_eq!(injector.supported_components(&mut firmware()), Ok(kinds));
}

#[test]
fn vendor_details_are_found_beside_the_target() {
    let steps = program(true);
    let mut host = firmware();
    let address = injector(&steps).vendor_address(&mut host);
    assert_eq!(address, Ok(Some(PARAMETERS + u64::from(VENDOR))));
    host.store(PARAMETERS + 4, &[0; 4]);
    assert_eq!(injector(&steps).vendor_address(&mut host), Ok(None));
    let steps = program(false);
    assert_eq!(injector(&steps).vendor_address(&mut host), Ok(None));
}

#[test]
fn errors_are_planted_at_an_address_and_triggered() {
    let steps = program(true);
    let mut host = firmware();
    injector(&steps)
        .inject(&mut host, errors(), &placed())
        .unwrap();
    let expected = InjectionTarget {
        errors: 0x10,
        vendor_offset: VENDOR,
        validity: TargetValidity {
            has_memory: true,
            ..TargetValidity::default()
        },
        memory_address: 0x1234_5000,
        memory_mask: !0xFFF,
        ..InjectionTarget::default()
    };
    assert_eq!(host.load(PARAMETERS, 36), encode(&expected));
    assert_eq!(host.load(COMMAND, 8), [0; 8]);
    for address in [0xA000, 0xA0C0] {
        let read = format!("read {:?}", Location::Memory { address });
        let is_trigger = |entry: &&String| entry.starts_with(&read);
        assert_eq!(host.journal.iter().filter(is_trigger).count(), 1);
    }
    let location = Location::Memory { address: COMMAND };
    let writes = |entry: &&String| entry.starts_with("write");
    let first = host.journal.iter().find(writes).unwrap();
    assert_eq!(*first, format!("write {location:?} QuadWord = 0x1"));
    let last = host.journal.last().unwrap();
    assert_eq!(*last, format!("write {location:?} QuadWord = 0x0"));
    let flush = "flush Line { address: 41024 }";
    assert!(host.journal.iter().any(|entry| entry == flush));
    assert!(!has_bytes(&host));
}

#[test]
fn targets_are_described_in_memory_only() {
    let action = InjectionAction::SetErrorKindWithAddress;
    let port = InjectionStep {
        register: address(AddressSpace::SystemPort, 32, 0x70),
        ..step(action, InjectionInstruction::WriteRegister, 0, 0)
    };
    let idle = step(action, InjectionInstruction::NoOperation, 0x7000, 0);
    let mut steps = vec![port, idle];
    let mut host = firmware();
    assert_eq!(injector(&steps).vendor_address(&mut host), Ok(None));
    steps.extend(program(true));
    let address = injector(&steps).vendor_address(&mut host);
    assert_eq!(address, Ok(Some(PARAMETERS + u64::from(VENDOR))));
}

#[test]
fn every_part_of_a_target_announces_itself() {
    let steps = program(true);
    let mut host = firmware();
    let express = ExpressLocation {
        bus: 3,
        ..ExpressLocation::default()
    };
    let target = Target {
        processor: Some(9),
        memory: None,
        express: Some(express),
    };
    injector(&steps)
        .inject(&mut host, errors(), &target)
        .unwrap();
    let expected = InjectionTarget {
        errors: 0x10,
        vendor_offset: VENDOR,
        validity: TargetValidity {
            has_processor: true,
            has_express: true,
            ..TargetValidity::default()
        },
        processor: 9,
        express_location: express,
        ..InjectionTarget::default()
    };
    assert_eq!(host.load(PARAMETERS, 36), encode(&expected));
}

#[test]
fn components_fit_into_the_room_the_firmware_offers() {
    let steps = program(true);
    let mut host = firmware();
    let kinds = ComponentKinds {
        memory: true,
        ..ComponentKinds::default()
    };
    let components = [
        ComponentError {
            identifier: [1; 16],
            syndrome: [2; 16],
        },
        ComponentError {
            identifier: [3; 16],
            syndrome: [4; 16],
        },
    ];
    let injector = injector(&steps);
    host.store(PARAMETERS + 42, &[0; 2]);
    injector
        .inject_components(&mut host, kinds, &components, &placed())
        .unwrap();
    let expected = InjectionTarget {
        errors: 2,
        vendor_offset: VENDOR,
        validity: TargetValidity {
            has_memory: true,
            has_components: true,
            ..TargetValidity::default()
        },
        memory_address: 0x1234_5000,
        memory_mask: !0xFFF,
        ..InjectionTarget::default()
    };
    assert_eq!(host.load(PARAMETERS, 36), encode(&expected));
    let extension = ComponentErrors {
        revision: 1,
        components: List::new(&components),
    };
    assert_eq!(host.load(PARAMETERS + 36, 72), encode(&extension));
    assert!(!has_bytes(&host));
    let crowd = [components[0]; 3];
    let outcome = injector.inject_components(&mut host, kinds, &crowd, &placed());
    assert_eq!(outcome, Err(Error::InsufficientSpace));
    for (room, expected) in [(39, Err(Error::InsufficientSpace)), (40, Ok(()))] {
        host.store(PARAMETERS + 36, &u32::to_le_bytes(room));
        let one = &components[..1];
        let outcome = injector.inject_components(&mut host, kinds, one, &placed());
        assert_eq!(outcome, expected, "{room}");
    }
    let steps = program(false);
    let outcome =
        self::injector(&steps).inject_components(&mut host, kinds, &components, &placed());
    assert_eq!(outcome, Err(Error::Unsupported));
}

#[test]
fn older_firmware_takes_the_kind_alone() {
    let steps = program(false);
    let mut host = firmware();
    let injector = injector(&steps);
    injector
        .inject(&mut host, errors(), &Target::default())
        .unwrap();
    assert_eq!(host.load(0x128, 8), 0x10_u64.to_le_bytes());
    let outcome = injector.inject(&mut host, errors(), &placed());
    assert_eq!(outcome, Err(Error::Unsupported));
    assert_eq!(host.load(COMMAND, 8), [0; 8]);
}

#[test]
fn failures_are_told_apart() {
    let steps = program(true);
    let inject = |host: &mut Simulator| injector(&steps).inject(host, errors(), &Target::default());
    for (status, error) in [
        (1_u64, Error::DeviceFailure),
        (2, Error::ValueOutOfRange),
        (3, Error::DeviceFailure),
        (0x100, Error::ValueOutOfRange),
    ] {
        let mut host = firmware();
        host.store(0x138, &status.to_le_bytes());
        assert_eq!(inject(&mut host), Err(error));
        assert_eq!(host.load(COMMAND, 8), [0; 8]);
    }
    let mut host = firmware();
    host.react = Some(|host, location, written| {
        if location == (Location::Memory { address: COMMAND }) && written == Some(2) {
            host.store(STATUS, &[1]);
        }
    });
    assert_eq!(inject(&mut host), Err(Error::TimeExhausted));
}

#[test]
fn hostile_trigger_tables_are_refused() {
    let steps = program(true);
    let inject = |host: &mut Simulator| injector(&steps).inject(host, errors(), &Target::default());
    for (position, value) in [(0, 17), (8, 1), (12, 5), (12, u32::MAX)] {
        let mut host = firmware();
        host.store(TRIGGER + position, &u32::to_le_bytes(value));
        let error = Error::InvalidStructure { position: 12 };
        assert_eq!(inject(&mut host), Err(error), "{position} {value}");
    }
    for (count, is_accepted) in [(1024_u32, true), (1025, false)] {
        let mut host = firmware();
        host.store(TRIGGER + 8, &(16 + count * 32).to_le_bytes());
        host.store(TRIGGER + 12, &count.to_le_bytes());
        assert_eq!(inject(&mut host).is_ok(), is_accepted);
    }
    let mut host = firmware();
    host.store(0x120, &[0; 8]);
    assert_eq!(inject(&mut host), Ok(()));
    let mut host = firmware();
    host.store(TRIGGER + 16 + 1, &[9]);
    assert_eq!(inject(&mut host), Err(Error::InvalidInstruction));
}

#[test]
fn unknown_actions_have_no_steps() {
    let steps = program(false);
    let action = InjectionAction::GetComponentErrorKinds;
    let outcome = injector(&steps).perform(&mut firmware(), action, 0);
    assert_eq!(outcome, Ok(None));
}

#[test]
fn gremlins_cannot_hold_an_injection() {
    let steps = program(true);
    let injector = injector(&steps);
    Gremlin::torment(|gremlin| {
        injector.supported(gremlin).ok();
        injector.supported_components(gremlin).ok();
        injector.vendor_address(gremlin).ok();
        injector.inject(gremlin, errors(), &placed()).ok();
        let kinds = ComponentKinds::default();
        injector
            .inject_components(gremlin, kinds, &[], &placed())
            .ok();
    });
}
