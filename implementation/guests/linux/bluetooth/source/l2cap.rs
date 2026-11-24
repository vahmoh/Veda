// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! L2CAP channels on Linux's sockets (`SOCK_SEQPACKET` of
//! `BTPROTO_L2CAP`): one SDU a message. A channel is opened to a device's
//! PSM, or accepted by a socket that listens on one, both on the controller
//! the driver serves (its address bound), with the link security the
//! service asks for; then its options say the MTUs it got. Their addresses
//! and options are Linux's (`include/net/bluetooth/l2cap.h` and
//! `bluetooth.h`), which `rustix` does not name.

use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};

use proto::bluetooth::{Address, LinkStatus, Security};
use rustix::net::addr::{SocketAddrArg, SocketAddrLen, SocketAddrOpaque};
use rustix::net::{AddressFamily, SocketFlags, SocketType, bind, connect, listen, socket_with};

use crate::mgmt::{BDADDR_BREDR, from_veda, to_veda};

const BTPROTO_L2CAP: u32 = 0;
const SOL_BLUETOOTH: i32 = 274;
const BT_SECURITY: i32 = 4;
const SOL_L2CAP: i32 = 6;
const L2CAP_OPTIONS: i32 = 1;
const SOL_SOCKET: i32 = 1;
const SO_SNDBUF: i32 = 7;
/// Security levels.
const BT_SECURITY_SDP: u8 = 0;
const BT_SECURITY_MEDIUM: u8 = 2;
const BT_SECURITY_HIGH: u8 = 3;
/// Channels a listener holds that are not accepted yet.
const BACKLOG: i32 = 4;

/// `struct sockaddr_l2`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct L2Addr {
    family: u16,
    psm: u16,
    bdaddr: [u8; 6],
    cid: u16,
    bdaddr_type: u8,
}

// SAFETY: the whole of a `sockaddr_l2`, which lives through the call.
unsafe impl SocketAddrArg for L2Addr {
    unsafe fn with_sockaddr<R>(&self, f: impl FnOnce(*const SocketAddrOpaque, SocketAddrLen) -> R) -> R {
        f((self as *const L2Addr).cast(), size_of::<L2Addr>() as SocketAddrLen)
    }
}

impl L2Addr {
    fn new(address: &Address, psm: u16) -> L2Addr {
        L2Addr {
            family: AddressFamily::BLUETOOTH.as_raw(),
            psm: psm.to_le(),
            bdaddr: from_veda(address),
            cid: 0,
            bdaddr_type: BDADDR_BREDR,
        }
    }
}

/// `struct bt_security`.
#[repr(C)]
#[derive(Clone, Copy)]
struct BtSecurity {
    level: u8,
    key_size: u8,
}

/// `struct l2cap_options`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Options {
    omtu: u16,
    imtu: u16,
    flush_to: u16,
    mode: u8,
    fcs: u8,
    max_tx: u8,
    txwin_size: u16,
}

fn level(security: Security) -> u8 {
    match security {
        Security::Open => BT_SECURITY_SDP,
        Security::Encrypted => BT_SECURITY_MEDIUM,
        Security::Authenticated => BT_SECURITY_HIGH,
    }
}

/// A socket bound to the controller of `local`, with `security`.
fn socket(local: &Address, psm: u16, security: Security) -> io::Result<OwnedFd> {
    let s = socket_with(
        AddressFamily::BLUETOOTH,
        SocketType::SEQPACKET,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        std::num::NonZeroU32::new(BTPROTO_L2CAP).map(rustix::net::Protocol::from_raw),
    )?;
    bind(&s, &L2Addr::new(local, psm))?;
    guest_sys::setsockopt(&s, SOL_BLUETOOTH, BT_SECURITY, BtSecurity { level: level(security), key_size: 0 })?;
    Ok(s)
}

/// Starts opening a channel from the controller of `local` to `peer`'s
/// `psm`: the socket is writable once it is open, or in error.
pub fn open(local: &Address, peer: &Address, psm: u16, security: Security) -> io::Result<OwnedFd> {
    let s = socket(local, 0, security)?;
    match connect(&s, &L2Addr::new(peer, psm)) {
        Ok(()) | Err(rustix::io::Errno::INPROGRESS) => Ok(s),
        Err(e) => Err(e.into()),
    }
}

/// A socket listening on `psm` of the controller of `local`.
pub fn listener(local: &Address, psm: u16, security: Security) -> io::Result<OwnedFd> {
    let s = socket(local, psm, security)?;
    listen(&s, BACKLOG)?;
    Ok(s)
}

/// A channel a listener has, and the device that opened it.
pub fn accept(listener: &OwnedFd) -> io::Result<Option<(OwnedFd, Address)>> {
    let mut addr = L2Addr::default();
    let mut len = size_of::<L2Addr>() as libc::socklen_t;
    // SAFETY: `addr` is a `sockaddr_l2` of `len` bytes, which the kernel
    // fills; the descriptor it returns is new and this program's.
    let fd = unsafe {
        libc::accept4(listener.as_raw_fd(), (&raw mut addr).cast(), &mut len, libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC)
    };
    if fd < 0 {
        let e = io::Error::last_os_error();
        return if e.kind() == io::ErrorKind::WouldBlock { Ok(None) } else { Err(e) };
    }
    // SAFETY: as above.
    let fd = unsafe { <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) };
    Ok(Some((fd, to_veda(&addr.bdaddr))))
}

/// How opening a channel went, once its socket is writable or in error.
pub fn opened(s: &OwnedFd) -> Result<(), LinkStatus> {
    match rustix::net::sockopt::socket_error(s) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(status_of(e.raw_os_error())),
        Err(e) => Err(status_of(e.raw_os_error())),
    }
}

/// What an error of opening a channel says of it.
pub fn status_of(errno: i32) -> LinkStatus {
    match errno {
        // The page timed out: the device is off or out of range.
        libc::EHOSTDOWN | libc::ETIMEDOUT | libc::EHOSTUNREACH => LinkStatus::Timeout,
        libc::ECONNREFUSED => LinkStatus::Rejected,
        // The link could not be made secure: no key, or a wrong one.
        libc::EACCES | libc::EPERM => LinkStatus::AuthenticationFailed,
        libc::ECONNRESET | libc::ECONNABORTED => LinkStatus::Cancelled,
        _ => LinkStatus::Failed,
    }
}

/// A channel's MTUs, received and sent.
pub fn mtus(s: &OwnedFd) -> io::Result<(u16, u16)> {
    let o: Options = getsockopt(s, SOL_L2CAP, L2CAP_OPTIONS)?;
    Ok((o.imtu, o.omtu))
}

/// Keeps a channel's queue in the kernel short: about `bytes`, which
/// Linux doubles (and raises to its least).
pub fn set_send_buffer(s: &OwnedFd, bytes: i32) -> io::Result<()> {
    guest_sys::setsockopt(s, SOL_SOCKET, SO_SNDBUF, bytes)
}

/// `getsockopt(fd, level, name)` for an option of the C type `T`.
fn getsockopt<T: Copy + Default>(fd: impl AsFd, level: i32, name: i32) -> io::Result<T> {
    let mut value = T::default();
    let mut len = size_of::<T>() as libc::socklen_t;
    // SAFETY: the kernel writes at most `len` bytes of `value`, which
    // lives through the call.
    let ret = unsafe { libc::getsockopt(fd.as_fd().as_raw_fd(), level, name, (&raw mut value).cast(), &mut len) };
    if ret == 0 { Ok(value) } else { Err(io::Error::last_os_error()) }
}

#[cfg(test)]
mod tests {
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
}
