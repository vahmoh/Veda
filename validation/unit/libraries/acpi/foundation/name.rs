// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of segments and paths: spelling, encoding, equality and everything that is no name.

use std::collections::HashSet;
use std::hash::{BuildHasher, RandomState};

use acpi::foundation::error::Error;
use acpi::foundation::name::{Origin, Path, Segment};
use acpi::foundation::reader::Reader;
use acpi::foundation::writer::Writer;

use crate::{Randomness, assert_round_trip, encode};

fn path_of(text: &str) -> Path<'_> {
    Path::parse(text).unwrap()
}

#[test]
fn segments_are_padded_and_trimmed() {
    let segment = Segment::parse("sb").unwrap();
    assert_eq!(segment.bytes(), *b"SB__");
    assert_eq!(segment.to_string(), "SB");
    assert_eq!(Segment::parse("_").unwrap().to_string(), "_");
    assert_eq!(Segment::parse("_SB_").unwrap().to_string(), "_SB");
    assert_eq!(assert_round_trip::<Segment>(b"A1_9").to_string(), "A1_9");
    for text in ["", "ABCDE", "1ABC", "A-B", "É", "A B"] {
        assert_eq!(Segment::parse(text), Err(Error::InvalidText), "{text}");
    }
    for bytes in [*b"1ABC", *b"AB C", *b"abcd", [0; 4], *b"AB\0\0"] {
        assert_eq!(Segment::from_bytes(bytes), Err(Error::InvalidText));
    }
}

#[test]
fn event_methods_are_named_by_number() {
    for (prefix, number, name) in [
        (b'Q', 0x00, "_Q00"),
        (b'Q', 0x9A, "_Q9A"),
        (b'L', 0x0F, "_L0F"),
        (b'E', 0xFF, "_EFF"),
    ] {
        assert_eq!(Segment::numbered(prefix, number).to_string(), name);
    }
}

#[test]
fn paths_have_the_specified_encoding() {
    let cases: [(&str, &[u8]); 10] = [
        ("", b"\0"),
        ("\\", b"\\\0"),
        ("^", b"^\0"),
        ("FOO", b"FOO_"),
        ("\\FOO", b"\\FOO_"),
        ("^^FOO", b"^^FOO_"),
        ("A.B", b"\x2EA___B___"),
        ("\\A.B", b"\\\x2EA___B___"),
        ("A.B.C", b"\x2F\x03A___B___C___"),
        ("^A.B.C.D", b"^\x2F\x04A___B___C___D___"),
    ];
    for (text, bytes) in cases {
        let path: Path<'_> = assert_round_trip(bytes);
        let parsed = Path::parse(text).unwrap();
        assert_eq!(path, parsed);
        assert_eq!(
            (path.to_string(), format!("{parsed:?}")),
            (text.to_owned(), text.to_owned())
        );
        assert_eq!(encode(&parsed), bytes);
        let twins = cases.iter().filter(|(other, _)| parsed == path_of(other));
        assert_eq!(twins.count(), 1, "{text}");
    }
}

#[test]
fn both_forms_hash_alike() {
    let state = RandomState::new();
    let encoded: Path<'_> = Reader::new(b"\\\x2EA___B___").read().unwrap();
    assert_eq!(state.hash_one(encoded), state.hash_one(path_of("\\a.b")));
    let paths = ["\\A.B", "A.B", "^A.B", "\\A.C", "\\A", "\\"];
    let hashes: HashSet<_> = paths.map(|text| state.hash_one(path_of(text))).into();
    assert_eq!(hashes.len(), paths.len());
}

#[test]
fn superfluous_roots_are_skipped() {
    for text in ["\\\\A.B", "\\\\\\A.B"] {
        assert_eq!(path_of(text), path_of("\\A.B"));
        assert_eq!(encode(&path_of(text)), b"\\\x2EA___B___");
    }
    assert_eq!(path_of("\\\\"), Path::ROOT);
}

#[test]
fn damaged_names_are_repaired() {
    for (bytes, name) in [
        (&b"AB\0\0"[..], "AB"),
        (b"Pci0", "PCI0"),
        (b"A?c ", "A_C"),
        (b"_\xFF1\x80", "__1"),
        (b"^AB~9", "^AB_9"),
        (b"\\AB\x7F9", "\\AB_9"),
        (b"\x2EAB\0\0a9\0\0", "AB._9"),
        (b"\x2F\x03A[00B`00@{00", "A_00.B_00.__00"),
    ] {
        let path = Reader::new(bytes).read::<Path<'_>>().unwrap();
        assert_eq!(path.to_string(), name);
        assert_eq!(path, path_of(name));
        assert_eq!(encode(&path), encode(&path_of(name)));
    }
    let segment = Reader::new(b"x_yz").read::<Segment>();
    assert_eq!(segment, Err(Error::InvalidStructure { position: 0 }));
    let segment = Reader::new(b"Xx\0z").read::<Segment>();
    assert_eq!(segment, Ok(Segment::parse("XX_Z").unwrap()));
}

#[test]
fn origins_and_segments_are_exposed() {
    let path = Path::try_from("^^A.B").unwrap();
    assert_eq!(path.origin(), Origin::Scope { ascent: 2 });
    let segments: Vec<_> = path.segments().map(|segment| segment.to_string()).collect();
    assert_eq!(segments, ["A", "B"]);
    assert_eq!(Path::ROOT.origin(), Origin::Root);
    assert!(Path::parse("A").unwrap().is_simple());
    assert!(!Path::parse("^A").unwrap().is_simple());
    assert!(!Path::parse("A.B").unwrap().is_simple());
    let segment = Segment::parse("A").unwrap();
    assert_eq!(Path::from(&segment), Path::parse("A").unwrap());
}

#[test]
fn malformed_text_is_refused() {
    for text in [
        "^\\A",
        "^\\\\A",
        "\\^A",
        "A..B",
        ".A",
        "A.",
        "A.TOOLONG",
        "\\.",
        " A",
        "A^B",
        "É.A",
    ] {
        assert_eq!(Path::parse(text), Err(Error::InvalidText), "{text}");
    }
}

#[test]
fn malformed_encodings_are_refused() {
    let decode = |bytes: &'static [u8]| Reader::new(bytes).read::<Path<'_>>().unwrap_err();
    assert_eq!(decode(b""), Error::UnexpectedEnd { position: 0 });
    assert_eq!(decode(b"\\"), Error::UnexpectedEnd { position: 1 });
    assert_eq!(decode(b"^^"), Error::UnexpectedEnd { position: 2 });
    assert_eq!(decode(b"\x2EABCD"), Error::UnexpectedEnd { position: 1 });
    assert_eq!(decode(b"\x2F\x00"), Error::InvalidStructure { position: 0 });
    assert_eq!(
        decode(b"\x2F\xFFABCD"),
        Error::UnexpectedEnd { position: 2 }
    );
    assert_eq!(decode(b"1ABC"), Error::InvalidStructure { position: 0 });
    assert_eq!(decode(b"\\aBCD"), Error::InvalidStructure { position: 1 });
    assert_eq!(
        decode(b"\x2E?BCDABCD"),
        Error::InvalidStructure { position: 0 }
    );
    assert_eq!(decode(b"\\\\ABCD"), Error::InvalidStructure { position: 1 });
    assert_eq!(decode(b"^\\ABCD"), Error::InvalidStructure { position: 1 });
}

#[test]
fn oversized_paths_cannot_be_encoded() {
    let fitting = ["A"; 255].join(".");
    let oversized = ["A"; 256].join(".");
    assert_eq!(encode(&Path::parse(&fitting).unwrap()).len(), 2 + 255 * 4);
    let outcome = Writer::measuring().write(&Path::parse(&oversized).unwrap());
    assert_eq!(outcome, Err(Error::ValueOutOfRange));
}

#[test]
fn noise_never_panics() {
    let mut randomness = Randomness::new(5);
    for _ in 0..20_000 {
        let length = randomness.below(24);
        let bytes: Vec<_> = (0..length)
            .map(|_| {
                *b"\\^./\0\x02\x03AB_19 z"
                    .get(randomness.below(17))
                    .unwrap_or(&b'A')
            })
            .collect();
        if let Ok(path) = Reader::new(&bytes).read::<Path<'_>>() {
            assert_eq!(Path::parse(&path.to_string()), Ok(path));
        }
        if let Ok(path) = str::from_utf8(&bytes)
            .map_err(|_| Error::InvalidText)
            .and_then(Path::parse)
        {
            let encoded = encode(&path);
            assert_eq!(Reader::new(&encoded).read(), Ok(path));
        }
    }
}
