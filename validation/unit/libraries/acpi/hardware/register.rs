// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of registers in every address space, of every width and at every offset.

use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::error::Error;
use acpi::foundation::platform::{Function, Location, Width};
use acpi::hardware::register::{Register, locate};

use crate::Randomness;
use crate::machine::host::Simulator;

fn memory(width: u8, offset: u8, access: AccessSize, address: u64) -> GenericAddress {
    GenericAddress {
        space: AddressSpace::SystemMemory,
        width,
        offset,
        access,
        address,
    }
}

fn space(space: AddressSpace, address: u64) -> GenericAddress {
    GenericAddress {
        space,
        ..memory(8, 0, AccessSize::Byte, address)
    }
}

fn recording() -> Simulator {
    Simulator {
        is_recording: true,
        ..Simulator::default()
    }
}

#[test]
fn whole_registers_take_one_access() {
    let widths = [
        (8, "Byte = 0x88"),
        (16, "Word = 0x7788"),
        (32, "DoubleWord = 0x55667788"),
        (64, "QuadWord = 0x1122334455667788"),
    ];
    for (width, access) in widths {
        for size in [
            AccessSize::Undefined,
            AccessSize::Byte,
            AccessSize::Word,
            AccessSize::DoubleWord,
            AccessSize::QuadWord,
            AccessSize::Unknown(9),
        ] {
            let mut host = recording();
            host.store(0x1000, &0x1122_3344_5566_7788_u64.to_le_bytes());
            let register = Register::new(&memory(width, 0, size, 0x1000)).unwrap();
            let expected = 0x1122_3344_5566_7788 & (u64::MAX >> (64 - width));
            assert_eq!(register.read(&mut host), Ok(expected));
            register.write(&mut host, !0).unwrap();
            assert_eq!(host.journal.len(), 2);
            assert!(host.journal[0].contains(access), "{:?}", host.journal);
        }
    }
}

#[test]
fn fields_keep_their_neighbors() {
    let mut host = recording();
    host.store(0x1000, &[0xFF; 8]);
    let register = Register::new(&memory(5, 10, AccessSize::Word, 0x1000)).unwrap();
    register.write(&mut host, 0b1_0010).unwrap();
    assert_eq!(register.read(&mut host), Ok(0b1_0010));
    let expected = !(0x1F << 10) | (0b1_0010_u16 << 10);
    assert_eq!(host.load(0x1000, 2), expected.to_le_bytes());
    register.update(&mut host, 0b11, 0b01).unwrap();
    assert_eq!(register.read(&mut host), Ok(0b1_0001));
    register.overwrite(&mut host, 0b11).unwrap();
    assert_eq!(host.load(0x1000, 2), (0b11_u16 << 10).to_le_bytes());
    assert_eq!(register.location(), Location::Memory { address: 0x1000 });
}

#[test]
fn fields_are_accessed_as_they_ask() {
    let cases = [
        (5, 10, AccessSize::Byte, 1, Width::Byte),
        (24, 0, AccessSize::Word, 2, Width::Word),
        (3, 0, AccessSize::DoubleWord, 1, Width::DoubleWord),
        (24, 0, AccessSize::QuadWord, 1, Width::QuadWord),
    ];
    for (width, offset, size, count, access) in cases {
        let mut host = recording();
        let register = memory(width, offset, size, 0x1000);
        Register::new(&register).unwrap().read(&mut host).unwrap();
        assert_eq!(host.journal.len(), count, "{:?}", host.journal);
        assert!(host.journal[0].contains(&format!("{access:?}")));
    }
}

#[test]
fn accesses_stay_aligned_when_nothing_is_said() {
    let cases = [
        (64, 0, 0x1004, 2, Width::DoubleWord),
        (32, 0, 0x1002, 2, Width::Word),
        (16, 0, 0x1001, 2, Width::Byte),
        (24, 0, 0x1000, 1, Width::DoubleWord),
        (24, 0, 0x1002, 2, Width::Word),
        (3, 6, 0x1003, 2, Width::Byte),
    ];
    for (width, offset, address, count, access) in cases {
        let mut host = recording();
        let register = memory(width, offset, AccessSize::Undefined, address);
        Register::new(&register).unwrap().read(&mut host).unwrap();
        assert_eq!(host.journal.len(), count, "{:?}", host.journal);
        assert!(host.journal[0].contains(&format!("{access:?}")));
    }
}

#[test]
fn every_field_matches_a_plain_model() {
    let mut random = Randomness::new(7);
    let sizes = [
        AccessSize::Undefined,
        AccessSize::Byte,
        AccessSize::Word,
        AccessSize::DoubleWord,
        AccessSize::QuadWord,
    ];
    for _ in 0..4000 {
        let bytes: Vec<u8> = (0..64).map(|_| random.byte()).collect();
        let (width, offset) = (1 + random.below(64), random.below(256));
        let access = sizes[random.below(sizes.len())];
        let start = 0x1000 + 8 * u64::try_from(random.below(2)).unwrap();
        let address = memory(
            u8::try_from(width).unwrap(),
            u8::try_from(offset).unwrap(),
            access,
            start,
        );
        let mut host = Simulator::default();
        host.store(0x1000, &bytes);
        let register = Register::new(&address).unwrap();
        let first = usize::try_from(start - 0x1000).unwrap() * 8 + offset;
        let bit =
            |bytes: &[u8], position: usize| u64::from(bytes[position / 8] >> (position % 8) & 1);
        let expected = (0..width).fold(0, |value, position| {
            value | bit(&bytes, first + position) << position
        });
        assert_eq!(register.read(&mut host), Ok(expected), "{address:?}");
        let written = random.next();
        register.write(&mut host, written).unwrap();
        let after = host.load(0x1000, 64);
        for position in 0..512 {
            let expected = if (first..first + width).contains(&position) {
                written >> (position - first) & 1
            } else {
                bit(&bytes, position)
            };
            assert_eq!(bit(&after, position), expected, "{address:?} at {position}");
        }
    }
}

#[test]
fn every_space_has_its_own_locations() {
    let function = |device, function| Function {
        device,
        function,
        ..Function::default()
    };
    let bridge = Function {
        segment: 2,
        bus: 3,
        device: 4,
        function: 5,
    };
    let cases = [
        (
            space(AddressSpace::SystemPort, 0x64),
            Location::Port { address: 0x64 },
        ),
        (
            space(AddressSpace::PeripheralConfiguration, 0x001F_0003_0040),
            Location::Configuration {
                function: function(0x1F, 3),
                offset: 0x40,
            },
        ),
        (
            space(
                AddressSpace::BaseAddressRegister,
                0x0203_2500_0000_0000 | 1 << 37 | 0x11,
            ),
            Location::BaseAddressRegister {
                function: bridge,
                register: 0x14,
                offset: 0x44,
            },
        ),
        (
            space(AddressSpace::EmbeddedController, 7),
            Location::EmbeddedController { address: 7 },
        ),
        (
            space(AddressSpace::RealTimeClockMemory, 7),
            Location::RealTimeClockMemory { address: 7 },
        ),
        (
            space(AddressSpace::FixedHardware, 0x199),
            Location::FixedHardware { address: 0x199 },
        ),
        (
            space(AddressSpace::Unknown(0x80), 7),
            Location::Other {
                space: AddressSpace::Unknown(0x80),
                address: 7,
            },
        ),
    ];
    for (address, location) in cases {
        assert_eq!(locate(&address), Ok(location), "{address:?}");
    }
    for address in [1 << 24, 1 << 40, 1 << 48] {
        let address = space(AddressSpace::PeripheralConfiguration, address);
        assert_eq!(locate(&address), Err(Error::ValueOutOfRange));
        assert_eq!(Register::new(&address), Err(Error::ValueOutOfRange));
    }
}

#[test]
fn narrow_spaces_split_wide_registers() {
    let cases = [
        (AddressSpace::SystemPort, 2, "DoubleWord"),
        (AddressSpace::PeripheralConfiguration, 2, "DoubleWord"),
        (AddressSpace::EmbeddedController, 8, "Byte"),
        (AddressSpace::RealTimeClockMemory, 8, "Byte"),
        (AddressSpace::FixedHardware, 1, "QuadWord"),
        (AddressSpace::Unknown(0x90), 1, "QuadWord"),
    ];
    for (space, count, access) in cases {
        let mut host = recording();
        let address = GenericAddress {
            space,
            ..memory(64, 0, AccessSize::QuadWord, 0x40)
        };
        let register = Register::new(&address).unwrap();
        register.write(&mut host, 0x0807_0605_0403_0201).unwrap();
        assert_eq!(host.journal.len(), count, "{:?}", host.journal);
        assert!(host.journal[0].contains(access), "{:?}", host.journal);
        assert_eq!(register.read(&mut host), Ok(0x0807_0605_0403_0201));
    }
}

#[test]
fn model_specific_registers_expose_fields() {
    let mut host = Simulator::default();
    let location = Location::FixedHardware { address: 0x1A0 };
    *host.register(location) = 0xFFFF_0000_FFFF_0000;
    let field = |access| GenericAddress {
        space: AddressSpace::FixedHardware,
        ..memory(8, 28, access, 0x1A0)
    };
    let register = Register::new(&field(AccessSize::Undefined)).unwrap();
    assert_eq!(Register::new(&field(AccessSize::Byte)), Ok(register));
    assert_eq!(register.read(&mut host), Ok(0x0F));
    register.write(&mut host, 0xF0).unwrap();
    assert_eq!(*host.register(location), 0xFFFF_000F_0FFF_0000);
}

#[test]
fn impossible_registers_are_refused() {
    let wide = memory(65, 0, AccessSize::Undefined, 0x1000);
    assert_eq!(Register::new(&wide), Err(Error::ValueOutOfRange));
    let last = memory(8, 8, AccessSize::Byte, u64::MAX);
    assert_eq!(Register::new(&last), Err(Error::ValueOutOfRange));
    let crossing = Register::new(&memory(9, 0, AccessSize::Byte, u64::MAX)).unwrap();
    let mut host = Simulator::default();
    assert_eq!(crossing.read(&mut host), Err(Error::ValueOutOfRange));
    assert_eq!(crossing.write(&mut host, 0), Err(Error::ValueOutOfRange));
    assert_eq!(
        crossing.overwrite(&mut host, 0),
        Err(Error::ValueOutOfRange)
    );
    for (offset, is_possible) in [(0xFFC, true), (0xFFE, false), (0xFFFF, false)] {
        let function = Function::default();
        let location = Location::Configuration { function, offset };
        let outcome = Register::at(location, Width::DoubleWord).read(&mut host);
        assert_eq!(outcome.is_ok(), is_possible, "{offset:#X}");
    }
    let unsized_register = Register::new(&memory(0, 0, AccessSize::DoubleWord, 0x1000)).unwrap();
    host.store(0x1000, &[1, 2, 3, 4, 5]);
    assert_eq!(unsized_register.read(&mut host), Ok(0x0403_0201));
}

#[test]
fn failures_of_the_host_are_passed_on() {
    let mut host = Simulator {
        failure: Some(Error::DeviceFailure),
        ..Simulator::default()
    };
    let register = Register::at(Location::Port { address: 1 }, Width::Byte);
    assert_eq!(register.read(&mut host), Err(Error::DeviceFailure));
    assert_eq!(register.write(&mut host, 1), Err(Error::DeviceFailure));
    assert_eq!(register.overwrite(&mut host, 1), Err(Error::DeviceFailure));
    assert_eq!(register.update(&mut host, 1, 1), Err(Error::DeviceFailure));
}
