// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::inet`.

use super::*;

#[test]
fn sockets_travel_as_they_are() {
    let options = Options { nodelay: true, recv_timeout: Some(9), hops: 3, v6only: true, ..Options::default() };
    let t = Travelling {
        domain: Family::V6.domain(),
        kind: STREAM,
        shape: shape::STREAM,
        local: Some("[::1]:8080".parse().unwrap()),
        remote: Some("[::1]:40000".parse().unwrap()),
        options,
        shut: (false, true),
        closed: false,
    };
    let mut e = ipc::Encoder::new();
    t.clone().encode(&mut e);
    let back = <Travelling as ipc::Decode>::decode(&mut ipc::Decoder::new(&e.bytes, Vec::new()));
    assert_eq!(back.ok(), Some(t));
}
