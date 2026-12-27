// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootloader`.

use std::format;
use std::string::String;
use std::vec::Vec;

use super::*;

const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

/// A hard-drive node of the partition `guid`.
fn hard_drive(guid: &str) -> Vec<u8> {
    let mut node = std::vec![4, 1, 42, 0];
    node.extend(1u32.to_le_bytes());
    node.extend(2048u64.to_le_bytes());
    node.extend(204_800u64.to_le_bytes());
    node.extend(Guid::parse(guid).unwrap().0);
    node.extend([2, 2]);
    node
}

/// A file node of `name`.
fn file_node(name: &str) -> Vec<u8> {
    let units: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let mut node = std::vec![4, 4];
    node.extend(((units.len() + 4) as u16).to_le_bytes());
    node.extend(units);
    node
}

const END: [u8; 4] = [0x7F, 0xFF, 4, 0];

/// A boot option as firmware and other systems write one.
fn boot_option(attributes: u32, description: &str, path: &[u8], data: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(attributes.to_le_bytes());
    bytes.extend((path.len() as u16).to_le_bytes());
    bytes.extend(description.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    bytes.extend(path);
    bytes.extend(data);
    bytes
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
        let mut out = [0u8; 64];
        let _ = order::placed(&bytes, next() as u16, round % 2 == 0, &mut out);
        let _ = order::numbers(&bytes).count();
        let mut list = [0u8; record::SIZE];
        let _ = record::with(&bytes, next(), &mut list);
        let _ = record::contains(&bytes, next());
        let _ = home(&String::from_utf8_lossy(&bytes));
    }
}
