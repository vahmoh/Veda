// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the reader: failed reads change nothing, and absurd lengths are ordinary errors.

use acpi::foundation::error::Error;
use acpi::foundation::reader::Reader;

#[test]
fn reads_advance_and_failures_do_not() {
    let mut reader = Reader::at(&[1, 2, 3, 4, 5], 10);
    assert_eq!(reader.take(2), Ok(&[1, 2][..]));
    assert_eq!(reader.take(4), Err(Error::UnexpectedEnd { position: 12 }));
    assert_eq!(
        reader.take(usize::MAX),
        Err(Error::UnexpectedEnd { position: 12 })
    );
    assert_eq!(
        reader.array::<4>(),
        Err(Error::UnexpectedEnd { position: 12 })
    );
    assert_eq!(reader.array(), Ok([3]));
    assert_eq!(reader.skip(3), Err(Error::UnexpectedEnd { position: 13 }));
    let mut part = reader.split(1).unwrap();
    assert_eq!((part.position(), part.rest()), (13, &[4][..]));
    assert_eq!(reader.rest(), [5]);
    assert_eq!((reader.position(), reader.is_empty()), (15, true));
    assert_eq!(reader.rest(), []);
    assert_eq!(
        reader.invalid_structure(),
        Error::InvalidStructure { position: 15 }
    );
}

#[test]
fn positions_saturate() {
    let mut reader = Reader::at(&[0; 4], usize::MAX - 1);
    reader.skip(4).unwrap();
    assert_eq!(reader.position(), usize::MAX);
}
