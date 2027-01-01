// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the register accesses behind action tables, seen through a watchdog.

use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::list::List;
use acpi::hardware::watchdog::Watchdog;
use acpi::table::diagnosis::watchdog::{
    WatchdogAction, WatchdogActions, WatchdogInstruction, WatchdogOperation, WatchdogStep,
};

use crate::machine::host::Simulator;

fn step(operation: WatchdogOperation, is_register_preserved: bool) -> WatchdogStep {
    WatchdogStep {
        action: WatchdogAction::Reset,
        instruction: WatchdogInstruction {
            operation,
            is_register_preserved,
        },
        register: GenericAddress {
            space: AddressSpace::SystemMemory,
            width: 16,
            offset: 8,
            access: AccessSize::DoubleWord,
            address: 0x1000,
        },
        value: 0xABC,
        mask: 0x0FF0,
    }
}

fn perform(step: WatchdogStep, input: u32) -> (u32, Vec<u8>) {
    let steps = [step];
    let table = WatchdogActions {
        steps: List::new(&steps),
        ..WatchdogActions::default()
    };
    let mut host = Simulator::default();
    host.store(0x1000, &[0x11, 0x22, 0x33, 0x44]);
    let watchdog = Watchdog::new(&table);
    let answer = watchdog
        .perform(&mut host, WatchdogAction::Reset, input)
        .unwrap();
    (answer.unwrap(), host.load(0x1000, 4))
}

#[test]
fn reads_apply_offset_and_mask() {
    let (answer, bytes) = perform(step(WatchdogOperation::ReadCountdown, false), 0);
    assert_eq!(answer, 0x0320);
    assert_eq!(bytes, [0x11, 0x22, 0x33, 0x44]);
}

#[test]
fn plain_writes_replace_the_whole_register() {
    let (answer, bytes) = perform(step(WatchdogOperation::WriteValue, false), 0);
    assert_eq!((answer, bytes), (0, vec![0, 0xB0, 0x0A, 0]));
    let (_, bytes) = perform(step(WatchdogOperation::WriteCountdown, false), 0xFFFF);
    assert_eq!(bytes, [0, 0xF0, 0x0F, 0]);
}

#[test]
fn preserving_writes_change_the_masked_bits_only() {
    let (_, bytes) = perform(step(WatchdogOperation::WriteValue, true), 0);
    assert_eq!(bytes, [0x11, 0xB2, 0x3A, 0x44]);
    let (_, bytes) = perform(step(WatchdogOperation::WriteCountdown, true), 0);
    assert_eq!(bytes, [0x11, 0x02, 0x30, 0x44]);
}
