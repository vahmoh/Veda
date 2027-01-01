// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of resource templates: framing, checksums, assembly and contained damage.

use acpi::Error;
use acpi::foundation::reader::Reader;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::range::{MemoryForm, MemoryRange, PortRange};
use acpi::resource::template::{Template, verify};

use crate::{Randomness, assemble, assert_round_trip, encode, name};

const MEMORY: Descriptor<'static> = Descriptor::Memory(MemoryRange {
    form: MemoryForm::Fixed,
    is_writable: true,
    minimum: 0xFED0_0000,
    maximum: 0xFED0_0000,
    alignment: 1,
    length: 0x400,
});

#[test]
fn templates_end_with_a_tag() {
    let bytes = [0x86, 9, 0, 1, 0, 0, 0xD0, 0xFE, 0, 4, 0, 0, 0x79, 0];
    assert_eq!(
        assert_round_trip::<Template<'_>>(&bytes),
        Template::new(&[MEMORY])
    );
    assert_eq!(
        assert_round_trip::<Template<'_>>(&[0x79, 0]),
        Template::default()
    );
    assert_eq!(Template::parse(&[0x79, 0, 1, 2]), Ok(Template::default()));
    assert_eq!(Template::parse(&[]), Ok(Template::default()));
    for lead in [0x78, 0x7A] {
        let bytes = [lead, 1, 2, 0x79, 0];
        let length = usize::from(lead & 7);
        let template = Template::parse(&bytes[..=length]);
        let position = length + 1;
        assert_eq!(template, Err(Error::UnexpectedEnd { position }));
    }
    let unknown = [Descriptor::Unknown {
        tag: 0x0F,
        data: &[1, 2],
    }];
    let template = assert_round_trip::<Template<'_>>(&[0x7A, 1, 2, 0x79, 0]);
    assert_eq!(template, Template::new(&unknown));
    assert_eq!(
        Template::parse(&[0x79]),
        Err(Error::UnexpectedEnd { position: 1 })
    );
    assert_eq!(
        Template::parse(&bytes[..12]),
        Err(Error::UnexpectedEnd { position: 12 })
    );
    assert_eq!(
        Template::parse(&bytes[..11]),
        Err(Error::UnexpectedEnd { position: 3 })
    );
}

#[test]
fn checksums_are_optional() {
    let bytes = [0x47, 1, 0, 1, 0, 1, 1, 8, 0x79, 0];
    assert_eq!(verify(&bytes), Ok(()));
    let sum = bytes.iter().fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    let mut checked = bytes;
    checked[9] = sum.wrapping_neg();
    assert_eq!(verify(&checked), Ok(()));
    checked[2] ^= 1;
    assert_eq!(verify(&checked), Err(Error::ChecksumMismatch));
    assert!(Template::parse(&checked).is_ok());
}

#[test]
fn templates_are_terms() {
    let descriptors = [MEMORY];
    let code = assemble(name("_CRS", Template::new(&descriptors)));
    assert_eq!(code[..8], *b"\x08_CRS\x11\x11\x0A");
    assert_eq!(code[8], 14);
    assert_eq!(code[9..], encode(&Template::new(&descriptors)));
}

#[test]
fn damaged_descriptors_do_not_hide_the_others() {
    let bytes = [0x86, 2, 0, 1, 0, 0x47, 1, 0, 1, 0, 1, 1, 8, 0x79, 0];
    let template = Template::parse(&bytes).unwrap();
    let descriptors: Vec<_> = template.descriptors.iter().collect();
    assert!(matches!(
        descriptors[0],
        Err(Error::UnexpectedEnd { position: 4 })
    ));
    assert!(matches!(
        descriptors[1],
        Ok(Descriptor::Ports(PortRange { minimum: 0x100, .. }))
    ));
    assert_eq!(descriptors.len(), 2);
}

#[test]
fn noise_never_panics() {
    let mut randomness = Randomness::new(23);
    for _ in 0..30_000 {
        let length = randomness.below(200);
        let mut bytes: Vec<_> = (0..length)
            .map(|_| randomness.byte() & randomness.byte())
            .collect();
        bytes.extend([0x79, 0]);
        if let Ok(template) = Reader::new(&bytes).read::<Template<'_>>() {
            assert!(template.descriptors.iter().count() <= bytes.len());
        }
    }
}
