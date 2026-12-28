// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::resolve`.

use super::*;

#[test]
fn addresses_are_laid_out_as_musl_has_them() {
    assert_eq!(size_of::<Address>(), 28);
    assert_eq!(core::mem::offset_of!(Address, addr), 8);
    let v4 = Address::new("192.0.2.7".parse().unwrap());
    assert_eq!((v4.family, &v4.addr[..5]), (AF_INET as c_int, &[192, 0, 2, 7, 0][..]));
    let v6 = Address::new("2001:db8::1".parse().unwrap());
    assert_eq!((v6.family, v6.addr[0], v6.addr[15]), (AF_INET6 as c_int, 0x20, 1));
}

#[test]
fn failures_say_whether_to_try_again() {
    assert_eq!(eai(NetError::NameNotFound), eai::NONAME);
    assert_eq!(eai(NetError::DnsFailure), eai::AGAIN);
    assert_eq!(eai(NetError::Unavailable), eai::AGAIN);
    assert_eq!(eai(NetError::Internal), eai::FAIL);
}
