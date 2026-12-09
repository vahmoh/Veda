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
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;
    use crate::tests::{END, ESP, file_node as node_of, hard_drive as drive};

    fn utf16(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn a_path_leads_to_a_partition_and_a_file() {
        // As firmware gives a loader's: the controller, the disk, the
        // partition, the file.
        let pci = [1u8, 1, 6, 0, 0, 3];
        let nvme = [3u8, 23, 16, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let path = [&pci[..], &nvme, &drive(ESP), &node_of("\\EFI\\veda\\vedax64.efi"), &END].concat();
        assert_eq!(nodes(&path).count(), 4);
        assert_eq!(length(&path), Some(path.len()));
        assert_eq!(partition(&path), Guid::parse(ESP));
        assert_eq!(hard_drive(&path).map(|node| node.to_vec()), Some(drive(ESP)));
        let named = file(&path).unwrap();
        assert_eq!(named.units(), utf16("\\EFI\\veda\\vedax64.efi"));
        assert!(named.is_named("EFI/veda/vedax64.efi"));
        assert!(named.is_named("efi/VEDA/VedaX64.EFI"));
        assert!(named.is(&utf16("\\\\EFI\\veda\\\\vedax64.efi")));
        assert!(!named.is_named("EFI/veda/vedaaa64.efi"));
        assert!(!named.is_named("EFI/veda"));
        assert!(!named.is_named("EFI/veda/vedax64.efi/more"));

        // A file some firmware names in several nodes.
        let parts = [&node_of("\\EFI")[..], &node_of("veda"), &node_of("vedax64.efi"), &END].concat();
        assert!(file(&parts).unwrap().is_named("EFI/veda/vedax64.efi"));

        // A path that says more after its end says it of something else.
        let more = [&END[..], &drive(ESP)].concat();
        assert_eq!(partition(&more), None);
        assert_eq!(length(&more), Some(4));
    }

    #[test]
    fn a_partition_of_an_older_table_has_no_guid() {
        let mut old = drive(ESP);
        old[40] = 1;
        old[41] = 1;
        let path = [&old[..], &END].concat();
        assert!(hard_drive(&path).is_some());
        assert_eq!(partition(&path), None);
    }

    #[test]
    fn a_path_that_stops_making_sense_ends_there() {
        let whole = [&drive(ESP)[..], &node_of("\\EFI\\veda\\vedax64.efi"), &END].concat();
        for cut in 0..whole.len() {
            let part = &whole[..cut];
            assert_eq!(length(part), None, "cut at {cut}");
            assert!(nodes(part).count() <= 2);
            // A node is whole, or it is not there.
            assert_eq!(partition(part).is_some(), cut >= 42, "cut at {cut}");
        }
        // A node that says it is shorter than a node is.
        for wrong in [0u8, 1, 2, 3] {
            let mut path = whole.clone();
            path[2] = wrong;
            assert_eq!(nodes(&path).count(), 0);
            assert_eq!(length(&path), None);
        }
        // A file's name that is longer than any file's.
        let long = [&node_of(&"a".repeat(MOST_FILE + 1))[..], &END].concat();
        assert!(file(&long).is_none());
        let fits = [&node_of(&"a".repeat(MOST_FILE))[..], &END].concat();
        assert!(file(&fits).is_some());
        assert!(file(&END).is_none());
    }

    #[test]
    fn a_files_node_is_written_as_firmware_reads_it() {
        let mut out = [0xAAu8; 128];
        let written = file_node("EFI/veda/vedax64.efi", &mut out).unwrap();
        assert_eq!(&out[..written], &node_of("\\EFI\\veda\\vedax64.efi")[..]);
        assert_eq!(out[written], 0xAA);
        // No room, no node.
        for room in 0..written {
            assert_eq!(file_node("EFI/veda/vedax64.efi", &mut out[..room]), None, "{room}");
        }
    }
}
