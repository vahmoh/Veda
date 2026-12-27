// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::archive`.

use super::*;
use crate::tests::manifest;

/// A package of `files`, compressed as asked.
fn package(files: &[(&str, &[u8])], compression: Compression) -> Vec<u8> {
    let mut b = Builder::new(manifest("hello 1.0"));
    for (path, data) in files {
        b.add(path, data.to_vec()).unwrap();
    }
    b.build(compression).unwrap()
}

/// Everything `archive` unpacks: each file's path and contents.
fn unpacked(archive: &Archive) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut ended = 0;
    archive
        .unpack(|piece| -> Result<(), ()> {
            match piece {
                Piece::Begin(e) => files.push((e.path.clone(), Vec::new())),
                Piece::Data(d) => files.last_mut().unwrap().1.extend_from_slice(d),
                Piece::End(e) => {
                    assert_eq!(files.last().unwrap().0, e.path);
                    ended += 1;
                }
            }
            Ok(())
        })
        .map_err(|e| match e {
            UnpackError::Archive(e) => e,
            UnpackError::Sink(()) => unreachable!(),
        })?;
    assert_eq!(ended, files.len());
    Ok(files)
}

#[test]
fn packages_hold_their_files() {
    let big: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let files: [(&str, &[u8]); 4] =
        [("share/hello/empty", b""), ("bin/hello", b"\x7fELF..."), ("share/hello/big", &big), ("apps/hello.app", b"x")];
    for compression in [Compression::Stored, Compression::Deflate] {
        let bytes = package(&files, compression);
        let archive = Archive::open(&bytes).unwrap();
        assert_eq!(archive.manifest.label(), "hello 1.0");
        assert_eq!(archive.unpacked(), 300_008);
        let paths: Vec<&str> = archive.files.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["apps/hello.app", "bin/hello", "share/hello/big", "share/hello/empty"]);
        let out = unpacked(&archive).unwrap();
        assert_eq!(out[2].1, big);
        assert_eq!(out[3], (String::from("share/hello/empty"), Vec::new()));
        assert_eq!(archive.files[1].sha256, Digest::of(b"\x7fELF..."));
    }
    // Compressed, the repetitive file shrinks.
    assert!(package(&files, Compression::Deflate).len() < 10_000);
}

#[test]
fn packages_build_the_same_every_time() {
    let a = package(&[("bin/a", b"1"), ("bin/b", b"2")], Compression::Deflate);
    let b = package(&[("bin/b", b"2"), ("bin/a", b"1")], Compression::Deflate);
    assert_eq!(a, b);
}

#[test]
fn only_paths_under_the_package_directories_are_taken() {
    for good in ["bin/x", "share/a/b/c.txt", "licences/hello/COPYING", "lib/.hidden"] {
        assert_eq!(check_path(good), Ok(()), "{good}");
    }
    let long = alloc::format!("share/{}", "x".repeat(limits::COMPONENT + 1));
    for bad in [
        "", "bin", "bin/", "/bin/x", "bin//x", "bin/./x", "bin/../x", "x/y", ".pkg/x", "home/x", "bin/a\\b",
        "bin/a\nb", &long,
    ] {
        assert!(check_path(bad).is_err(), "{bad:?}");
    }
    let mut b = Builder::new(manifest("hello 1.0"));
    b.add("bin/x", Vec::new()).unwrap();
    assert!(matches!(b.add("bin/x", Vec::new()), Err(Error::Path(_, "is added twice"))));
    b.add("bin/x/y", Vec::new()).unwrap();
    assert!(matches!(b.build(Compression::Stored), Err(Error::Path(p, _)) if p == "bin/x/y"));
}

/// `bytes` with the metadata's JSON replaced by `json` (lengths
/// mended).
fn with_metadata(bytes: &[u8], json: &str) -> Vec<u8> {
    let old = u64_at(bytes, 16) as usize;
    let mut out = bytes[..HEADER].to_vec();
    out[16..24].copy_from_slice(&(json.len() as u64).to_le_bytes());
    out.extend_from_slice(json.as_bytes());
    out.extend_from_slice(&bytes[HEADER + old..]);
    out
}

#[test]
fn damaged_packages_are_refused_before_anything_is_unpacked() {
    let good = package(&[("bin/a", b"aaaa"), ("bin/b", b"bbbb")], Compression::Stored);
    let json = core::str::from_utf8(&good[HEADER..HEADER + u64_at(&good, 16) as usize]).unwrap().to_string();
    let mut cases: Vec<(Vec<u8>, &str)> = Vec::new();
    cases.push((b"VEDAPK".to_vec(), "cut short"));
    cases.push((
        b"PK\x03\x04 a zip file, not a package at all........................................".to_vec(),
        "not a Veda package",
    ));
    let mut c = good.clone();
    c[8] = 2;
    cases.push((c, "format 2"));
    let mut c = good.clone();
    c[12] = 9;
    cases.push((c, "compressed in a way"));
    let mut c = good.clone();
    c.push(0);
    cases.push((c, "cut short"));
    cases.push((good[..good.len() - 1].to_vec(), "cut short"));
    let mut c = good.clone();
    c[50] = 1;
    cases.push((c, "leaves zero"));
    let mut c = good.clone();
    c[32] += 1;
    cases.push((c, "do not add up"));
    cases.push((with_metadata(&good, &json.replace("bin/b", "../b")), "'../b'"));
    cases.push((with_metadata(&good, &json.replace("bin/b", "bin/a")), "out of order"));
    cases.push((with_metadata(&good, &json.replace("\"files\"", "\"scripts\":[],\"files\"")), "not valid"));
    cases.push((with_metadata(&good, "{"), "not valid"));
    for (bytes, why) in cases {
        let e = Archive::open(&bytes).unwrap_err();
        assert!(e.to_string().contains(why), "{why}: {e}");
    }
}

#[test]
fn damaged_contents_are_caught_as_they_unpack() {
    // A byte changed in a stored file: its SHA-256 no longer matches.
    let mut stored = package(&[("bin/a", b"aaaa"), ("bin/b", b"bbbb")], Compression::Stored);
    let at = stored.len() - 2;
    stored[at] ^= 1;
    let e = unpacked(&Archive::open(&stored).unwrap()).unwrap_err();
    assert!(e.to_string().contains("bin/b is not what was packed"), "{e}");
    // A deflate stream cut short, or followed by more.
    let deflated = package(&[("bin/a", &[7u8; 5000])], Compression::Deflate);
    let mut short = deflated[..deflated.len() - 3].to_vec();
    let payload = (u64_at(&short, 24) - 3).to_le_bytes();
    short[24..32].copy_from_slice(&payload);
    assert!(matches!(unpacked(&Archive::open(&short).unwrap()), Err(Error::Corrupt(_))));
    let mut long = deflated.clone();
    long.extend_from_slice(b"more");
    let payload = (u64_at(&long, 24) + 4).to_le_bytes();
    long[24..32].copy_from_slice(&payload);
    assert!(matches!(unpacked(&Archive::open(&long).unwrap()), Err(Error::Corrupt(_))));
}

#[test]
fn a_stream_that_says_less_than_it_holds_is_cut_off() {
    // The list says a 10-byte file; the stream holds a megabyte.
    let mut b = Builder::new(manifest("hello 1.0"));
    b.add("bin/a", vec![0u8; 1 << 20]).unwrap();
    let bytes = b.build(Compression::Deflate).unwrap();
    let json = core::str::from_utf8(&bytes[HEADER..HEADER + u64_at(&bytes, 16) as usize]).unwrap().to_string();
    let mut bomb = with_metadata(&bytes, &json.replace("1048576", "10"));
    bomb[32..40].copy_from_slice(&10u64.to_le_bytes());
    let archive = Archive::open(&bomb).unwrap();
    let mut seen = 0;
    let r = archive.unpack(|piece| -> Result<(), ()> {
        if let Piece::Data(d) = piece {
            seen += d.len();
        }
        Ok(())
    });
    assert!(matches!(r, Err(UnpackError::Archive(Error::Corrupt(_)))));
    assert!(seen <= 10, "{seen} bytes given out");
}

#[test]
fn what_the_sink_refuses_stops_unpacking() {
    let bytes = package(&[("bin/a", b"aaaa"), ("bin/b", b"bbbb")], Compression::Deflate);
    let archive = Archive::open(&bytes).unwrap();
    let mut begun = Vec::new();
    let r = archive.unpack(|piece| match piece {
        Piece::Begin(e) if e.path == "bin/b" => Err("no room"),
        Piece::Begin(e) => {
            begun.push(e.path.clone());
            Ok(())
        }
        _ => Ok(()),
    });
    assert_eq!(r, Err(UnpackError::Sink("no room")));
    assert_eq!(begun, ["bin/a"]);
}
