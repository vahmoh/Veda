// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::archive`.

use super::*;

/// `printf 'Veda reads xz.\n' | xz -9 --check=crc64`.
const SMALL: [u8; 80] = [
    0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00, 0x00, 0x04, 0xE6, 0xD6, 0xB4, 0x46, 0x04, 0xC0, 0x13, 0x0F, 0x21, 0x01, 0x1C,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xA7, 0x69, 0xDD, 0xFE, 0x01, 0x00, 0x0E, 0x56, 0x65, 0x64,
    0x61, 0x20, 0x72, 0x65, 0x61, 0x64, 0x73, 0x20, 0x78, 0x7A, 0x2E, 0x0A, 0x00, 0x00, 0x42, 0xA0, 0x43, 0x1B, 0x0E,
    0x19, 0x29, 0xEB, 0x00, 0x01, 0x2F, 0x0F, 0xD7, 0x90, 0x25, 0xA2, 0x1F, 0xB6, 0xF3, 0x7D, 0x01, 0x00, 0x00, 0x00,
    0x00, 0x04, 0x59, 0x5A,
];

#[test]
fn an_xz_stream_is_unpacked() {
    let mut text = String::new();
    Xz::new(&SMALL[..]).read_to_string(&mut text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(text, "Veda reads xz.\n");
}

#[test]
fn what_is_not_xz_is_refused() {
    let mut out = Vec::new();
    assert!(Xz::new(&b"not an xz stream at all"[..]).read_to_end(&mut out).is_err());
    // A damaged header, and a stream cut short.
    let mut damaged = SMALL;
    damaged[7] = 1;
    assert!(Xz::new(&damaged[..]).read_to_end(&mut out).is_err());
    assert!(Xz::new(&SMALL[..30]).read_to_end(&mut out).is_err());
    // A dictionary larger than this reader keeps.
    let mut large = SMALL;
    large[18] = 38;
    let sum = crc32fast::hash(&large[12..28]).to_le_bytes();
    large[28..32].copy_from_slice(&sum);
    let refused = Xz::new(&large[..]).read_to_end(&mut out).map_err(|e| e.to_string());
    assert_eq!(refused, Err("an LZMA2 dictionary too large".into()));
}

/// A tar header for `path`, of `kind`, with `size` bytes to follow.
fn header(path: &str, kind: u8, size: usize) -> [u8; 512] {
    let mut header = [0u8; 512];
    header[..path.len()].copy_from_slice(path.as_bytes());
    header[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    header[156] = kind;
    header[257..262].copy_from_slice(b"ustar");
    header[148..156].fill(b' ');
    let sum: u32 = header.iter().map(|&b| u32::from(b)).sum();
    header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    header
}

fn archive() -> Vec<u8> {
    let mut tar = Vec::new();
    tar.extend(header("top/", b'5', 0));
    tar.extend(header("top/first", b'0', 5));
    tar.extend(b"first");
    tar.extend([0u8; 507]);
    tar.extend(header("top/link", b'2', 0));
    tar.extend(header("top/second", b'0', 600));
    tar.extend([7u8; 600]);
    tar.extend([0u8; 424]);
    tar.extend(header("top/third", b'0', 0));
    tar.extend([0u8; 1024]);
    tar
}

#[test]
fn a_tar_archive_is_read_member_by_member() {
    let bytes = archive();
    let mut tar = Tar::new(&bytes[..]);
    let mut seen = Vec::new();
    let mut second = Vec::new();
    while let Some(member) = tar.member().unwrap_or_else(|e| panic!("{e}")) {
        // The first file is passed over unread; the second is read.
        if member.path == "top/second" {
            let mut piece = [0u8; 256];
            loop {
                let n = tar.read(&mut piece).unwrap_or_else(|e| panic!("{e}"));
                if n == 0 {
                    break;
                }
                second.extend_from_slice(&piece[..n]);
            }
        }
        seen.push((member.path, member.size, member.file));
    }
    let named = |path: &str, size, file| (path.to_string(), size, file);
    assert_eq!(
        seen,
        [
            named("top/", 0, false),
            named("top/first", 5, true),
            named("top/link", 0, false),
            named("top/second", 600, true),
            named("top/third", 0, true)
        ]
    );
    assert_eq!(second, vec![7u8; 600]);
}

#[test]
fn a_damaged_tar_archive_is_refused() {
    let mut bytes = archive();
    bytes[512 + 3] ^= 1;
    let mut tar = Tar::new(&bytes[..]);
    assert!(tar.member().is_ok());
    assert!(tar.member().is_err());
    // One that ends in the middle of a file.
    let bytes = archive();
    let mut tar = Tar::new(&bytes[..512 * 5 + 100]);
    while let Ok(Some(member)) = tar.member() {
        if member.path == "top/second" {
            let mut piece = [0u8; 256];
            assert!(tar.read(&mut piece).is_ok_and(|n| n == 100));
            assert!(tar.read(&mut piece).is_err());
            return;
        }
    }
    panic!("the second file was not reached");
}
