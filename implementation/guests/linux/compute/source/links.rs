// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The names NVIDIA's libraries are loaded by.
//!
//! A library comes from NVIDIA under one name, with its release in it
//! (`libcuda.so.620.73.04`), and is loaded under others: the name it
//! gives itself (its `SONAME`, `libcuda.so.1`, which programs linked with
//! it ask for) and its name without any version (`libcuda.so`, which
//! programs that load it themselves often ask for). NVIDIA's installer
//! makes those names as links when it installs; Veda runs no installer,
//! and its file system has no links, so the GPU VM makes them itself, in
//! a directory of its own, from what each library says: [`dynamic`] reads
//! that out of the file, and [`names`] gives the names to make.
//!
//! What a library needs in turn is read too ([`Dynamic::needed`]), so that
//! a library kept without one it needs is said in the log, by name, and
//! not found out by a program that fails to start ([`unresolved`]).

/// A file read at any place.
pub trait ReadAt {
    /// Fills `buf` from the byte `offset` on; `false` if the file does
    /// not hold that many bytes there, or cannot be read.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> bool;
}

impl ReadAt for [u8] {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> bool {
        let from = usize::try_from(offset).ok().and_then(|at| self.get(at..)?.get(..buf.len()));
        from.is_some_and(|from| {
            buf.copy_from_slice(from);
            true
        })
    }
}

#[cfg(unix)]
impl ReadAt for std::fs::File {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> bool {
        std::os::unix::fs::FileExt::read_exact_at(self, buf, offset).is_ok()
    }
}

/// What a shared library says of itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dynamic {
    /// The name it is loaded by.
    pub soname: Option<String>,
    /// The libraries it needs, by the names they are loaded by.
    pub needed: Vec<String>,
}

/// The most program headers and bytes of a dynamic section that are read,
/// and the most bytes of a name: more than any library has.
const MAX_HEADERS: usize = 128;
const MAX_DYNAMIC: u64 = 256 * 1024;
const MAX_NAME: usize = 255;

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_STRSZ: u64 = 10;
const DT_SONAME: u64 = 14;

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// What the 64-bit little-endian ELF file `file` says of itself as a
/// shared library; `None` for a file that is none, or whose headers do
/// not hold together. Nothing in a file makes this read more than a few
/// hundred kilobytes of it.
pub fn dynamic(file: &(impl ReadAt + ?Sized)) -> Option<Dynamic> {
    let mut header = [0u8; 64];
    if !file.read_at(0, &mut header) || header.get(..6)? != b"\x7fELF\x02\x01" {
        return None;
    }
    let (table, size, count) = (u64_at(&header, 0x20)?, u16_at(&header, 0x36)?, u16_at(&header, 0x38)?);
    if usize::from(size) < 56 || usize::from(count) > MAX_HEADERS {
        return None;
    }
    // Where the file's bytes are in memory, and where it describes itself.
    let mut loaded: Vec<(u64, u64, u64)> = Vec::new();
    let mut section = None;
    for i in 0..u64::from(count) {
        let mut entry = [0u8; 56];
        if !file.read_at(table.checked_add(i * u64::from(size))?, &mut entry) {
            return None;
        }
        let (offset, address, length) = (u64_at(&entry, 8)?, u64_at(&entry, 16)?, u64_at(&entry, 32)?);
        match u32_at(&entry, 0)? {
            PT_LOAD => loaded.push((address, offset, length)),
            PT_DYNAMIC => section = Some((offset, length)),
            _ => {}
        }
    }
    let (at, length) = section?;
    if length > MAX_DYNAMIC {
        return None;
    }
    let mut entries = vec![0u8; usize::try_from(length).ok()?];
    if !file.read_at(at, &mut entries) {
        return None;
    }
    let (mut strings, mut strings_size, mut soname, mut needed) = (None, 0u64, None, Vec::new());
    for entry in entries.as_chunks::<16>().0 {
        let (tag, value) = (u64_at(entry, 0)?, u64_at(entry, 8)?);
        match tag {
            DT_NULL => break,
            DT_NEEDED => needed.push(value),
            DT_SONAME => soname = Some(value),
            DT_STRTAB => strings = Some(value),
            DT_STRSZ => strings_size = value,
            _ => {}
        }
    }
    // The names are in a table that is given by its place in memory.
    let strings = strings?;
    let strings = loaded
        .iter()
        .find(|(address, _, length)| strings >= *address && strings - address < *length)
        .map(|(address, offset, _)| offset + (strings - address))?;
    let name = |at: u64| -> Option<String> {
        let room = usize::try_from(strings_size.checked_sub(at)?).ok()?.min(MAX_NAME + 1);
        let mut bytes = vec![0u8; room];
        if !file.read_at(strings.checked_add(at)?, &mut bytes) {
            return None;
        }
        let end = bytes.iter().position(|&b| b == 0)?;
        let name = core::str::from_utf8(bytes.get(..end)?).ok()?;
        plain(name).then(|| name.to_string())
    };
    Some(Dynamic { soname: soname.and_then(name), needed: needed.into_iter().filter_map(name).collect() })
}

/// Whether `name` is one file's name, with nothing in it that leads
/// anywhere else.
fn plain(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.chars().any(char::is_control)
}

/// The names a library is to be found under, from the name of its file
/// and the name it gives itself: the file's, its own if that is another,
/// and the one with no version (`libcuda.so` for `libcuda.so.620.73.04`).
/// Empty for a file whose name is not one file's.
pub fn names(file: &str, soname: Option<&str>) -> Vec<String> {
    if !plain(file) {
        return Vec::new();
    }
    let mut names = vec![file.to_string()];
    let bare = file.find(".so.").map(|at| &file[..at + 3]);
    for name in [soname, bare].into_iter().flatten() {
        if plain(name) && !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// What the libraries need that is neither among them nor among `system`,
/// the libraries the GPU VM's own image has (`/lib64`): each with the
/// library that needs it. `libraries` are the files' names and what each
/// says of itself.
pub fn unresolved(libraries: &[(String, Dynamic)], system: &[String]) -> Vec<(String, String)> {
    let found: Vec<String> = libraries.iter().flat_map(|(file, d)| names(file, d.soname.as_deref())).collect();
    let mut lacking = Vec::new();
    for (file, dynamic) in libraries {
        for needed in &dynamic.needed {
            let there = system.iter().chain(&found).any(|name| name == needed);
            if !there && !lacking.iter().any(|(_, n)| n == needed) {
                lacking.push((file.clone(), needed.clone()));
            }
        }
    }
    lacking
}

#[cfg(test)]
#[path = "../../../../../verification/unit/guests/linux/compute/links/tests.rs"]
mod tests;
