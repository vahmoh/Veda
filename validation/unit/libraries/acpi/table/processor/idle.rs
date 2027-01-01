// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the low power idle table.

use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::list::List;
use acpi::table::processor::idle::{IdleFlags, IdleState, IdleStates, NativeIdleState};

use crate::{assert_table, register, seal, wire};

#[test]
fn native_states_have_counters() {
    let trigger = GenericAddress {
        space: AddressSpace::FixedHardware,
        width: 1,
        offset: 2,
        access: AccessSize::Undefined,
        address: 0x60,
    };
    let states = [
        IdleState::Native(NativeIdleState {
            identifier: 1,
            flags: IdleFlags {
                is_disabled: true,
                lacks_counter: true,
            },
            entry_trigger: trigger,
            residency_microseconds: 30_000,
            latency_microseconds: 3000,
            residency_counter: GenericAddress {
                address: 0x632,
                ..trigger
            },
            counter_hertz: 1_000_000,
        }),
        IdleState::Unknown {
            kind: 1,
            data: &[1, 0, 0, 0, 9, 0, 0, 0, 0xAA],
        },
    ];
    let content = wire![
        0_u32,
        56_u32,
        1_u16,
        0_u16,
        3_u32,
        register(0x7F, 1, 2, 0, 0x60),
        30_000_u32,
        3000_u32,
        register(0x7F, 1, 2, 0, 0x632),
        1_000_000_u64,
        1_u32,
        9_u32,
        0xAA_u8,
    ];
    let expected = IdleStates {
        states: List::new(&states),
    };
    assert_table(&expected, &seal(*b"LPIT", 0, &content));
}
