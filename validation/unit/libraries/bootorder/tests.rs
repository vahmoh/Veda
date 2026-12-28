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
        let text = std::string::String::from_utf8_lossy(&bytes);
        let _ = Installed::parse(&text);
        let _ = Guid::parse(&text);
    }
    let _ = format!("{:?}", Guid([0xAB; 16]));
}
