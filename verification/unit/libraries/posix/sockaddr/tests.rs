// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::sockaddr`.

use super::*;

fn read_raw(raw: &Raw, family: Family, v6only: bool) -> Result<Target, isize> {
    let bytes = raw.bytes();
    // SAFETY: the test's own bytes.
    unsafe { read(bytes.as_ptr() as usize, bytes.len(), family, v6only) }
}

#[test]
fn addresses_go_both_ways() {
    let v4: SocketAddr = "192.0.2.1:8080".parse().unwrap();
    let raw = Raw::of(v4, Family::V4).unwrap();
    assert!(matches!(raw, Raw::V4(a) if a.port == [0x1f, 0x90] && a.addr == [192, 0, 2, 1]));
    assert_eq!(read_raw(&raw, Family::V4, false), Ok(Target::Addr(v4)));
    let v6: SocketAddr = "[2001:db8::7]:443".parse().unwrap();
    let raw = Raw::of(v6, Family::V6).unwrap();
    assert_eq!(read_raw(&raw, Family::V6, false), Ok(Target::Addr(v6)));
    // Each socket takes its own family alone.
    assert_eq!(read_raw(&raw, Family::V4, false), Err(EAFNOSUPPORT));
    assert_eq!(read_raw(&Raw::of(v4, Family::V4).unwrap(), Family::V6, false), Err(EAFNOSUPPORT));
}

#[test]
fn ipv6_sockets_reach_ipv4_through_mapped_addresses() {
    let v4: SocketAddr = "10.0.2.2:53".parse().unwrap();
    let mapped = Raw::of(v4, Family::V6).unwrap();
    let Raw::V6(m) = mapped else { panic!("{mapped:?}") };
    assert_eq!(Ipv6Addr::from(m.addr), "::ffff:10.0.2.2".parse::<Ipv6Addr>().unwrap());
    assert_eq!(read_raw(&mapped, Family::V6, false), Ok(Target::Addr(v4)));
    assert_eq!(read_raw(&mapped, Family::V6, true), Err(ENETUNREACH));
    // An IPv4 socket has no IPv6 peers.
    let v6: SocketAddr = "[2001:db8::7]:443".parse().unwrap();
    assert_eq!(Raw::of(v6, Family::V4), None);
}

#[test]
fn short_and_strange_addresses_are_refused() {
    let raw = Raw::of("192.0.2.1:1".parse().unwrap(), Family::V4).unwrap();
    let bytes = raw.bytes();
    // SAFETY: the test's own bytes (fewer than there are).
    assert_eq!(unsafe { read(bytes.as_ptr() as usize, 8, Family::V4, false) }, Err(EINVAL));
    // SAFETY: a null address.
    assert_eq!(unsafe { read(0, 16, Family::V4, false) }, Err(EFAULT));
    let unix = [1u8, 0, 0, 0];
    // SAFETY: the test's own bytes.
    assert_eq!(unsafe { read(unix.as_ptr() as usize, 4, Family::V4, false) }, Err(EAFNOSUPPORT));
    let unspec = [0u8; 16];
    // SAFETY: the test's own bytes.
    assert_eq!(unsafe { read(unspec.as_ptr() as usize, 16, Family::V6, false) }, Ok(Target::Unspec));
}

#[test]
fn stored_addresses_say_their_length() {
    let raw = Raw::of("[2001:db8::7]:443".parse().unwrap(), Family::V6).unwrap();
    let mut buf = [0xaau8; 16];
    let mut len: u32 = 16;
    // SAFETY: the test's buffer and length.
    unsafe { raw.store(buf.as_mut_ptr() as usize, &mut len as *mut u32 as usize).unwrap() };
    assert_eq!(len, 28);
    assert_eq!(&buf[..4], &[10, 0, 1, 0xbb]);
}
