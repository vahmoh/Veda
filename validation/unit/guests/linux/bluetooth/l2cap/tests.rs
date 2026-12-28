// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::l2cap`.

use super::*;

#[test]
fn addresses_are_linuxs() {
    assert_eq!(size_of::<L2Addr>(), 14);
    let a = L2Addr::new(&[0x00, 0x1B, 0x66, 0xAA, 0xBB, 0xCC], 0x0019);
    assert_eq!(a.bdaddr, [0xCC, 0xBB, 0xAA, 0x66, 0x1B, 0x00]);
    assert_eq!(u16::from_le(a.psm), 0x0019);
    assert_eq!(size_of::<Options>(), 12);
    assert_eq!(size_of::<BtSecurity>(), 2);
    assert_eq!(status_of(libc::EHOSTDOWN), LinkStatus::Timeout);
    assert_eq!(status_of(libc::EACCES), LinkStatus::AuthenticationFailed);
}
