// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `abi::startup`.

extern crate std;
use std::vec::Vec;

use super::*;

#[test]
fn linux_launches_round_trip() {
    let launch = linux::Launch {
        file_len: 0x1_0000_0042,
        path: b"/home/user/a\xffb",
        args: &[b"a\xffb", b"", b"--x"],
        env: &[b"HOME=/home/user"],
    };
    let mut bytes = Vec::new();
    launch.encode(&mut |b| bytes.extend_from_slice(b));
    assert_eq!(bytes.len(), launch.encoded_len());
    let v = linux::LaunchView::parse(&bytes).unwrap();
    assert_eq!(v.file_len, 0x1_0000_0042);
    assert_eq!(v.path(), launch.path);
    assert_eq!(v.args().collect::<Vec<_>>(), launch.args);
    assert_eq!(v.env().collect::<Vec<_>>(), launch.env);
    for len in 0..bytes.len() {
        assert!(linux::LaunchView::parse(&bytes[..len]).is_err(), "accepted {len} of {} bytes", bytes.len());
    }
    let mut huge = bytes.clone();
    huge[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(linux::LaunchView::parse(&huge).is_err());
}

fn encode(s: &Startup) -> Vec<u8> {
    let mut v = Vec::new();
    s.encode(&mut |b| v.extend_from_slice(b));
    assert_eq!(v.len(), s.encoded_len());
    v
}

#[test]
fn round_trip() {
    let msg = Startup {
        args: &["cc", "-o", "hello", "hello.c"],
        env: &["HOME=/home/user", "PATH=/system/bin"],
        cwd: "/home/user/src",
        roles: &[role::REGISTRY, role::FD, role::FD + 1, role::FD + 2, role::TERMINAL],
    };
    let bytes = encode(&msg);
    let v = StartupView::parse(&bytes).unwrap();
    assert_eq!(v.args().collect::<Vec<_>>(), msg.args);
    assert_eq!(v.env().collect::<Vec<_>>(), msg.env);
    assert_eq!(v.cwd(), "/home/user/src");
    assert_eq!(v.handle_count(), 5);
    assert_eq!((0..5).map(|i| v.role(i).unwrap()).collect::<Vec<_>>(), msg.roles);
    assert_eq!(v.role(5), None);
}

#[test]
fn empty_cwd_is_root() {
    let bytes = encode(&Startup { args: &["init"], ..Default::default() });
    let v = StartupView::parse(&bytes).unwrap();
    assert_eq!(v.cwd(), "/");
    assert_eq!(v.env().count(), 0);
}

#[test]
fn rejects_damage() {
    let bytes = encode(&Startup { args: &["a"], env: &["B=c"], cwd: "/d", roles: &[role::REGISTRY] });
    for len in 0..bytes.len() {
        assert!(StartupView::parse(&bytes[..len]).is_err(), "accepted {len} of {} bytes", bytes.len());
    }
    let mut old = bytes.clone();
    old[4] = 1;
    assert_eq!(StartupView::parse(&old).unwrap_err(), StartupError::BadMagic);
    let mut huge = bytes.clone();
    huge[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(StartupView::parse(&huge).unwrap_err(), StartupError::Truncated);
    let mut bad = bytes;
    bad[24] = 0xFF;
    assert_eq!(StartupView::parse(&bad).unwrap_err(), StartupError::BadUtf8);
}

#[test]
fn fd_roles() {
    assert_eq!(role::fd(role::FD), Some(0));
    assert_eq!(role::fd(role::FD + 2), Some(2));
    assert_eq!(role::fd(role::FD + role::MAX_FDS), None);
    assert_eq!(role::fd(role::REGISTRY), None);
}
