// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the configuration spaces of PCI Express and of the addresses inside them.

use acpi::foundation::list::List;
use acpi::table::device::express::{ConfigurationSpace, ConfigurationSpaces};

use crate::{assert_table, seal, wire};

#[test]
fn segments_have_their_own_space() {
    let spaces = [
        ConfigurationSpace {
            address: 0xE000_0000,
            segment: 0,
            first_bus: 0,
            last_bus: 0xFF,
        },
        ConfigurationSpace {
            address: 0x40_0000_0000,
            segment: 1,
            first_bus: 0x10,
            last_bus: 0x1F,
        },
    ];
    let content = wire![
        0_u64,
        0xE000_0000_u64,
        0_u16,
        [0_u8, 0xFF],
        0_u32,
        0x40_0000_0000_u64,
        1_u16,
        [0x10_u8, 0x1F],
        0_u32,
    ];
    let expected = ConfigurationSpaces {
        spaces: List::new(&spaces),
    };
    assert_table(&expected, &seal(*b"MCFG", 1, &content));
}

#[test]
fn functions_are_located() {
    let space = ConfigurationSpace {
        address: 0x40_0000_0000,
        segment: 1,
        first_bus: 0x10,
        last_bus: 0x1F,
    };
    assert_eq!(space.locate(1, 0x10, 0, 0), Some(0x40_0100_0000));
    assert_eq!(space.locate(1, 0x1F, 0x1F, 7), Some(0x40_01FF_F000));
    for (segment, bus, device, function) in [
        (0, 0x10, 0, 0),
        (1, 0x0F, 0, 0),
        (1, 0x20, 0, 0),
        (1, 0x10, 0x20, 0),
        (1, 0x10, 0, 8),
    ] {
        assert_eq!(space.locate(segment, bus, device, function), None);
    }
    let absurd = ConfigurationSpace {
        address: u64::MAX,
        ..space
    };
    assert_eq!(absurd.locate(1, 0x10, 0, 0), None);
}
