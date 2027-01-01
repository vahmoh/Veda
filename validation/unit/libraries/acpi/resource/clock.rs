// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of clock inputs and the frequency they work out to.

use acpi::foundation::text::Text;
use acpi::resource::clock::{ClockInput, ClockMode, FrequencyScale};
use acpi::resource::descriptor::Descriptor;
use acpi::resource::source::Source;

use crate::{assert_round_trip, codes, positions};

#[test]
fn clocks_are_rational_frequencies() {
    let bytes = [0x93, 12, 0, 1, 0x03, 0, 3, 0, 100, 0, 0, 0, 0, b'C', 0];
    let expected = ClockInput {
        revision: 1,
        mode: ClockMode {
            is_variable: true,
            scale: FrequencyScale::Kilohertz,
        },
        divisor: 3,
        numerator: 100,
        source: Some(Source {
            index: 0,
            path: Some(Text::new(b"C")),
        }),
    };
    assert_eq!(
        assert_round_trip::<Descriptor<'_>>(&bytes),
        Descriptor::ClockInput(expected)
    );
    assert_eq!(expected.hertz(), Some(33_333));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        FrequencyScale: u8 {
            Hertz = 0,
            Kilohertz = 1,
            Megahertz = 2,
        }
    }
    assert_eq!(ClockInput::default().revision, 1);
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ClockMode {
            is_variable = 0,
            scale = 1..=2,
        }
    }
}

#[test]
fn impossible_frequencies_are_absent() {
    let clock = ClockInput {
        divisor: 1,
        numerator: u32::MAX,
        ..ClockInput::default()
    };
    assert_eq!(clock.hertz(), Some(u32::MAX.into()));
    assert_eq!(
        ClockInput {
            divisor: 0,
            ..clock
        }
        .hertz(),
        None
    );
    let mode = ClockMode {
        is_variable: false,
        scale: FrequencyScale::Unknown(3),
    };
    assert_eq!(ClockInput { mode, ..clock }.hertz(), None);
    let mode = ClockMode {
        is_variable: false,
        scale: FrequencyScale::Megahertz,
    };
    assert_eq!(
        ClockInput { mode, ..clock }.hertz(),
        Some(4_294_967_295_000_000)
    );
}
