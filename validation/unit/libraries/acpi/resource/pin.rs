// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of pin descriptors, whose offsets must survive hostile firmware.

use acpi::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::Text;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::interrupt::{Polarity, Signaling, Trigger};
use acpi::resource::pin::{
    PinConfiguration, PinConnection, PinFlags, PinFunction, PinGroup, PinGroupConfiguration,
    PinGroupFunction, PinMode, PinPull, PinRestriction, PinRole, PinSetting, PinSharing, PinUsage,
};
use acpi::resource::source::Source;

use crate::{assert_encoding, assert_round_trip, codes};

const SOURCE: Source<'static> = Source {
    index: 0,
    path: Some(Text::new(b"\\G")),
};

#[test]
fn an_interrupt_has_exactly_one_pin() {
    let pins = [7, 8, 9];
    let input = PinMode::InputOutput {
        restriction: PinRestriction::InputOnly,
        is_shared: false,
    };
    let unknown = PinMode::Unknown { kind: 2, flags: 0 };
    for (mode, expected) in [
        (
            PinMode::Interrupt(Signaling::default()),
            [false, true, false, false],
        ),
        (input, [false, true, true, true]),
        (unknown, [false, true, true, true]),
    ] {
        for (count, expected) in expected.into_iter().enumerate() {
            let connection = PinConnection {
                usage: PinUsage {
                    mode,
                    is_consumer: true,
                },
                pins: List::new(&pins[..count]),
                ..PinConnection::default()
            };
            assert_eq!(connection.is_consistent(), expected, "{connection:?}");
        }
    }
}

#[test]
fn interrupts_and_plain_pins_are_connections() {
    let bytes = [
        0x8C, 32, 0, 1, 0, 1, 0, 0x15, 0, 1, 0x34, 0x12, 0x78, 0x56, 23, 0, 0, 27, 0, 30, 0, 5, 0,
        0x40, 0, 0x41, 0, b'\\', b'G', 0, 1, 2, 3, 4, 5,
    ];
    let signaling = Signaling {
        trigger: Trigger::Edge,
        polarity: Polarity::ActiveBoth,
        is_shared: false,
        is_wake_capable: true,
    };
    let expected = PinConnection {
        revision: 1,
        usage: PinUsage {
            mode: PinMode::Interrupt(signaling),
            is_consumer: true,
        },
        pull: PinPull::Up,
        drive_strength: 0x1234,
        debounce_timeout: 0x5678,
        pins: List::new(&[0x40, 0x41]),
        source: SOURCE,
        vendor: &[1, 2, 3, 4, 5],
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::PinConnection(expected)
    );
    assert_encoding(&expected, &bytes[3..]);
    let bytes = [
        0x8C, 25, 0, 1, 1, 0, 0, 0x0A, 0, 0, 0, 0, 0, 0, 23, 0, 0, 25, 0, 28, 0, 0, 0, 7, 0, b'\\',
        b'G', 0,
    ];
    let mode = PinMode::InputOutput {
        restriction: PinRestriction::OutputOnly,
        is_shared: true,
    };
    let expected = PinConnection {
        usage: PinUsage {
            mode,
            is_consumer: false,
        },
        pins: List::new(&[7]),
        source: SOURCE,
        ..PinConnection::default()
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::PinConnection(expected)
    );
    let mut unknown = bytes;
    unknown[4] = 9;
    unknown[8] = 0xFF;
    let Descriptor::PinConnection(connection) = assert_round_trip(&unknown) else {
        panic!()
    };
    assert_eq!(
        connection.usage.mode,
        PinMode::Unknown {
            kind: 9,
            flags: 0xFF0A
        }
    );
}

#[test]
fn every_flag_has_its_place() {
    let quiet = Signaling {
        trigger: Trigger::Level,
        polarity: Polarity::ActiveHigh,
        is_shared: false,
        is_wake_capable: false,
    };
    let edge = Signaling {
        trigger: Trigger::Edge,
        ..quiet
    };
    let [low, both] =
        [Polarity::ActiveLow, Polarity::ActiveBoth].map(|polarity| Signaling { polarity, ..quiet });
    let shared = Signaling {
        is_shared: true,
        ..quiet
    };
    let waking = Signaling {
        is_wake_capable: true,
        ..quiet
    };
    for (flags, signaling) in [
        (0x00, quiet),
        (0x01, edge),
        (0x02, low),
        (0x04, both),
        (0x08, shared),
        (0x10, waking),
    ] {
        let bytes = [
            0x8C, 20, 0, 1, 0, 0, 0, flags, 0, 0, 0, 0, 0, 0, 23, 0, 0, 0, 0, 23, 0, 0, 0,
        ];
        let expected = PinConnection {
            usage: PinUsage {
                mode: PinMode::Interrupt(signaling),
                is_consumer: false,
            },
            ..PinConnection::default()
        };
        let descriptor = assert_round_trip::<Descriptor<'_>>(&bytes);
        assert_eq!(descriptor, Descriptor::PinConnection(expected), "{flags}");
    }
}

#[test]
fn reserved_flags_say_nothing_about_sharing() {
    let bytes = [
        0x8C, 25, 0, 1, 1, 0, 0, 0xF4, 0xFF, 0, 0, 0, 0, 0, 23, 0, 0, 25, 0, 28, 0, 0, 0, 7, 0,
        b'\\', b'G', 0,
    ];
    let Ok(Descriptor::PinConnection(connection)) = Reader::new(&bytes).read() else {
        panic!("the descriptor is complete");
    };
    let mode = PinMode::InputOutput {
        restriction: PinRestriction::Unrestricted,
        is_shared: false,
    };
    assert_eq!(connection.usage.mode, mode);
}

#[test]
fn missing_parts_have_no_place() {
    let empty = PinConnection::default();
    let mode = PinMode::Interrupt(Signaling::default());
    assert_eq!(
        empty.usage,
        PinUsage {
            mode,
            is_consumer: false
        }
    );
    let bytes = [
        0x8C, 20, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 23, 0, 0, 0, 0, 23, 0, 0, 0,
    ];
    assert_encoding(&Descriptor::PinConnection(empty), &bytes);
    let mut displaced = bytes;
    displaced[19] = 0xFF;
    let descriptor = Reader::new(&displaced).read();
    assert_eq!(descriptor, Ok(Descriptor::PinConnection(empty)));
}

#[test]
fn functions_and_configurations_select_pins() {
    let bytes = [
        0x8D, 20, 0, 1, 1, 0, 2, 0x22, 0x11, 18, 0, 0, 20, 0, 23, 0, 0, 0, 9, 0, b'\\', b'G', 0,
    ];
    let expected = PinFunction {
        revision: 1,
        sharing: PinSharing { is_shared: true },
        pull: PinPull::Down,
        function: 0x1122,
        pins: List::new(&[9]),
        source: SOURCE,
        vendor: &[],
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::PinFunction(expected)
    );
    let bytes = [
        0x8F, 22, 0, 1, 2, 0, 0x0A, 1, 2, 3, 4, 20, 0, 0, 22, 0, 25, 0, 0, 0, 9, 0, b'\\', b'G', 0,
    ];
    let expected = PinConfiguration {
        revision: 1,
        flags: PinFlags {
            is_shared: false,
            is_consumer: true,
        },
        setting: PinSetting::DriveStrength,
        value: 0x0403_0201,
        pins: List::new(&[9]),
        source: SOURCE,
        vendor: &[],
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::PinConfiguration(expected)
    );
}

#[test]
fn groups_are_named_by_labels() {
    let bytes = [
        0x90, 18, 0, 1, 1, 0, 14, 0, 18, 0, 20, 0, 1, 0, 1, 0, 2, 0, b'L', 0, 0xEE,
    ];
    let expected = PinGroup {
        revision: 1,
        role: PinRole { is_consumer: true },
        pins: List::new(&[1, 2]),
        label: Text::new(b"L"),
        vendor: &[0xEE],
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::PinGroup(expected)
    );
    let bytes = [
        0x91, 19, 0, 1, 3, 0, 5, 0, 0, 17, 0, 20, 0, 22, 0, 0, 0, b'\\', b'G', 0, b'L', 0,
    ];
    let expected = PinGroupFunction {
        revision: 1,
        flags: PinFlags {
            is_shared: true,
            is_consumer: true,
        },
        function: 5,
        source: SOURCE,
        label: Text::new(b"L"),
        vendor: &[],
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::PinGroupFunction(expected)
    );
    let bytes = [
        0x92, 22, 0, 1, 0, 0, 1, 9, 0, 0, 0, 0, 20, 0, 23, 0, 25, 0, 0, 0, b'\\', b'G', 0, b'L', 0,
    ];
    let expected = PinGroupConfiguration {
        revision: 1,
        flags: PinFlags::default(),
        setting: PinSetting::BiasPullUp,
        value: 9,
        source: SOURCE,
        label: Text::new(b"L"),
        vendor: &[],
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::PinGroupConfiguration(expected)
    );
}

#[test]
fn hostile_offsets_are_refused() {
    let valid = [
        0x8D, 20, 0, 1, 1, 0, 2, 0x22, 0x11, 18, 0, 0, 20, 0, 23, 0, 0, 0, 9, 0, b'\\', b'G', 0,
    ];
    let decode = |position: usize, value: u8| {
        let mut bytes = valid;
        bytes[position] = value;
        Reader::new(&bytes).read::<Descriptor<'_>>().map(|_| ())
    };
    assert_eq!(decode(9, 2), Err(Error::InvalidStructure { position: 3 }));
    assert_eq!(decode(9, 24), Err(Error::UnexpectedEnd { position: 3 }));
    assert_eq!(decode(10, 0xFF), Err(Error::UnexpectedEnd { position: 3 }));
    assert_eq!(decode(16, 1), Err(Error::UnexpectedEnd { position: 23 }));
    assert_eq!(decode(9, 0), Ok(()));
    assert_eq!(decode(12, 0), Ok(()));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        PinPull: u8 {
            Default = 0,
            Up = 1,
            Down = 2,
            Disabled = 3,
        }
        PinSetting: u8 {
            Default = 0x00,
            BiasPullUp = 0x01,
            BiasPullDown = 0x02,
            BiasDefault = 0x03,
            BiasDisable = 0x04,
            BiasHighImpedance = 0x05,
            BiasBusHold = 0x06,
            DriveOpenDrain = 0x07,
            DriveOpenSource = 0x08,
            DrivePushPull = 0x09,
            DriveStrength = 0x0A,
            SlewRate = 0x0B,
            InputDebounce = 0x0C,
            InputSchmittTrigger = 0x0D,
        }
        PinRestriction: u8 {
            Unrestricted = 0,
            InputOnly = 1,
            OutputOnly = 2,
            Preserved = 3,
        }
    }
}
