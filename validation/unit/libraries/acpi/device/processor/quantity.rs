// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of quantities: numbers, registers and everything that is neither.

use acpi::Error;
use acpi::device::processor::quantity::Quantity;
use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::machine::object::Object;

use crate::declares;
use crate::machine::host::Simulator;

const REGISTER: Quantity = Quantity::Register(GenericAddress {
    space: AddressSpace::SystemPort,
    width: 32,
    offset: 0,
    access: AccessSize::DoubleWord,
    address: 0x1000,
});

#[test]
fn quantities_are_numbers_or_registers() {
    let mut host = Simulator::default();
    assert_eq!(Quantity::Number(9).read(&mut host), Ok(9));
    assert_eq!(REGISTER.write(&mut host, 0x1234_5678), Ok(()));
    assert_eq!(REGISTER.read(&mut host), Ok(0x1234_5678));
    assert_eq!(*host.port(0x1000), 0x1234_5678);
    declares! {
        Quantity: REGISTER,
        Quantity: Quantity::Number(u64::MAX),
        Quantity: Quantity::ABSENT,
    }
}

#[test]
fn absent_quantities_cannot_be_used() {
    let mut host = Simulator::default();
    let absent = Quantity::default();
    assert!(!absent.is_present() && REGISTER.is_present());
    assert_eq!(absent.read(&mut host), Err(Error::Unsupported));
    assert_eq!(absent.write(&mut host, 1), Err(Error::Unsupported));
    assert_eq!(
        Quantity::Number(1).write(&mut host, 1),
        Err(Error::Unsupported)
    );
    let text = Object::from("text").read::<Quantity>();
    assert_eq!(text, Err(Error::UnexpectedType));
}
