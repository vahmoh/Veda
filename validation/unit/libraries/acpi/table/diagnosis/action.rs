// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the steps shared by the tables of actions.

use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::table::diagnosis::action::{Step, StepFlags};

use crate::{assert_encoding, register, wire};

#[test]
fn a_step_acts_on_one_register() {
    for is_register_preserved in [false, true] {
        let step = Step::<u8, u8> {
            action: 7,
            instruction: 3,
            flags: StepFlags {
                is_register_preserved,
            },
            register: GenericAddress {
                space: AddressSpace::SystemMemory,
                width: 64,
                offset: 0,
                access: AccessSize::QuadWord,
                address: 0x1122_3344_5566_7788,
            },
            value: 0x99,
            mask: u64::MAX,
        };
        let bytes = wire![
            [7_u8, 3, u8::from(is_register_preserved), 0],
            register(0, 64, 0, 4, 0x1122_3344_5566_7788),
            0x99_u64,
            u64::MAX,
        ];
        assert_eq!(bytes.len(), 32);
        assert_encoding(&step, &bytes);
    }
}
