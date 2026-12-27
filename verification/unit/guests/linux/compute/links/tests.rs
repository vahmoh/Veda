// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_compute::links`.

use super::*;

/// A shared library as a linker lays one out, small: the headers, one
/// loaded segment that holds everything at `BASE` in memory, a table of
/// names and a dynamic section that names `soname` and `needed`.
fn library(soname: Option<&str>, needed: &[&str]) -> Vec<u8> {
    const BASE: u64 = 0x10000;
    let mut strings = vec![0u8];
    let mut place = |name: &str| {
        let at = strings.len() as u64;
        strings.extend_from_slice(name.as_bytes());
        strings.push(0);
        at
    };
    let mut entries: Vec<(u64, u64)> = needed.iter().map(|n| (DT_NEEDED, place(n))).collect();
    if let Some(soname) = soname {
        entries.push((DT_SONAME, place(soname)));
    }
    let strings_at = 64 + 2 * 56;
    let dynamic_at = strings_at + strings.len() as u64;
    entries.push((DT_STRTAB, BASE + strings_at));
    entries.push((DT_STRSZ, strings.len() as u64));
    entries.push((DT_NULL, 0));
    // A tag after the end is not read.
    entries.push((DT_SONAME, 0));
    let length = dynamic_at + 16 * entries.len() as u64;

    let mut file = vec![0u8; 64];
    file[..6].copy_from_slice(b"\x7fELF\x02\x01");
    file[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
    file[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
    file[0x38..0x3A].copy_from_slice(&2u16.to_le_bytes());
    let mut header = |kind: u32, offset: u64, address: u64, size: u64| {
        let mut h = [0u8; 56];
        h[..4].copy_from_slice(&kind.to_le_bytes());
        h[8..16].copy_from_slice(&offset.to_le_bytes());
        h[16..24].copy_from_slice(&address.to_le_bytes());
        h[32..40].copy_from_slice(&size.to_le_bytes());
        file.extend_from_slice(&h);
    };
    header(PT_LOAD, 0, BASE, length);
    header(PT_DYNAMIC, dynamic_at, BASE + dynamic_at, 16 * entries.len() as u64);
    file.extend_from_slice(&strings);
    for (tag, value) in entries {
        file.extend_from_slice(&tag.to_le_bytes());
        file.extend_from_slice(&value.to_le_bytes());
    }
    file
}

#[test]
fn a_library_says_its_name_and_what_it_needs() {
    let file = library(Some("libcuda.so.1"), &["libm.so.6", "libnvidia-nvvm.so.4"]);
    let said = dynamic(file.as_slice()).unwrap_or_else(|| panic!("a library"));
    assert_eq!(said.soname.as_deref(), Some("libcuda.so.1"));
    assert_eq!(said.needed, ["libm.so.6", "libnvidia-nvvm.so.4"]);
    // One that names itself nothing.
    let said = dynamic(library(None, &["libc.so.6"]).as_slice()).unwrap_or_else(|| panic!("a library"));
    assert_eq!((said.soname, said.needed.len()), (None, 1));
}

#[test]
fn what_is_no_library_says_nothing_and_breaks_nothing() {
    let file = library(Some("libcuda.so.1"), &["libm.so.6"]);
    assert_eq!(dynamic(b"#!/bin/sh\n".as_slice()), None);
    assert_eq!(dynamic([].as_slice()), None);
    // A 32-bit file, and one of the other byte order.
    for (at, value) in [(4, 1u8), (5, 2)] {
        let mut other = file.clone();
        other[at] = value;
        assert_eq!(dynamic(other.as_slice()), None);
    }
    // Cut short anywhere, and with any one byte of its headers turned:
    // nothing panics, and no name leads out of its directory.
    for end in 0..file.len() {
        let _ = dynamic(&file[..end]);
    }
    for at in 0..file.len() {
        let mut turned = file.clone();
        turned[at] ^= 0xFF;
        if let Some(said) = dynamic(turned.as_slice()) {
            assert!(said.soname.iter().chain(&said.needed).all(|name| plain(name)), "{at}");
        }
    }
    // A name that would lead elsewhere is no name.
    let said = dynamic(library(Some("../../bin/sh"), &["/etc/passwd", "libm.so.6"]).as_slice());
    assert_eq!(said, Some(Dynamic { soname: None, needed: vec!["libm.so.6".into()] }));
}

#[test]
fn a_library_is_found_under_every_name_it_goes_by() {
    assert_eq!(
        names("libcuda.so.620.73.04", Some("libcuda.so.1")),
        ["libcuda.so.620.73.04", "libcuda.so.1", "libcuda.so"]
    );
    // One whose own name is its file's, and one with no version.
    assert_eq!(
        names("libnvidia-nvvm70.so.4", Some("libnvidia-nvvm70.so.4")),
        ["libnvidia-nvvm70.so.4", "libnvidia-nvvm70.so"]
    );
    assert_eq!(
        names("libOpenCL.so.1.0.0", Some("libOpenCL.so.1")),
        ["libOpenCL.so.1.0.0", "libOpenCL.so.1", "libOpenCL.so"]
    );
    assert_eq!(names("libfoo.so", None), ["libfoo.so"]);
    assert_eq!(names("libfoo.so", Some("../x")), ["libfoo.so"]);
    assert!(names("a/b.so", None).is_empty());
}

#[test]
fn a_library_kept_without_one_it_needs_is_found_out() {
    let says = |soname: &str, needed: &[&str]| Dynamic {
        soname: Some(soname.into()),
        needed: needed.iter().map(|n| n.to_string()).collect(),
    };
    let libraries = vec![
        ("libcuda.so.620.73.04".to_string(), says("libcuda.so.1", &["libc.so.6", "libm.so.6", "libdl.so.2"])),
        (
            "libnvidia-opencl.so.620.73.04".to_string(),
            says("libnvidia-opencl.so.1", &["libnvidia-gpucomp.so.620.73.04"]),
        ),
        ("libnvcuvid.so.620.73.04".to_string(), says("libnvcuvid.so.1", &["libcuda.so.1", "libX11.so.6"])),
    ];
    // What the GPU VM's image has of its own.
    let system: Vec<String> =
        ["libc.so.6", "libm.so.6", "libdl.so.2", "libpthread.so.0", "librt.so.1", "ld-linux-x86-64.so.2"]
            .map(String::from)
            .to_vec();
    assert_eq!(
        unresolved(&libraries, &system),
        [
            ("libnvidia-opencl.so.620.73.04".to_string(), "libnvidia-gpucomp.so.620.73.04".to_string()),
            ("libnvcuvid.so.620.73.04".to_string(), "libX11.so.6".to_string()),
        ]
    );
    assert!(unresolved(&libraries[..1], &system).is_empty());
    // An image without the mathematics library lacks it for CUDA's.
    let without: Vec<String> = system.iter().filter(|name| *name != "libm.so.6").cloned().collect();
    assert_eq!(unresolved(&libraries[..1], &without), [("libcuda.so.620.73.04".into(), "libm.so.6".into())]);
}
