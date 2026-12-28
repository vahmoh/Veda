// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::mgmt`.

use super::*;

impl Mgmt {
    /// One whose commands go to the other end of a pair of sockets, where a
    /// test answers for Linux.
    pub fn pair() -> (Mgmt, OwnedFd) {
        use rustix::net::socketpair;
        let (ours, theirs) =
            socketpair(AddressFamily::UNIX, SocketType::SEQPACKET, SocketFlags::CLOEXEC, None).expect("a socket pair");
        rustix::io::ioctl_fionbio(&ours, true).expect("a socket that does not wait");
        (Mgmt::over(ours), theirs)
    }
}

#[test]
fn addresses_turn_round() {
    let veda = [0x00, 0x1B, 0x66, 0xAA, 0xBB, 0xCC];
    assert_eq!(from_veda(&veda), [0xCC, 0xBB, 0xAA, 0x66, 0x1B, 0x00]);
    assert_eq!(to_veda(&from_veda(&veda)), veda);
    assert_eq!(addr_info(&veda), [0xCC, 0xBB, 0xAA, 0x66, 0x1B, 0x00, BDADDR_BREDR]);
}

#[test]
fn messages_and_answers_parse() {
    let m = Message { code: op::SET_POWERED, index: 0, params: vec![1] };
    assert_eq!(m.encode(), [0x05, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01]);
    let complete =
        Message::parse(&[0x01, 0x00, 0x00, 0x00, 0x07, 0x00, 0x05, 0x00, 0x00, 0x81, 0x0E, 0x00, 0x00]).unwrap();
    assert_eq!(complete.answer(), Some((op::SET_POWERED, status::SUCCESS, &[0x81, 0x0E, 0x00, 0x00][..])));
    // A length beyond the data.
    assert_eq!(Message::parse(&[0x01, 0x00, 0x00, 0x00, 0x09, 0x00, 0x05]), None);
    assert_eq!(Message::parse(&[0x01]), None);
    assert_eq!(Message { code: ev::DEVICE_FOUND, index: 0, params: vec![0; 3] }.answer(), None);
}

#[test]
fn controller_information_parses() {
    let mut p = vec![0x13, 0x71, 0xDA, 0x7D, 0x1A, 0x00, 12, 2, 0];
    p.extend_from_slice(&0x0001_FEFFu32.to_le_bytes());
    p.extend_from_slice(&0x0000_0080u32.to_le_bytes());
    p.extend_from_slice(&[0x0C, 0x01, 0x00]);
    let mut name = vec![0u8; 249];
    name[..4].copy_from_slice(b"Veda");
    p.extend_from_slice(&name);
    p.extend_from_slice(&[0u8; 11]);
    let info = Info::parse(&p).unwrap();
    assert_eq!(info.address, [0x00, 0x1A, 0x7D, 0xDA, 0x71, 0x13]);
    assert_eq!((info.version, info.manufacturer, info.name.as_str()), (12, 2, "Veda"));
    assert_eq!(info.supported & setting::BREDR, setting::BREDR);
    assert_eq!(info.current, setting::BREDR);
    assert_eq!(Info::parse(&p[..100]), None);
    assert_eq!(index_list(&[2, 0, 0, 0, 3, 0]), [0, 3]);
    assert_eq!(index_list(&[5, 0, 0, 0]), [0]);
    assert_eq!(index_list(&[]), Vec::<u16>::new());
}

#[test]
fn statuses_read_as_veda_says_them() {
    assert_eq!(link_status(status::SUCCESS), LinkStatus::Success);
    assert_eq!(link_status(status::CONNECT_FAILED), LinkStatus::Timeout);
    assert_eq!(link_status(status::AUTH_FAILED), LinkStatus::AuthenticationFailed);
    assert_eq!(link_status(0x42), LinkStatus::Failed);
    assert_eq!(disconnect_reason(1), DisconnectReason::Timeout);
    assert_eq!(disconnect_reason(9), DisconnectReason::Unknown);
    assert_eq!(Failed(status::BUSY).to_string(), "busy");
}
