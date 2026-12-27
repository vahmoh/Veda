// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The firewall: what other machines may start with this one, decided
//! before smoltcp sees a packet.
//!
//! Every frame an interface other than loopback receives passes
//! [`Firewall::inbound`] first, and every frame it sends passes
//! [`Firewall::outbound`]; what programs of the machine send each other,
//! on the loopback interface, passes neither. The settings are
//! `proto::net::FirewallConfig`'s, which `network` gives the stack.
//!
//! * **What comes in.** A new connection (a TCP segment that only
//!   synchronises) or a datagram for a port is let in when a port rule opens
//!   the port to where it comes from, or the socket that takes it (the one
//!   on the port bound to its address) is open to it (by its application's
//!   rule, which `network` sets with [`Firewall::set_exposure`]). A port
//!   rule that closes the port to the source wins over both, and blocking
//!   everything incoming sets every rule that lets something in aside.
//!   Replies always come in: the segments of a connection (smoltcp takes
//!   them if it has the connection), and datagrams from where this machine
//!   sent one in the last three minutes; so do DHCP's answers, the ICMP
//!   errors that tell TCP and ping what became of their packets, and IPv6's
//!   neighbour discovery (from the link itself: a hop limit of 255).
//! * **Stealth.** smoltcp answers what comes for a port nothing uses (a
//!   reset, "port unreachable"), which shows the machine is there: in
//!   stealth mode it is dropped instead, and [`Firewall::outbound`] drops
//!   such answers too, a reset for a connection this machine sent nothing
//!   on (it remembers the connections it did), "port unreachable" and
//!   "protocol unreachable". A ping is answered only from where the
//!   settings say.
//! * **What no host sends** is dropped whether the firewall is on or not:
//!   a source address that is this machine's own, a loopback, multicast or
//!   broadcast one (IPv6's unspecified address only for neighbour
//!   discovery and multicast listener reports), a loopback destination,
//!   impossible TCP flags (a SYN with a FIN or a reset, a segment with
//!   neither SYN, ACK nor reset), port 0, IPv6's type 0 routing header,
//!   ICMP redirects and the like.
//! * **Fragments.** smoltcp reassembles IPv4 datagrams, whose ports are in
//!   the first piece only: the first piece is judged as the whole datagram
//!   would be, and must hold its whole transport header; the others come in
//!   for a minute after a first piece of their datagram did, unless they
//!   would rewrite its TCP header (RFC 1858). IPv6 fragments, which smoltcp
//!   does not reassemble, are dropped.
//! * **Rates.** The new connections let in from one address, and the pings
//!   answered, are limited (a burst, then so many a second), and so are they
//!   from all addresses together, so that a flood takes no more than a share
//!   of the machine.
//! * **The log** keeps the last [`LOG_LEN`] things turned away, repeats
//!   within a second of each other counted into one (a scan from one
//!   address, into one entry), and counts everything ([`FirewallStats`]).

use alloc::borrow::ToOwned;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;
use core::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use proto::net::{FirewallConfig, FirewallEvent, FirewallProtocol, FirewallReason, FirewallStats, Scope};
use smoltcp::phy::Medium;
use smoltcp::wire::{
    Icmpv4Message, Icmpv4Packet, Icmpv6Message, Icmpv6Packet, IpAddress, IpCidr, IpProtocol, Ipv4Packet, Ipv6Packet,
    TcpPacket, UDP_HEADER_LEN, UdpPacket,
};

use super::sockets::Binding;
use super::{SockId, Stack};

/// The things turned away that the log keeps.
pub const LOG_LEN: usize = 256;
/// The conversations remembered of each protocol, at most.
const MAX_FLOWS: usize = 4096;
/// A UDP conversation is forgotten this long after its last datagram.
const UDP_IDLE_US: u64 = 180_000_000;
/// A TCP connection, this long after the last segment this machine sent on
/// it (as long as Linux keeps an established connection's state).
const TCP_IDLE_US: u64 = 5 * 24 * 3600 * 1_000_000;
/// The first piece of a fragmented datagram lets the others in for this
/// long (as long as smoltcp waits for them).
const FRAGMENT_US: u64 = 60_000_000;
/// Fragmented datagrams being let in at once, at most.
const MAX_FRAGMENTED: usize = 256;
/// The addresses whose rates are kept, at most.
const MAX_SOURCES: usize = 1024;
/// Repeats this close together count into one entry of the log.
const FOLD_US: u64 = 1_000_000;
/// What the log looks back over for an entry to count a repeat into.
const FOLD_BACK: usize = 16;
/// The ethertypes of what smoltcp takes.
const ETHERTYPE_IPV4: u16 = 0x0800;
const ETHERTYPE_ARP: u16 = 0x0806;
const ETHERTYPE_IPV6: u16 = 0x86dd;
const ETHERNET_HEADER: usize = 14;

/// A rate: a burst, then so many a second.
#[derive(Debug, Clone, Copy)]
struct Rate {
    burst: u64,
    per_second: u64,
}

/// New connections let in from one address, and from all together.
const CONNECTIONS_FROM_ONE: Rate = Rate { burst: 20, per_second: 10 };
const CONNECTIONS_FROM_ALL: Rate = Rate { burst: 200, per_second: 100 };
/// Pings answered, to one address and to all together.
const PINGS_FROM_ONE: Rate = Rate { burst: 5, per_second: 1 };
const PINGS_FROM_ALL: Rate = Rate { burst: 50, per_second: 20 };

/// The tokens of a rate, in thousandths.
#[derive(Debug, Clone, Copy)]
struct Bucket {
    milli: u64,
    at: u64,
}

impl Bucket {
    fn full(rate: Rate, now: u64) -> Bucket {
        Bucket { milli: rate.burst * 1000, at: now }
    }

    /// Takes a token, if the rate has one now.
    fn take(&mut self, rate: Rate, now: u64) -> bool {
        let earned = now.saturating_sub(self.at).saturating_mul(rate.per_second) / 1000;
        self.milli = self.milli.saturating_add(earned).min(rate.burst * 1000);
        self.at = now;
        if self.milli < 1000 {
            return false;
        }
        self.milli -= 1000;
        true
    }
}

/// What a rate limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Limit {
    Connections = 0,
    Pings = 1,
}

/// A conversation: this machine's port, and the other end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Flow {
    port: u16,
    remote: IpAddr,
    remote_port: u16,
}

/// A socket that takes what other machines start (a TCP listener, a UDP
/// socket), to the addresses of its binding, and where from.
#[derive(Debug, Clone)]
struct Receiver {
    sock: SockId,
    binding: Binding,
    from: Option<Scope>,
    app: String,
}

/// What the firewall needs of the interface a frame comes in on.
pub(crate) struct Place<'a> {
    pub name: &'a str,
    pub addrs: &'a [IpCidr],
}

impl Place<'_> {
    /// Whether `ip` is one of the interface's addresses.
    fn owns(&self, ip: IpAddr) -> bool {
        self.addrs.iter().any(|c| IpAddr::from(c.address()) == ip)
    }

    /// Whether `ip` is within `scope`, seen from this interface.
    fn within(&self, scope: &Scope, ip: IpAddr) -> bool {
        match *scope {
            Scope::Anywhere {} => true,
            Scope::LocalNetwork {} => {
                link_local(ip) || self.addrs.iter().any(|c| c.contains_addr(&IpAddress::from(ip)))
            }
            Scope::Prefix { address, len } => in_prefix(address, len, ip),
        }
    }
}

/// Whether `ip` is a link-local address (169.254.0.0/16, fe80::/10).
fn link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_link_local(),
        IpAddr::V6(a) => a.segments()[0] & 0xffc0 == 0xfe80,
    }
}

/// Whether the first `len` bits of `ip` are `prefix`'s.
fn in_prefix(prefix: IpAddr, len: u8, ip: IpAddr) -> bool {
    match (prefix, ip) {
        (IpAddr::V4(p), IpAddr::V4(a)) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(len.min(32))).unwrap_or(0);
            u32::from(p) & mask == u32::from(a) & mask
        }
        (IpAddr::V6(p), IpAddr::V6(a)) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(len.min(128))).unwrap_or(0);
            u128::from(p) & mask == u128::from(a) & mask
        }
        _ => false,
    }
}

/// Whether no host sends from `src`.
fn forged_v4(src: Ipv4Addr) -> bool {
    src.is_loopback() || src.is_unspecified() || src.octets()[0] >= 224
}

/// Whether no host sends from `src` (the unspecified address aside).
fn forged_v6(src: Ipv6Addr) -> bool {
    src.is_loopback() || src.is_multicast() || src.to_ipv4_mapped().is_some()
}

/// What becomes of a new connection or datagram.
enum Admit {
    /// A rule lets it in.
    Yes,
    /// It is for a socket, or a port, closed to where it comes from.
    No,
    /// It is for a socket of an application kept off the network.
    Blocked,
    /// Nothing uses the port.
    Closed,
}

/// An entry of the log, when it last happened by the stack's clock.
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub at_us: u64,
    pub event: FirewallEvent,
}

/// The firewall's settings and what it keeps track of.
pub struct Firewall {
    config: FirewallConfig,
    /// The sockets that take what other machines start, by protocol and
    /// port: one listener or UDP socket for each address of a port (those on
    /// one port are bound to addresses apart, an IPv4 socket and an
    /// IPv6-only one, or sockets on different addresses).
    receivers: BTreeMap<(FirewallProtocol, u16), Vec<Receiver>>,
    ports_of: BTreeMap<SockId, (FirewallProtocol, u16)>,
    /// When the last datagram of each UDP conversation went either way.
    udp: BTreeMap<Flow, u64>,
    /// When this machine last sent a segment on each TCP connection.
    tcp: BTreeMap<Flow, u64>,
    /// Fragmented datagrams let in (source, destination, protocol and
    /// identification), until when their pieces may come.
    fragments: BTreeMap<(IpAddr, IpAddr, u8, u16), u64>,
    sources: BTreeMap<(Limit, IpAddr), Bucket>,
    all: [Option<Bucket>; 2],
    log: VecDeque<LogEntry>,
    stats: FirewallStats,
    swept_at: u64,
}

impl Default for Firewall {
    fn default() -> Firewall {
        Firewall::new()
    }
}

impl Firewall {
    /// A firewall that is off (until [`Firewall::set_config`]).
    pub fn new() -> Firewall {
        Firewall {
            config: FirewallConfig { enabled: false, ..FirewallConfig::default() },
            receivers: BTreeMap::new(),
            ports_of: BTreeMap::new(),
            udp: BTreeMap::new(),
            tcp: BTreeMap::new(),
            fragments: BTreeMap::new(),
            sources: BTreeMap::new(),
            all: [None, None],
            log: VecDeque::new(),
            stats: FirewallStats::default(),
            swept_at: 0,
        }
    }

    pub fn config(&self) -> &FirewallConfig {
        &self.config
    }

    /// Applies new settings (which the caller has checked).
    pub fn set_config(&mut self, config: FirewallConfig) {
        self.config = config;
    }

    /// Socket `sock`, bound so (`binding`), takes what other machines start
    /// on `port`.
    pub(crate) fn add_receiver(&mut self, sock: SockId, protocol: FirewallProtocol, port: u16, binding: Binding) {
        self.receivers.entry((protocol, port)).or_default().push(Receiver {
            sock,
            binding,
            from: None,
            app: String::new(),
        });
        self.ports_of.insert(sock, (protocol, port));
    }

    /// Socket `sock` is gone.
    pub(crate) fn remove_receiver(&mut self, sock: SockId) {
        let Some(key) = self.ports_of.remove(&sock) else { return };
        if let Some(on_port) = self.receivers.get_mut(&key) {
            on_port.retain(|r| r.sock != sock);
            if on_port.is_empty() {
                self.receivers.remove(&key);
            }
        }
    }

    /// Where socket `sock`, of application `app`, takes what other machines
    /// start from (`None`: nowhere, as a socket is until this says).
    pub fn set_exposure(&mut self, sock: SockId, from: Option<Scope>, app: &str) {
        let on_port = self.ports_of.get(&sock).and_then(|key| self.receivers.get_mut(key));
        if let Some(r) = on_port.and_then(|on_port| on_port.iter_mut().find(|r| r.sock == sock)) {
            r.from = from;
            app.clone_into(&mut r.app);
        }
    }

    /// The socket that takes what other machines start to `local` (the
    /// sockets on a port are bound to addresses apart: one at most).
    fn receiver(&self, protocol: FirewallProtocol, local: SocketAddr) -> Option<&Receiver> {
        self.receivers.get(&(protocol, local.port()))?.iter().find(|r| r.binding.takes(local.ip()))
    }

    /// What was turned away lately, oldest first.
    pub fn log(&self) -> impl Iterator<Item = &LogEntry> {
        self.log.iter()
    }

    pub fn stats(&self) -> FirewallStats {
        self.stats
    }

    /// An application kept off the network reached for `remote` with
    /// `protocol`.
    pub fn note_app_blocked(&mut self, protocol: u8, remote: SocketAddr, app: &str, now: u64) {
        self.record(FirewallReason::AppBlocked, "", protocol, remote, 0, app, now);
    }

    /// Forgets the conversations, fragments and rates that have run out
    /// (at most once a second).
    pub(crate) fn sweep(&mut self, now: u64) {
        if now.saturating_sub(self.swept_at) < 1_000_000 {
            return;
        }
        self.swept_at = now;
        self.udp.retain(|_, seen| now.saturating_sub(*seen) < UDP_IDLE_US);
        self.tcp.retain(|_, seen| now.saturating_sub(*seen) < TCP_IDLE_US);
        self.fragments.retain(|_, until| now < *until);
        // A bucket left alone a minute is full again, as a new one is.
        self.sources.retain(|_, b| now.saturating_sub(b.at) < 60_000_000);
    }

    /// Whether a frame interface `place` received goes on to smoltcp.
    pub(crate) fn inbound(&mut self, frame: &[u8], medium: Medium, place: &Place, now: u64) -> bool {
        let ip = match medium {
            Medium::Ethernet => {
                let Some(ethertype) = frame.get(12..14).map(|b| u16::from_be_bytes([b[0], b[1]])) else {
                    return false;
                };
                match ethertype {
                    ETHERTYPE_ARP => return true,
                    ETHERTYPE_IPV4 | ETHERTYPE_IPV6 => &frame[ETHERNET_HEADER..],
                    _ => return false,
                }
            }
            _ => frame,
        };
        match ip.first().map(|b| b >> 4) {
            Some(4) => self.inbound_v4(ip, place, now),
            Some(6) => self.inbound_v6(ip, place, now),
            _ => false,
        }
    }

    fn inbound_v4(&mut self, ip: &[u8], place: &Place, now: u64) -> bool {
        let Ok(p) = Ipv4Packet::new_checked(ip) else { return false };
        let (src, dst) = (p.src_addr(), p.dst_addr());
        let from = IpAddr::V4(src);
        let protocol = u8::from(p.next_header());
        if forged_v4(src) || dst.is_loopback() || place.owns(from) {
            return self.refuse(FirewallReason::Invalid, place, protocol, SocketAddr::new(from, 0), 0, "", now);
        }
        let key = (from, IpAddr::V4(dst), protocol, p.ident());
        if p.frag_offset() != 0 {
            if !self.config.enabled {
                return true;
            }
            // A piece that would rewrite the TCP header (RFC 1858) is
            // turned away with its datagram's others.
            let header_kept = p.next_header() != IpProtocol::Tcp || p.frag_offset() >= 20;
            let known = self.fragments.get(&key).is_some_and(|&until| now < until);
            return (known && header_kept)
                || self.refuse(FirewallReason::Fragment, place, protocol, SocketAddr::new(from, 0), 0, "", now);
        }
        let first_piece = p.more_frags();
        let pass = self.transport(p.next_header(), p.payload(), (from, IpAddr::V4(dst)), place, now, first_piece);
        if pass && first_piece && self.config.enabled {
            if self.fragments.len() >= MAX_FRAGMENTED {
                self.fragments.pop_first();
            }
            self.fragments.insert(key, now + FRAGMENT_US);
        }
        pass
    }

    fn inbound_v6(&mut self, ip: &[u8], place: &Place, now: u64) -> bool {
        let Ok(p) = Ipv6Packet::new_checked(ip) else { return false };
        let (src, dst) = (p.src_addr(), p.dst_addr());
        let from = IpAddr::V6(src);
        // The extension headers, to the transport's.
        let mut next = p.next_header();
        let mut rest = p.payload();
        let mut headers = 0;
        loop {
            match next {
                IpProtocol::HopByHop | IpProtocol::Ipv6Opts | IpProtocol::Ipv6Route => {
                    headers += 1;
                    let len = rest.get(1).map(|&l| (usize::from(l) + 1) * 8).filter(|&l| l <= rest.len());
                    // The type 0 routing header (RFC 5095) bounced packets
                    // between hosts.
                    let type0 = next == IpProtocol::Ipv6Route && rest.get(2) == Some(&0);
                    let Some(len) = len.filter(|_| headers <= 8 && !type0) else {
                        let protocol = u8::from(next);
                        return self.refuse(
                            FirewallReason::Invalid,
                            place,
                            protocol,
                            SocketAddr::new(from, 0),
                            0,
                            "",
                            now,
                        );
                    };
                    next = IpProtocol::from(rest[0]);
                    rest = &rest[len..];
                }
                IpProtocol::Ipv6Frag => {
                    let protocol = u8::from(next);
                    return self.refuse(
                        FirewallReason::Fragment,
                        place,
                        protocol,
                        SocketAddr::new(from, 0),
                        0,
                        "",
                        now,
                    );
                }
                _ => break,
            }
        }
        let protocol = u8::from(next);
        let invalid = |fw: &mut Firewall| {
            fw.refuse(FirewallReason::Invalid, place, protocol, SocketAddr::new(from, 0), 0, "", now)
        };
        if forged_v6(src) || dst.is_loopback() || (!src.is_unspecified() && place.owns(from)) {
            return invalid(self);
        }
        if next != IpProtocol::Icmpv6 {
            // From no address comes nothing but neighbour discovery.
            if src.is_unspecified() {
                return invalid(self);
            }
            return self.transport(next, rest, (from, IpAddr::V6(dst)), place, now, false);
        }
        let Ok(m) = Icmpv6Packet::new_checked(rest) else { return invalid(self) };
        match m.msg_type() {
            // Duplicate address detection and listener reports come from no
            // address; nothing else does.
            Icmpv6Message::NeighborSolicit | Icmpv6Message::MldReport if src.is_unspecified() => true,
            _ if src.is_unspecified() => invalid(self),
            Icmpv6Message::EchoRequest => self.ping(protocol, from, place, now),
            Icmpv6Message::EchoReply
            | Icmpv6Message::DstUnreachable
            | Icmpv6Message::PktTooBig
            | Icmpv6Message::TimeExceeded
            | Icmpv6Message::ParamProblem
            | Icmpv6Message::MldQuery
            | Icmpv6Message::MldReport => true,
            // Neighbour discovery comes from the link itself: a hop limit of
            // 255, which no router passes on.
            Icmpv6Message::RouterAdvert | Icmpv6Message::NeighborSolicit | Icmpv6Message::NeighborAdvert => {
                p.hop_limit() == 255 || invalid(self)
            }
            // Router solicitations (this machine routes nothing), redirects.
            _ => invalid(self),
        }
    }

    /// Whether a datagram of `protocol` from `from` to `to` goes on to
    /// smoltcp (`piece`: the first piece of a fragmented one).
    fn transport(
        &mut self,
        protocol: IpProtocol,
        payload: &[u8],
        (from, to): (IpAddr, IpAddr),
        place: &Place,
        now: u64,
        piece: bool,
    ) -> bool {
        let number = u8::from(protocol);
        let short = if piece { FirewallReason::Fragment } else { FirewallReason::Invalid };
        let on = self.config.enabled;
        match protocol {
            IpProtocol::Tcp => {
                let Ok(t) = TcpPacket::new_checked(payload) else {
                    return self.refuse(short, place, number, SocketAddr::new(from, 0), 0, "", now);
                };
                let (remote, port) = (SocketAddr::new(from, t.src_port()), t.dst_port());
                let (syn, ack, fin, rst) = (t.syn(), t.ack(), t.fin(), t.rst());
                if t.src_port() == 0 || port == 0 || syn && (fin || rst) || fin && rst || !syn && !ack && !rst {
                    return self.refuse(FirewallReason::Invalid, place, number, remote, port, "", now);
                }
                // A segment of a connection: smoltcp takes it if it has one.
                if !syn || ack || !on {
                    return true;
                }
                self.admit_new(FirewallProtocol::Tcp, number, remote, SocketAddr::new(to, port), place, now)
            }
            IpProtocol::Udp => {
                let Some((remote_port, port)) = udp_ports(payload, piece) else {
                    return self.refuse(short, place, number, SocketAddr::new(from, 0), 0, "", now);
                };
                let remote = SocketAddr::new(from, remote_port);
                if port == 0 {
                    return self.refuse(FirewallReason::Invalid, place, number, remote, port, "", now);
                }
                if !on {
                    return true;
                }
                let flow = Flow { port, remote: from, remote_port };
                if let Some(seen) = self.udp.get_mut(&flow)
                    && now.saturating_sub(*seen) < UDP_IDLE_US
                {
                    *seen = now;
                    return true;
                }
                // DHCP's answers to this machine's client.
                if from.is_ipv4() && remote_port == 67 && port == 68 {
                    return true;
                }
                self.admit_new(FirewallProtocol::Udp, number, remote, SocketAddr::new(to, port), place, now)
            }
            IpProtocol::Icmp => {
                let Ok(m) = Icmpv4Packet::new_checked(payload) else {
                    return self.refuse(short, place, number, SocketAddr::new(from, 0), 0, "", now);
                };
                match m.msg_type() {
                    Icmpv4Message::EchoRequest => self.ping(number, from, place, now),
                    Icmpv4Message::EchoReply
                    | Icmpv4Message::DstUnreachable
                    | Icmpv4Message::TimeExceeded
                    | Icmpv4Message::ParamProblem => true,
                    // Redirects, router discovery, timestamps.
                    _ => self.refuse(FirewallReason::Invalid, place, number, SocketAddr::new(from, 0), 0, "", now),
                }
            }
            _ => self.refuse(FirewallReason::Invalid, place, number, SocketAddr::new(from, 0), 0, "", now),
        }
    }

    /// Whether a new connection or datagram from `remote` for `local` comes
    /// in.
    fn admit_new(
        &mut self,
        protocol: FirewallProtocol,
        number: u8,
        remote: SocketAddr,
        local: SocketAddr,
        place: &Place,
        now: u64,
    ) -> bool {
        let port = local.port();
        match self.admit(protocol, local, remote.ip(), place) {
            Admit::Yes => {
                if protocol == FirewallProtocol::Tcp && !self.limit(Limit::Connections, remote.ip(), now) {
                    let app = self.app_on(protocol, local);
                    return self.refuse(FirewallReason::RateLimited, place, number, remote, port, &app, now);
                }
                self.stats.allowed += 1;
                true
            }
            Admit::No => {
                let app = self.app_on(protocol, local);
                self.refuse(FirewallReason::NotAllowed, place, number, remote, port, &app, now)
            }
            Admit::Blocked => {
                let app = self.app_on(protocol, local);
                self.refuse(FirewallReason::AppBlocked, place, number, remote, port, &app, now)
            }
            Admit::Closed if self.config.stealth => {
                self.refuse(FirewallReason::Probe, place, number, remote, port, "", now)
            }
            // smoltcp says the port is closed.
            Admit::Closed => true,
        }
    }

    /// The rules about a new connection or datagram from `from` for
    /// `local`.
    fn admit(&self, protocol: FirewallProtocol, local: SocketAddr, from: IpAddr, place: &Place) -> Admit {
        let receiver = self.receiver(protocol, local);
        let port = local.port();
        let rules = &self.config.ports;
        if rules.iter().any(|r| !r.allow && r.covers(protocol, port) && place.within(&r.from, from)) {
            return Admit::No;
        }
        // Nothing reaches an application kept off the network, whatever
        // opens its port.
        if receiver.is_some_and(|r| !self.config.allows_network(&r.app)) {
            return Admit::Blocked;
        }
        if self.config.block_incoming {
            return if receiver.is_some() { Admit::No } else { Admit::Closed };
        }
        if rules.iter().any(|r| r.allow && r.covers(protocol, port) && place.within(&r.from, from)) {
            return Admit::Yes;
        }
        match receiver {
            Some(r) if r.from.as_ref().is_some_and(|s| place.within(s, from)) => Admit::Yes,
            Some(_) => Admit::No,
            None => Admit::Closed,
        }
    }

    /// The application whose socket takes what comes to `local` ("" if
    /// none).
    fn app_on(&self, protocol: FirewallProtocol, local: SocketAddr) -> String {
        self.receiver(protocol, local).map(|r| r.app.clone()).unwrap_or_default()
    }

    /// Whether a ping from `from` is answered.
    fn ping(&mut self, number: u8, from: IpAddr, place: &Place, now: u64) -> bool {
        if !self.config.enabled {
            return true;
        }
        let remote = SocketAddr::new(from, 0);
        if !self.config.ping.as_ref().is_some_and(|s| place.within(s, from)) {
            return self.refuse(FirewallReason::Ping, place, number, remote, 0, "", now);
        }
        if !self.limit(Limit::Pings, from, now) {
            return self.refuse(FirewallReason::RateLimited, place, number, remote, 0, "", now);
        }
        true
    }

    /// Whether the rates of `kind` let one more from `from` through.
    fn limit(&mut self, kind: Limit, from: IpAddr, now: u64) -> bool {
        let (one, all) = match kind {
            Limit::Connections => (CONNECTIONS_FROM_ONE, CONNECTIONS_FROM_ALL),
            Limit::Pings => (PINGS_FROM_ONE, PINGS_FROM_ALL),
        };
        if !self.sources.contains_key(&(kind, from)) && self.sources.len() >= MAX_SOURCES {
            self.sources.pop_first();
        }
        let mine = self.sources.entry((kind, from)).or_insert(Bucket::full(one, now));
        if !mine.take(one, now) {
            return false;
        }
        self.all[kind as usize].get_or_insert(Bucket::full(all, now)).take(all, now)
    }

    /// Counts what was turned away, and logs it: false, for the caller to
    /// return.
    #[allow(clippy::too_many_arguments)]
    fn refuse(
        &mut self,
        reason: FirewallReason,
        place: &Place,
        protocol: u8,
        remote: SocketAddr,
        port: u16,
        app: &str,
        now: u64,
    ) -> bool {
        self.record(reason, place.name, protocol, remote, port, app, now);
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn record(
        &mut self,
        reason: FirewallReason,
        interface: &str,
        protocol: u8,
        remote: SocketAddr,
        port: u16,
        app: &str,
        now: u64,
    ) {
        let s = &mut self.stats;
        match reason {
            FirewallReason::NotAllowed => s.not_allowed += 1,
            FirewallReason::Probe => s.probes += 1,
            FirewallReason::Ping => s.pings += 1,
            FirewallReason::Invalid => s.invalid += 1,
            FirewallReason::RateLimited => s.rate_limited += 1,
            FirewallReason::Fragment => s.fragments += 1,
            FirewallReason::AppBlocked => s.app_blocked += 1,
        }
        if !self.config.log {
            return;
        }
        // A scan's probes, a flood's packets, count into one entry.
        let same = |e: &FirewallEvent| {
            e.reason == reason
                && e.interface == interface
                && e.protocol == protocol
                && e.remote.ip() == remote.ip()
                && (reason == FirewallReason::Probe || e.port == port)
                && e.app == app
        };
        let recent = |e: &&mut LogEntry| now.saturating_sub(e.at_us) < FOLD_US && same(&e.event);
        if let Some(e) = self.log.iter_mut().rev().take(FOLD_BACK).find(recent) {
            e.at_us = now;
            e.event.count = e.event.count.saturating_add(1);
            e.event.port = port;
            return;
        }
        if self.log.len() >= LOG_LEN {
            self.log.pop_front();
        }
        let event = FirewallEvent {
            at: 0,
            reason,
            interface: String::from(interface),
            protocol,
            remote,
            port,
            app: String::from(app),
            count: 1,
        };
        self.log.push_back(LogEntry { at_us: now, event });
    }

    /// Whether a frame an interface sends goes out; what it says of
    /// conversations is remembered either way.
    pub(crate) fn outbound(&mut self, frame: &[u8], medium: Medium, now: u64) -> bool {
        let ip = match medium {
            Medium::Ethernet => match frame.get(12..14).map(|b| u16::from_be_bytes([b[0], b[1]])) {
                Some(ETHERTYPE_IPV4 | ETHERTYPE_IPV6) => &frame[ETHERNET_HEADER..],
                _ => return true,
            },
            _ => frame,
        };
        let (protocol, payload, dst, piece) = match ip.first().map(|b| b >> 4) {
            Some(4) => {
                let Ok(p) = Ipv4Packet::new_checked(ip) else { return true };
                if p.frag_offset() != 0 {
                    return true;
                }
                (p.next_header(), p.payload(), IpAddr::V4(p.dst_addr()), p.more_frags())
            }
            Some(6) => {
                let Ok(p) = Ipv6Packet::new_checked(ip) else { return true };
                // smoltcp adds a hop-by-hop header to listener reports alone.
                let (mut next, mut rest) = (p.next_header(), p.payload());
                while next == IpProtocol::HopByHop {
                    let Some(len) = rest.get(1).map(|&l| (usize::from(l) + 1) * 8).filter(|&l| l <= rest.len()) else {
                        return true;
                    };
                    next = IpProtocol::from(rest[0]);
                    rest = &rest[len..];
                }
                (next, rest, IpAddr::V6(p.dst_addr()), false)
            }
            _ => return true,
        };
        let stealth = self.config.enabled && self.config.stealth;
        match protocol {
            IpProtocol::Tcp => {
                let Ok(t) = TcpPacket::new_checked(payload) else { return true };
                let flow = Flow { port: t.src_port(), remote: dst, remote_port: t.dst_port() };
                if t.rst() {
                    // A reset for a connection this machine sent nothing on
                    // answers a probe.
                    return !stealth || self.tcp.get(&flow).is_some_and(|&seen| now.saturating_sub(seen) < TCP_IDLE_US);
                }
                remember(&mut self.tcp, flow, now);
                true
            }
            IpProtocol::Udp => {
                if let Some((port, remote_port)) = udp_ports(payload, piece) {
                    remember(&mut self.udp, Flow { port, remote: dst, remote_port }, now);
                }
                true
            }
            // "Protocol unreachable" and "port unreachable".
            IpProtocol::Icmp => {
                !(stealth
                    && Icmpv4Packet::new_checked(payload)
                        .is_ok_and(|m| m.msg_type() == Icmpv4Message::DstUnreachable && matches!(m.msg_code(), 2 | 3)))
            }
            // "Port unreachable", and "unrecognized next header".
            IpProtocol::Icmpv6 => {
                !(stealth
                    && Icmpv6Packet::new_checked(payload).is_ok_and(|m| {
                        m.msg_type() == Icmpv6Message::DstUnreachable && m.msg_code() == 4
                            || m.msg_type() == Icmpv6Message::ParamProblem && m.msg_code() == 1
                    }))
            }
            _ => true,
        }
    }
}

/// The ports a UDP datagram goes from and to, if its header is whole and the
/// datagram as long as that says. Its first `piece`, of one sent in several,
/// is shorter: the length is the whole datagram's.
fn udp_ports(datagram: &[u8], piece: bool) -> Option<(u16, u16)> {
    let u = match UdpPacket::new_checked(datagram) {
        Ok(u) => u,
        Err(_) if piece && datagram.len() >= UDP_HEADER_LEN => UdpPacket::new_unchecked(datagram),
        Err(_) => return None,
    };
    Some((u.src_port(), u.dst_port()))
}

/// Notes a conversation seen now (the one seen longest ago making room, if
/// need be).
fn remember(flows: &mut BTreeMap<Flow, u64>, flow: Flow, now: u64) {
    if let Some(seen) = flows.get_mut(&flow) {
        *seen = now;
        return;
    }
    if flows.len() >= MAX_FLOWS
        && let Some(oldest) = flows.iter().min_by_key(|(_, seen)| **seen).map(|(f, _)| *f)
    {
        flows.remove(&oldest);
    }
    flows.insert(flow, now);
}

impl Stack {
    /// The firewall's settings.
    pub fn firewall_config(&self) -> &FirewallConfig {
        self.firewall.config()
    }

    /// Applies the firewall's settings (which the caller has checked:
    /// `FirewallConfig::check`).
    pub fn set_firewall(&mut self, config: FirewallConfig) {
        self.firewall.set_config(config);
    }

    /// Where socket `id`, a listener or a UDP socket of application `app`,
    /// takes what other machines start from (`None`, as until this says:
    /// nowhere).
    pub fn set_exposure(&mut self, id: SockId, from: Option<Scope>, app: &str) {
        self.firewall.set_exposure(id, from, app);
    }

    /// What the firewall turned away lately, oldest first, each with when
    /// it last happened (the stack's clock).
    pub fn firewall_log(&self) -> impl Iterator<Item = &LogEntry> {
        self.firewall.log()
    }

    /// The firewall's counts.
    pub fn firewall_stats(&self) -> FirewallStats {
        self.firewall.stats()
    }

    /// Application `app`, kept off the network, reached for `remote` with
    /// IP protocol `protocol`.
    pub fn note_app_blocked(&mut self, protocol: u8, remote: SocketAddr, app: &str) {
        let now = self.now_us;
        self.firewall.note_app_blocked(protocol, remote, app, now);
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/services/network/stack/firewall/tests.rs"]
mod tests;
