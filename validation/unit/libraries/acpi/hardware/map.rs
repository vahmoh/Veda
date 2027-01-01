// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the system address map: both ends of the call, and firmware that never finishes.

use acpi::foundation::error::Error;
use acpi::hardware::map::{
    FirmwareMemoryKind, INTERRUPT, LONGEST_RANGE, MemoryMap, MemoryRange, MemoryRangeAttributes,
    MemoryRangeKind, Registers,
};

use crate::{assert_round_trip, codes, encode, positions, wire};

const SIGNATURE: u32 = 0x534D_4150;

const fn range(address: u64, length: u64, kind: MemoryRangeKind) -> MemoryRange {
    MemoryRange {
        address,
        length,
        kind,
        attributes: None,
    }
}

const RANGES: [MemoryRange; 4] = [
    range(0, 0x9_FC00, MemoryRangeKind::Usable),
    range(0x9_FC00, 0x400, MemoryRangeKind::Reserved),
    MemoryRange {
        attributes: Some(MemoryRangeAttributes {
            is_enabled: true,
            is_error_log: true,
        }),
        ..range(0x7FFE_0000, 0x2_0000, MemoryRangeKind::DescriptionTables)
    },
    range(0x1_0000_0000, 0x8000_0000, MemoryRangeKind::Persistent),
];

const fn request(continuation: u32) -> Registers {
    Registers {
        accumulator: 0xE820,
        base: continuation,
        counter: 24,
        data: SIGNATURE,
        has_carry: false,
    }
}

fn collect(
    call: impl FnMut(&mut Registers, &mut [u8; LONGEST_RANGE]),
) -> Vec<Result<MemoryRange, Error>> {
    MemoryMap::new(call).collect()
}

#[test]
fn every_range_arrives() {
    let map = collect(|registers, memory| registers.answer(&RANGES, memory));
    assert_eq!(map, RANGES.map(Ok));
    assert_eq!(INTERRUPT, 0x15);
}

#[test]
fn registers_follow_the_protocol() {
    let mut calls = Vec::new();
    let map = collect(|registers, memory| {
        calls.push(*registers);
        registers.answer(&RANGES[..2], memory);
        calls.push(*registers);
    });
    assert_eq!(map.len(), 2);
    let answer = |continuation| Registers {
        accumulator: SIGNATURE,
        counter: 20,
        ..request(continuation)
    };
    assert_eq!(calls, [request(0), answer(1), request(1), answer(0)]);
}

#[test]
fn ranges_are_as_long_as_their_attributes() {
    let bytes = wire![0x10_0000_u64, 0x20_0000_u64, 1_u32];
    let plain = range(0x10_0000, 0x20_0000, MemoryRangeKind::Usable);
    assert_eq!(encode(&plain), bytes);
    assert_round_trip::<MemoryRange>(&bytes);
    let extended = MemoryRange {
        attributes: Some(MemoryRangeAttributes {
            is_enabled: true,
            is_error_log: false,
        }),
        ..plain
    };
    assert_eq!(encode(&extended), wire![bytes, 1_u32]);
    assert_round_trip::<MemoryRange>(&wire![bytes, 9_u32]);
}

#[test]
fn callers_get_what_fits() {
    let mut memory = [0xEE; 32];
    for (counter, length) in [(24, 24), (400, 24), (23, 20), (20, 20)] {
        let mut registers = Registers {
            counter,
            ..request(2)
        };
        registers.answer(&RANGES, &mut memory);
        assert_eq!((registers.counter, registers.base), (length, 3));
        assert!(!registers.has_carry);
    }
    let mut registers = request(2);
    registers.answer(&RANGES, &mut memory[..20]);
    assert_eq!((registers.counter, registers.has_carry), (20, false));
}

#[test]
fn unanswerable_calls_are_refused() {
    let refused = [
        Registers {
            accumulator: 0xE801,
            ..request(0)
        },
        Registers {
            data: 0,
            ..request(0)
        },
        Registers {
            counter: 19,
            ..request(0)
        },
        request(4),
        request(u32::MAX),
    ];
    for call in refused {
        let (mut registers, mut memory) = (call, [0; LONGEST_RANGE]);
        registers.answer(&RANGES, &mut memory);
        let expected = Registers {
            has_carry: true,
            ..call
        };
        assert_eq!(registers, expected);
    }
    let mut registers = request(0);
    registers.answer(&RANGES, &mut [0; 19]);
    assert!(registers.has_carry);
    let mut registers = request(0);
    registers.answer(&[], &mut [0; 24]);
    assert!(registers.has_carry);
}

#[test]
fn the_carry_flag_ends_the_map() {
    let absent = collect(|registers, _| registers.has_carry = true);
    assert_eq!(absent, [Err(Error::Unsupported)]);
    let ended = collect(|registers, memory| {
        registers.answer(&RANGES[..2], memory);
        if registers.base == 0 {
            registers.has_carry = true;
            registers.accumulator = 0x8600;
        }
    });
    assert_eq!(ended, [Ok(RANGES[0])]);
}

#[test]
fn nonsense_ends_the_map() {
    let unsigned = collect(|registers, memory| {
        registers.answer(&RANGES, memory);
        if registers.base == 2 {
            registers.accumulator = 0;
        }
    });
    assert_eq!(unsigned, [Ok(RANGES[0]), Err(Error::SignatureMismatch)]);
    for (length, error) in [
        (0, Error::UnexpectedEnd { position: 0 }),
        (19, Error::UnexpectedEnd { position: 16 }),
        (23, Error::UnexpectedEnd { position: 20 }),
        (25, Error::ValueOutOfRange),
        (u32::MAX, Error::ValueOutOfRange),
    ] {
        let map = collect(|registers, memory| {
            registers.answer(&RANGES, memory);
            registers.counter = length;
        });
        assert_eq!(map, [Err(error)], "{length}");
    }
}

#[test]
fn maps_without_an_end_are_cut_off() {
    let mut map = collect(|registers, memory| {
        registers.answer(&RANGES, memory);
        registers.base = 1;
    });
    assert_eq!(map.pop(), Some(Err(Error::OperationsExhausted)));
    assert_eq!(map.len(), 4096);
    assert!(map.iter().all(Result::is_ok));
}

#[test]
fn firmware_kinds_become_ranges() {
    let expected = [
        MemoryRangeKind::Reserved,
        MemoryRangeKind::Usable,
        MemoryRangeKind::Usable,
        MemoryRangeKind::Usable,
        MemoryRangeKind::Usable,
        MemoryRangeKind::Reserved,
        MemoryRangeKind::Reserved,
        MemoryRangeKind::Usable,
        MemoryRangeKind::Reserved,
        MemoryRangeKind::DescriptionTables,
        MemoryRangeKind::NonVolatileStorage,
        MemoryRangeKind::Reserved,
        MemoryRangeKind::Reserved,
        MemoryRangeKind::Reserved,
        MemoryRangeKind::Persistent,
        MemoryRangeKind::Unaccepted,
    ];
    for (code, expected) in (0_u32..).zip(expected) {
        let kind = MemoryRangeKind::from(FirmwareMemoryKind::from(code));
        assert_eq!(kind, expected, "{code}");
    }
    for code in [16, 0x7000_0000, 0x8000_0000, u32::MAX] {
        let kind = MemoryRangeKind::from(FirmwareMemoryKind::from(code));
        assert_eq!(kind, MemoryRangeKind::Reserved, "{code}");
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        MemoryRangeKind: u32 {
            Usable = 1,
            Reserved = 2,
            DescriptionTables = 3,
            NonVolatileStorage = 4,
            Defective = 5,
            Disabled = 6,
            Persistent = 7,
            Unaccepted = 8,
        }
        FirmwareMemoryKind: u32 {
            Reserved = 0,
            LoaderCode = 1,
            LoaderData = 2,
            BootServicesCode = 3,
            BootServicesData = 4,
            RuntimeServicesCode = 5,
            RuntimeServicesData = 6,
            Conventional = 7,
            Unusable = 8,
            DescriptionTables = 9,
            NonVolatileStorage = 10,
            DeviceMemory = 11,
            DevicePorts = 12,
            ProcessorCode = 13,
            Persistent = 14,
            Unaccepted = 15,
        }
    }
    positions! {
        MemoryRangeAttributes {
            is_enabled = 0,
            is_error_log = 3,
        }
    }
}
