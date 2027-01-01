// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of interrupt descriptors in every form that compilers emit.

use acpi::Error;
use acpi::foundation::list::List;
use acpi::foundation::text::Text;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::interrupt::{ExtendedInterrupts, Interrupts, Polarity, Signaling, Trigger};
use acpi::resource::source::Source;

use crate::{assert_round_trip, codes, refuse};

const LEVEL_LOW_SHARED: Signaling = Signaling {
    trigger: Trigger::Level,
    polarity: Polarity::ActiveLow,
    is_shared: true,
    is_wake_capable: false,
};

const EDGE: Signaling = Signaling {
    trigger: Trigger::Edge,
    ..QUIET
};

const LOW: Signaling = Signaling {
    polarity: Polarity::ActiveLow,
    ..QUIET
};

const SHARED: Signaling = Signaling {
    is_shared: true,
    ..QUIET
};

const WAKING: Signaling = Signaling {
    is_wake_capable: true,
    ..QUIET
};

const QUIET: Signaling = Signaling {
    trigger: Trigger::Level,
    polarity: Polarity::ActiveHigh,
    is_shared: false,
    is_wake_capable: false,
};

#[test]
fn every_name_has_its_code() {
    codes! {
        Polarity: u8 {
            ActiveHigh = 0,
            ActiveLow = 1,
            ActiveBoth = 2,
        }
    }
}

#[test]
fn every_flag_has_its_place() {
    for (flags, signaling) in [
        (0x00, QUIET),
        (0x01, EDGE),
        (0x08, LOW),
        (0x10, SHARED),
        (0x20, WAKING),
    ] {
        let expected = Interrupts {
            lines: 1,
            signaling,
            is_brief: false,
        };
        let bytes = [0x23, 1, 0, flags];
        let descriptor = assert_round_trip::<Descriptor<'_>>(&bytes);
        assert_eq!(descriptor, Descriptor::Interrupts(expected), "{flags}");
    }
    for (flags, is_consumer, signaling) in [
        (0x00, false, QUIET),
        (0x01, true, QUIET),
        (0x02, false, EDGE),
        (0x04, false, LOW),
        (0x08, false, SHARED),
        (0x10, false, WAKING),
    ] {
        let expected = ExtendedInterrupts {
            signaling,
            is_consumer,
            ..ExtendedInterrupts::default()
        };
        let bytes = [0x89, 2, 0, flags, 0];
        let descriptor = assert_round_trip::<Descriptor<'_>>(&bytes);
        assert_eq!(
            descriptor,
            Descriptor::ExtendedInterrupts(expected),
            "{flags}"
        );
    }
}

#[test]
fn legacy_lines_have_two_forms() {
    let brief = Interrupts {
        lines: 0x0010,
        signaling: Signaling {
            trigger: Trigger::Edge,
            ..Signaling::default()
        },
        is_brief: true,
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&[0x22, 0x10, 0x00]),
        Descriptor::Interrupts(brief)
    );
    let complete = Interrupts {
        lines: 0x8A01,
        signaling: LEVEL_LOW_SHARED,
        is_brief: false,
    };
    let descriptor = assert_round_trip::<Descriptor<'_>>(&[0x23, 0x01, 0x8A, 0x18]);
    assert_eq!(descriptor, Descriptor::Interrupts(complete));
    assert_eq!(complete.numbers().collect::<Vec<_>>(), [0, 9, 11, 15]);
    let wake = Descriptor::Interrupts(Interrupts {
        signaling: Signaling {
            is_wake_capable: true,
            ..LEVEL_LOW_SHARED
        },
        ..complete
    });
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&[0x23, 0x01, 0x8A, 0x38]),
        wake
    );
}

#[test]
fn brief_lines_cannot_hide_their_signaling() {
    let descriptor = Interrupts {
        lines: 1,
        signaling: LEVEL_LOW_SHARED,
        is_brief: true,
    };
    assert_eq!(
        refuse(&Descriptor::Interrupts(descriptor)),
        Error::ValueOutOfRange
    );
    let signaling = Signaling {
        polarity: Polarity::ActiveBoth,
        ..Signaling::default()
    };
    let descriptor = Interrupts {
        lines: 1,
        signaling,
        is_brief: false,
    };
    assert_eq!(
        refuse(&Descriptor::Interrupts(descriptor)),
        Error::ValueOutOfRange
    );
}

#[test]
fn extended_lines_may_name_their_source() {
    let descriptor = assert_round_trip::<Descriptor<'_>>(&[0x89, 6, 0, 0x01, 1, 16, 0, 0, 0]);
    let expected = ExtendedInterrupts {
        signaling: Signaling::default(),
        is_consumer: true,
        numbers: List::new(&[16]),
        source: None,
    };
    assert_eq!(descriptor, Descriptor::ExtendedInterrupts(expected));
    let bytes = [
        0x89, 15, 0, 0x0D, 2, 0x21, 0, 0, 0, 0x22, 0, 0, 0, 0, b'\\', b'P', b'I', 0,
    ];
    let expected = ExtendedInterrupts {
        signaling: LEVEL_LOW_SHARED,
        is_consumer: true,
        numbers: List::new(&[0x21, 0x22]),
        source: Some(Source {
            index: 0,
            path: Some(Text::new(b"\\PI")),
        }),
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::ExtendedInterrupts(expected)
    );
}

#[test]
fn producers_are_told_by_their_own_bit() {
    let descriptor = assert_round_trip::<Descriptor<'_>>(&[0x89, 6, 0, 0x02, 1, 16, 0, 0, 0]);
    let expected = ExtendedInterrupts {
        signaling: Signaling {
            trigger: Trigger::Edge,
            ..Signaling::default()
        },
        is_consumer: false,
        numbers: List::new(&[16]),
        source: None,
    };
    assert_eq!(descriptor, Descriptor::ExtendedInterrupts(expected));
}

#[test]
fn numbers_are_a_selection() {
    let all: Vec<u32> = (0..256).collect();
    let mut repeated = all[..255].to_vec();
    repeated[254] = 0;
    for (numbers, expected) in [
        (&[][..], false),
        (&[7], true),
        (&[7, 8], true),
        (&[7, 7], false),
        (&[7, 8, 9, 8], false),
        (&all[..255], true),
        (&repeated, false),
        (&all, false),
    ] {
        let descriptor = ExtendedInterrupts {
            numbers: List::new(numbers),
            ..ExtendedInterrupts::default()
        };
        assert_eq!(descriptor.is_consistent(), expected, "{numbers:?}");
    }
}

#[test]
fn too_many_lines_are_refused() {
    let numbers = [0; 256];
    let descriptor = ExtendedInterrupts {
        numbers: List::new(&numbers),
        ..ExtendedInterrupts::default()
    };
    assert_eq!(
        refuse(&Descriptor::ExtendedInterrupts(descriptor)),
        Error::ValueOutOfRange
    );
}
