// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootorder::option`.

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
    let is_system =
        |attributes: u32, path: &[u8]| LoadOption::parse(&boot_option(attributes, "x", path, &[])).unwrap().is_system();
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
