// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of address space ranges in every width and for every kind of address.

use acpi::Error;
use acpi::foundation::text::Text;
use acpi::resource::address::{
    AddressRange, Caching, MemoryAttributes, MemoryUsage, PortAttributes, PortCoverage, RangeForm,
    RangeKind,
};
use acpi::resource::descriptor::Descriptor;
use acpi::resource::source::Source;

use crate::{assert_round_trip, codes, positions, refuse};

const FIXED: AddressRange<'static> = AddressRange {
    form: RangeForm::Word,
    kind: RangeKind::BusNumbers,
    is_consumer: false,
    is_subtractive: false,
    is_minimum_fixed: true,
    is_maximum_fixed: true,
    granularity: 0,
    minimum: 0,
    maximum: 0xFF,
    translation: 0,
    length: 0x100,
    source: None,
};

fn small_ranges() -> impl Iterator<Item = AddressRange<'static>> {
    (0..1_u64 << 14).map(|bits| {
        let digit = |place: u32| bits >> place & 7;
        AddressRange {
            is_minimum_fixed: bits >> 12 & 1 != 0,
            is_maximum_fixed: bits >> 13 & 1 != 0,
            granularity: digit(0),
            minimum: digit(3),
            maximum: digit(6),
            length: digit(9),
            ..AddressRange::default()
        }
    })
}

#[test]
fn only_some_combinations_are_consistent() {
    for range in small_ranges() {
        let AddressRange {
            granularity,
            minimum,
            maximum,
            length,
            ..
        } = range;
        let unit = granularity + 1;
        let window = (maximum + 1).saturating_sub(minimum);
        let expected = match (length, range.is_minimum_fixed, range.is_maximum_fixed) {
            (0, _, _) if (granularity, minimum, maximum) == (0, 0, 0) => true,
            _ if window == 0 || !unit.is_power_of_two() => false,
            (0, false, false) => true,
            (0, true, false) => minimum % unit == 0,
            (0, false, true) => (maximum + 1) % unit == 0,
            (1.., false, false) => length % unit == 0 && length <= window,
            (1.., true, true) => granularity == 0 && length == window,
            _ => false,
        };
        assert_eq!(range.is_consistent(), expected, "{range:?}");
    }
    let everything = AddressRange {
        maximum: u64::MAX,
        length: u64::MAX,
        ..AddressRange::default()
    };
    assert!(everything.is_consistent());
    let is_fixed = AddressRange {
        is_minimum_fixed: true,
        is_maximum_fixed: true,
        minimum: 1,
        ..everything
    };
    assert!(is_fixed.is_consistent());
    let endless = AddressRange {
        is_maximum_fixed: true,
        granularity: u64::MAX,
        length: 0,
        ..everything
    };
    assert!(endless.is_consistent());
}

#[test]
fn ranges_say_what_may_be_chosen() {
    for range in small_ranges().filter(AddressRange::is_consistent) {
        let unit = range.granularity + 1;
        for (start, length) in (0..10).flat_map(|start| (0..10).map(move |length| (start, length)))
        {
            let end = start + length;
            let is_start = if range.is_minimum_fixed {
                start == range.minimum
            } else {
                start >= range.minimum && start % unit == 0
            };
            let is_end = if range.is_maximum_fixed {
                end == range.maximum + 1
            } else {
                end <= range.maximum + 1 && end % unit == 0
            };
            let is_length = length != 0 && [0, length].contains(&range.length);
            let expected = is_start && is_end && is_length;
            assert_eq!(
                range.admits(start, length),
                expected,
                "{range:?} {start} {length}"
            );
        }
    }
    let everything = AddressRange {
        maximum: u64::MAX,
        ..AddressRange::default()
    };
    assert!(everything.admits(0, u64::MAX) && everything.admits(u64::MAX, 1));
    assert!(everything.admits(1, u64::MAX) && !everything.admits(2, u64::MAX));
    assert!(!everything.admits(u64::MAX, 2) && !everything.admits(0, 0));
    assert!(FIXED.admits(0, 0x100) && !FIXED.admits(0, 0xFF) && !FIXED.admits(1, 0xFF));
}

#[test]
fn words_describe_bus_numbers() {
    let bytes = [0x88, 13, 0, 2, 0x0C, 0, 0, 0, 0, 0, 0xFF, 0, 0, 0, 0, 1];
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Addresses(FIXED)
    );
    for damaged in [
        AddressRange {
            maximum: 0x1_0000,
            ..FIXED
        },
        AddressRange {
            translation: u64::MAX,
            ..FIXED
        },
    ] {
        assert_eq!(
            refuse(&Descriptor::Addresses(damaged)),
            Error::ValueOutOfRange
        );
    }
}

#[test]
fn double_words_describe_ports() {
    let mut bytes = vec![0x87, 24, 0, 1, 0x0C, 0x33];
    for value in [0_u32, 0x0D00, 0xFFFF, 0, 0xF300] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    let attributes = PortAttributes {
        coverage: PortCoverage::AllPorts,
        is_translated_to_memory: true,
        is_sparse: true,
    };
    let expected = AddressRange {
        form: RangeForm::DoubleWord,
        kind: RangeKind::Ports(attributes),
        minimum: 0x0D00,
        maximum: 0xFFFF,
        length: 0xF300,
        source: Some(Source {
            index: 0,
            path: None,
        }),
        ..FIXED
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Addresses(expected)
    );
}

#[test]
fn quad_words_describe_memory() {
    let mut bytes = vec![0x8A, 46, 0, 0, 0x0D, 0x3D];
    for value in [0_u64, 0x80_0000_0000, 0xFF_FFFF_FFFF, 0, 0x80_0000_0000] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(b"\x01P\0");
    let attributes = MemoryAttributes {
        is_writable: true,
        caching: Caching::WriteCombining,
        usage: MemoryUsage::NonVolatileStorage,
        is_translated_to_ports: true,
    };
    let expected = AddressRange {
        form: RangeForm::QuadWord,
        kind: RangeKind::Memory(attributes),
        is_consumer: true,
        minimum: 0x80_0000_0000,
        maximum: 0xFF_FFFF_FFFF,
        length: 0x80_0000_0000,
        source: Some(Source {
            index: 1,
            path: Some(Text::new(b"P")),
        }),
        ..FIXED
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Addresses(expected)
    );
}

#[test]
fn extended_ranges_carry_attributes() {
    let mut bytes = vec![0x8B, 53, 0, 0, 0x0C, 0x00, 1, 0];
    for value in [0_u64, 0x1000, 0x1FFF, 0, 0x1000, 0x8008] {
        bytes.extend(value.to_le_bytes());
    }
    let expected = AddressRange {
        form: RangeForm::Extended {
            revision: 1,
            attributes: 0x8008,
        },
        kind: RangeKind::default(),
        minimum: 0x1000,
        maximum: 0x1FFF,
        length: 0x1000,
        ..FIXED
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Addresses(expected)
    );
    let sourced = AddressRange {
        source: Some(Source::default()),
        ..expected
    };
    assert_eq!(
        refuse(&Descriptor::Addresses(sourced)),
        Error::ValueOutOfRange
    );
}

#[test]
fn other_kinds_keep_their_attributes() {
    let bytes = [0x88, 13, 0, 0xC1, 0x00, 0x5A, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let Descriptor::Addresses(range) = assert_round_trip(&bytes) else {
        panic!()
    };
    assert_eq!(
        range.kind,
        RangeKind::Unknown {
            kind: 0xC1,
            attributes: 0x5A
        }
    );
    let bytes = [0x88, 13, 0, 0x0A, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let Descriptor::Addresses(range) = assert_round_trip(&bytes) else {
        panic!()
    };
    assert_eq!(range.kind, RangeKind::CommunicationChannels);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        Caching: u8 {
            Uncacheable = 0,
            Cacheable = 1,
            WriteCombining = 2,
            Prefetchable = 3,
        }
        MemoryUsage: u8 {
            General = 0,
            Reserved = 1,
            DescriptionTables = 2,
            NonVolatileStorage = 3,
        }
        PortCoverage: u8 {
            NonLegacyPorts = 1,
            LegacyPorts = 2,
            AllPorts = 3,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        MemoryAttributes {
            is_writable = 0,
            caching = 1..=2,
            usage = 3..=4,
            is_translated_to_ports = 5,
        }
        PortAttributes {
            coverage = 0..=1,
            is_translated_to_memory = 4,
            is_sparse = 5,
        }
    }
}
