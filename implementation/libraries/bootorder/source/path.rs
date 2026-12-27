// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Device paths (UEFI 2.10, chapter 10): where on the computer something
//! is, as a row of nodes that each narrow it down, to a partition of a
//! disk and a file on it.
//!
//! ```text
//! node: u8 type, u8 sub-type, u16 length (the node's, these four bytes
//!       included), data
//! ```
//!
//! A path ends with an end node. One that is cut short, or whose lengths
//! lead nowhere, ends where it stops making sense.

use crate::Guid;

/// The type of the nodes that end a path, and of those of the media.
const END: u8 = 0x7F;
const MEDIA: u8 = 4;
/// The media nodes Veda goes by: a partition of a disk, and a file.
const HARD_DRIVE: u8 = 1;
const FILE: u8 = 4;

/// The sub-type of the node that ends a whole path.
const END_ENTIRE: u8 = 0xFF;

/// The bytes of a hard-drive node, and where it keeps the partition's
/// signature and what kind that is.
pub const HARD_DRIVE_SIZE: usize = 42;
const SIGNATURE: usize = 24;
const SIGNATURE_KIND: usize = 41;
/// The signature is the partition's GUID in a GUID partition table.
const SIGNATURE_GUID: u8 = 2;

/// The bytes of a node that ends a path.
pub const END_NODE: [u8; 4] = [END, END_ENTIRE, 4, 0];

/// A node of a path.
#[derive(Debug, Clone, Copy)]
pub struct Node<'a> {
    pub kind: u8,
    pub sub: u8,
    /// All of it, its first four bytes included.
    pub bytes: &'a [u8],
}

impl<'a> Node<'a> {
    /// What follows its first four bytes.
    pub fn data(&self) -> &'a [u8] {
        self.bytes.get(4..).unwrap_or(&[])
    }
}

/// The nodes of a path, to its end.
pub struct Nodes<'a> {
    rest: &'a [u8],
}

/// The nodes of `path` before its end (of its first instance, if it is
/// one of several).
pub fn nodes(path: &[u8]) -> Nodes<'_> {
    Nodes { rest: path }
}

impl<'a> Iterator for Nodes<'a> {
    type Item = Node<'a>;

    fn next(&mut self) -> Option<Node<'a>> {
        let (&kind, &sub) = (self.rest.first()?, self.rest.get(1)?);
        let length = usize::from(u16::from_le_bytes([*self.rest.get(2)?, *self.rest.get(3)?]));
        if kind == END || length < 4 {
            self.rest = &[];
            return None;
        }
        let Some(bytes) = self.rest.get(..length) else {
            self.rest = &[];
            return None;
        };
        self.rest = &self.rest[length..];
        Some(Node { kind, sub, bytes })
    }
}

/// The bytes `path` takes, its end node included; `None` if it has no end
/// in the bytes given.
pub fn length(path: &[u8]) -> Option<usize> {
    let mut at = 0;
    loop {
        let (&kind, &sub) = (path.get(at)?, path.get(at + 1)?);
        let length = usize::from(u16::from_le_bytes([*path.get(at + 2)?, *path.get(at + 3)?]));
        if length < 4 {
            return None;
        }
        at = at.checked_add(length)?;
        if at > path.len() {
            return None;
        }
        if kind == END && sub == END_ENTIRE {
            return Some(at);
        }
    }
}

/// The node of `path` that names a partition of a disk, whole.
pub fn hard_drive(path: &[u8]) -> Option<&[u8; HARD_DRIVE_SIZE]> {
    nodes(path).find(|node| node.kind == MEDIA && node.sub == HARD_DRIVE).and_then(|node| node.bytes.try_into().ok())
}

/// The GUID of the partition `path` leads to, if it is one of a GUID
/// partition table.
pub fn partition(path: &[u8]) -> Option<Guid> {
    let node = hard_drive(path)?;
    let signature: [u8; 16] = node[SIGNATURE..SIGNATURE + 16].try_into().ok()?;
    (node[SIGNATURE_KIND] == SIGNATURE_GUID).then_some(Guid(signature))
}

/// The longest name of a file Veda reads from a path (UTF-16 code units).
pub const MOST_FILE: usize = 260;

/// The name of a file, as a path gives it.
#[derive(Clone, Copy)]
pub struct File {
    units: [u16; MOST_FILE],
    length: usize,
}

impl File {
    /// Its name (UTF-16, no NUL).
    pub fn units(&self) -> &[u16] {
        &self.units[..self.length]
    }

    /// Whether it is the file `other` names: as FAT reads names, in
    /// either case, and however many `\` stand between its parts.
    pub fn is(&self, other: &[u16]) -> bool {
        same(self.units(), other)
    }

    /// Whether it is the file `name` names (`EFI/veda/vedax64.efi`).
    pub fn is_named(&self, name: &str) -> bool {
        let mut units = [0u16; MOST_FILE];
        let mut length = 0;
        for unit in name.encode_utf16() {
            let Some(slot) = units.get_mut(length) else { return false };
            *slot = unit;
            length += 1;
        }
        self.is(&units[..length])
    }
}

/// The file `path` names: its file nodes, one after another. `None` if
/// it names none, or one longer than Veda reads.
pub fn file(path: &[u8]) -> Option<File> {
    let mut file = File { units: [0; MOST_FILE], length: 0 };
    let mut any = false;
    for node in nodes(path).filter(|node| node.kind == MEDIA && node.sub == FILE) {
        if any {
            *file.units.get_mut(file.length)? = u16::from(b'\\');
            file.length += 1;
        }
        any = true;
        for unit in node.data().as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)) {
            if unit == 0 {
                break;
            }
            *file.units.get_mut(file.length)? = unit;
            file.length += 1;
        }
    }
    any.then_some(file)
}

/// Whether `unit` stands between the parts of a file's name.
fn divides(unit: u16) -> bool {
    unit == u16::from(b'\\') || unit == u16::from(b'/')
}

/// `unit` in lower case, if it is an ASCII letter.
fn lower(unit: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) { unit + 32 } else { unit }
}

fn same(a: &[u16], b: &[u16]) -> bool {
    let mut a = a.split(|&unit| divides(unit)).filter(|part| !part.is_empty());
    let mut b = b.split(|&unit| divides(unit)).filter(|part| !part.is_empty());
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) if a.len() == b.len() && a.iter().zip(b).all(|(&a, &b)| lower(a) == lower(b)) => {}
            _ => return false,
        }
    }
}

/// Writes into `out` the node of the file `name` (`EFI/veda/vedax64.efi`:
/// its parts are divided by `\` in the node, and it starts with one);
/// returns the bytes written, `None` if `out` has no room.
pub fn file_node(name: &str, out: &mut [u8]) -> Option<usize> {
    let mut at = 4;
    let mut put = |unit: u16, out: &mut [u8]| {
        out.get_mut(at..at + 2)?.copy_from_slice(&unit.to_le_bytes());
        at += 2;
        Some(())
    };
    for part in name.split(['/', '\\']).filter(|part| !part.is_empty()) {
        put(u16::from(b'\\'), out)?;
        for unit in part.encode_utf16() {
            put(unit, out)?;
        }
    }
    put(0, out)?;
    let length = u16::try_from(at).ok()?;
    out[0] = MEDIA;
    out[1] = FILE;
    out[2..4].copy_from_slice(&length.to_le_bytes());
    Some(at)
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/bootorder/path/tests.rs"]
mod tests;
