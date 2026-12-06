// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Installers made here, byte by byte, and what the reader makes of them:
//! a script with the real one's first lines, the bytes of a program after
//! it, and a tar archive in a zstd frame, each laid out by hand from its
//! format's description, so that no test needs `tar`, `zstd` or a file of
//! NVIDIA's.
//!
//! The real installer is read by one test that is run by hand, by whoever
//! has fetched it:
//!
//! ```text
//! NVIDIA_INSTALLER=FILE cargo test --release -p nvidia --features installer \
//!     the_real_installer -- --ignored --nocapture
//! ```
//!
//! It lists every file. What the compute service makes of the installer
//! (which files it keeps, and what those need) is `cargo automation nvidia
//! FILE`'s to say.

use std::format;
use std::io::{self, Read, Write};
use std::string::{String, ToString};
use std::vec;
use std::vec::Vec;

use super::tar::BLOCK;
use super::*;
use crate::chip::Firmware;
use crate::release::RELEASE;

/// What a test expects to be there, or the test's failure, with the error
/// in words.
fn ok<T>(result: Result<T, Error>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{error}"),
    }
}

/// Bytes that are no text and the same every time: a program's, a file's.
fn noise(length: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    };
    (0..length).map(|_| next()).collect()
}

/// Writes `bytes` into a header, `at` bytes into it.
fn put(block: &mut [u8; BLOCK], at: usize, bytes: &[u8]) {
    block[at..at + bytes.len()].copy_from_slice(bytes);
}

/// Writes a header's checksum as tar does: the sum of its bytes, the
/// checksum's own counted as spaces, in six octal digits, a zero byte and a
/// space.
fn seal(block: &mut [u8; BLOCK]) {
    put(block, 148, b"        ");
    let sum: u32 = block.iter().map(|&byte| u32::from(byte)).sum();
    put(block, 148, format!("{sum:06o}\0 ").as_bytes());
}

/// A header as GNU tar writes one: the name, the mode, an owner, the size,
/// a time, the kind, a link's target, and GNU's mark.
fn header(name: &[u8], kind: u8, size: u64, mode: u32, target: &[u8]) -> [u8; BLOCK] {
    let mut block = [0; BLOCK];
    put(&mut block, 0, name);
    put(&mut block, 100, format!("{mode:07o}\0").as_bytes());
    put(&mut block, 108, b"0000000\0");
    put(&mut block, 116, b"0000000\0");
    put(&mut block, 124, format!("{size:011o}\0").as_bytes());
    put(&mut block, 136, b"15012345670\0");
    block[156] = kind;
    put(&mut block, 157, target);
    put(&mut block, 257, b"ustar  \0");
    put(&mut block, 265, b"root");
    put(&mut block, 297, b"root");
    seal(&mut block);
    block
}

/// A header with some of its bytes changed, and its checksum made right
/// again.
fn changed(mut block: [u8; BLOCK], at: usize, bytes: &[u8]) -> [u8; BLOCK] {
    put(&mut block, at, bytes);
    seal(&mut block);
    block
}

/// A tar archive, made an entry at a time.
#[derive(Default)]
struct Tar(Vec<u8>);

impl Tar {
    /// Where the next header will be, in bytes into the archive.
    fn at(&self) -> u64 {
        self.0.len() as u64
    }

    /// A block as it is: a header a test made itself.
    fn block(&mut self, block: [u8; BLOCK]) -> &mut Tar {
        self.0.extend_from_slice(&block);
        self
    }

    /// Bytes after a header, filled out to whole blocks.
    fn data(&mut self, bytes: &[u8]) -> &mut Tar {
        self.0.extend_from_slice(bytes);
        self.0.resize(self.0.len().next_multiple_of(BLOCK), 0);
        self
    }

    /// An entry: its header and its bytes. A name too long for the header
    /// goes ahead of it in an entry of GNU's kind `L`, as GNU tar puts it,
    /// and the header keeps the name's first hundred bytes.
    fn entry(&mut self, name: &str, kind: u8, mode: u32, target: &str, bytes: &[u8]) -> &mut Tar {
        let name = name.as_bytes();
        if name.len() > 100 {
            self.block(header(b"././@LongLink", b'L', name.len() as u64 + 1, 0o644, b""));
            self.data(&[name, b"\0"].concat());
        }
        self.block(header(&name[..name.len().min(100)], kind, bytes.len() as u64, mode, target.as_bytes()));
        self.data(bytes)
    }

    fn file(&mut self, name: &str, mode: u32, bytes: &[u8]) -> &mut Tar {
        self.entry(name, b'0', mode, "", bytes)
    }

    fn directory(&mut self, name: &str) -> &mut Tar {
        self.entry(name, b'5', 0o755, "", &[])
    }

    fn symbolic_link(&mut self, name: &str, target: &str) -> &mut Tar {
        self.entry(name, b'2', 0o777, target, &[])
    }

    fn hard_link(&mut self, name: &str, target: &str) -> &mut Tar {
        self.entry(name, b'1', 0o644, target, &[])
    }

    /// pax's extended records for the next entry (kind `x`) or for all
    /// later ones (kind `g`), each record with its length worked out.
    fn extended(&mut self, kind: u8, records: &[(&str, &str)]) -> &mut Tar {
        let mut bytes = Vec::new();
        for (key, value) in records {
            // The length counts its own digits.
            let rest = key.len() + value.len() + 3;
            let mut length = rest + 1;
            while length != rest + length.to_string().len() {
                length += 1;
            }
            bytes.extend_from_slice(format!("{length} {key}={value}\n").as_bytes());
        }
        self.block(header(b"./PaxHeaders/entry", kind, bytes.len() as u64, 0o644, b""));
        self.data(&bytes)
    }

    /// The archive, ended as GNU tar ends one: two blocks of zeroes, and
    /// more to fill a record of twenty blocks.
    fn end(&self) -> Vec<u8> {
        let mut bytes = self.0.clone();
        bytes.resize(bytes.len() + 2 * BLOCK, 0);
        bytes.resize(bytes.len().next_multiple_of(20 * BLOCK), 0);
        bytes
    }
}

/// `data` as a zstd frame that stores it as it is, laid out from the
/// format's description (RFC 8878): the magic number; a header that says no
/// checksum, no dictionary and no content size, with a window of 128 KiB;
/// and `Raw_Block`s of several sizes up to the largest a block may be, the
/// last one marked as the last.
fn frame(data: &[u8]) -> Vec<u8> {
    let mut frame = vec![0x28, 0xB5, 0x2F, 0xFD, 0x00, 0x38];
    let mut sizes = [1, 3, 1000, 131_072, 4096, 100_000].into_iter().cycle();
    let mut rest = data;
    loop {
        let (block, after) = rest.split_at(sizes.next().unwrap_or(1).min(rest.len()));
        // Three bytes, little-endian: whether the block is the last, its
        // kind in two bits (0, raw) and its size in twenty-one.
        let block_header = ((block.len() as u32) << 3) | u32::from(after.is_empty());
        frame.extend_from_slice(&block_header.to_le_bytes()[..3]);
        frame.extend_from_slice(block);
        rest = after;
        if rest.is_empty() {
            return frame;
        }
    }
}

/// `bytes` with `to` wherever `from` was in it.
fn replaced(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = bytes;
    while let Some((first, after)) = rest.split_first() {
        match rest.strip_prefix(from) {
            Some(after) => {
                out.extend_from_slice(to);
                rest = after;
            }
            None => {
                out.push(*first);
                rest = after;
            }
        }
    }
    out
}

/// A skippable frame: its magic number, its length, and that many bytes
/// that are nothing of the stream's.
fn skippable(length: u32) -> Vec<u8> {
    [&0x184D_2A53_u32.to_le_bytes()[..], &length.to_le_bytes(), &noise(length as usize, 9)].concat()
}

/// A file laid out as NVIDIA's installer is: the script's first lines as
/// release 620.73.04 has them, more of the script, `program` bytes that are
/// no text where the real one carries a `zstd` program, and `payload` from
/// the first byte of a line. `skip` is given that line's number and returns
/// what the script says of it.
fn installer_with(program: usize, payload: &[u8], skip: impl Fn(u32) -> String) -> Vec<u8> {
    let version = RELEASE.version;
    let mut rest = format!(
        "skip_decompress=842\n\
         size_decompress=173\n\
         label=\"NVIDIA Accelerated Graphics Driver for Linux-x86_64 {version}\"\n\
         version_string={version}\n\
         pkg_version=1\n\
         script=./nvidia-installer\n\
         targetdir=NVIDIA-Linux-x86_64-{version}-no-compat32\n\
         scriptargs=\"\"\n\
         TMPROOT=${{TMPDIR:=/tmp}}\n\
         if [ \"$1\" = \"--info\" ]; then\n\
         \x20   echo \"  Identification    : $label\"\n\
         \x20   exit 0\n\
         fi\n\
         tail -n +$skip $0 | zstd -d | tar xvf -\n\
         exit $?\n"
    )
    .into_bytes();
    rest.extend(noise(program, 1));
    rest.push(b'\n');
    // The script's first two lines, and those in `rest`, come before it.
    let line = 3 + rest.iter().filter(|&&byte| byte == b'\n').count() as u32;
    [format!("#! /bin/sh\nskip={}\n", skip(line)).as_bytes(), &rest, payload].concat()
}

/// An installer with `archive` in one frame, after a program of 100 000
/// bytes: the archive starts beyond the head, as the real one's does.
fn installer(archive: &[u8]) -> Vec<u8> {
    installer_with(100_000, &frame(archive), |line| line.to_string())
}

/// What is in the archive the tests share.
enum Item {
    /// A regular file: the name the archive has for it, the path a visitor
    /// is to see, its mode and its bytes.
    File(String, &'static str, u32, Vec<u8>),
    Directory(&'static str),
    SymbolicLink(&'static str, &'static str),
    HardLink(&'static str, &'static str),
}

/// A name longer than a header holds, and the path it is to be offered as.
const LONG: &str =
    "kernel-open/nvidia-modeset/a/directory/that/goes/deeper/than/a/header/of/tar/has/room/for/in/its/name/nv.c";

/// The archive the tests share, laid out as the real one is thought to be:
/// names from `./`, directories ahead of what is in them, a library with a
/// link by its soname. Its files are of 0, 1, 511, 512 and 513 bytes, which
/// are the cases of padding to a block, and one of several of zstd's
/// blocks.
fn items() -> Vec<Item> {
    vec![
        Item::Directory("./"),
        Item::File(String::from("./.manifest"), ".manifest", 0o644, noise(513, 2)),
        Item::File(String::from("./nvidia-installer"), "nvidia-installer", 0o755, noise(300_001, 3)),
        Item::Directory("./firmware/"),
        Item::File(String::from("./firmware/gsp_ga10x.bin"), "firmware/gsp_ga10x.bin", 0o444, noise(512, 4)),
        Item::File(String::from("./firmware/empty"), "firmware/empty", 0o600, Vec::new()),
        Item::File(String::from("./libnvidia-ml.so.620.73.04"), "libnvidia-ml.so.620.73.04", 0o755, noise(511, 5)),
        Item::SymbolicLink("./libnvidia-ml.so.1", "libnvidia-ml.so.620.73.04"),
        Item::File(String::from("./LICENSE"), "LICENSE", 0o644, vec![b'\n']),
        Item::HardLink("./LICENSE.txt", "./LICENSE"),
        Item::Directory("./kernel-open/"),
        Item::File(format!("./{LONG}"), LONG, 0o644, noise(2000, 6)),
        Item::File(String::from("./nvidia-modprobe"), "nvidia-modprobe", 0o4755, noise(4096, 7)),
    ]
}

/// The archive of `items`.
fn archive(items: &[Item]) -> Tar {
    let mut tar = Tar::default();
    for item in items {
        match item {
            Item::File(name, _, mode, bytes) => tar.file(name, *mode, bytes),
            Item::Directory(name) => tar.directory(name),
            Item::SymbolicLink(name, target) => tar.symbolic_link(name, target),
            Item::HardLink(name, target) => tar.hard_link(name, target),
        };
    }
    tar
}

/// A file as a visitor was offered it, read whole.
#[derive(Debug, PartialEq, Eq)]
struct Offered {
    path: String,
    size: u64,
    mode: u32,
    bytes: Vec<u8>,
}

/// The files a visitor is to be offered of `items`, in order.
fn expected(items: &[Item]) -> Vec<Offered> {
    let file = |item: &Item| match item {
        Item::File(_, path, mode, bytes) => {
            Some(Offered { path: path.to_string(), size: bytes.len() as u64, mode: *mode, bytes: bytes.clone() })
        }
        _ => None,
    };
    items.iter().filter_map(file).collect()
}

/// Unpacks `installer` and reads every file offered, whole.
fn offered(installer: impl Read) -> Result<(Vec<Offered>, Summary), Error> {
    let mut all = Vec::new();
    let summary = unpack(installer, |mut entry| {
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        all.push(Offered { path: entry.path().to_string(), size: entry.size(), mode: entry.mode(), bytes });
        Ok(())
    })?;
    Ok((all, summary))
}

/// The paths offered of an installer with `archive` in it.
fn paths(archive: &Tar) -> Result<Vec<String>, Error> {
    let (all, _) = offered(installer(&archive.end()).as_slice())?;
    Ok(all.into_iter().map(|file| file.path).collect())
}

#[test]
fn every_regular_file_is_offered_as_the_archive_has_it() {
    let items = items();
    let file = installer(&archive(&items).end());
    let (all, summary) = ok(offered(file.as_slice()));
    assert_eq!(all, expected(&items));
    assert_eq!(
        summary,
        Summary {
            header: Header {
                skip: summary.header.skip,
                version: String::from(RELEASE.version),
                label: format!("NVIDIA Accelerated Graphics Driver for Linux-x86_64 {}", RELEASE.version),
                target_directory: format!("NVIDIA-Linux-x86_64-{}-no-compat32", RELEASE.version),
            },
            files: 8,
            bytes: 513 + 300_001 + 512 + 511 + 1 + 2000 + 4096,
            directories: 3,
            symbolic_links: 1,
            hard_links: 1,
            others: 0,
        }
    );
    // The line the script names is the one the archive starts on: the
    // payload follows that many line feeds less one.
    let payload = file.len() - frame(&archive(&items).end()).len();
    let lines = file.iter().take(payload).filter(|&&byte| byte == b'\n').count();
    assert_eq!(summary.header.skip as usize, lines + 1);
    assert_eq!(file.get(payload - 1), Some(&b'\n'));
    assert!(payload > limits::HEAD);
}

#[test]
fn the_script_is_read_before_anything_is_offered() {
    let payload = frame(&archive(&items()).end());
    let file = installer_with(100_000, &payload, |line| line.to_string());
    // Opening reads the script and no more of the archive than a buffer of
    // it: the reader here fails beyond that.
    let opened = ok(Installer::open(Failing(file.len() - payload.len() + limits::HEAD, &file)));
    assert_eq!(opened.header().version, RELEASE.version);
    assert_eq!(
        opened.header().label,
        format!("NVIDIA Accelerated Graphics Driver for Linux-x86_64 {}", RELEASE.version)
    );
    assert_eq!(opened.header().target_directory, format!("NVIDIA-Linux-x86_64-{}-no-compat32", RELEASE.version));
    // An installer of another release says so, for its caller to drop it
    // there.
    let other = replaced(&file, RELEASE.version.as_bytes(), b"1.0");
    assert_eq!(ok(Installer::open(other.as_slice())).header().version, "1.0");
}

#[test]
fn an_archive_within_the_head_is_found_too() {
    // No program, so the archive starts a few hundred bytes in.
    let items = items();
    let file = installer_with(0, &frame(&archive(&items).end()), |line| line.to_string());
    assert_eq!(ok(offered(file.as_slice())).0, expected(&items));
}

#[test]
fn what_a_visitor_leaves_is_passed_over() {
    let items = items();
    let file = installer(&archive(&items).end());
    let expected = expected(&items);
    // Nothing read at all.
    let mut seen = Vec::new();
    let summary = ok(unpack(file.as_slice(), |entry| {
        seen.push((entry.path().to_string(), entry.size(), entry.mode()));
        Ok(())
    }));
    assert_eq!(seen, expected.iter().map(|file| (file.path.clone(), file.size, file.mode)).collect::<Vec<_>>());
    assert_eq!((summary.files, summary.bytes), (8, 513 + 300_001 + 512 + 511 + 1 + 2000 + 4096));
    // Every other file read whole, and of the rest the first 100 bytes or
    // none: what follows a file left in part is still what it was.
    let mut seen = Vec::new();
    ok(unpack(file.as_slice(), |mut entry| {
        let mut bytes = Vec::new();
        match seen.len() % 3 {
            0 => entry.read_to_end(&mut bytes)?,
            1 => entry.by_ref().take(100).read_to_end(&mut bytes)?,
            _ => 0,
        };
        seen.push(bytes);
        Ok(())
    }));
    assert_eq!(seen.len(), expected.len());
    for (index, (seen, expected)) in seen.iter().zip(&expected).enumerate() {
        match index % 3 {
            0 => assert_eq!(seen, &expected.bytes),
            1 => assert_eq!(seen.as_slice(), expected.bytes.get(..100).unwrap_or(&expected.bytes)),
            _ => assert!(seen.is_empty()),
        }
    }
}

#[test]
fn an_entry_ends_where_its_file_does() {
    let file = installer(&archive(&items()).end());
    ok(unpack(file.as_slice(), |mut entry| {
        let mut bytes = vec![0; entry.size() as usize + 4096];
        let mut read = 0;
        loop {
            match entry.read(&mut bytes[read..])? {
                0 => break,
                count => read += count,
            }
        }
        assert_eq!(read as u64, entry.size());
        // And stays ended.
        assert_eq!(entry.read(&mut bytes)?, 0);
        Ok(())
    }));
}

/// A reader that gives its file a byte at a time, and is interrupted before
/// every third.
struct Trickle<'a>(&'a [u8], usize);

impl Read for Trickle<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.1 += 1;
        if self.1.is_multiple_of(3) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let (Some((byte, rest)), Some(to)) = (self.0.split_first(), out.first_mut()) else {
            return Ok(0);
        };
        *to = *byte;
        self.0 = rest;
        Ok(1)
    }
}

#[test]
fn a_file_that_arrives_in_small_pieces_is_read_the_same() {
    let items = items();
    let file = installer(&archive(&items).end());
    assert_eq!(ok(offered(Trickle(&file, 0))).0, expected(&items));
}

/// A reader that fails once it has given `0` bytes of its file.
struct Failing<'a>(usize, &'a [u8]);

impl Read for Failing<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.0 == 0 {
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        let count = self.0.min(out.len()).min(self.1.len());
        let (from, rest) = self.1.split_at(count);
        out[..count].copy_from_slice(from);
        (self.0, self.1) = (self.0 - count, rest);
        Ok(count)
    }
}

#[test]
fn a_reader_that_fails_is_said_to_have() {
    let file = installer(&archive(&items()).end());
    // In the script's head, among the program's lines, in the archive.
    for good in [0, 100, 70_000, 150_000, file.len() - 1] {
        assert_eq!(offered(Failing(good, &file)).err(), Some(Error::Read(io::ErrorKind::ConnectionReset)), "{good}");
    }
}

#[test]
fn a_file_cut_short_is_refused_wherever_it_is_cut() {
    let file = installer(&archive(&items()).end());
    let payload = file.len() - frame(&archive(&items()).end()).len();
    let skip = ok(Installer::open(file.as_slice())).header().skip;
    let cut = |length: usize| offered(file.get(..length).unwrap_or_default()).err();
    // Nothing, half of the line that sets `skip`, the head's lines without
    // the last variable.
    assert_eq!(cut(0), Some(Error::Unset("skip")));
    assert_eq!(cut(14), Some(Error::Unset("skip")));
    assert_eq!(cut(150), Some(Error::Unset("version_string")));
    // Among the program's lines, and where the archive would start.
    assert_eq!(cut(50_000), Some(Error::NoArchive(skip)));
    assert_eq!(cut(payload - 1), Some(Error::NoArchive(skip)));
    assert_eq!(cut(payload), Some(Error::NoArchive(skip)));
    // In the frame's magic number, in its header, in its first block's
    // header, in a block, and one byte short of the end.
    for length in [payload + 1, payload + 3, payload + 5, payload + 7, payload + 2000, file.len() - 1] {
        assert_eq!(cut(length), Some(Error::Truncated), "{length}");
    }
    // And everywhere between: never the files, and never a panic.
    for length in (0..file.len()).step_by(1777) {
        let error = cut(length);
        assert!(
            matches!(error, Some(Error::Unset(_) | Error::NoArchive(_) | Error::Truncated)),
            "cut to {length} bytes: {error:?}"
        );
    }
}

#[test]
fn an_archive_cut_short_inside_its_frame_is_refused() {
    // The frame is whole, and the archive in it is not: cut in a header,
    // after one, in a file, between entries, and before the second of the
    // two blocks that end it.
    let whole = archive(&items()).0;
    let one_block_of_zeroes = [whole.as_slice(), &[0; BLOCK]].concat();
    let cuts =
        [0, 100, 512, 1024, 1536, 2048, 200_000, whole.len()].map(|length| whole.get(..length).unwrap_or_default());
    for cut in cuts.into_iter().chain([one_block_of_zeroes.as_slice()]) {
        assert_eq!(offered(installer(cut).as_slice()).err(), Some(Error::Truncated), "{}", cut.len());
    }
}

#[test]
fn a_header_that_fails_its_checksum_is_refused() {
    let mut tar = Tar::default();
    tar.file("./first", 0o644, &noise(700, 1));
    let at = tar.at();
    // A mode changed after the checksum was written.
    let mut block = header(b"./second", b'0', 3, 0o644, b"");
    put(&mut block, 100, b"0000755\0");
    tar.block(block).data(b"abc").file("./third", 0o644, b"");
    assert_eq!(at, 512 + 1024);
    assert_eq!(paths(&tar), Err(Error::Checksum(at)));
    // A checksum that is no number, and one that is another number.
    for checksum in [&b"abcdef\0 "[..], b"\0\0\0\0\0\0\0\0", b"0000000\0"] {
        let mut block = header(b"./file", b'0', 0, 0o644, b"");
        put(&mut block, 148, checksum);
        assert_eq!(paths(Tar::default().block(block)), Err(Error::Checksum(0)));
    }
    // Bytes that are no header at all.
    let mut tar = Tar::default();
    tar.data(&noise(512, 8));
    assert_eq!(paths(&tar), Err(Error::Checksum(0)));
}

#[test]
fn a_header_that_is_not_tars_is_refused() {
    // No `ustar`: the oldest tar's header, or anything whose bytes add up.
    let block = changed(header(b"./file", b'0', 0, 0o644, b""), 257, &[0; 8]);
    assert!(matches!(paths(Tar::default().block(block)), Err(Error::Header(0, _))));
    // A mode that is no number, on a file; on a directory it is not read.
    let block = changed(header(b"./file", b'0', 0, 0o644, b""), 100, b"rwxr-xr\0");
    assert!(matches!(paths(Tar::default().block(block)), Err(Error::Header(0, _))));
    let block = changed(header(b"./directory/", b'5', 0, 0o755, b""), 100, b"rwxr-xr\0");
    assert_eq!(paths(Tar::default().block(block)), Ok(Vec::new()));
    // One block of zeroes, and then more of the archive.
    let mut tar = Tar::default();
    tar.file("./first", 0o644, b"1").data(&[0; BLOCK]).file("./second", 0o644, b"2");
    assert!(matches!(paths(&tar), Err(Error::Header(1024, _))));
    // A long name, and then the archive's end.
    let mut tar = Tar::default();
    tar.block(header(b"././@LongLink", b'L', 4, 0o644, b"")).data(b"./a\0");
    assert!(matches!(paths(&tar), Err(Error::Header(1024, _))));
    // A long name that is empty.
    let mut tar = Tar::default();
    tar.block(header(b"././@LongLink", b'L', 1, 0o644, b"")).data(b"\0").file("./a", 0o644, b"");
    assert!(matches!(paths(&tar), Err(Error::Header(0, _))));
}

#[test]
fn what_the_reader_does_not_read_is_refused_not_guessed_at() {
    // A sparse file as GNU tar writes one, a volume's label, a kind that
    // is none of tar's, and pax's records of a sparse file.
    for kind in *b"SVMZ8 " {
        let mut tar = Tar::default();
        tar.file("./first", 0o644, b"1").block(header(b"./odd", kind, 0, 0o644, b""));
        assert!(matches!(paths(&tar), Err(Error::Unsupported(1024, _))), "{}", kind as char);
    }
    let mut tar = Tar::default();
    tar.extended(b'x', &[("GNU.sparse.major", "1"), ("GNU.sparse.minor", "0")]).file("./sparse", 0o644, b"");
    assert!(matches!(paths(&tar), Err(Error::Unsupported(0, _))));
    let mut tar = Tar::default();
    tar.extended(b'g', &[("path", "./every")]).file("./file", 0o644, b"");
    assert!(matches!(paths(&tar), Err(Error::Unsupported(0, _))));
}

#[test]
fn a_script_without_skip_is_refused() {
    let file = installer(&archive(&items()).end());
    let without = [b"#! /bin/sh\nskap=", file.get(16..).unwrap_or_default()].concat();
    assert_eq!(file.get(..16), Some(&b"#! /bin/sh\nskip="[..]));
    assert_eq!(offered(without.as_slice()).err(), Some(Error::Unset("skip")));
    // A file that is no script at all.
    assert_eq!(offered(noise(200_000, 3).as_slice()).err(), Some(Error::Unset("skip")));
    assert_eq!(offered(frame(&archive(&items()).end()).as_slice()).err(), Some(Error::Unset("skip")));
}

#[test]
fn a_skip_that_is_not_where_the_archive_starts_is_refused() {
    let payload = frame(&archive(&items()).end());
    // Past the file's end: by one line, by many.
    let lines = payload.iter().filter(|&&byte| byte == b'\n').count() as u32;
    for beyond in [lines + 1, lines + 2, 1_000_000] {
        let file = installer_with(100_000, &payload, |line| (line + beyond).to_string());
        let skip = ok(Header::read(&file)).skip;
        assert_eq!(offered(file.as_slice()).err(), Some(Error::NoArchive(skip)), "{beyond} lines beyond");
    }
    // A line early: what starts there is the program's last line.
    let file = installer_with(100_000, &payload, |line| (line - 1).to_string());
    assert_eq!(offered(file.as_slice()).err(), Some(Error::NotZstd));
    // No line of the file at all.
    let file = installer_with(100_000, &payload, |_| String::from("1"));
    assert_eq!(offered(file.as_slice()).err(), Some(Error::Value("skip")));
    // Further into the file than a script goes.
    let file = installer_with(limits::SCRIPT as usize + 1, &payload, |line| line.to_string());
    assert_eq!(offered(file.as_slice()).err(), Some(Error::ScriptTooLong));
}

#[test]
fn an_archive_compressed_otherwise_is_refused() {
    // gzip's and xz's first bytes, as NVIDIA's older installers have them,
    // and a tar archive that is not compressed.
    for payload in [&b"\x1F\x8B\x08\x00\x00\x00\x00\x00"[..], b"\xFD7zXZ\x00\x00\x04", &archive(&items()).end()] {
        let file = installer_with(100_000, payload, |line| line.to_string());
        assert_eq!(offered(file.as_slice()).err(), Some(Error::NotZstd));
    }
}

#[test]
fn a_stream_of_several_frames_is_one_archive() {
    let items = items();
    let archive = archive(&items).end();
    let (first, second) = archive.split_at(150_000);
    let payload = [skippable(0), frame(first), skippable(70_000), frame(second), skippable(5)].concat();
    let file = installer_with(100_000, &payload, |line| line.to_string());
    assert_eq!(ok(offered(file.as_slice())).0, expected(&items));
    // The second frame missing, a skippable frame cut short, and what is
    // no frame where the second would be: in the middle of a file, which
    // the visitor is reading.
    for (after, error) in [
        (Vec::new(), Error::Truncated),
        (skippable(70_000).get(..1000).unwrap_or_default().to_vec(), Error::Truncated),
        (noise(1000, 4), Error::Compression(String::from("what follows a frame of the stream is not another"))),
    ] {
        let file = installer_with(100_000, &[frame(first), after].concat(), |line| line.to_string());
        assert_eq!(offered(file.as_slice()).err(), Some(error));
    }
}

#[test]
fn a_frame_that_does_not_decode_is_refused() {
    let archive = archive(&items()).end();
    // A block of the kind the format keeps for later (3), a frame that
    // needs a dictionary, and a window beyond what is kept in memory
    // (1 GiB), which is refused before any of it is allocated.
    let reserved = [&[0x28, 0xB5, 0x2F, 0xFD, 0x00, 0x38, 0x07, 0x00, 0x00][..], &archive].concat();
    let dictionary =
        [&[0x28, 0xB5, 0x2F, 0xFD, 0x01, 0x38, 0x2A][..], frame(&archive).get(6..).unwrap_or_default()].concat();
    let window = [&[0x28, 0xB5, 0x2F, 0xFD, 0x00, 0xA0][..], frame(&archive).get(6..).unwrap_or_default()].concat();
    for payload in [reserved, dictionary, window] {
        let file = installer_with(100_000, &payload, |line| line.to_string());
        let error = offered(file.as_slice()).err();
        assert!(matches!(error, Some(Error::Compression(_))), "{error:?}");
    }
}

#[test]
fn a_stream_the_decoder_has_to_decompress_is_read_the_same() {
    // Text that repeats, so that the frame holds compressed blocks: made by
    // `ruzstd`'s own compressor, the only one the tests have.
    let text = "Section \"Device\"\n    Driver \"nvidia\"\nEndSection\n".repeat(9000).into_bytes();
    let mut tar = Tar::default();
    tar.file("./README.txt", 0o644, &text).file("./nvidia-installer", 0o755, &noise(70_000, 3));
    let compressed =
        ruzstd::encoding::compress_to_vec(tar.end().as_slice(), ruzstd::encoding::CompressionLevel::Fastest);
    assert!(compressed.len() < 200_000 && tar.end().len() > 400_000);
    let file = installer_with(100_000, &compressed, |line| line.to_string());
    let (all, _) = ok(offered(file.as_slice()));
    assert_eq!(all.len(), 2);
    assert!(all.iter().map(|file| &file.bytes).eq([&text, &noise(70_000, 3)]));
}

#[test]
fn a_name_longer_than_a_path_may_be_is_refused() {
    let name =
        |length: usize| format!("./{}", "directory/".repeat(length / 10 + 1)).chars().take(length).collect::<String>();
    // As long as a name may be, by GNU's long name and by pax's.
    let longest = name(limits::PATH - 1) + "f";
    let mut tar = Tar::default();
    tar.file(&longest, 0o644, b"1").extended(b'x', &[("path", &longest)]).file("./short", 0o644, b"2");
    let seen = ok(paths(&tar));
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|path| path.len() == limits::PATH - 2 && path.starts_with("directory/directory/")));
    // One byte longer, each way; and far longer, of which nothing is read.
    let longer = name(limits::PATH) + "f";
    let mut tar = Tar::default();
    tar.file("./first", 0o644, b"1");
    let at = tar.at();
    tar.file(&longer, 0o644, b"2");
    assert_eq!(paths(&tar), Err(Error::NameTooLong(at)));
    let mut tar = Tar::default();
    tar.extended(b'x', &[("path", &longer)]).file("./short", 0o644, b"2");
    assert_eq!(paths(&tar), Err(Error::NameTooLong(0)));
    let mut tar = Tar::default();
    tar.block(header(b"././@LongLink", b'L', (1 << 33) - 1, 0o644, b"")).data(&noise(3000, 1));
    assert_eq!(paths(&tar), Err(Error::NameTooLong(0)));
    // A link's target is not a name that is read: it is passed over,
    // however long, and still within what an archive may hold.
    let mut tar = Tar::default();
    tar.block(header(b"././@LongLink", b'K', 5000, 0o644, b"")).data(&noise(5000, 1));
    tar.symbolic_link("./link", "target").file("./short", 0o644, b"2");
    assert_eq!(paths(&tar), Ok(vec![String::from("short")]));
    let mut tar = Tar::default();
    tar.block(header(b"././@LongLink", b'K', (1 << 33) - 1, 0o644, b"")).data(&noise(3000, 1));
    assert_eq!(paths(&tar), Err(Error::TooLarge));
    // And pax's records, whatever is in them.
    let mut tar = Tar::default();
    tar.extended(b'x', &[("comment", &"a".repeat(limits::EXTENDED))]).file("./short", 0o644, b"2");
    assert!(matches!(paths(&tar), Err(Error::Header(0, _))));
}

#[test]
fn a_size_that_lies_is_caught_where_the_archive_stops_adding_up() {
    let bytes = noise(2000, 5);
    // More than the file has: the entry would run past the archive's end.
    let mut tar = Tar::default();
    tar.file("./first", 0o644, b"1").block(header(b"./second", b'0', 2_000_000, 0o644, b"")).data(&bytes);
    assert_eq!(paths(&tar), Err(Error::Truncated));
    // More than it has, and less than the archive: the next header is
    // taken for the file's bytes, and what is taken for a header is not
    // one.
    let mut tar = Tar::default();
    tar.block(header(b"./first", b'0', 2048 + 512 + 10, 0o644, b"")).data(&bytes);
    tar.file("./second", 0o644, &noise(1500, 6)).file("./third", 0o644, b"3");
    assert_eq!(paths(&tar), Err(Error::Checksum(512 + 2048 + 1024)));
    // Less than it has: the file's own bytes are taken for a header.
    let mut tar = Tar::default();
    tar.block(header(b"./first", b'0', 100, 0o644, b"")).data(&bytes).file("./second", 0o644, b"2");
    assert_eq!(paths(&tar), Err(Error::Checksum(1024)));
    // No number: digits octal has not, and a negative number in GNU's
    // binary form.
    for size in [&b"00000009999\0"[..], b"1e3\0\0\0\0\0\0\0\0\0", b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFE"] {
        let mut tar = Tar::default();
        tar.block(changed(header(b"./first", b'0', 0, 0o644, b""), 124, size)).data(&bytes);
        assert!(matches!(paths(&tar), Err(Error::Header(0, _))), "{}", size.escape_ascii());
    }
    // More than an archive may hold, in GNU's binary form (64 GiB) and in
    // pax's records, each refused at its header.
    let mut tar = Tar::default();
    tar.block(changed(header(b"./first", b'0', 0, 0o644, b""), 124, b"\x80\0\0\0\0\0\0\x10\0\0\0\0")).data(&bytes);
    assert_eq!(paths(&tar), Err(Error::TooLarge));
    let mut tar = Tar::default();
    tar.extended(b'x', &[("size", "68719476736")]).file("./first", 0o644, &bytes);
    assert_eq!(paths(&tar), Err(Error::TooLarge));
    // A size in GNU's binary form that is the file's is read.
    let mut tar = Tar::default();
    tar.block(changed(header(b"./first", b'0', 0, 0o644, b""), 124, b"\x80\0\0\0\0\0\0\0\0\0\x07\xD0")).data(&bytes);
    assert_eq!(ok(offered(installer(&tar.end()).as_slice())).0.first().map(|file| &file.bytes), Some(&bytes));
    // A size on what holds no bytes.
    for kind in *b"123456" {
        let mut tar = Tar::default();
        tar.block(header(b"./other", kind, 2000, 0o644, b"./first")).data(&bytes);
        assert!(matches!(paths(&tar), Err(Error::Header(0, _))), "{}", kind as char);
    }
}

#[test]
fn links_directories_and_devices_are_never_offered_or_followed() {
    let mut tar = Tar::default();
    tar.directory("./")
        .directory("../outside/")
        .directory("/etc/")
        .symbolic_link("./passwd", "/etc/passwd")
        .symbolic_link("./up", "../../..")
        .hard_link("./shadow", "/etc/shadow")
        .hard_link("../../escape", "./real")
        .entry("./null", b'3', 0o666, "", &[])
        .entry("./disk", b'4', 0o660, "", &[])
        .entry("./fifo", b'6', 0o644, "", &[])
        // A link with a long target, as GNU tar writes one.
        .block(header(b"././@LongLink", b'K', 301, 0o644, b""))
        .data(&[&[b'x'; 300][..], b"\0"].concat())
        .symbolic_link("./long", &"x".repeat(100))
        // A directory as tar wrote them before it had a kind for them.
        .file("./old/", 0o755, b"")
        // A file behind a link of the archive is a file by its own name:
        // the link is not looked at.
        .file("./up/real", 0o644, b"real");
    let (all, summary) = ok(offered(installer(&tar.end()).as_slice()));
    assert_eq!(all, [Offered { path: String::from("up/real"), size: 4, mode: 0o644, bytes: b"real".to_vec() }]);
    assert_eq!(
        (summary.files, summary.directories, summary.symbolic_links, summary.hard_links, summary.others),
        (1, 4, 3, 2, 3)
    );
}

#[test]
fn a_file_named_outside_the_archive_is_refused() {
    for name in ["../outside", "./a/../../outside", "/etc/passwd", "./a/..", "./line\nfeed", "./", "."] {
        let mut tar = Tar::default();
        tar.file("./first", 0o644, b"1");
        let at = tar.at();
        // By its header, by a long name's and by pax's records.
        let mut by_header = Tar(tar.0.clone());
        by_header.block(header(name.as_bytes(), b'0', 0, 0o644, b""));
        let mut by_long_name = Tar(tar.0.clone());
        by_long_name.block(header(b"././@LongLink", b'L', name.len() as u64 + 1, 0o644, b""));
        by_long_name.data(&[name.as_bytes(), b"\0"].concat()).file("./short", 0o644, b"");
        let mut by_records = Tar(tar.0.clone());
        by_records.extended(b'x', &[("path", name)]).file("./short", 0o644, b"");
        for (tar, at) in [(by_header, at), (by_long_name, at + 1024), (by_records, at + 1024)] {
            let mut seen = Vec::new();
            let error = unpack(installer(&tar.end()).as_slice(), |entry| {
                seen.push(entry.path().to_string());
                Ok(())
            })
            .err();
            // `./` as a file's name is a directory's, and is passed over.
            if name == "./" {
                assert_eq!(error, None);
                continue;
            }
            assert!(matches!(&error, Some(Error::Name(where_, _, _)) if *where_ == at), "{name:?}: {error:?}");
            assert_eq!(seen, ["first"]);
        }
    }
    // The name is in the error as text that prints.
    let mut tar = Tar::default();
    tar.file("./a\x1B[2Jb/../c", 0o644, b"");
    let error = paths(&tar).err().map(|error| error.to_string()).unwrap_or_default();
    assert!(error.contains(r"'./a\x1b[2Jb/../c'"), "{error}");
}

#[test]
fn names_are_read_from_wherever_tar_puts_them() {
    // POSIX's prefix, under POSIX's mark.
    let mut posix = header(b"gsp_tu10x.bin", b'0', 2, 0o644, b"");
    put(&mut posix, 257, b"ustar\x0000");
    put(&mut posix, 345, b"./firmware");
    seal(&mut posix);
    // Under GNU's mark the same bytes are times, and no part of the name.
    let mut gnu = header(b"./gsp_ga10x.bin", b'0', 2, 0o644, b"");
    put(&mut gnu, 345, b"15012345670\x0015012345670\0");
    seal(&mut gnu);
    let mut tar = Tar::default();
    tar.block(posix).data(b"tu").block(gnu).data(b"ga");
    // pax's records: for every later entry (a comment, which is passed
    // over), and for the next one, a name and a size in place of the
    // header's.
    tar.extended(b'g', &[("comment", "made by hand")]);
    tar.extended(b'x', &[("mtime", "1700000000.5"), ("path", "./firmware/pax name.bin"), ("size", "700")]);
    tar.block(header(b"./truncated", b'0', 0, 0o600, b"")).data(&noise(700, 2));
    // And what the records said is said of that entry alone.
    tar.file("./after", 0o644, b"after");
    let (all, _) = ok(offered(installer(&tar.end()).as_slice()));
    let seen: Vec<(&str, usize)> = all.iter().map(|file| (file.path.as_str(), file.bytes.len())).collect();
    assert_eq!(
        seen,
        [("firmware/gsp_tu10x.bin", 2), ("gsp_ga10x.bin", 2), ("firmware/pax name.bin", 700), ("after", 5)]
    );
    assert_eq!(all.get(2).map(|file| (&file.bytes, file.mode)), Some((&noise(700, 2), 0o600)));
}

#[test]
fn a_visitor_stops_the_unpacking_with_its_own_reason() {
    let file = installer(&archive(&items()).end());
    let mut seen = 0;
    let stopped = unpack(file.as_slice(), |_| {
        seen += 1;
        if seen == 2 { Err(Error::stopped("no room for it")) } else { Ok(()) }
    });
    assert_eq!(stopped.err(), Some(Error::Stopped(String::from("no room for it"))));
    assert_eq!(seen, 2);
    // What a visitor's own writing fails with comes through `?`.
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::StorageFull, "the disk is full"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let stopped = unpack(file.as_slice(), |mut entry| {
        io::copy(&mut entry, &mut Full)?;
        Ok(())
    });
    assert_eq!(stopped.err(), Some(Error::Stopped(String::from("the disk is full"))));
}

#[test]
fn the_archives_own_fault_is_returned_whatever_the_visitor_made_of_it() {
    // The file ends in the middle of the second file, which is long enough
    // for its first bytes to have been offered.
    let whole = installer(&archive(&items()).end());
    let file = whole.get(..whole.len() - 100_000).unwrap_or_default();
    // A visitor that passes the error on, one that gives its own, and one
    // that takes what it was given and says nothing.
    let passed = unpack(file, |mut entry| {
        io::copy(&mut entry, &mut io::sink())?;
        Ok(())
    });
    assert_eq!(passed.err(), Some(Error::Truncated));
    let replaced = unpack(file, |mut entry| match io::copy(&mut entry, &mut io::sink()) {
        Ok(_) => Ok(()),
        Err(_) => Err(Error::stopped("something went wrong")),
    });
    assert_eq!(replaced.err(), Some(Error::Truncated));
    let mut errors = Vec::new();
    let swallowed = unpack(file, |mut entry| {
        if let Err(error) = io::copy(&mut entry, &mut io::sink()) {
            errors.push((entry.path().to_string(), error.kind(), error.to_string()));
        }
        Ok(())
    });
    assert_eq!(swallowed.err(), Some(Error::Truncated));
    // The visitor was told once, of the file it was reading, in words.
    assert_eq!(
        errors,
        [(String::from("nvidia-installer"), io::ErrorKind::UnexpectedEof, Error::Truncated.to_string())]
    );
}

#[test]
fn errors_say_what_is_wrong_in_words() {
    for (error, words) in [
        (Error::Read(io::ErrorKind::UnexpectedEof), "reading the installer failed: unexpected end of file"),
        (Error::Unset("skip"), "the installer's script does not set `skip` where an installer of NVIDIA's does"),
        (Error::Value("skip"), "the installer's script sets `skip` to what is no value for it"),
        (Error::NoArchive(1015), "the installer ends before its line 1015, where its script says its archive starts"),
        (Error::ScriptTooLong, "the installer's archive would start more than 4194304 bytes into the file"),
        (Error::NotZstd, "the installer's archive is not a zstd stream"),
        (Error::Truncated, "the installer is cut short: it ends before its archive does"),
        (Error::Checksum(1024), "the header at byte 1024 of the installer's archive fails its checksum"),
        (
            Error::Header(512, "its size is not a number"),
            "the header at byte 512 of the installer's archive is not one tar writes: its size is not a number",
        ),
        (
            Error::Unsupported(0, "a sparse file"),
            "the installer's archive holds a sparse file (at byte 0), which is not read",
        ),
        (Error::NameTooLong(0), "a name in the installer's archive (at byte 0) is longer than 1024 bytes"),
        (
            Error::Name(0, String::from("../x"), "has a `..` component, which leads out of the archive"),
            "the installer's archive names a file '../x' (at byte 0), which has a `..` component, which leads out of \
             the archive",
        ),
        (Error::TooLarge, "the installer's archive is larger than 8589934592 bytes"),
        (Error::stopped("no room"), "unpacking the installer was stopped: no room"),
    ] {
        assert_eq!(error.to_string(), words);
    }
}

/// The real installer, read to its end: run by hand by whoever has fetched
/// it, with its path in `NVIDIA_INSTALLER` (the module's overview has the
/// command). It prints what the installer holds, and checks what this crate
/// says of it elsewhere: its version, and where its firmware is.
#[test]
#[ignore]
fn the_real_installer_is_read_to_its_end() {
    let Some(path) = std::env::var_os("NVIDIA_INSTALLER") else {
        panic!("NVIDIA_INSTALLER is not set to the installer's path");
    };
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let installer = ok(Installer::open(file));
    std::println!("{:?}", installer.header());
    assert_eq!(installer.header().version, RELEASE.version);
    let mut firmware = Vec::new();
    let summary = ok(installer.unpack(|entry| {
        std::println!("{:04o} {:>11} {}", entry.mode(), entry.size(), entry.path());
        if let Some(name) = entry.path().strip_prefix("firmware/") {
            firmware.push(name.to_string());
        }
        Ok(())
    }));
    std::println!("{summary:?}");
    for name in Firmware::ALL.iter().flat_map(|firmware| firmware.files()) {
        assert!(firmware.iter().any(|found| found == name), "no firmware/{name}");
    }
}
