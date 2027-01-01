// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of structures of several kinds: known ones are typed, unknown ones keep every byte.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::diagnosis::node::ProcessorResource;
use acpi::table::diagnosis::polling::{PolledProcessor, StreamlinedProcessor};

use crate::{assert_encoding, refuse};

#[test]
fn unknown_kinds_keep_every_byte() {
    for kind in 1..=u8::MAX {
        let bytes = [kind, 5, 1, 2, 3];
        let element = PolledProcessor::Unknown {
            kind: kind.into(),
            data: &bytes,
        };
        assert_encoding(&element, &bytes);
    }
}

#[test]
fn the_frame_is_written_over_the_content() {
    let element = PolledProcessor::Unknown {
        kind: 7,
        data: &[0xFF, 0xFF, 1],
    };
    assert_eq!(crate::encode(&element), [7, 3, 1]);
    let wide = PolledProcessor::Unknown {
        kind: 0x100,
        data: &[0; 2],
    };
    assert_eq!(refuse(&wide), Error::ValueOutOfRange);
    let long = PolledProcessor::Unknown {
        kind: 1,
        data: &[0; 256],
    };
    assert_eq!(refuse(&long), Error::ValueOutOfRange);
}

#[test]
fn a_damaged_element_does_not_hide_the_next() {
    let bytes = [0, 3, 1, 0, 8, 1, 2, 3, 0, 0, 0, 0, 1, 0];
    let mut elements = List::<PolledProcessor<'_>>::from_reader(&Reader::new(&bytes)).iter();
    assert_eq!(
        elements.next(),
        Some(Err(Error::UnexpectedEnd { position: 3 }))
    );
    let sound = StreamlinedProcessor {
        identifier: 1,
        extended_identifier: 2,
        interval_milliseconds: 3,
    };
    assert_eq!(
        elements.next(),
        Some(Ok(PolledProcessor::Streamlined(sound)))
    );
    assert_eq!(
        elements.next(),
        Some(Err(Error::InvalidStructure { position: 11 }))
    );
    assert_eq!(elements.next(), None);
}

#[test]
fn the_first_kind_is_the_default() {
    assert_eq!(
        PolledProcessor::default(),
        PolledProcessor::Streamlined(StreamlinedProcessor::default())
    );
    assert!(matches!(
        ProcessorResource::default(),
        ProcessorResource::Cache(_)
    ));
}
