// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the generic address structure and its address spaces.

use acpi::foundation::address::{
    AccessSize, AddressSpace, GenericAddress, PeripheralAddress, PeripheralFunction,
};

use crate::{assert_round_trip, codes, positions};

#[test]
fn addresses_have_the_specified_form() {
    let bytes = [0x01, 0x10, 0x04, 0x02, 0x08, 0x04, 0, 0, 0, 0, 0, 0];
    let address: GenericAddress = assert_round_trip(&bytes);
    let expected = GenericAddress {
        space: AddressSpace::SystemPort,
        width: 16,
        offset: 4,
        access: AccessSize::Word,
        address: 0x408,
    };
    assert_eq!(address, expected);
    assert!(address.is_present());
    let absent: GenericAddress = assert_round_trip(&[0; 12]);
    assert_eq!(absent, GenericAddress::ABSENT);
    assert_eq!(absent, GenericAddress::default());
    assert!(!absent.is_present());
}

#[test]
fn every_name_has_its_code() {
    codes! {
        AddressSpace: u8 {
            SystemMemory = 0x00,
            SystemPort = 0x01,
            PeripheralConfiguration = 0x02,
            EmbeddedController = 0x03,
            SystemManagementBus = 0x04,
            RealTimeClockMemory = 0x05,
            BaseAddressRegister = 0x06,
            IntelligentPlatformManagement = 0x07,
            GeneralPurposePins = 0x08,
            GenericSerialBus = 0x09,
            PlatformCommunicationsChannel = 0x0A,
            PlatformRuntimeMechanism = 0x0B,
            FixedHardware = 0x7F,
        }
        AccessSize: u8 {
            Undefined = 0,
            Byte = 1,
            Word = 2,
            DoubleWord = 3,
            QuadWord = 4,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        PeripheralFunction {
            function = 0..=2,
            device = 3..=7,
        }
        PeripheralAddress {
            function = 0..=2,
            device = 3..=7,
            bus = 8..=15,
        }
    }
}
