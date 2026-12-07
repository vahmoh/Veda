// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Reads the archives NVIDIA publishes CUDA's libraries in: a tar archive
//! in an xz stream (`.tar.xz`), read as it arrives, start to end, with
//! nothing kept but the files that are wanted.
//!
//! **xz** ([`Xz`]) is a stream header, blocks and an index. A block is a
//! header that names its filters, the filtered data, padding and a check.
//! The archives' blocks have one filter, LZMA2, which the `lzma-rust2`
//! crate decodes; anything else is refused. A block's check is passed
//! over: what is kept of an archive is checked whole against the SHA-256
//! this release of Veda pins for it ([`crate::cuda`]), which is the
//! stronger check and the one that says whose bytes they are.
//!
//! **tar** ([`Tar`]) is a sequence of members, each a 512-byte header and
//! its bytes, padded to 512. Members are regular files, links and
//! directories; only regular files are read.

use std::io::{Error, ErrorKind, Read};

use lzma_rust2::Lzma2Reader;

/// The largest LZMA2 dictionary an archive may ask for: the decoder keeps
/// that much in memory. xz's highest preset asks for 64 MiB.
pub const MAX_DICTIONARY: u32 = 128 << 20;

fn invalid(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what.to_string())
}

/// A reader that counts the bytes it passed on.
struct Counted<R> {
    inner: R,
    read: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        Ok(n)
    }
}

/// Where the reader of an xz stream is.
enum At<R: Read> {
    /// Before the stream's header.
    Start(Counted<R>),
    /// Between blocks.
    Between(Counted<R>),
    /// In a block.
    Block(Box<Lzma2Reader<Counted<R>>>),
    /// After the last block: the index, which is not read.
    End,
}

/// The bytes an xz stream packs, as it is read from `R`.
pub struct Xz<R: Read> {
    at: At<R>,
    /// The bytes of the check after each block.
    check: usize,
}

impl<R: Read> Xz<R> {
    pub fn new(inner: R) -> Self {
        Xz { at: At::Start(Counted { inner, read: 0 }), check: 0 }
    }

    /// The bytes of the stream read so far (packed).
    pub fn taken(&self) -> u64 {
        match &self.at {
            At::Start(inner) | At::Between(inner) => inner.read,
            At::Block(block) => block.inner().read,
            At::End => 0,
        }
    }
}

/// The stream's header: its magic, its flags (which say what check
/// follows each block), and their CRC-32. Gives the check's size.
fn stream_header(inner: &mut impl Read) -> std::io::Result<usize> {
    let mut header = [0u8; 12];
    inner.read_exact(&mut header)?;
    if header[..6] != [0xFD, b'7', b'z', b'X', b'Z', 0] {
        return Err(invalid("not an xz stream"));
    }
    if crc32fast::hash(&header[6..8]) != u32::from_le_bytes([header[8], header[9], header[10], header[11]]) {
        return Err(invalid("the xz stream's header is damaged"));
    }
    match (header[6], header[7]) {
        (0, 0) => Ok(0),
        (0, 1) => Ok(4),
        (0, 4) => Ok(8),
        (0, 10) => Ok(32),
        _ => Err(invalid("an xz stream with a check this reader does not know")),
    }
}

/// A number as xz writes it: seven bits a byte, the lowest first.
fn number(bytes: &[u8], at: &mut usize) -> std::io::Result<u64> {
    let mut value = 0u64;
    for shift in (0..63).step_by(7) {
        let byte = *bytes.get(*at).ok_or_else(|| invalid("an xz block header that ends early"))?;
        *at += 1;
        value |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(invalid("an xz number that is too long"))
}

/// Reads a block's header, whose first byte is `first`; gives the LZMA2
/// dictionary's size.
fn block_header(inner: &mut impl Read, first: u8) -> std::io::Result<u32> {
    let mut header = vec![0u8; (usize::from(first) + 1) * 4];
    header[0] = first;
    inner.read_exact(&mut header[1..])?;
    let (body, sum) = header.split_at(header.len() - 4);
    if crc32fast::hash(body) != u32::from_le_bytes([sum[0], sum[1], sum[2], sum[3]]) {
        return Err(invalid("an xz block header is damaged"));
    }
    let flags = body[1];
    if flags & 0x3C != 0 || flags & 0x03 != 0 {
        return Err(invalid("an xz block with filters this reader does not know"));
    }
    let mut at = 2;
    for present in [flags & 0x40 != 0, flags & 0x80 != 0] {
        if present {
            // The block's packed and unpacked sizes: the data says both.
            number(body, &mut at)?;
        }
    }
    let (filter, properties) = (number(body, &mut at)?, number(body, &mut at)?);
    if filter != 0x21 || properties != 1 {
        return Err(invalid("an xz block that is not LZMA2"));
    }
    let bits = u32::from(*body.get(at).ok_or_else(|| invalid("an xz block header that ends early"))?);
    if bits > 40 {
        return Err(invalid("an LZMA2 dictionary of no size"));
    }
    let size = if bits == 40 { u64::from(u32::MAX) } else { u64::from(2 | (bits & 1)) << (bits / 2 + 11) };
    u32::try_from(size)
        .ok()
        .filter(|&size| size <= MAX_DICTIONARY)
        .ok_or_else(|| invalid("an LZMA2 dictionary too large"))
}

impl<R: Read> Read for Xz<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            match std::mem::replace(&mut self.at, At::End) {
                At::Start(mut inner) => {
                    self.check = stream_header(&mut inner)?;
                    self.at = At::Between(inner);
                }
                At::Between(mut inner) => {
                    let mut first = [0u8; 1];
                    inner.read_exact(&mut first)?;
                    // The index begins with a zero, where a block's
                    // header begins with its size.
                    if first[0] == 0 {
                        return Ok(0);
                    }
                    let dictionary = block_header(&mut inner, first[0])?;
                    self.at = At::Block(Box::new(Lzma2Reader::new(inner, dictionary, None)));
                }
                At::Block(mut block) => {
                    let n = block.read(buf)?;
                    if n > 0 {
                        self.at = At::Block(block);
                        return Ok(n);
                    }
                    // The block's end: padding to four bytes (headers are
                    // multiples of four, so the stream's count says how
                    // much), then its check.
                    let mut inner = block.into_inner();
                    let mut rest = [0u8; 3 + 32];
                    let padding = (4 - (inner.read % 4) as usize) % 4;
                    inner.read_exact(&mut rest[..padding + self.check])?;
                    if rest[..padding].iter().any(|&b| b != 0) {
                        return Err(invalid("an xz block's padding is not empty"));
                    }
                    self.at = At::Between(inner);
                }
                At::End => return Ok(0),
            }
        }
    }
}

/// A member of a tar archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Its path in the archive.
    pub path: String,
    pub size: u64,
    /// A regular file: its bytes follow.
    pub file: bool,
}

/// A tar archive, read member by member from `R`.
pub struct Tar<R: Read> {
    inner: R,
    /// The bytes of the member last named that have not been read, and
    /// the padding after them.
    left: u64,
    padding: u64,
}

/// A number as tar writes it: octal digits, ended by a space or a zero.
fn octal(field: &[u8]) -> Option<u64> {
    let mut digits = field.iter().copied().skip_while(|&b| b == b' ').take_while(|&b| b != b' ' && b != 0);
    digits.try_fold(0u64, |value, digit| {
        (b'0'..=b'7').contains(&digit).then(|| value.checked_mul(8)?.checked_add(u64::from(digit - b'0'))).flatten()
    })
}

fn text(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

impl<R: Read> Tar<R> {
    pub fn new(inner: R) -> Self {
        Tar { inner, left: 0, padding: 0 }
    }

    pub fn inner(&self) -> &R {
        &self.inner
    }

    /// Passes over `count` bytes.
    fn pass(&mut self, mut count: u64) -> std::io::Result<()> {
        let mut scrap = [0u8; 16 * 1024];
        while count > 0 {
            let want = usize::try_from(count).unwrap_or(scrap.len()).min(scrap.len());
            self.inner.read_exact(&mut scrap[..want])?;
            count -= want as u64;
        }
        Ok(())
    }

    /// The next member, after passing over what was not read of the one
    /// before; `None` at the archive's end.
    pub fn member(&mut self) -> std::io::Result<Option<Member>> {
        let skipped = self.left + self.padding;
        (self.left, self.padding) = (0, 0);
        self.pass(skipped)?;
        loop {
            let mut header = [0u8; 512];
            self.inner.read_exact(&mut header)?;
            // Two empty blocks end an archive; one is enough to stop at.
            if header.iter().all(|&b| b == 0) {
                return Ok(None);
            }
            let stated = octal(&header[148..156]).ok_or_else(|| invalid("a tar header without its sum"))?;
            let sum: u64 =
                header.iter().enumerate().map(|(i, &b)| if (148..156).contains(&i) { 32 } else { u64::from(b) }).sum();
            if sum != stated {
                return Err(invalid("a tar header is damaged"));
            }
            let size = octal(&header[124..136]).ok_or_else(|| invalid("a tar member of no size"))?;
            let kind = header[156];
            let padding = (512 - size % 512) % 512;
            // What describes the next member (a long name, extended
            // attributes) is passed over: the members wanted here need
            // neither.
            if matches!(kind, b'L' | b'K' | b'x' | b'g') {
                self.pass(size + padding)?;
                continue;
            }
            let (name, prefix) = (text(&header[..100]), text(&header[345..500]));
            let ustar = &header[257..262] == b"ustar";
            let path = if ustar && !prefix.is_empty() { format!("{prefix}/{name}") } else { name };
            let file = matches!(kind, b'0' | 0);
            // Only a regular file has bytes after its header.
            let size = if file { size } else { 0 };
            (self.left, self.padding) = (size, if file { padding } else { 0 });
            return Ok(Some(Member { path, size, file }));
        }
    }

    /// Reads bytes of the member last named; 0 at its end.
    pub fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let want = usize::try_from(self.left).unwrap_or(buf.len()).min(buf.len());
        if want == 0 {
            return Ok(0);
        }
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 {
            return Err(Error::new(ErrorKind::UnexpectedEof, "the archive ends in the middle of a file"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `printf 'Veda reads xz.\n' | xz -9 --check=crc64`.
    const SMALL: [u8; 80] = [
        0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00, 0x00, 0x04, 0xE6, 0xD6, 0xB4, 0x46, 0x04, 0xC0, 0x13, 0x0F, 0x21, 0x01,
        0x1C, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xA7, 0x69, 0xDD, 0xFE, 0x01, 0x00, 0x0E, 0x56,
        0x65, 0x64, 0x61, 0x20, 0x72, 0x65, 0x61, 0x64, 0x73, 0x20, 0x78, 0x7A, 0x2E, 0x0A, 0x00, 0x00, 0x42, 0xA0,
        0x43, 0x1B, 0x0E, 0x19, 0x29, 0xEB, 0x00, 0x01, 0x2F, 0x0F, 0xD7, 0x90, 0x25, 0xA2, 0x1F, 0xB6, 0xF3, 0x7D,
        0x01, 0x00, 0x00, 0x00, 0x00, 0x04, 0x59, 0x5A,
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
}
