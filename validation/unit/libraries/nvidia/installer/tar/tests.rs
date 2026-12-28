// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `nvidia::installer::tar`.

use super::*;

#[test]
fn a_number_is_octal_digits_or_gnus_binary() {
    assert_eq!(number(b"00000001750\0"), Some(1000));
    assert_eq!(number(b"0000644\0"), Some(0o644));
    assert_eq!(number(b"   644 \0"), Some(0o644));
    assert_eq!(number(b"77777777777\0"), Some(0o77_777_777_777));
    assert_eq!(number(b"777777777777"), Some(0o777_777_777_777));
    // No digit, a digit octal has not, digits after the end, a sign.
    for field in [&b""[..], b"\0\0\0\0\0\0\0\0", b"        ", b"0000008\0", b"12 34\0\0\0", b"-0000001", b"0x1f\0"] {
        assert_eq!(number(field), None, "{}", field.escape_ascii());
    }
    // 8 GiB, which eleven octal digits cannot hold, as GNU tar writes
    // it; the most 64 bits hold; more than that; a negative number.
    assert_eq!(number(b"\x80\0\0\0\0\0\0\x02\0\0\0\0"), Some(8 << 30));
    assert_eq!(number(b"\x80\0\0\0\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF"), Some(u64::MAX));
    assert_eq!(number(b"\x80\0\0\x01\0\0\0\0\0\0\0\0"), None);
    assert_eq!(number(b"\x81\0\0\0\0\0\0\0\0\0\0\0"), None);
    assert_eq!(number(b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF"), None);
}

#[test]
fn a_path_is_a_names_components_inside_the_archive() {
    assert_eq!(path(b"./firmware/gsp_ga10x.bin"), Ok(String::from("firmware/gsp_ga10x.bin")));
    assert_eq!(path(b"firmware//./gsp_ga10x.bin"), Ok(String::from("firmware/gsp_ga10x.bin")));
    assert_eq!(path(b"././.manifest"), Ok(String::from(".manifest")));
    assert_eq!(path(b"libnvidia-ml.so.620.73.04"), Ok(String::from("libnvidia-ml.so.620.73.04")));
    assert_eq!(path("./html/caf\u{e9}.html".as_bytes()), Ok(String::from("html/caf\u{e9}.html")));
    for name in [
        &b""[..],
        b".",
        b"./",
        b"..",
        b"../etc/passwd",
        b"./a/../../etc/passwd",
        b"a/..",
        b"/etc/passwd",
        b"//etc/passwd",
        b"a\nb",
        b"a\x7Fb",
        b"a\xFFb",
    ] {
        assert!(path(name).is_err(), "{}", name.escape_ascii());
    }
    // A name that only looks like `..` is a name.
    assert_eq!(path(b"./..a/b.."), Ok(String::from("..a/b..")));
}

#[test]
fn padding_fills_whole_blocks() {
    for (size, expected) in [(0, 0), (1, 511), (511, 1), (512, 0), (513, 511), (1024, 0)] {
        assert_eq!(padding(size), expected);
    }
}

#[test]
fn pax_records_give_a_name_and_a_size() {
    let mut said = Said::default();
    assert_eq!(said.extended(b"30 mtime=1700000000.123456789\n17 path=./a/long\n19 size=8589934592\n", 0), Ok(()));
    assert_eq!(said.path.as_deref(), Some(&b"./a/long"[..]));
    assert_eq!(said.size, Some(8 << 30));
    // A value may hold `=` and line feeds: the length says where it
    // ends.
    let mut said = Said::default();
    assert_eq!(said.extended(b"14 path=a=b\nc\n", 0), Ok(()));
    assert_eq!(said.path.as_deref(), Some(&b"a=b\nc"[..]));
    // A length that is none, that is short of the record or beyond the
    // records, no key, an empty name, a size that is no number.
    for records in [
        &b"path=a\n"[..],
        b" path=a\n",
        b"0 path=a\n",
        b"5 path=a\n",
        b"99 path=a\n",
        b"10 path=a\n\n",
        b"9 path=a ",
        b"7 path\n",
        b"8 path=\n",
        b"11 size=1k\n",
        b"8 size=\n",
        b"99999999999999999999999 path=a\n",
    ] {
        assert!(matches!(Said::default().extended(records, 7), Err(Error::Header(7, _))), "{}", records.escape_ascii());
    }
    assert_eq!(
        Said::default().extended(b"22 GNU.sparse.major=1\n", 7).err(),
        Some(Error::Unsupported(7, "a sparse file"))
    );
}

#[test]
fn records_for_every_entry_may_not_name_one() {
    assert_eq!(global(b"17 comment=a tar\n30 mtime=1700000000.123456789\n", 0), Ok(()));
    assert!(matches!(global(b"9 path=a\n", 3), Err(Error::Unsupported(3, _))));
    assert!(matches!(global(b"9 size=1\n", 3), Err(Error::Unsupported(3, _))));
}
