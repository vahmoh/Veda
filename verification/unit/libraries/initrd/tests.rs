// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `initrd`.

use super::builder::Builder;
use super::*;
use std::vec;

#[test]
fn round_trip() {
    let mut b = Builder::new();
    b.add("bin/init", vec![1, 2, 3]);
    b.add("/fonts/ui.ttf", vec![9; 5000]);
    b.add("a.txt", vec![]);
    let img = b.build();
    let ar = Archive::open(&img).unwrap();
    assert_eq!(ar.len(), 3);
    let init = ar.find("/bin/init").unwrap();
    assert_eq!(init.data, &[1, 2, 3]);
    assert_eq!(init.offset % DATA_ALIGN, 0);
    assert_eq!(ar.find("fonts/ui.ttf").unwrap().data.len(), 5000);
    assert_eq!(ar.find("a.txt").unwrap().data.len(), 0);
    assert!(ar.find("missing").is_none());
    let paths: std::vec::Vec<_> = ar.files().map(|f| f.path).collect();
    assert_eq!(paths, ["a.txt", "bin/init", "fonts/ui.ttf"]);
}

#[test]
fn files_of_the_same_contents_share_their_data() {
    let program = vec![7u8; 5000];
    let mut b = Builder::new();
    b.add("bin/python3", program.clone());
    b.add("bin/python3.15", program.clone());
    b.add("bin/python", program.clone());
    b.add("bin/other", vec![8; 100]);
    b.add("a", vec![]);
    b.add("b", vec![]);
    let img = b.build();
    // One copy of the program, aligned, and one of the other file.
    assert_eq!(img.len() as u64, 2 * DATA_ALIGN + 5000u64.div_ceil(DATA_ALIGN) * DATA_ALIGN);
    let ar = Archive::open(&img).unwrap();
    let (a, b, c) =
        (ar.find("bin/python").unwrap(), ar.find("bin/python3").unwrap(), ar.find("bin/python3.15").unwrap());
    assert_eq!((a.data, b.data, c.data), (&program[..], &program[..], &program[..]));
    assert!(a.offset == b.offset && b.offset == c.offset);
    assert_eq!(ar.find("bin/other").unwrap().data, &[8; 100]);
    assert_ne!(ar.find("bin/other").unwrap().offset, a.offset);
    assert!(ar.find("a").unwrap().data.is_empty() && ar.find("b").unwrap().data.is_empty());
}

#[test]
fn rejects_corruption() {
    assert_eq!(Archive::open(b"nope").unwrap_err(), InitrdError::Truncated);
    let mut img = Builder::new().build();
    img[0] = b'X';
    assert_eq!(Archive::open(&img).unwrap_err(), InitrdError::BadMagic);
}

#[test]
fn rejects_entries_out_of_order() {
    let mut b = Builder::new();
    b.add("a", vec![1]);
    b.add("b", vec![2]);
    let mut img = b.build();
    // Swap the two entries (32 bytes each, after the 64-byte header).
    let (first, second) = img[64..128].split_at_mut(32);
    first.swap_with_slice(second);
    assert_eq!(Archive::open(&img).unwrap_err(), InitrdError::Unsorted);
    // The same path twice.
    let copy: std::vec::Vec<u8> = img[64..96].to_vec();
    img[96..128].copy_from_slice(&copy);
    assert_eq!(Archive::open(&img).unwrap_err(), InitrdError::Unsorted);
}
