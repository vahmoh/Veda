// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the embedded controller boot table.

use acpi::foundation::address::{AddressSpace, GenericAddress};
use acpi::foundation::text::Text;
use acpi::table::device::embedded::EmbeddedControllerBoot;
use acpi::table::system::header::Table;

use crate::{assert_table, register, seal, wire};

#[test]
fn the_controller_is_known_before_the_namespace() {
    let port = |address| GenericAddress {
        space: AddressSpace::SystemPort,
        width: 8,
        address,
        ..GenericAddress::ABSENT
    };
    let expected = EmbeddedControllerBoot {
        control: port(0x66),
        data: port(0x62),
        identifier: 1,
        event: 0x6E,
        path: Text::from("\\_SB.PCI0.LPCB.EC0"),
    };
    let fixed = wire![
        register(1, 8, 0, 0, 0x66),
        register(1, 8, 0, 0, 0x62),
        1_u32,
        0x6E_u8,
    ];
    let content = wire![fixed, b"\\_SB.PCI0.LPCB.EC0\0"];
    assert_table(&expected, &seal(*b"ECDT", 1, &content));
    let endless = seal(*b"ECDT", 1, &wire![fixed, b"\\_SB"]);
    let table = Table::<EmbeddedControllerBoot<'_>>::parse(&endless).unwrap();
    assert_eq!(table.content.path, "\\_SB");
}
