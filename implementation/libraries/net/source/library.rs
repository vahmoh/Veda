// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `net` — networking for Veda applications.
//!
//! Blocking, `std::net`-like types on top of the network service's socket
//! protocol (`proto::net`):
//!
//! * [`TcpStream`] and [`TcpListener`] — connections, with timeouts;
//!   [`TcpStream::connect_host`] resolves a name and tries each address.
//! * [`UdpSocket`] — datagrams.
//! * [`resolve`] / [`lookup`] — name resolution through the system's
//!   caching resolver.
//! * [`Pinger`] — ICMP echo (what `ping` uses).
//! * [`status`], [`interfaces`], ... — the state of the network, and
//!   configuration (for the Settings app and the Terminal: the service
//!   refuses it to other programs).
//! * [`watch_firewall`], [`answer_firewall`] — the firewall's questions
//!   about applications that start listening, and their answers (for the
//!   desktop shell alone).
//! * [`wifi`] — Wi-Fi: networks in range, joining, saved networks, events.
//!
//! Addresses are the standard `core::net` types. Errors are
//! [`NetError`]s. Every socket owns a channel to the network service and is
//! closed when dropped: a TCP connection is shut down gracefully, the data
//! written before delivered.
//!
//! Applications with an event loop (like `ui` apps) can wait on
//! [`TcpStream::handle`] and call the non-blocking methods
//! ([`TcpStream::try_read`], [`TcpStream::poll_connect`]) when it is
//! readable.
//!
//! HTTP and WebSocket clients, over plain or TLS connections, are the
//! `web` crate's; TLS itself is `tls`'s, over a [`TcpStream`].

#![no_std]

extern crate alloc;

mod ping;
mod tcp;
mod udp;
pub mod wifi;

use alloc::string::String;
use alloc::vec::Vec;

pub use core::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
pub use ping::{PingReply, Pinger};
pub use proto::net::{
    AddrFamily, AppRule, Connectivity, FirewallConfig, FirewallEvent, FirewallNotice, FirewallProtocol,
    FirewallQuestion, FirewallReason, FirewallStats, InterfaceInfo, InterfaceKind, IpConfig, NetError, NetEvent,
    NetStatus, PortRule, RouteInfo, Scope, SocketInfo, TcpOptions, format_mac,
};
pub use runtime::time::Duration;
pub use tcp::{TcpListener, TcpStream};
pub use udp::UdpSocket;

use ipc::{Encode, Encoder, IpcError};
use proto::net::{ResolveResult, SocketRequest, net};
use runtime::object::Channel;
use runtime::sync::Mutex;

/// Default time to wait for a connection.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Longest a lookup may take (the service gives up after ten seconds).
pub const RESOLVE_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest the service may take to answer a request, in nanoseconds: it does
/// so at once, and what takes time (connecting, lookups) is told later, so
/// that only a service that hangs is given up on.
const ANSWER_TIMEOUT_NS: u64 = 10_000_000_000;

static CLIENT: Mutex<Option<net::Client>> = Mutex::new(None);

/// Whether the network service is running (connecting to a service that
/// is not registered would wait until it is).
pub fn available() -> bool {
    proto::with_registry(|r| r.list().map(|l| l.iter().any(|n| n == net::NAME)).unwrap_or(false)).unwrap_or(false)
}

/// Runs `f` with the connection to the network service, reconnecting once
/// if the service restarted.
pub(crate) fn with_client<R>(mut f: impl FnMut(&net::Client) -> Result<R, IpcError>) -> Result<R, NetError> {
    let mut slot = CLIENT.lock();
    for _ in 0..2 {
        if slot.is_none() {
            if !available() {
                return Err(NetError::Unavailable);
            }
            let ch = proto::connect(net::NAME).map_err(|_| NetError::Unavailable)?;
            let client = net::Client::new(ch);
            client.set_timeout(ANSWER_TIMEOUT_NS);
            *slot = Some(client);
        }
        match f(slot.as_ref().unwrap()) {
            Ok(r) => return Ok(r),
            Err(IpcError::PeerClosed) => *slot = None,
            Err(IpcError::Kernel(abi::Error::TimedOut)) => return Err(NetError::TimedOut),
            Err(_) => return Err(NetError::Internal),
        }
    }
    Err(NetError::Unavailable)
}

/// Sends a request on a socket channel.
pub(crate) fn send_request(ch: &Channel, req: SocketRequest) -> Result<(), NetError> {
    let mut e = Encoder::with_header(0, 0, ipc::FLAG_EVENT);
    req.encode(&mut e);
    loop {
        match ch.write(&e.bytes, Vec::new()) {
            Ok(()) => return Ok(()),
            Err(abi::Error::ShouldWait) => {
                let s = ch.wait(abi::signals::WRITABLE | abi::signals::PEER_CLOSED, abi::DEADLINE_INFINITE);
                if s.is_ok_and(|s| s & abi::signals::PEER_CLOSED != 0) {
                    return Err(NetError::Closed);
                }
            }
            Err(_) => return Err(NetError::Closed),
        }
    }
}

/// A deadline `timeout` from now (`None`: forever).
pub(crate) fn deadline(timeout: Option<Duration>) -> u64 {
    match timeout {
        Some(t) => runtime::time::deadline_after(t),
        None => abi::DEADLINE_INFINITE,
    }
}

/// The result of a lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup {
    /// Addresses in order of preference.
    pub addresses: Vec<IpAddr>,
    /// The canonical name (after CNAMEs).
    pub canonical: String,
    /// Seconds the answer may be cached.
    pub ttl_s: u32,
}

/// Looks up a host name (or parses an address literal).
pub fn lookup(name: &str, family: AddrFamily, timeout: Duration) -> Result<Lookup, NetError> {
    let name = String::from(name);
    // A fresh reply channel per attempt (a retry after a service restart
    // cannot reuse the one sent to the old instance).
    let ours = with_client(|c| {
        let (ours, theirs) = Channel::create().map_err(IpcError::Kernel)?;
        Ok(c.resolve(name.clone(), family, theirs)?.map(|()| ours))
    })??;
    let msg = ours.read_blocking(runtime::time::deadline_after(timeout)).map_err(|e| match e {
        abi::Error::TimedOut => NetError::TimedOut,
        _ => NetError::Unavailable,
    })?;
    match ipc::decode_event::<ResolveResult>(msg) {
        Ok((_, ResolveResult::Found { addresses, ttl_s, canonical })) => Ok(Lookup { addresses, canonical, ttl_s }),
        Ok((_, ResolveResult::Failed { error })) => Err(error),
        Err(_) => Err(NetError::Internal),
    }
}

/// The addresses of a host (IPv4 ones first), or of an address literal.
pub fn resolve(name: &str) -> Result<Vec<IpAddr>, NetError> {
    lookup(name, AddrFamily::Any, RESOLVE_TIMEOUT).map(|l| l.addresses)
}

/// The overall network state.
pub fn status() -> Result<NetStatus, NetError> {
    with_client(|c| c.status())
}

pub fn interfaces() -> Result<Vec<InterfaceInfo>, NetError> {
    with_client(|c| c.interfaces())
}

pub fn routes() -> Result<Vec<RouteInfo>, NetError> {
    with_client(|c| c.routes())
}

/// The caller's open sockets (for Settings and the Terminal, every socket
/// in the system).
pub fn sockets() -> Result<Vec<SocketInfo>, NetError> {
    with_client(|c| c.sockets())
}

/// Empties the DNS cache.
pub fn flush_dns_cache() -> Result<(), NetError> {
    with_client(|c| c.flush_dns_cache())?
}

/// Sets how an interface obtains its IPv4 configuration (Settings only).
pub fn configure(interface: &str, config: IpConfig) -> Result<(), NetError> {
    with_client(|c| c.configure(String::from(interface), config.clone()))?
}

/// Asks an interface's DHCP server for a new lease (Settings only).
pub fn renew(interface: &str) -> Result<(), NetError> {
    with_client(|c| c.renew(String::from(interface)))?
}

/// Overrides the DNS servers (empty: automatic; Settings only).
pub fn set_dns_servers(servers: &[IpAddr]) -> Result<(), NetError> {
    with_client(|c| c.set_dns_servers(servers.to_vec()))?
}

/// The firewall's settings (Settings and the Terminal only).
pub fn firewall() -> Result<FirewallConfig, NetError> {
    with_client(|c| c.firewall())?
}

/// Replaces the firewall's settings (Settings only).
pub fn set_firewall(config: &FirewallConfig) -> Result<(), NetError> {
    with_client(|c| c.set_firewall(config.clone()))?
}

/// What the firewall turned away lately, oldest first (Settings and the
/// Terminal only).
pub fn firewall_log() -> Result<Vec<FirewallEvent>, NetError> {
    with_client(|c| c.firewall_log())?
}

/// The firewall's counts since the system started (Settings and the
/// Terminal only).
pub fn firewall_stats() -> Result<FirewallStats, NetError> {
    with_client(|c| c.firewall_stats())?
}

/// The questions about applications waiting for the user's answer
/// (Settings and the Terminal only).
pub fn firewall_questions() -> Result<Vec<FirewallQuestion>, NetError> {
    with_client(|c| c.firewall_questions())?
}

/// A channel that receives [`FirewallNotice`]s: the questions to ask the
/// user, and those settled (the desktop shell only). Wait for it to be
/// readable, then call [`next_firewall_notice`].
pub fn watch_firewall() -> Result<Channel, NetError> {
    with_client(|c| {
        let (ours, theirs) = Channel::create().map_err(IpcError::Kernel)?;
        Ok(c.watch_firewall(theirs)?.map(|()| ours))
    })?
}

/// Takes the next notice from a [`watch_firewall`] channel without
/// blocking. `Err(Closed)` means the service went away (watch again
/// later).
pub fn next_firewall_notice(ch: &Channel) -> Result<Option<FirewallNotice>, NetError> {
    match ch.read() {
        Ok(msg) => match ipc::decode_event::<FirewallNotice>(msg) {
            Ok((_, notice)) => Ok(Some(notice)),
            Err(_) => Ok(None),
        },
        Err(abi::Error::ShouldWait) => Ok(None),
        Err(_) => Err(NetError::Closed),
    }
}

/// The user's answer to the question about `app`: where it may accept
/// connections from, `None` for nowhere (the desktop shell only).
pub fn answer_firewall(app: &str, from: Option<Scope>) -> Result<(), NetError> {
    with_client(|c| c.answer_firewall(app.into(), from))?
}

/// A channel that receives [`NetEvent`]s whenever the network changes. Wait
/// for it to be readable, then call [`next_event`].
pub fn watch() -> Result<Channel, NetError> {
    with_client(|c| {
        let (ours, theirs) = Channel::create().map_err(IpcError::Kernel)?;
        Ok(c.watch(theirs)?.map(|()| ours))
    })?
}

/// Takes the next event from a [`watch`] channel without blocking.
/// `Err(Closed)` means the service went away (watch again later).
pub fn next_event(ch: &Channel) -> Result<Option<NetEvent>, NetError> {
    match ch.read() {
        Ok(msg) => match ipc::decode_event::<NetEvent>(msg) {
            Ok((_, ev)) => Ok(Some(ev)),
            Err(_) => Ok(None),
        },
        Err(abi::Error::ShouldWait) => Ok(None),
        Err(_) => Err(NetError::Closed),
    }
}
