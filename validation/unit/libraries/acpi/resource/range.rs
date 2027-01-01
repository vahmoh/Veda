// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of memory and port ranges, whose values are bytes in every form.

use acpi::Error;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::range::{MemoryForm, MemoryRange, PortDecoding, PortForm, PortRange};

use crate::{assert_round_trip, refuse};

#[test]
fn compact_memory_is_scaled() {
    let bytes = [
        0x81, 9, 0, 1, 0x00, 0x0C, 0x00, 0x0E, 0x00, 0x00, 0x80, 0x00,
    ];
    let expected = MemoryRange {
        form: MemoryForm::Bits24,
        is_writable: true,
        minimum: 0x000C_0000,
        maximum: 0x000E_0000,
        alignment: 0x0001_0000,
        length: 0x8000,
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Memory(expected)
    );
    let bytes = [
        0x81, 9, 0, 0, 0x34, 0x12, 0xFF, 0xFF, 0x00, 0x10, 0x01, 0x00,
    ];
    let Descriptor::Memory(range) = assert_round_trip(&bytes) else {
        panic!()
    };
    assert_eq!(
        (range.minimum, range.alignment, range.length),
        (0x0012_3400, 0x1000, 0x100)
    );
    for damaged in [
        MemoryRange {
            minimum: 0x01,
            ..expected
        },
        MemoryRange {
            maximum: 0x0100_0000,
            ..expected
        },
        MemoryRange {
            alignment: 0,
            ..expected
        },
        MemoryRange {
            alignment: 0x0001_0001,
            ..expected
        },
        MemoryRange {
            length: 0x80,
            ..expected
        },
    ] {
        assert_eq!(
            refuse(&Descriptor::Memory(damaged)),
            Error::ValueOutOfRange,
            "{damaged:?}"
        );
    }
}

#[test]
fn wide_memory_is_exact() {
    let mut bytes = vec![0x85, 17, 0, 0];
    for value in [0x1000_0000_u32, 0x2000_0000, 0x1000, 0x10_0000] {
        bytes.extend(value.to_le_bytes());
    }
    let expected = MemoryRange {
        form: MemoryForm::Bits32,
        is_writable: false,
        minimum: 0x1000_0000,
        maximum: 0x2000_0000,
        alignment: 0x1000,
        length: 0x10_0000,
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Memory(expected)
    );
}

#[test]
fn fixed_memory_has_one_place() {
    let bytes = [
        0x86, 9, 0, 1, 0x00, 0x00, 0xC0, 0xFE, 0x00, 0x10, 0x00, 0x00,
    ];
    let expected = MemoryRange {
        form: MemoryForm::Fixed,
        is_writable: true,
        minimum: 0xFEC0_0000,
        maximum: 0xFEC0_0000,
        alignment: 1,
        length: 0x1000,
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Memory(expected)
    );
    for damaged in [
        MemoryRange {
            maximum: 0xFEC0_1000,
            ..expected
        },
        MemoryRange {
            alignment: 0x1000,
            ..expected
        },
    ] {
        assert_eq!(refuse(&Descriptor::Memory(damaged)), Error::ValueOutOfRange);
    }
}

#[test]
fn ranges_say_what_may_be_chosen() {
    let choices = |minimum: u16, maximum: u16, alignment: u8| {
        let ports = PortRange {
            minimum,
            maximum,
            alignment,
            length: 4,
            ..PortRange::default()
        };
        let memory = MemoryRange {
            minimum: minimum.into(),
            maximum: maximum.into(),
            alignment: alignment.into(),
            length: 4,
            ..MemoryRange::default()
        };
        assert_eq!(ports.is_consistent(), minimum <= maximum);
        assert_eq!(memory.is_consistent(), minimum <= maximum);
        let starts: Vec<_> = (0..64).filter(|start| ports.admits(*start)).collect();
        let is_same = |start: u16| memory.admits(start.into()) == starts.contains(&start);
        assert!((0..64).all(is_same));
        starts
    };
    assert_eq!(choices(8, 32, 8), [8, 16, 24, 32]);
    assert_eq!(choices(8, 31, 8), [8, 16, 24]);
    assert_eq!(choices(9, 31, 8), [9, 17, 25]);
    assert_eq!(choices(5, 8, 1), [5, 6, 7, 8]);
    assert_eq!(choices(8, 32, 0), [8]);
    assert_eq!(choices(8, 8, 8), [8]);
    assert_eq!(choices(9, 8, 1), []);
    assert_eq!(choices(9, 8, 0), []);
}

#[test]
fn fixed_ports_have_ten_bits() {
    for (form, address, is_consistent) in [
        (PortForm::Fixed, 0x03FF, true),
        (PortForm::Fixed, 0x0400, false),
        (PortForm::Relocatable, 0x0400, true),
        (PortForm::Relocatable, 0xFFFF, true),
    ] {
        let range = PortRange {
            form,
            minimum: address,
            maximum: address,
            alignment: 1,
            ..PortRange::default()
        };
        assert_eq!(range.is_consistent(), is_consistent, "{range:?}");
    }
}

#[test]
fn ports_have_two_forms() {
    let bytes = [0x47, 0x01, 0xF8, 0x03, 0xE8, 0x03, 0x08, 0x07];
    let expected = PortRange {
        form: PortForm::Relocatable,
        decoding: PortDecoding::Bits16,
        minimum: 0x03F8,
        maximum: 0x03E8,
        alignment: 8,
        length: 7,
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Ports(expected)
    );
    let narrow = PortRange {
        decoding: PortDecoding::Bits10,
        ..expected
    };
    let bytes = [0x47, 0x00, 0xF8, 0x03, 0xE8, 0x03, 0x08, 0x07];
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Ports(narrow)
    );
    let expected = PortRange {
        form: PortForm::Fixed,
        decoding: PortDecoding::Bits10,
        minimum: 0x60,
        maximum: 0x60,
        alignment: 1,
        length: 1,
    };
    let bytes = [0x4B, 0x60, 0x00, 0x01];
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::Ports(expected)
    );
    for damaged in [
        PortRange {
            decoding: PortDecoding::Bits16,
            ..expected
        },
        PortRange {
            maximum: 0x61,
            ..expected
        },
        PortRange {
            alignment: 2,
            ..expected
        },
    ] {
        assert_eq!(refuse(&Descriptor::Ports(damaged)), Error::ValueOutOfRange);
    }
}
