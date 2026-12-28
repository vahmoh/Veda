// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootorder::variables`.

extern crate std;

use std::string::ToString;
use std::vec::Vec;

use super::*;

/// 02f9af02-7734-4233-b43d-93fe5aa35db3, as UEFI lays it out.
const CIRRUS: [u8; 16] =
    [0x02, 0xaf, 0xf9, 0x02, 0x34, 0x77, 0x33, 0x42, 0xb4, 0x3d, 0x93, 0xfe, 0x5a, 0xa3, 0x5d, 0xb3];

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn written(variables: &[(&[u8; 16], u32, &str, &[u8])]) -> Vec<u8> {
    let mut out = std::vec![0xAA; 4096];
    let mut w = Writer::new(&mut out).unwrap();
    for &(guid, attributes, name, data) in variables {
        assert!(w.push(guid, attributes, &utf16(name), data));
    }
    let n = w.finish();
    out.truncate(n);
    out
}

#[test]
fn variables_come_back_as_written() {
    let rt = attributes::NON_VOLATILE | attributes::BOOTSERVICE_ACCESS | attributes::RUNTIME_ACCESS;
    let bytes = written(&[
        (&CIRRUS, rt, "CirrusSmartAmpCalibrationData", &[1, 2, 3]),
        (&[7; 16], attributes::RUNTIME_ACCESS, "Lang", b"eng"),
        (&[0; 16], rt, "Empty", &[]),
    ]);
    let vars = Variables::parse(&bytes).unwrap();
    assert_eq!(vars.len(), 3);
    let all: Vec<_> = vars.iter().collect();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].attributes, rt);
    assert_eq!(all[0].data, &[1, 2, 3]);
    assert_eq!(all[1].name, utf16le("Lang"));
    assert_eq!(all[2].data, &[] as &[u8]);
    let found = vars.find(&CIRRUS, &utf16le("CirrusSmartAmpCalibrationData")).unwrap();
    assert_eq!(found.data, &[1, 2, 3]);
    assert!(vars.find(&[7; 16], &utf16le("CirrusSmartAmpCalibrationData")).is_none());
    assert!(vars.find(&[7; 16], &utf16le("Lan")).is_none());
    // Records start 8-byte aligned, the padding zeroed.
    assert_eq!(bytes.len() % 8, 0);
    assert!(!bytes.contains(&0xAA));
}

#[test]
fn variables_are_named_as_efivarfs_names_them() {
    let bytes = written(&[(&CIRRUS, 7, "CirrusSmartAmpCalibrationData", &[0])]);
    let v = Variables::parse(&bytes).unwrap().iter().next().unwrap();
    assert_eq!(v.to_string(), "CirrusSmartAmpCalibrationData-02f9af02-7734-4233-b43d-93fe5aa35db3");
}

#[test]
fn memory_after_the_records_is_not_theirs() {
    let mut bytes = written(&[(&CIRRUS, 7, "A", &[1])]);
    bytes.resize(4096, 0);
    assert_eq!(Variables::parse(&bytes).unwrap().iter().count(), 1);
}

#[test]
fn broken_records_are_refused() {
    let bytes = written(&[(&CIRRUS, 7, "Name", &[1, 2, 3, 4, 5]), (&CIRRUS, 7, "Other", &[6])]);
    assert!(Variables::parse(&bytes).is_some());
    // Cut short, anywhere.
    for n in 0..bytes.len() {
        assert!(Variables::parse(&bytes[..n]).is_none(), "{n} bytes");
    }
    // A size that claims more than there is, or a name longer than its record.
    let mut long = bytes.clone();
    long[8] = long[8].wrapping_add(8);
    assert!(Variables::parse(&long).is_none());
    let mut name = bytes.clone();
    name[HEADER_SIZE + 20] = 200;
    assert!(Variables::parse(&name).is_none());
    // More records than the size holds, or fewer.
    let mut more = bytes.clone();
    more[4] = 3;
    assert!(Variables::parse(&more).is_none());
    let mut fewer = bytes.clone();
    fewer[4] = 1;
    assert!(Variables::parse(&fewer).is_none());
    let mut magic = bytes;
    magic[0] = b'X';
    assert!(Variables::parse(&magic).is_none());
}

#[test]
fn a_full_writer_takes_no_more() {
    let mut out = [0u8; 64];
    let mut w = Writer::new(&mut out).unwrap();
    assert!(w.push(&CIRRUS, 7, &utf16("ab"), &[1, 2]));
    assert!(!w.push(&CIRRUS, 7, &utf16("cd"), &[3]));
    let n = w.finish();
    assert_eq!(n, HEADER_SIZE + 40);
    assert_eq!(Variables::parse(&out[..n]).unwrap().len(), 1);
    assert!(Writer::new(&mut [0u8; 15]).is_none());
    assert_eq!(record_size(usize::MAX, 0), None);
}
