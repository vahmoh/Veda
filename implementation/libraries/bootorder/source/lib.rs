// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a UEFI firmware keeps about the systems a computer starts, without
//! the firmware: for Veda's loader, which tells a computer's firmware of a
//! Veda installed beside other systems, and for the installer, which
//! writes what the loader goes by.
//!
//! * [`path`]: device paths, which say where on the computer something
//!   is: the partition, the file.
//! * [`option`]: boot options (`Boot0001`), each a system the firmware
//!   can start.
//! * [`order`]: the order the firmware tries them in (`BootOrder`).
//! * [`record`]: the installations a loader has already told the firmware
//!   of, so that it tells it once: where a person then moves Veda in the
//!   firmware's settings is theirs to decide.
//! * [`Installed`]: `LOADER.CFG`, which an installation leaves on the EFI
//!   system partition for the loader.
//! * [`home`]: the partition an installed Veda keeps its files on.
//!
//! Everything here reads bytes that come from a computer's firmware and
//! disks, which other systems and their people write: it takes none of
//! them on trust, and no content makes it panic. It uses no memory but
//! what it is given.

#![no_std]

pub mod option;
pub mod order;
pub mod path;
pub mod record;

use core::fmt;

/// What every loader of Veda's holds, in its file: how an installation
/// tells a loader of Veda's on a disk from another system's.
pub const MARK: &str = "Veda's loader for UEFI";

/// Where an installed Veda keeps its loader's files on the EFI system
/// partition, and the loader's configuration among them.
pub const DIRECTORY: &str = "EFI/veda";
pub const CONFIG: &str = "EFI/veda/LOADER.CFG";

/// What an installed Veda is called among the systems the firmware starts.
pub const NAME: &str = "Veda";

/// The loader's names on the EFI system partition, which differ by the
/// computer's architecture as UEFI names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Names {
    /// The loader, in Veda's directory.
    pub loader: &'static str,
    /// The path firmware starts when it has no entry to go by.
    pub fallback: &'static str,
}

impl Names {
    pub const AMD64: Names = Names { loader: "EFI/veda/vedax64.efi", fallback: "EFI/BOOT/BOOTX64.EFI" };
    pub const ARM64: Names = Names { loader: "EFI/veda/vedaaa64.efi", fallback: "EFI/BOOT/BOOTAA64.EFI" };

    /// Those of the computer this is built for.
    pub const fn here() -> Names {
        if cfg!(target_arch = "aarch64") { Names::ARM64 } else { Names::AMD64 }
    }
}

/// A GUID, as UEFI lays it out in memory and on disks: its first three
/// fields little-endian.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid(pub [u8; 16]);

impl Guid {
    /// From its text (`ef57b965-1e27-455e-9068-216b2553ef67`, in either
    /// case); `None` if `text` is no GUID.
    pub fn parse(text: &str) -> Option<Guid> {
        let text = text.as_bytes();
        if text.len() != 36 {
            return None;
        }
        let mut written = [0u8; 16];
        let mut digits = text.iter().enumerate().filter(|(i, _)| !matches!(i, 8 | 13 | 18 | 23));
        for byte in &mut written {
            let (_, high) = digits.next()?;
            let (_, low) = digits.next()?;
            *byte = (hex(*high)? << 4) | hex(*low)?;
        }
        if [8, 13, 18, 23].iter().any(|&i| text[i] != b'-') {
            return None;
        }
        let w = written;
        Some(Guid([
            w[3], w[2], w[1], w[0], w[5], w[4], w[7], w[6], w[8], w[9], w[10], w[11], w[12], w[13], w[14], w[15],
        ]))
    }
}

fn hex(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = &self.0;
        write!(
            f,
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
        )
    }
}

impl fmt::Debug for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// The longest a loader's menu waits (seconds): a file that asks for more
/// asks for this.
pub const MOST_MENU_SECONDS: u32 = 600;

/// What an installation leaves for the loader (`LOADER.CFG`, a
/// `key=value` file):
///
/// ```text
/// # comment
/// system=ef57b965-1e27-455e-9068-216b2553ef67
/// order=first
/// menu=5
/// installation=9f3a61c2d4e8b570
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Installed {
    /// The partition Veda's system is on, by its own GUID in the
    /// partition table.
    pub system: Guid,
    /// Whether the computer starts Veda first, with a menu of the other
    /// systems, or goes on starting what it starts.
    pub first: bool,
    /// The seconds the menu waits before Veda starts by itself.
    pub menu: u32,
    /// The installation's number, which each installation makes anew: a
    /// loader tells the firmware once of each.
    pub installation: u64,
}

impl Installed {
    /// From the file's text; `None` if it names no system partition. What
    /// else it does not say is as careful as can be: Veda is not put
    /// first.
    pub fn parse(text: &str) -> Option<Installed> {
        let (mut system, mut first, mut menu, mut installation) = (None, false, 5, 0);
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match key.trim() {
                "system" => system = Guid::parse(value),
                "order" => first = value == "first",
                "menu" => menu = value.parse().unwrap_or(menu),
                "installation" => installation = u64::from_str_radix(value, 16).unwrap_or(installation),
                _ => {}
            }
        }
        Some(Installed { system: system?, first, menu: menu.min(MOST_MENU_SECONDS), installation })
    }
}

/// The partition that a system's kernel command line has it keep its files
/// on, as the system reads it (`home=<GUID>`); `None` for a live system,
/// which keeps them in memory, and for one that names no partition.
pub fn home(cmdline: &str) -> Option<Guid> {
    if cmdline.split_whitespace().any(|word| word == "live") {
        return None;
    }
    cmdline.split_whitespace().find_map(|word| word.strip_prefix("home=")).and_then(Guid::parse)
}

/// Whether a loader was started by another system's loader (GRUB's menu,
/// say) and not by the firmware: by the boot option the firmware says it
/// started (`current`, the bytes of `Boot####` for `BootCurrent`), the
/// partition the loader is on and its file there. What cannot be told is
/// taken for the firmware's start: a loader that shows its menu once too
/// often does less harm than one that hides the other systems.
pub fn chained(current: Option<&[u8]>, partition: Option<&Guid>, file: Option<&path::File>) -> bool {
    let Some(started) = current.and_then(option::LoadOption::parse) else { return false };
    if let (Some(theirs), Some(ours)) = (path::partition(started.path), partition)
        && theirs != *ours
    {
        return true;
    }
    match (path::file(started.path), file) {
        (Some(theirs), Some(ours)) => !theirs.is(ours.units()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::format;
    use std::string::ToString;
    use std::vec::Vec;

    use super::*;

    pub const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

    /// A hard-drive node of the partition `guid`.
    pub fn hard_drive(guid: &str) -> Vec<u8> {
        let mut node = std::vec![4, 1, 42, 0];
        node.extend(1u32.to_le_bytes());
        node.extend(2048u64.to_le_bytes());
        node.extend(204_800u64.to_le_bytes());
        node.extend(Guid::parse(guid).unwrap().0);
        node.extend([2, 2]);
        node
    }

    /// A file node of `name`.
    pub fn file_node(name: &str) -> Vec<u8> {
        let units: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let mut node = std::vec![4, 4];
        node.extend(((units.len() + 4) as u16).to_le_bytes());
        node.extend(units);
        node
    }

    pub const END: [u8; 4] = [0x7F, 0xFF, 4, 0];

    /// A boot option as firmware and other systems write one.
    pub fn boot_option(attributes: u32, description: &str, path: &[u8], data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(attributes.to_le_bytes());
        bytes.extend((path.len() as u16).to_le_bytes());
        bytes.extend(description.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        bytes.extend(path);
        bytes.extend(data);
        bytes
    }

    #[test]
    fn a_guid_reads_as_it_is_written() {
        let text = "ef57b965-1e27-455e-9068-216b2553ef67";
        let guid = Guid::parse(text).unwrap();
        assert_eq!(
            guid.0,
            [0x65, 0xB9, 0x57, 0xEF, 0x27, 0x1E, 0x5E, 0x45, 0x90, 0x68, 0x21, 0x6B, 0x25, 0x53, 0xEF, 0x67]
        );
        assert_eq!(guid.to_string(), text);
        assert_eq!(Guid::parse(&text.to_uppercase()), Some(guid));
        for wrong in [
            "",
            "ef57b965-1e27-455e-9068-216b2553ef6",
            "ef57b965-1e27-455e-9068-216b2553ef677",
            "ef57b965+1e27-455e-9068-216b2553ef67",
            "ef57b965-1e27-455e-9068-216b2553eg67",
            "ef57b9651-e27-455e-9068-216b2553ef67",
            "ef57b965-1e27-455e-9068-216b2553éf6",
        ] {
            assert_eq!(Guid::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_loaders_file_says_where_the_system_is() {
        let text = "# Veda's loader reads this\n\
                    system=EF57B965-1E27-455E-9068-216B2553EF67\n\
                    order=first\n menu = 7 \ninstallation=9f3a61c2d4e8b570\nsomething=else\n";
        let read = Installed::parse(text).unwrap();
        assert_eq!(read.system, Guid::parse("ef57b965-1e27-455e-9068-216b2553ef67").unwrap());
        assert!(read.first);
        assert_eq!((read.menu, read.installation), (7, 0x9F3A_61C2_D4E8_B570));

        // What it does not say is as careful as can be.
        let bare = Installed::parse("system=ef57b965-1e27-455e-9068-216b2553ef67").unwrap();
        assert_eq!((bare.first, bare.menu, bare.installation), (false, 5, 0));
        let odd = "system=ef57b965-1e27-455e-9068-216b2553ef67\r\norder=FIRST\r\nmenu=99999\r\ninstallation=xyz\r\n";
        let read = Installed::parse(odd).unwrap();
        assert_eq!((read.first, read.menu, read.installation), (false, MOST_MENU_SECONDS, 0));

        // Without a system partition there is nothing to start.
        for none in
            ["", "order=first\nmenu=5\n", "system=\n", "system=there\n", "#system=ef57b965-1e27-455e-9068-216b2553ef67"]
        {
            assert_eq!(Installed::parse(none), None, "{none:?}");
        }
    }

    #[test]
    fn the_command_line_says_where_the_files_are() {
        let text = "4606ea6e-27fc-401e-88d6-7cd5b30cce85";
        let guid = Guid::parse(text);
        assert!(guid.is_some());
        assert_eq!(home(&format!("home={text} models.disk=7ce58c75-2b09-4d19-bc29-9898e54b5137 log=debug")), guid);
        assert_eq!(home(&format!("  log=debug\thome={}\n", text.to_uppercase())), guid);
        // The first counts, also if it names no partition.
        assert_eq!(home(&format!("home={text} home={ESP}")), guid);
        assert_eq!(home(&format!("home=there home={text}")), None);
        // A live system keeps its files in memory, whatever else it is told.
        assert_eq!(home(&format!("live home={text}")), None);
        assert_eq!(home(&format!("home={text} live")), None);
        assert_eq!(home(&format!("home={text} alive live=1")), guid);
        for none in ["", "live", "home=", "home", "models.disk=7ce58c75-2b09-4d19-bc29-9898e54b5137"] {
            assert_eq!(home(none), None, "{none:?}");
        }
        assert_eq!(home(&format!("athome={text}")), None);
    }

    #[test]
    fn a_loader_knows_whether_the_firmware_started_it() {
        let ours = Guid::parse(ESP).unwrap();
        let own = path::file(&[file_node("\\EFI\\veda\\vedax64.efi"), END.to_vec()].concat()).unwrap();
        let entry = |partition: &str, file: Option<&str>| {
            let mut path = hard_drive(partition);
            if let Some(file) = file {
                path.extend(file_node(file));
            }
            path.extend(END);
            boot_option(1, "A system", &path, &[])
        };
        let is_chained = |current: Option<&[u8]>| chained(current, Some(&ours), Some(&own));

        // Its own entry, in whatever case the firmware keeps the name.
        assert!(!is_chained(Some(&entry(ESP, Some("\\EFI\\VEDA\\VEDAX64.EFI")))));
        // Another system's loader on the same partition, which went on to
        // start Veda's: GRUB, with Veda in its menu.
        assert!(is_chained(Some(&entry(ESP, Some("\\EFI\\ubuntu\\shimx64.efi")))));
        // One on another disk.
        let other = "0fc63daf-8483-4772-8e79-3d69d8477de4";
        assert!(is_chained(Some(&entry(other, Some("\\EFI\\veda\\vedax64.efi")))));
        // A disk the firmware started by where it keeps a loader when it
        // has no entry (`\EFI\BOOT`): it names no file.
        assert!(!is_chained(Some(&entry(ESP, None))));
        let whole_disk = boot_option(1, "UEFI OS", &END, &[]);
        assert!(!is_chained(Some(&whole_disk)));
        // What cannot be told.
        assert!(!is_chained(None));
        assert!(!is_chained(Some(&[1, 2, 3])));
        assert!(!chained(Some(&entry(ESP, Some("\\EFI\\ubuntu\\shimx64.efi"))), Some(&ours), None));
        assert!(chained(Some(&entry(other, None)), Some(&ours), None));
        assert!(!chained(Some(&entry(other, None)), None, None));
    }

    #[test]
    fn nothing_firmware_keeps_makes_this_code_panic() {
        // A generator of bytes, the same in every run.
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let whole = boot_option(
            1,
            "Windows Boot Manager",
            &[hard_drive(ESP), file_node("\\EFI\\Microsoft\\Boot\\bootmgfw.efi"), END.to_vec()].concat(),
            b"WINDOWS\0",
        );
        let own = path::file(&[file_node("\\EFI\\veda\\vedax64.efi"), END.to_vec()].concat()).unwrap();
        let ours = Guid::parse(ESP).unwrap();
        for round in 0..20_000 {
            // A whole option with some bytes changed, cut anywhere; or
            // bytes of no meaning at all.
            let mut bytes = if round % 4 == 0 {
                (0..next() % 200).map(|_| next() as u8).collect::<Vec<u8>>()
            } else {
                let mut bytes = whole.clone();
                for _ in 0..1 + next() % 4 {
                    let at = next() as usize % bytes.len();
                    bytes[at] = next() as u8;
                }
                bytes
            };
            bytes.truncate(next() as usize % (bytes.len() + 1));

            let _ = chained(Some(&bytes), Some(&ours), Some(&own));
            if let Some(read) = option::LoadOption::parse(&bytes) {
                let mut text = [0u8; 40];
                let _ = read.name(&mut text);
                let _ = read.is_system();
                let _ = read.starts(&ours, "EFI/veda/vedax64.efi");
            }
            for node in path::nodes(&bytes) {
                assert!(node.bytes.len() >= 4);
            }
            let _ = (path::hard_drive(&bytes), path::partition(&bytes), path::file(&bytes), path::length(&bytes));
            let mut out = [0u8; 64];
            let _ = order::placed(&bytes, next() as u16, round % 2 == 0, &mut out);
            let _ = order::numbers(&bytes).count();
            let mut list = [0u8; record::SIZE];
            let _ = record::with(&bytes, next(), &mut list);
            let _ = record::contains(&bytes, next());
            let text = std::string::String::from_utf8_lossy(&bytes);
            let _ = Installed::parse(&text);
            let _ = Guid::parse(&text);
        }
        let _ = format!("{:?}", Guid([0xAB; 16]));
    }
}
