// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootloader`.

use std::format;
use std::string::String;
use std::vec::Vec;

use super::*;

const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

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
fn a_loader_takes_the_system_image_of_its_own_build_alone() {
    let image = |files: &[(&str, &str)]| {
        let mut image = initrd::builder::Builder::new();
        for (path, text) in files {
            image.add(path, text.as_bytes().to_vec());
        }
        image.build()
    };
    let ours = image(&[("bin/init", "init"), ("etc/build", "1f9a")]);
    assert_eq!(check_image(&ours, "1f9a"), Ok(()));
    // Of another build, or of none.
    let other = Err("\\VEDA\\INITRD.IMG and Veda's loader are not of the same build");
    for build in ["1f9b", "1f9", "1f9a0", ""] {
        assert_eq!(check_image(&ours, build), other, "{build:?}");
    }
    assert_eq!(check_image(&image(&[("bin/init", "init"), ("etc/builds", "1f9a")]), "1f9a"), other);
    // Cut short, as by a copy that was not finished; not an image at all.
    let damaged = Err("\\VEDA\\INITRD.IMG is damaged");
    for length in [0, 1, 63, 64, 100, 4096, ours.len() - 1] {
        assert_eq!(check_image(&ours[..length], "1f9a"), damaged, "{length}");
    }
    assert_eq!(check_image(b"MZ", ""), damaged);
    // The firmware's memory may go on behind it.
    assert_eq!(check_image(&[&ours[..], &[0xAA; 100]].concat(), "1f9a"), Ok(()));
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
    for round in 0..20_000 {
        let bytes: Vec<u8> = (0..next() % 200).map(|_| next() as u8).collect();
        let mut out = [0u8; 64];
        let _ = order::placed(&bytes, next() as u16, round % 2 == 0, &mut out);
        let _ = order::numbers(&bytes).count();
        let mut list = [0u8; record::SIZE];
        let _ = record::with(&bytes, next(), &mut list);
        let _ = record::contains(&bytes, next());
        let _ = home(&String::from_utf8_lossy(&bytes));
    }
}
