// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Linux's Bluetooth management interface (`mgmt`, BlueZ's
//! `doc/mgmt-api.txt`; `include/net/bluetooth/mgmt.h`): a raw socket on
//! HCI's control channel, on which a program commands the kernel's
//! controllers (power, discovery, pairing, keys) and hears what they do.
//!
//! Every message is a header (opcode, controller index, length, all
//! little-endian) and parameters. A command is answered by a Command
//! Complete or a Command Status event with its opcode; [`Mgmt::call`]
//! waits for that answer and keeps the other events that come meanwhile,
//! in order, for [`Mgmt::events`]. Addresses are least significant byte
//! first in mgmt, and most significant first in Veda's protocols:
//! [`to_veda`] and [`from_veda`] turn them round.

use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::{Duration, Instant};

use proto::bluetooth::{Address, DisconnectReason, LinkStatus};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::net::addr::{SocketAddrArg, SocketAddrLen, SocketAddrOpaque};
use rustix::net::{AddressFamily, Protocol, SocketFlags, SocketType, bind, socket_with};

/// Bluetooth's sockets: HCI's protocol, and its control channel.
const BTPROTO_HCI: u32 = 1;
const HCI_DEV_NONE: u16 = 0xFFFF;
const HCI_CHANNEL_CONTROL: u16 = 3;

/// The index of no controller, for the commands of all.
pub const INDEX_NONE: u16 = 0xFFFF;

/// Commands.
pub mod op {
    pub const READ_INDEX_LIST: u16 = 0x0003;
    pub const READ_INFO: u16 = 0x0004;
    pub const SET_POWERED: u16 = 0x0005;
    pub const SET_DISCOVERABLE: u16 = 0x0006;
    pub const SET_CONNECTABLE: u16 = 0x0007;
    pub const SET_BONDABLE: u16 = 0x0009;
    pub const SET_SSP: u16 = 0x000B;
    pub const SET_DEV_CLASS: u16 = 0x000E;
    pub const SET_LOCAL_NAME: u16 = 0x000F;
    pub const ADD_UUID: u16 = 0x0010;
    pub const REMOVE_UUID: u16 = 0x0011;
    pub const LOAD_LINK_KEYS: u16 = 0x0012;
    pub const DISCONNECT: u16 = 0x0014;
    pub const PIN_CODE_REPLY: u16 = 0x0016;
    pub const PIN_CODE_NEG_REPLY: u16 = 0x0017;
    pub const SET_IO_CAPABILITY: u16 = 0x0018;
    pub const PAIR_DEVICE: u16 = 0x0019;
    pub const CANCEL_PAIR_DEVICE: u16 = 0x001A;
    pub const UNPAIR_DEVICE: u16 = 0x001B;
    pub const USER_CONFIRM_REPLY: u16 = 0x001C;
    pub const USER_CONFIRM_NEG_REPLY: u16 = 0x001D;
    pub const USER_PASSKEY_REPLY: u16 = 0x001E;
    pub const USER_PASSKEY_NEG_REPLY: u16 = 0x001F;
    pub const START_DISCOVERY: u16 = 0x0023;
    pub const STOP_DISCOVERY: u16 = 0x0024;
    pub const CONFIRM_NAME: u16 = 0x0025;
    pub const SET_SECURE_CONN: u16 = 0x002D;
    pub const GET_CONN_INFO: u16 = 0x0031;
    pub const ADD_DEVICE: u16 = 0x0033;
    pub const REMOVE_DEVICE: u16 = 0x0034;
}

/// Events.
pub mod ev {
    pub const CMD_COMPLETE: u16 = 0x0001;
    pub const CMD_STATUS: u16 = 0x0002;
    pub const CONTROLLER_ERROR: u16 = 0x0003;
    pub const INDEX_REMOVED: u16 = 0x0005;
    pub const NEW_SETTINGS: u16 = 0x0006;
    pub const NEW_LINK_KEY: u16 = 0x0009;
    pub const DEVICE_CONNECTED: u16 = 0x000B;
    pub const DEVICE_DISCONNECTED: u16 = 0x000C;
    pub const CONNECT_FAILED: u16 = 0x000D;
    pub const PIN_CODE_REQUEST: u16 = 0x000E;
    pub const USER_CONFIRM_REQUEST: u16 = 0x000F;
    pub const USER_PASSKEY_REQUEST: u16 = 0x0010;
    pub const AUTH_FAILED: u16 = 0x0011;
    pub const DEVICE_FOUND: u16 = 0x0012;
    pub const DISCOVERING: u16 = 0x0013;
    pub const DEVICE_UNPAIRED: u16 = 0x0016;
    pub const PASSKEY_NOTIFY: u16 = 0x0017;
}

/// Bits of a controller's settings.
pub mod setting {
    pub const POWERED: u32 = 1 << 0;
    pub const SSP: u32 = 1 << 6;
    pub const BREDR: u32 = 1 << 7;
    pub const LE: u32 = 1 << 9;
    pub const SECURE_CONN: u32 = 1 << 11;
}

/// Statuses.
pub mod status {
    pub const SUCCESS: u8 = 0x00;
    pub const NOT_CONNECTED: u8 = 0x02;
    pub const CONNECT_FAILED: u8 = 0x04;
    pub const AUTH_FAILED: u8 = 0x05;
    pub const NOT_PAIRED: u8 = 0x06;
    pub const TIMEOUT: u8 = 0x08;
    pub const BUSY: u8 = 0x0A;
    pub const REJECTED: u8 = 0x0B;
    pub const NOT_SUPPORTED: u8 = 0x0C;
    pub const INVALID_PARAMS: u8 = 0x0D;
    pub const NOT_POWERED: u8 = 0x0F;
    pub const CANCELLED: u8 = 0x10;
    pub const INVALID_INDEX: u8 = 0x11;
    pub const ALREADY_PAIRED: u8 = 0x13;
}

/// The address type of classic Bluetooth.
pub const BDADDR_BREDR: u8 = 0;
/// Discovery of classic devices (an inquiry), as a type mask.
pub const DISCOVER_BREDR: u8 = 1 << BDADDR_BREDR;
/// Bits of a found device's flags.
pub const FOUND_CONFIRM_NAME: u32 = 1 << 0;
pub const FOUND_LEGACY_PAIRING: u32 = 1 << 1;
pub const FOUND_NOT_CONNECTABLE: u32 = 1 << 2;
/// IO capability: a display and a yes or no.
pub const IO_DISPLAY_YES_NO: u8 = 0x01;
/// The action of Add Device that lets a classic device connect.
pub const ACTION_ALLOW_INCOMING: u8 = 0x01;
/// How long a command's answer may take (a power change disconnects
/// links, which may take a while).
const ANSWER: Duration = Duration::from_secs(6);
/// The longest message, and the most events kept while a command waits.
const MAX_MESSAGE: usize = 8192;
const MAX_KEPT: usize = 1024;

/// An address of Veda's (most significant byte first) as mgmt has it.
pub fn from_veda(a: &Address) -> [u8; 6] {
    let mut b = *a;
    b.reverse();
    b
}

/// An address of mgmt's (least significant byte first) as Veda has it.
pub fn to_veda(b: &[u8]) -> Address {
    let mut a = [0u8; 6];
    for (i, x) in b.iter().take(6).enumerate() {
        a[5 - i] = *x;
    }
    a
}

/// An address and its type, as commands and events carry them.
pub fn addr_info(peer: &Address) -> [u8; 7] {
    let mut out = [0u8; 7];
    out[..6].copy_from_slice(&from_veda(peer));
    out[6] = BDADDR_BREDR;
    out
}

/// A message: its code (an opcode or an event), controller and parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub code: u16,
    pub index: u16,
    pub params: Vec<u8>,
}

impl Message {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + self.params.len());
        out.extend_from_slice(&self.code.to_le_bytes());
        out.extend_from_slice(&self.index.to_le_bytes());
        out.extend_from_slice(&(self.params.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.params);
        out
    }

    /// A message the kernel sent, if its length is what its header says.
    pub fn parse(data: &[u8]) -> Option<Message> {
        let h = data.get(..6)?;
        let len = u16::from_le_bytes([h[4], h[5]]) as usize;
        let params = data.get(6..6 + len)?;
        Some(Message {
            code: u16::from_le_bytes([h[0], h[1]]),
            index: u16::from_le_bytes([h[2], h[3]]),
            params: params.to_vec(),
        })
    }

    /// For a Command Complete or Command Status: its opcode, status and
    /// return parameters.
    pub fn answer(&self) -> Option<(u16, u8, &[u8])> {
        if !matches!(self.code, ev::CMD_COMPLETE | ev::CMD_STATUS) || self.params.len() < 3 {
            return None;
        }
        Some((u16::from_le_bytes([self.params[0], self.params[1]]), self.params[2], &self.params[3..]))
    }
}

/// A command's failure: its status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed(pub u8);

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self.0 {
            status::NOT_CONNECTED => "not connected",
            status::CONNECT_FAILED => "the connection failed",
            status::AUTH_FAILED => "authentication failed",
            status::NOT_PAIRED => "not paired",
            status::TIMEOUT => "timed out",
            status::BUSY => "busy",
            status::REJECTED => "rejected",
            status::NOT_SUPPORTED => "not supported",
            status::INVALID_PARAMS => "invalid parameters",
            status::NOT_POWERED => "not powered",
            status::INVALID_INDEX => "no such controller",
            0xFF => "no answer",
            _ => return write!(f, "status {:#04x}", self.0),
        };
        f.write_str(what)
    }
}

/// How a pairing's or a connection's status reads in Veda's protocol.
pub fn link_status(s: u8) -> LinkStatus {
    match s {
        status::SUCCESS => LinkStatus::Success,
        status::AUTH_FAILED => LinkStatus::AuthenticationFailed,
        status::NOT_PAIRED => LinkStatus::NotPaired,
        status::TIMEOUT | status::CONNECT_FAILED => LinkStatus::Timeout,
        status::REJECTED => LinkStatus::Rejected,
        status::CANCELLED => LinkStatus::Cancelled,
        status::ALREADY_PAIRED => LinkStatus::AlreadyPaired,
        _ => LinkStatus::Failed,
    }
}

/// Why a link went, as Device Disconnected says.
pub fn disconnect_reason(r: u8) -> DisconnectReason {
    match r {
        1 => DisconnectReason::Timeout,
        2 | 5 => DisconnectReason::Local,
        3 => DisconnectReason::Remote,
        4 => DisconnectReason::AuthenticationFailed,
        _ => DisconnectReason::Unknown,
    }
}

/// A controller, as Read Controller Information says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub address: Address,
    pub version: u8,
    pub manufacturer: u16,
    pub supported: u32,
    pub current: u32,
    pub name: String,
}

impl Info {
    pub fn parse(p: &[u8]) -> Option<Info> {
        if p.len() < 6 + 1 + 2 + 4 + 4 + 3 + 249 {
            return None;
        }
        let le32 = |i: usize| u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]);
        let name = &p[20..20 + 249];
        let name = name.split(|&b| b == 0).next().unwrap_or(&[]);
        Some(Info {
            address: to_veda(&p[..6]),
            version: p[6],
            manufacturer: u16::from_le_bytes([p[7], p[8]]),
            supported: le32(9),
            current: le32(13),
            name: String::from_utf8_lossy(name).into_owned(),
        })
    }
}

/// The controllers' indexes, as Read Controller Index List says.
pub fn index_list(p: &[u8]) -> Vec<u16> {
    let Some(count) = p.get(..2).map(|c| u16::from_le_bytes([c[0], c[1]]) as usize) else { return Vec::new() };
    p[2..].as_chunks::<2>().0.iter().take(count).map(|c| u16::from_le_bytes(*c)).collect()
}

/// HCI's control channel's address (`struct sockaddr_hci`).
#[repr(C)]
struct HciAddr {
    family: u16,
    dev: u16,
    channel: u16,
}

// SAFETY: the whole of a `sockaddr_hci`, which lives through the call.
unsafe impl SocketAddrArg for HciAddr {
    unsafe fn with_sockaddr<R>(&self, f: impl FnOnce(*const SocketAddrOpaque, SocketAddrLen) -> R) -> R {
        f((self as *const HciAddr).cast(), size_of::<HciAddr>() as SocketAddrLen)
    }
}

/// A management socket, with the events that came while a command waited.
pub struct Mgmt {
    socket: OwnedFd,
    kept: VecDeque<Message>,
}

impl Mgmt {
    pub fn open() -> io::Result<Mgmt> {
        let socket = socket_with(
            AddressFamily::BLUETOOTH,
            SocketType::RAW,
            SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            std::num::NonZeroU32::new(BTPROTO_HCI).map(Protocol::from_raw),
        )?;
        let address =
            HciAddr { family: AddressFamily::BLUETOOTH.as_raw(), dev: HCI_DEV_NONE, channel: HCI_CHANNEL_CONTROL };
        bind(&socket, &address)?;
        Ok(Mgmt::over(socket))
    }

    /// The interface over `socket`, which reads without waiting.
    fn over(socket: OwnedFd) -> Mgmt {
        Mgmt { socket, kept: VecDeque::new() }
    }

    /// One whose commands go to the other end of a pair of sockets, where a
    /// test answers for Linux.
    #[cfg(test)]
    pub fn pair() -> (Mgmt, OwnedFd) {
        use rustix::net::socketpair;
        let (ours, theirs) =
            socketpair(AddressFamily::UNIX, SocketType::SEQPACKET, SocketFlags::CLOEXEC, None).expect("a socket pair");
        rustix::io::ioctl_fionbio(&ours, true).expect("a socket that does not wait");
        (Mgmt::over(ours), theirs)
    }

    /// Sends a command without waiting for its answer, which is then
    /// dropped as it comes (or, for Pair Device, read as an event).
    pub fn send(&self, code: u16, index: u16, params: &[u8]) -> io::Result<()> {
        let m = Message { code, index, params: params.to_vec() }.encode();
        rustix::io::write(&self.socket, &m)?;
        Ok(())
    }

    /// Sends a command and waits for its answer: its return parameters, or
    /// its status. The other events that come meanwhile are kept.
    pub fn call(&mut self, code: u16, index: u16, params: &[u8]) -> io::Result<Result<Vec<u8>, Failed>> {
        self.send(code, index, params)?;
        let end = Instant::now() + ANSWER;
        loop {
            while let Some(m) = self.read_one()? {
                if let Some((opcode, s, rest)) = m.answer()
                    && opcode == code
                    && m.index == index
                    // Pair Device's answer is the pairing's end: an event.
                    && code != op::PAIR_DEVICE
                {
                    return Ok(if s == status::SUCCESS { Ok(rest.to_vec()) } else { Err(Failed(s)) });
                }
                if self.kept.len() < MAX_KEPT {
                    self.kept.push_back(m);
                }
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(Err(Failed(0xFF)));
            }
            let mut fds = [PollFd::new(&self.socket, PollFlags::IN)];
            let _ = poll(&mut fds, guest_sys::poll_timeout(left.as_millis().min(1000) as i32).as_ref());
        }
    }

    /// The events that came, the kept first; none if there are none yet.
    pub fn events(&mut self) -> io::Result<Vec<Message>> {
        let mut out: Vec<Message> = self.kept.drain(..).collect();
        while let Some(m) = self.read_one()? {
            out.push(m);
        }
        Ok(out)
    }

    /// Whether events are kept, to handle without waiting.
    pub fn has_events(&self) -> bool {
        !self.kept.is_empty()
    }

    fn read_one(&self) -> io::Result<Option<Message>> {
        let mut buf = vec![0u8; MAX_MESSAGE];
        match rustix::io::read(&self.socket, &mut buf) {
            Ok(n) => Ok(Message::parse(&buf[..n])),
            Err(rustix::io::Errno::AGAIN) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

impl AsFd for Mgmt {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
