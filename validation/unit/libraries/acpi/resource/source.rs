// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of resource sources: a lone index is as valid as an index with a path.

use acpi::foundation::reader::Reader;
use acpi::foundation::text::Text;
use acpi::resource::source::Source;

use crate::assert_round_trip;

#[test]
fn paths_are_optional() {
    let lone = Source {
        index: 3,
        path: None,
    };
    assert_eq!(assert_round_trip::<Source<'_>>(&[3]), lone);
    let complete = Source {
        index: 0,
        path: Some(Text::new(b"\\_SB.LNKA")),
    };
    assert_eq!(assert_round_trip::<Source<'_>>(b"\0\\_SB.LNKA\0"), complete);
    let empty = Source {
        index: 0,
        path: Some(Text::new(b"")),
    };
    assert_eq!(assert_round_trip::<Source<'_>>(&[0, 0]), empty);
    let unterminated: Source<'_> = Reader::new(b"\0\\_SB.LNKA").read().unwrap();
    assert_eq!(unterminated, complete);
}
