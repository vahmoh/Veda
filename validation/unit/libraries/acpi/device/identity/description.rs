// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of descriptions: wide text, languages, logical names and slots.

use acpi::bytecode::assembly::Buffer;
use acpi::device::Device;
use acpi::device::identity::description::{Caption, LocalizedCaption};
use acpi::foundation::text::WideText;
use acpi::machine::sequence::Sequence;

use crate::{answers, declares, name};

#[test]
fn descriptions_are_readable() {
    let text = Caption::Wide(WideText::new(b"F\0a\0n\0\0\0"));
    let texts = [
        LocalizedCaption {
            language: "en".into(),
            text,
        },
        LocalizedCaption {
            language: "fa".into(),
            text: Caption::Wide(WideText::new(b"\x41\x06")),
        },
    ];
    answers! {
        Device,
        (
            name("_STR", Buffer(b"F\0a\0n\0\0\0")),
            name("_MLS", Sequence::new(&texts)),
            name("_DDN", "COM1"),
            name("_SUN", 0x0012_0034_u32),
        ),
        description() => text,
        localized_descriptions() => Sequence::new(&texts),
        logical_name() => "COM1".into(),
        slot_number() => 0x0012_0034,
    }
}

#[test]
fn plain_descriptions_are_understood() {
    let plain = Caption::Plain("Fan".into());
    let texts = [LocalizedCaption {
        language: "en".into(),
        text: plain,
    }];
    answers! {
        Device, (name("_STR", "Fan"), name("_MLS", Sequence::new(&texts))),
        description() => plain,
        localized_descriptions() => Sequence::new(&texts),
    }
    let wide = Caption::Wide(WideText::new(b"F\0a\0n\0\0\0"));
    assert_eq!([wide, plain].map(|text| text.to_string()), ["Fan", "Fan"]);
    declares! {
        Caption<'_>: wide,
        Caption<'_>: plain,
        LocalizedCaption<'_>: texts[0],
    }
}
