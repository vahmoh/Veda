// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `files::zip`.

use super::*;
use alloc::format;

fn u16_at(b: &[u8], at: usize) -> usize {
    u16::from_le_bytes([b[at], b[at + 1]]) as usize
}

fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
}

/// An entry as [`unpack`] finds it.
struct Unpacked {
    name: String,
    contents: Vec<u8>,
    /// Its time and date.
    when: (usize, usize),
    /// Its type and permission bits.
    mode: usize,
}

/// The entries of `archive` as its central directory lists them, each
/// unpacked and checked against its size and CRC-32.
fn unpack(archive: &[u8]) -> Vec<Unpacked> {
    let end = archive.len() - 22;
    assert_eq!(u32_at(archive, end), END as usize);
    let (count, size, start) = (u16_at(archive, end + 10), u32_at(archive, end + 12), u32_at(archive, end + 16));
    assert_eq!(start + size, end, "the directory ends where the end record begins");
    let mut at = start;
    let mut entries = Vec::new();
    for _ in 0..count {
        assert_eq!(u32_at(archive, at), CENTRAL as usize);
        let (method, time, date) = (u16_at(archive, at + 10), u16_at(archive, at + 12), u16_at(archive, at + 14));
        let (crc, packed, size) = (u32_at(archive, at + 16), u32_at(archive, at + 20), u32_at(archive, at + 24));
        let (name_len, local) = (u16_at(archive, at + 28), u32_at(archive, at + 42));
        let name = String::from_utf8(archive[at + 46..at + 46 + name_len].to_vec()).unwrap();
        // The local header says the same name, and the contents follow.
        assert_eq!(u32_at(archive, local), LOCAL as usize);
        assert_eq!(&archive[local + 30..local + 30 + name_len], name.as_bytes());
        let data = &archive[local + 30 + name_len..local + 30 + name_len + packed];
        let contents = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec(data).unwrap(),
            other => panic!("method {other}"),
        };
        assert_eq!(contents.len(), size, "{name}");
        assert_eq!(crc32fast::hash(&contents) as usize, crc, "{name}");
        let flags = u16_at(archive, at + 8);
        assert_eq!((flags, method), (u16_at(archive, local + 6), u16_at(archive, local + 8)), "{name}");
        if method == 8 {
            assert_ne!(flags & FLAG_DESCRIPTOR as usize, 0);
            let d = local + 30 + name_len + packed;
            assert_eq!(
                (u32_at(archive, d), u32_at(archive, d + 4), u32_at(archive, d + 8), u32_at(archive, d + 12)),
                (DESCRIPTOR as usize, crc, packed, size)
            );
        } else {
            // Known when the header was written, and said there.
            assert_eq!(flags & FLAG_DESCRIPTOR as usize, 0);
            assert_eq!(
                (u32_at(archive, local + 14), u32_at(archive, local + 18), u32_at(archive, local + 22)),
                (crc, packed, size)
            );
        }
        entries.push(Unpacked { name, contents, when: (time, date), mode: u16_at(archive, at + 40) });
        at += 46 + name_len;
    }
    assert_eq!(at, end);
    entries
}

/// 2026-12-21 13:45:10 UTC.
const WHEN: u64 = 1_797_860_710;

#[test]
fn an_archive_holds_files_and_folders() {
    let text = "Release notes\nWork at once.\n".repeat(400);
    // What does not compress (a xorshift generator's bytes): more than
    // the compressor's piece holds at once.
    let mut x = 0x9e37_79b9u32;
    let noise: Vec<u8> = (0..200_000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 24) as u8
        })
        .collect();
    let mut w = Writer::new();
    let mut out = Vec::new();
    w.folder("hello-0.1.0", 0o755, WHEN, &mut out).unwrap();
    w.begin("hello-0.1.0/NOTES.md", 0o644, WHEN, &mut out).unwrap();
    // In pieces, as a file is read.
    for piece in text.as_bytes().chunks(1000) {
        w.write(piece, &mut out).unwrap();
    }
    w.end(&mut out).unwrap();
    w.begin("hello-0.1.0/build/hello", 0o4755, WHEN, &mut out).unwrap();
    w.write(&noise, &mut out).unwrap();
    w.end(&mut out).unwrap();
    w.begin("hello-0.1.0/empty.txt", 0o600, 0, &mut out).unwrap();
    w.end(&mut out).unwrap();
    w.link("hello-0.1.0/hello", "build/hello", WHEN, &mut out).unwrap();
    w.begin("Größe ø.txt", 0o644, WHEN, &mut out).unwrap();
    w.write(b"1", &mut out).unwrap();
    w.end(&mut out).unwrap();
    assert_eq!(w.len(), 6);
    w.finish(&mut out).unwrap();

    let entries = unpack(&out);
    let names: Vec<(&str, usize)> = entries.iter().map(|e| (e.name.as_str(), e.mode)).collect();
    assert_eq!(
        names,
        [
            ("hello-0.1.0/", 0o040_755),
            ("hello-0.1.0/NOTES.md", 0o100_644),
            ("hello-0.1.0/build/hello", 0o104_755),
            ("hello-0.1.0/empty.txt", 0o100_600),
            ("hello-0.1.0/hello", 0o120_777),
            ("Größe ø.txt", 0o100_644),
        ]
    );
    assert_eq!(entries[1].contents, text.as_bytes());
    assert_eq!(entries[2].contents, noise);
    assert!(entries[3].contents.is_empty());
    assert_eq!(entries[4].contents, b"build/hello");
    assert_eq!(entries[5].contents, b"1");
    // Text takes much less room than it had, and noise hardly more.
    assert!(out.len() > noise.len() && out.len() < noise.len() + text.len() / 10, "{}", out.len());
    // 13:45:10 on 21 December 2026, and a time before the format's
    // first day as that day.
    assert_eq!(entries[1].when, ((13 << 11) | (45 << 5) | 5, ((2026 - 1980) << 9) | (12 << 5) | 21));
    assert_eq!(entries[3].when, (0, (1 << 5) | 1));
    // The same again makes the same bytes.
    let mut again = Vec::new();
    let mut w = Writer::new();
    w.folder("hello-0.1.0", 0o755, WHEN, &mut again).unwrap();
    w.begin("hello-0.1.0/NOTES.md", 0o644, WHEN, &mut again).unwrap();
    w.write(text.as_bytes(), &mut again).unwrap();
    w.end(&mut again).unwrap();
    assert_eq!(again[..], out[..again.len()]);
}

#[test]
fn an_empty_archive_is_its_end_record() {
    let mut out = Vec::new();
    Writer::new().finish(&mut out).unwrap();
    assert_eq!(out.len(), 22);
    assert!(unpack(&out).is_empty());
}

#[test]
fn names_that_would_leave_the_folder_are_refused() {
    let mut w = Writer::new();
    let mut out = Vec::new();
    for name in ["", "/etc/passwd", "../up", "a/../b", "a//b", "a/./b", "a/", "a\\b", "a\nb", &"n".repeat(MAX_NAME + 1)]
    {
        assert_eq!(w.begin(name, 0o644, 0, &mut out), Err(Error::Name), "{name:?}");
        assert_eq!(w.folder(name, 0o755, 0, &mut out), Err(Error::Name), "{name:?}");
        assert_eq!(w.link(name, "target", 0, &mut out), Err(Error::Name), "{name:?}");
    }
    assert!(out.is_empty() && w.is_empty());
    w.begin("a/b", 0o644, 0, &mut out).unwrap();
    // One file at a time, each name once.
    assert_eq!(w.begin("c", 0o644, 0, &mut out), Err(Error::Order));
    assert_eq!(w.folder("c", 0o755, 0, &mut out), Err(Error::Order));
    assert_eq!(w.link("c", "target", 0, &mut out), Err(Error::Order));
    w.end(&mut out).unwrap();
    assert_eq!(w.end(&mut out), Err(Error::Order));
    assert_eq!(w.write(b"x", &mut out), Err(Error::Order));
    assert_eq!(w.begin("a/b", 0o644, 0, &mut out), Err(Error::Twice));
    assert_eq!(w.folder("a/b", 0o755, 0, &mut out), Err(Error::Twice));
    assert_eq!(w.link("a/b", "target", 0, &mut out), Err(Error::Twice));
    // Nothing is unpacked through a link.
    w.link("etc", "/etc", 0, &mut out).unwrap();
    assert_eq!(w.begin("etc/passwd", 0o644, 0, &mut out), Err(Error::Name));
    assert_eq!(w.folder("etc/a", 0o755, 0, &mut out), Err(Error::Name));
    w.folder("etcetera", 0o755, 0, &mut out).unwrap();
}

#[test]
fn an_archive_is_bounded() {
    let mut w = Writer::new();
    let mut out = Vec::new();
    for i in 0..MAX_ENTRIES {
        w.folder(&format!("f{i}"), 0o755, 0, &mut out).unwrap();
        out.clear();
    }
    assert_eq!(w.folder("one-more", 0o755, 0, &mut out), Err(Error::TooMany));
    // More contents than an archive holds, without making them.
    let mut w = Writer::new();
    w.contents = MAX_BYTES - 1;
    assert_eq!(w.link("link", "ab", 0, &mut out), Err(Error::TooLarge));
    w.begin("big", 0o644, 0, &mut out).unwrap();
    assert_eq!(w.write(b"ab", &mut out), Err(Error::TooLarge));
    w.write(b"a", &mut out).unwrap();
    // An open file cannot be left open.
    assert_eq!(w.finish(&mut out), Err(Error::Order));
}

#[test]
fn dates_are_the_formats() {
    assert_eq!(dos_time(315_532_800), (0, (1 << 5) | 1), "1980-01-01");
    assert_eq!(dos_time(951_782_400 + 86_399), ((23 << 11) | (59 << 5) | 29, (20 << 9) | (2 << 5) | 29), "leap day");
    assert_eq!(dos_time(u64::MAX / 2).1, (127 << 9) | (12 << 5) | 31);
}
