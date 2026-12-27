// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootorder`.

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
