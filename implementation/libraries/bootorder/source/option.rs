// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Boot options (UEFI 2.10, section 3.1.3): each a system the firmware
//! can start, kept in a variable `Boot0000` to `BootFFFF`.
//!
//! ```text
//! u32 attributes, u16 the path's bytes, the description (UTF-16, ended
//! by a NUL), the path (crate::path), then data for what is started
//! ```

use crate::Guid;
use crate::path::{self, END_NODE, HARD_DRIVE_SIZE};

/// The firmware offers the option.
pub const ACTIVE: u32 = 1;
/// It is not for a menu.
pub const HIDDEN: u32 = 8;
/// What kind of thing it starts: a system (0), or a program of the
/// firmware's own.
const CATEGORY: u32 = 0x1F00;

/// A boot option, read.
#[derive(Debug, Clone, Copy)]
pub struct LoadOption<'a> {
    pub attributes: u32,
    /// Its description: UTF-16, without the NUL.
    pub description: &'a [u8],
    /// Where what it starts is.
    pub path: &'a [u8],
    /// What it hands to what it starts.
    pub data: &'a [u8],
}

impl<'a> LoadOption<'a> {
    /// Reads the variable's bytes; `None` if they are no boot option.
    pub fn parse(bytes: &'a [u8]) -> Option<LoadOption<'a>> {
        let attributes = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
        let path_size = usize::from(u16::from_le_bytes(bytes.get(4..6)?.try_into().ok()?));
        let rest = bytes.get(6..)?;
        let units = rest.as_chunks::<2>().0.iter().position(|pair| *pair == [0, 0])?;
        let description = &rest[..units * 2];
        let rest = &rest[units * 2 + 2..];
        let path = rest.get(..path_size)?;
        Some(LoadOption { attributes, description, path, data: &rest[path_size..] })
    }

    /// Whether it starts the file `name` (`EFI/veda/vedax64.efi`) on the
    /// partition `partition`.
    pub fn starts(&self, partition: &Guid, name: &str) -> bool {
        path::partition(self.path) == Some(*partition) && path::file(self.path).is_some_and(|file| file.is_named(name))
    }

    /// Whether it is a system on a disk that a menu can offer: one the
    /// firmware offers itself, that starts a file on a partition (and not
    /// the network, or whatever is in a drive).
    pub fn is_system(&self) -> bool {
        self.attributes & ACTIVE != 0
            && self.attributes & (HIDDEN | CATEGORY) == 0
            && path::hard_drive(self.path).is_some()
            && path::file(self.path).is_some()
    }

    /// Its description as text in `out`, as much of it as there is room
    /// for; what cannot be shown is a `?`.
    pub fn name<'o>(&self, out: &'o mut [u8]) -> &'o str {
        let units = self.description.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair));
        let mut length = 0;
        for unit in char::decode_utf16(units) {
            let shown = match unit {
                Ok(c) if !c.is_control() => c,
                _ => '?',
            };
            let Some(room) = out.get_mut(length..length + shown.len_utf8()) else { break };
            shown.encode_utf8(room);
            length += shown.len_utf8();
        }
        // Whole characters were written, one after another.
        core::str::from_utf8(&out[..length]).unwrap_or("")
    }
}

/// Writes into `out` an option the firmware offers, described as
/// `description`, that starts the file `name` (`EFI/veda/vedax64.efi`) on
/// the partition the node `hard_drive` names; returns the bytes written,
/// `None` if `out` has no room.
pub fn build(out: &mut [u8], description: &str, hard_drive: &[u8; HARD_DRIVE_SIZE], name: &str) -> Option<usize> {
    let mut at = 6;
    for unit in description.encode_utf16().chain([0]) {
        out.get_mut(at..at + 2)?.copy_from_slice(&unit.to_le_bytes());
        at += 2;
    }
    let path = at;
    out.get_mut(at..at + HARD_DRIVE_SIZE)?.copy_from_slice(hard_drive);
    at += HARD_DRIVE_SIZE;
    at += path::file_node(name, out.get_mut(at..)?)?;
    out.get_mut(at..at + END_NODE.len())?.copy_from_slice(&END_NODE);
    at += END_NODE.len();
    out[..4].copy_from_slice(&ACTIVE.to_le_bytes());
    out[4..6].copy_from_slice(&u16::try_from(at - path).ok()?.to_le_bytes());
    Some(at)
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;
    use crate::tests::{END, ESP, boot_option, file_node, hard_drive};

    fn windows() -> Vec<u8> {
        let path = [hard_drive(ESP), file_node("\\EFI\\Microsoft\\Boot\\bootmgfw.efi"), END.to_vec()].concat();
        boot_option(1, "Windows Boot Manager", &path, b"WINDOWS\0\x01\0\0\0")
    }

    #[test]
    fn an_option_is_read_as_other_systems_write_it() {
        let bytes = windows();
        let read = LoadOption::parse(&bytes).unwrap();
        assert_eq!(read.attributes, 1);
        assert_eq!(read.name(&mut [0; 64]), "Windows Boot Manager");
        assert_eq!(read.data, b"WINDOWS\0\x01\0\0\0");
        assert!(read.is_system());
        let esp = Guid::parse(ESP).unwrap();
        assert!(read.starts(&esp, "EFI/Microsoft/Boot/bootmgfw.efi"));
        assert!(!read.starts(&esp, "EFI/veda/vedax64.efi"));
        assert!(!read.starts(&Guid([7; 16]), "EFI/Microsoft/Boot/bootmgfw.efi"));

        // A name longer than the menu shows is cut at a whole character.
        let long = boot_option(1, "Füür — 文字 and more of it", &END, &[]);
        let read = LoadOption::parse(&long).unwrap();
        assert_eq!(read.name(&mut [0; 8]), "Füür ");
        assert_eq!(read.name(&mut [0; 9]), "Füür ");
        assert_eq!(read.name(&mut [0; 10]), "Füür —");
        assert_eq!(read.name(&mut [0; 0]), "");
        // What a console cannot show is not sent to it.
        let odd = boot_option(1, "a\u{7}b\nc", &END, &[]);
        assert_eq!(LoadOption::parse(&odd).unwrap().name(&mut [0; 8]), "a?b?c");
    }

    #[test]
    fn only_systems_on_disks_are_for_a_menu() {
        let disk = [hard_drive(ESP), file_node("\\EFI\\ubuntu\\shimx64.efi"), END.to_vec()].concat();
        let is_system = |attributes: u32, path: &[u8]| {
            LoadOption::parse(&boot_option(attributes, "x", path, &[])).unwrap().is_system()
        };
        assert!(is_system(ACTIVE, &disk));
        // One switched off, one hidden, a program of the firmware's.
        assert!(!is_system(0, &disk));
        assert!(!is_system(ACTIVE | HIDDEN, &disk));
        assert!(!is_system(ACTIVE | 0x100, &disk));
        // The network; a drive with whatever is in it.
        let mac = [3u8, 11, 37, 0].iter().copied().chain([0; 33]).chain(END).collect::<Vec<u8>>();
        assert!(!is_system(ACTIVE, &mac));
        assert!(!is_system(ACTIVE, &[hard_drive(ESP), END.to_vec()].concat()));
        assert!(!is_system(ACTIVE, &END));
    }

    #[test]
    fn an_option_that_is_cut_short_is_none() {
        let bytes = windows();
        let whole = LoadOption::parse(&bytes).unwrap();
        let least = bytes.len() - whole.data.len();
        for cut in 0..bytes.len() {
            assert_eq!(LoadOption::parse(&bytes[..cut]).is_some(), cut >= least, "cut at {cut}");
        }
        // A description without an end.
        let mut endless = bytes.clone();
        endless.truncate(6 + 10);
        assert!(LoadOption::parse(&endless).is_none());
    }

    #[test]
    fn vedas_option_is_written_as_firmware_reads_it() {
        let drive: [u8; HARD_DRIVE_SIZE] = hard_drive(ESP).try_into().unwrap();
        let mut out = [0xAAu8; 256];
        let written = build(&mut out, "Veda", &drive, "EFI/veda/vedax64.efi").unwrap();
        let expected = boot_option(
            ACTIVE,
            "Veda",
            &[hard_drive(ESP), file_node("\\EFI\\veda\\vedax64.efi"), END.to_vec()].concat(),
            &[],
        );
        assert_eq!(&out[..written], &expected[..]);
        assert_eq!(out[written], 0xAA);

        let read = LoadOption::parse(&out[..written]).unwrap();
        assert!(read.is_system());
        assert!(read.starts(&Guid::parse(ESP).unwrap(), "EFI/veda/vedax64.efi"));
        assert_eq!(read.name(&mut [0; 16]), "Veda");
        assert_eq!(path::length(read.path), Some(read.path.len()));

        for room in 0..written {
            assert_eq!(build(&mut out[..room], "Veda", &drive, "EFI/veda/vedax64.efi"), None, "{room}");
        }
    }
}
