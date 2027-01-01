// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the high precision event timer table.

use acpi::foundation::address::GenericAddress;
use acpi::table::device::counter::{
    EventTimer, EventTimerIdentity, EventTimerProtection, PageProtection,
};

use crate::{assert_table, codes, positions, register, seal, wire};

#[test]
fn the_timer_is_described() {
    let expected = EventTimer {
        identity: EventTimerIdentity {
            revision: 1,
            last_comparator: 7,
            is_wide: true,
            has_legacy_routing: true,
            vendor: 0x8086,
        },
        address: GenericAddress {
            width: 64,
            address: 0xFED0_0000,
            ..GenericAddress::ABSENT
        },
        number: 0,
        minimum_tick: 0x37EE,
        protection: EventTimerProtection {
            page: PageProtection::Large,
            manufacturer: 5,
        },
    };
    let content = wire![
        0x8086_A701_u32,
        register(0, 64, 0, 0, 0xFED0_0000),
        0_u8,
        0x37EE_u16,
        0x52_u8,
    ];
    assert_table(&expected, &seal(*b"HPET", 1, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        PageProtection: u8 {
            None = 0,
            Small = 1,
            Large = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        EventTimerIdentity {
            revision = 0..=7,
            last_comparator = 8..=12,
            is_wide = 13,
            has_legacy_routing = 15,
            vendor = 16..=31,
        }
        EventTimerProtection {
            page = 0..=3,
            manufacturer = 4..=7,
        }
    }
}
