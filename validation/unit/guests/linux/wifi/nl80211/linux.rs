// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Linux's end of the interface, as far as the tests of joining go: access
//! points that take everyone, and what mac80211 (`net/mac80211/mlme.c`)
//! reports of them. What a command itself ends is reported before its
//! answer, what the access point says to it after.

use rustix::fd::OwnedFd;
use rustix::net::{RecvFlags, SendFlags, recv, send};

use super::*;

const FAMILY: u16 = 0x1C;
const IFINDEX: u32 = 3;
/// The station's address, and an access point's that never answers an
/// association.
pub const OURS: [u8; 6] = [2, 0, 0, 0, 0, 9];
pub const SILENT: [u8; 6] = [2, 0, 0, 0, 0, 0xFF];
const EBUSY: i32 = 16;

impl Nl80211 {
    /// The interface of a station whose Linux is a thread that answers as
    /// mac80211 does where joining goes ([`serve`]).
    pub fn for_tests() -> Nl80211 {
        use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};
        let (ours, theirs) =
            socketpair(AddressFamily::UNIX, SocketType::SEQPACKET, SocketFlags::CLOEXEC, None).expect("a socket pair");
        rustix::io::ioctl_fionbio(&ours, true).expect("a socket that does not wait");
        std::thread::spawn(move || serve(&theirs));
        Nl80211 { socket: Socket::over(ours), family: FAMILY, ifindex: IFINDEX }
    }
}

/// How far joining went.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Joined {
    No,
    Authenticated,
    Associating,
    Associated,
}

/// Carries out the commands that come through `socket`.
pub fn serve(socket: &OwnedFd) {
    let (mut joined, mut with) = (Joined::No, [0; 6]);
    let mut buf = [0u8; 4096];
    while let Ok((n @ 1.., _)) = recv(socket, &mut buf, RecvFlags::empty()) {
        let peer = Attrs(&buf[20..n]).get(attr::MAC).and_then(mac).expect("an access point");
        let command = buf[16];
        if command == cmd::AUTHENTICATE && joined == Joined::Associating {
            answer(socket, &buf[..16], EBUSY);
            continue;
        }
        let ends = match command {
            cmd::AUTHENTICATE => joined == Joined::Associated,
            cmd::DEAUTHENTICATE => joined != Joined::No,
            _ => false,
        };
        if ends {
            report(socket, cmd::DEAUTHENTICATE, &frame(0xC0, OURS, with, with, &[3, 0]));
            joined = Joined::No;
        }
        answer(socket, &buf[..16], 0);
        let said = match command {
            cmd::AUTHENTICATE => {
                (joined, with) = (Joined::Authenticated, peer);
                frame(0xB0, peer, OURS, peer, &[0, 0, 2, 0, 0, 0])
            }
            cmd::ASSOCIATE if peer == SILENT => {
                joined = Joined::Associating;
                continue;
            }
            cmd::ASSOCIATE => {
                joined = Joined::Associated;
                frame(0x10, peer, OURS, peer, &[1, 0, 0, 0, 1, 0xC0])
            }
            _ => continue,
        };
        report(socket, command, &said);
    }
}

/// A management frame of type `kind`.
fn frame(kind: u8, from: [u8; 6], to: [u8; 6], bssid: [u8; 6], body: &[u8]) -> Vec<u8> {
    [&[kind, 0, 0, 0][..], &to, &from, &bssid, &[0, 0], body].concat()
}

fn report(socket: &OwnedFd, command: u8, frame: &[u8]) {
    let m = Builder::genl(FAMILY, 0, command, 0).u32(attr::IFINDEX, IFINDEX).attr(attr::FRAME, frame);
    let _ = send(socket, &m.finish(0), SendFlags::NOSIGNAL);
}

/// Answers the request that began with `header`: a header with its
/// number, the error (0 for none) and the header itself.
fn answer(socket: &OwnedFd, header: &[u8], errno: i32) {
    let (len, kind) = (36u32.to_ne_bytes(), 2u32.to_ne_bytes());
    let m = [&len[..], &kind, &header[8..12], &[0; 4], &(-errno).to_ne_bytes(), header].concat();
    let _ = send(socket, &m, SendFlags::NOSIGNAL);
}
