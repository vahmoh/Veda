// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootorder::path`.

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
