// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `network::stack::firewall`.

use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;

use proto::net::{AppRule, PortRule};
use smoltcp::phy::ChecksumCapabilities;
use smoltcp::wire::{Ipv4Cidr, Ipv4Repr, Ipv6Cidr, Ipv6Repr};

use super::*;

const ME: &str = "192.168.1.10";
const NEIGHBOUR: &str = "192.168.1.20";
const STRANGER: &str = "203.0.113.5";

fn addrs() -> [IpCidr; 2] {
    [IpCidr::Ipv4(Ipv4Cidr::new(ME.parse().unwrap(), 24)), IpCidr::Ipv6(Ipv6Cidr::new("fe80::10".parse().unwrap(), 64))]
}

fn on(change: impl FnOnce(&mut FirewallConfig)) -> Firewall {
    let mut fw = Firewall::new();
    let mut c = FirewallConfig::default();
    change(&mut c);
    fw.set_config(c);
    fw
}

/// An IPv4 packet (bare, as the loopback interface's medium has them;
/// `frag`: the offset in bytes and whether more pieces follow).
fn v4(src: &str, dst: &str, protocol: IpProtocol, payload: &[u8], frag: (u16, bool)) -> Vec<u8> {
    let repr = Ipv4Repr {
        src_addr: src.parse().unwrap(),
        dst_addr: dst.parse().unwrap(),
        next_header: protocol,
        payload_len: payload.len(),
        hop_limit: 64,
    };
    let mut buf = vec![0u8; repr.buffer_len() + payload.len()];
    let mut p = Ipv4Packet::new_unchecked(&mut buf);
    repr.emit(&mut p, &ChecksumCapabilities::default());
    p.set_ident(77);
    p.set_frag_offset(frag.0);
    p.set_more_frags(frag.1);
    p.payload_mut().copy_from_slice(payload);
    buf
}

fn v6(src: &str, dst: &str, protocol: IpProtocol, hops: u8, payload: &[u8]) -> Vec<u8> {
    let repr = Ipv6Repr {
        src_addr: src.parse().unwrap(),
        dst_addr: dst.parse().unwrap(),
        next_header: protocol,
        payload_len: payload.len(),
        hop_limit: hops,
    };
    let mut buf = vec![0u8; repr.buffer_len() + payload.len()];
    let mut p = Ipv6Packet::new_unchecked(&mut buf);
    repr.emit(&mut p);
    p.payload_mut().copy_from_slice(payload);
    buf
}

/// A TCP header: `flags` are FIN 1, SYN 2, RST 4, PSH 8, ACK 16, URG 32.
fn tcp(src_port: u16, dst_port: u16, flags: u8) -> Vec<u8> {
    let mut h = vec![0u8; 20];
    h[0..2].copy_from_slice(&src_port.to_be_bytes());
    h[2..4].copy_from_slice(&dst_port.to_be_bytes());
    h[12] = 5 << 4;
    h[13] = flags;
    h
}

const SYN: u8 = 2;
const ACK: u8 = 16;

fn udp(src_port: u16, dst_port: u16) -> Vec<u8> {
    let mut h = vec![0u8; 12];
    h[0..2].copy_from_slice(&src_port.to_be_bytes());
    h[2..4].copy_from_slice(&dst_port.to_be_bytes());
    h[4..6].copy_from_slice(&12u16.to_be_bytes());
    h
}

fn icmp(kind: u8, code: u8) -> Vec<u8> {
    vec![kind, code, 0, 0, 0, 1, 0, 1]
}

fn syn_from(src: &str, port: u16) -> Vec<u8> {
    v4(src, ME, IpProtocol::Tcp, &tcp(40000, port, SYN), (0, false))
}

fn comes_in(fw: &mut Firewall, packet: &[u8], now: u64) -> bool {
    let a = addrs();
    fw.inbound(packet, Medium::Ip, &Place { name: "eth0", addrs: &a }, now)
}

fn goes_out(fw: &mut Firewall, packet: &[u8], now: u64) -> bool {
    fw.outbound(packet, Medium::Ip, now)
}

#[test]
fn off_it_drops_only_what_no_host_sends() {
    let mut fw = Firewall::new();
    assert!(comes_in(&mut fw, &syn_from(STRANGER, 22), 0));
    assert!(comes_in(&mut fw, &v4(STRANGER, ME, IpProtocol::Icmp, &icmp(8, 0), (0, false)), 0));
    // This machine's own address, loopback, multicast: forged.
    for src in [ME, "127.0.0.1", "224.0.0.9", "0.0.0.0", "255.255.255.255"] {
        assert!(!comes_in(&mut fw, &syn_from(src, 22), 0), "{src}");
    }
    assert!(!comes_in(&mut fw, &v4(STRANGER, "127.0.0.1", IpProtocol::Udp, &udp(1, 2), (0, false)), 0));
    // SYN with FIN; nothing at all; FIN alone (a scan's probes).
    for flags in [SYN | 1, 0, 1, 1 | 8 | 32] {
        assert!(!comes_in(&mut fw, &v4(STRANGER, ME, IpProtocol::Tcp, &tcp(1, 22, flags), (0, false)), 0));
    }
    assert_eq!(fw.stats().invalid, 10);
    // ICMP redirects.
    assert!(!comes_in(&mut fw, &v4(NEIGHBOUR, ME, IpProtocol::Icmp, &icmp(5, 1), (0, false)), 0));
}

#[test]
fn new_connections_need_a_rule_or_an_open_socket() {
    let mut fw = on(|_| {});
    fw.add_receiver(1, FirewallProtocol::Tcp, 22, Binding::Any);
    // A listener open to nobody yet.
    assert!(!comes_in(&mut fw, &syn_from(NEIGHBOUR, 22), 0));
    assert_eq!(fw.log().last().map(|e| e.event.reason), Some(FirewallReason::NotAllowed));
    fw.set_exposure(1, Some(Scope::LocalNetwork {}), "terminal");
    assert!(comes_in(&mut fw, &syn_from(NEIGHBOUR, 22), 0));
    assert!(!comes_in(&mut fw, &syn_from(STRANGER, 22), 0));
    assert_eq!(fw.log().last().map(|e| e.event.app.as_str()), Some("terminal"));
    // What a connection sends after its SYN is smoltcp's to take.
    assert!(comes_in(&mut fw, &v4(STRANGER, ME, IpProtocol::Tcp, &tcp(40000, 22, ACK), (0, false)), 0));
    // A port rule opens a port to where it says, whatever uses it.
    let mut fw = on(|c| {
        c.ports.push(PortRule {
            protocol: FirewallProtocol::Tcp,
            first: 8000,
            last: 8100,
            from: Scope::Prefix { address: "203.0.113.0".parse().unwrap(), len: 24 },
            allow: true,
        })
    });
    assert!(comes_in(&mut fw, &syn_from(STRANGER, 8080), 0));
    assert!(!comes_in(&mut fw, &syn_from(NEIGHBOUR, 8080), 0));
    // But not to an application kept off the network, nor are its
    // datagrams let in.
    let mut fw = on(|c| {
        c.blocked.push("videos".into());
        c.ports.push(PortRule {
            protocol: FirewallProtocol::Tcp,
            first: 8080,
            last: 8080,
            from: Scope::Anywhere {},
            allow: true,
        });
        c.ports.push(PortRule {
            protocol: FirewallProtocol::Udp,
            first: 5353,
            last: 5353,
            from: Scope::Anywhere {},
            allow: true,
        });
    });
    fw.add_receiver(1, FirewallProtocol::Tcp, 8080, Binding::Any);
    fw.set_exposure(1, None, "videos");
    fw.add_receiver(2, FirewallProtocol::Udp, 5353, Binding::Any);
    fw.set_exposure(2, None, "videos");
    assert!(!comes_in(&mut fw, &syn_from(STRANGER, 8080), 0));
    let last = fw.log().last().map(|e| (e.event.reason, e.event.app.clone(), e.event.port));
    assert_eq!(last, Some((FirewallReason::AppBlocked, "videos".into(), 8080)));
    assert!(!comes_in(&mut fw, &v4(NEIGHBOUR, ME, IpProtocol::Udp, &udp(5353, 5353), (0, false)), 0));
    assert_eq!(fw.stats().app_blocked, 2);
    // Once let back on, the rule opens its port again.
    fw.set_config(FirewallConfig { blocked: Vec::new(), ..fw.config.clone() });
    assert!(comes_in(&mut fw, &syn_from(STRANGER, 8080), 0));
    // One that closes a port wins over the socket's own rule.
    let mut fw = on(|c| {
        c.ports.push(PortRule {
            protocol: FirewallProtocol::Tcp,
            first: 22,
            last: 22,
            from: Scope::Anywhere {},
            allow: false,
        })
    });
    fw.add_receiver(1, FirewallProtocol::Tcp, 22, Binding::Any);
    fw.set_exposure(1, Some(Scope::Anywhere {}), "terminal");
    assert!(!comes_in(&mut fw, &syn_from(NEIGHBOUR, 22), 0));
    // Blocking everything incoming sets every rule aside.
    let mut fw = on(|c| c.block_incoming = true);
    fw.add_receiver(1, FirewallProtocol::Tcp, 22, Binding::Any);
    fw.set_exposure(1, Some(Scope::Anywhere {}), "terminal");
    assert!(!comes_in(&mut fw, &syn_from(NEIGHBOUR, 22), 0));
    // A socket that is gone is a closed port.
    let mut fw = on(|c| c.stealth = false);
    fw.add_receiver(1, FirewallProtocol::Tcp, 22, Binding::Any);
    fw.remove_receiver(1);
    assert!(comes_in(&mut fw, &syn_from(NEIGHBOUR, 22), 0));
}

#[test]
fn sockets_on_one_port_are_judged_by_their_addresses() {
    // A port's IPv4 socket and IPv6-only one, of two applications.
    let mut fw = on(|c| c.stealth = false);
    fw.add_receiver(1, FirewallProtocol::Tcp, 8080, Binding::AnyV4);
    fw.set_exposure(1, Some(Scope::Anywhere {}), "web");
    fw.add_receiver(2, FirewallProtocol::Tcp, 8080, Binding::AnyV6);
    fw.set_exposure(2, None, "chat");
    let syn6 = v6("fe80::20", "fe80::10", IpProtocol::Tcp, 64, &tcp(40000, 8080, SYN));
    assert!(comes_in(&mut fw, &syn_from(STRANGER, 8080), 0));
    assert!(!comes_in(&mut fw, &syn6, 0));
    assert_eq!(fw.log().last().map(|e| e.event.app.as_str()), Some("chat"));
    // The one that is gone leaves its addresses closed, the other's
    // judged by it still.
    fw.remove_receiver(1);
    assert!(comes_in(&mut fw, &syn_from(STRANGER, 8080), 0));
    assert!(!comes_in(&mut fw, &syn6, 0));
    fw.set_exposure(2, Some(Scope::LocalNetwork {}), "chat");
    assert!(comes_in(&mut fw, &syn6, 0));
    // A socket bound to one address: what comes to others is not its.
    fw.add_receiver(3, FirewallProtocol::Udp, 5353, Binding::Addr(ME.parse().unwrap()));
    let to = |dst: &str| v4(NEIGHBOUR, dst, IpProtocol::Udp, &udp(5353, 5353), (0, false));
    assert!(!comes_in(&mut fw, &to(ME), 0));
    assert!(comes_in(&mut fw, &to("192.168.1.255"), 0));
}

#[test]
fn stealth_answers_no_probe() {
    // A closed port: smoltcp's reset would answer, and goes out unless
    // in stealth mode.
    let mut open = on(|c| c.stealth = false);
    assert!(comes_in(&mut open, &syn_from(STRANGER, 23), 0));
    let reset = v4(ME, STRANGER, IpProtocol::Tcp, &tcp(23, 40000, 4 | ACK), (0, false));
    assert!(goes_out(&mut open, &reset, 0));
    let mut fw = on(|_| {});
    assert!(!comes_in(&mut fw, &syn_from(STRANGER, 23), 0));
    assert_eq!(fw.stats().probes, 1);
    assert!(!goes_out(&mut fw, &reset, 0));
    // A connection this machine sent on is reset when it must be.
    let out = v4(ME, STRANGER, IpProtocol::Tcp, &tcp(23, 40000, ACK), (0, false));
    assert!(goes_out(&mut fw, &out, 0));
    assert!(goes_out(&mut fw, &reset, 10));
    // "Port unreachable" stays in too.
    let unreachable = v4(ME, STRANGER, IpProtocol::Icmp, &icmp(3, 3), (0, false));
    assert!(!goes_out(&mut fw, &unreachable, 0));
    assert!(goes_out(&mut open, &unreachable, 0));
}

#[test]
fn replies_come_in_and_others_do_not() {
    let mut fw = on(|_| {});
    let query = v4(ME, "198.51.100.53", IpProtocol::Udp, &udp(50000, 53), (0, false));
    assert!(goes_out(&mut fw, &query, 0));
    let answer = v4("198.51.100.53", ME, IpProtocol::Udp, &udp(53, 50000), (0, false));
    assert!(comes_in(&mut fw, &answer, 1_000_000));
    // From elsewhere, to the same port: not a reply.
    let other = v4("198.51.100.54", ME, IpProtocol::Udp, &udp(53, 50000), (0, false));
    assert!(!comes_in(&mut fw, &other, 1_000_000));
    // Forgotten after three minutes without a datagram.
    assert!(comes_in(&mut fw, &answer, 1_000_000 + UDP_IDLE_US - 1));
    assert!(!comes_in(&mut fw, &answer, 1_000_000 + 2 * UDP_IDLE_US));
    // DHCP's answers.
    assert!(comes_in(&mut fw, &v4(NEIGHBOUR, "255.255.255.255", IpProtocol::Udp, &udp(67, 68), (0, false)), 0));
    // A UDP socket open to the local network.
    fw.add_receiver(2, FirewallProtocol::Udp, 5353, Binding::Any);
    fw.set_exposure(2, Some(Scope::LocalNetwork {}), "music");
    assert!(comes_in(&mut fw, &v4(NEIGHBOUR, ME, IpProtocol::Udp, &udp(5353, 5353), (0, false)), 0));
    assert!(!comes_in(&mut fw, &v4(STRANGER, ME, IpProtocol::Udp, &udp(5353, 5353), (0, false)), 0));
}

#[test]
fn pings_are_answered_from_where_the_settings_say() {
    let echo = |src| v4(src, ME, IpProtocol::Icmp, &icmp(8, 0), (0, false));
    let mut fw = on(|_| {});
    assert!(!comes_in(&mut fw, &echo(NEIGHBOUR), 0));
    assert_eq!(fw.stats().pings, 1);
    let mut fw = on(|c| c.ping = Some(Scope::LocalNetwork {}));
    assert!(comes_in(&mut fw, &echo(NEIGHBOUR), 0));
    assert!(!comes_in(&mut fw, &echo(STRANGER), 0));
    // A burst, then one a second.
    for _ in 1..PINGS_FROM_ONE.burst {
        assert!(comes_in(&mut fw, &echo(NEIGHBOUR), 0));
    }
    assert!(!comes_in(&mut fw, &echo(NEIGHBOUR), 0));
    assert_eq!(fw.stats().rate_limited, 1);
    assert!(comes_in(&mut fw, &echo(NEIGHBOUR), 1_000_000));
    // Replies to this machine's pings, and the errors about its
    // packets, always come in.
    let mut fw = on(|_| {});
    for (kind, code) in [(0, 0), (3, 4), (11, 0)] {
        assert!(comes_in(&mut fw, &v4(STRANGER, ME, IpProtocol::Icmp, &icmp(kind, code), (0, false)), 0));
    }
}

#[test]
fn a_flood_of_connections_is_held_back() {
    let mut fw = on(|_| {});
    fw.add_receiver(1, FirewallProtocol::Tcp, 80, Binding::Any);
    fw.set_exposure(1, Some(Scope::Anywhere {}), "web");
    let mut let_in = 0;
    for _ in 0..100 {
        let_in += comes_in(&mut fw, &syn_from(STRANGER, 80), 0) as u64;
    }
    assert_eq!(let_in, CONNECTIONS_FROM_ONE.burst);
    // The log counts a flood from one address into one entry.
    let floods = fw.log().filter(|e| e.event.reason == FirewallReason::RateLimited);
    assert_eq!(floods.map(|e| e.event.count).collect::<Vec<_>>(), vec![80]);
    // Another address is not held back by that one.
    assert!(comes_in(&mut fw, &syn_from(NEIGHBOUR, 80), 0));
    // All of them together are, past the burst.
    let mut all = 0;
    for i in 0..2000u32 {
        let src = Ipv4Addr::from(0x0a00_0000 + i).to_string();
        all += comes_in(&mut fw, &syn_from(&src, 80), 0) as u64;
    }
    assert!(all < CONNECTIONS_FROM_ALL.burst, "{all}");
}

#[test]
fn fragments_follow_their_first_piece() {
    let mut fw = on(|_| {});
    fw.add_receiver(1, FirewallProtocol::Udp, 9000, Binding::Any);
    fw.set_exposure(1, Some(Scope::Anywhere {}), "game");
    let first = v4(STRANGER, ME, IpProtocol::Udp, &udp(9000, 9000), (0, true));
    let later = v4(STRANGER, ME, IpProtocol::Udp, &[0; 16], (16, false));
    // A later piece before any first: turned away.
    assert!(!comes_in(&mut fw, &later, 0));
    assert!(comes_in(&mut fw, &first, 0));
    assert!(comes_in(&mut fw, &later, 1_000_000));
    assert!(!comes_in(&mut fw, &later, FRAGMENT_US + 1));
    // A first piece too short for its TCP header, and one that would
    // rewrite it.
    let short = v4(STRANGER, ME, IpProtocol::Tcp, &tcp(40000, 22, SYN)[..8], (0, true));
    assert!(!comes_in(&mut fw, &short, 0));
    let mut fw = on(|c| c.stealth = false);
    assert!(comes_in(&mut fw, &v4(STRANGER, ME, IpProtocol::Tcp, &tcp(40000, 22, SYN), (0, true)), 0));
    assert!(!comes_in(&mut fw, &v4(STRANGER, ME, IpProtocol::Tcp, &[0; 16], (8, false)), 0));
    assert_eq!(fw.stats().fragments, 1);
}

#[test]
fn ipv6_neighbour_discovery_comes_from_the_link_alone() {
    let mut fw = on(|_| {});
    // A message as long as a neighbour solicitation's (its header and
    // target address).
    let nd = |kind: u8| {
        let mut m = icmp(kind, 0);
        m.resize(24, 0);
        m
    };
    // Neighbour solicitations and advertisements, router
    // advertisements: from the link (a hop limit of 255).
    for kind in [134, 135, 136] {
        assert!(comes_in(&mut fw, &v6("fe80::1", "fe80::10", IpProtocol::Icmpv6, 255, &nd(kind)), 0));
        assert!(!comes_in(&mut fw, &v6("fe80::1", "fe80::10", IpProtocol::Icmpv6, 64, &nd(kind)), 0));
    }
    // Duplicate address detection, from no address.
    assert!(comes_in(&mut fw, &v6("::", "ff02::1:ff00:10", IpProtocol::Icmpv6, 255, &nd(135)), 0));
    assert!(!comes_in(&mut fw, &v6("::", "fe80::10", IpProtocol::Udp, 64, &udp(1, 2)), 0));
    // Redirects and router solicitations are not for this machine.
    assert!(!comes_in(&mut fw, &v6("fe80::1", "fe80::10", IpProtocol::Icmpv6, 255, &nd(137)), 0));
    assert!(!comes_in(&mut fw, &v6("fe80::1", "fe80::10", IpProtocol::Icmpv6, 255, &nd(133)), 0));
    // Packet too big: what TCP needs to find the path's size.
    assert!(comes_in(&mut fw, &v6("2001:db8::1", "fe80::10", IpProtocol::Icmpv6, 64, &nd(2)), 0));
    // The type 0 routing header, and fragments.
    let mut routed = vec![u8::from(IpProtocol::Udp), 0, 0, 1, 0, 0, 0, 0];
    routed.extend(udp(1, 2));
    assert!(!comes_in(&mut fw, &v6("2001:db8::1", "fe80::10", IpProtocol::Ipv6Route, 64, &routed), 0));
    let mut piece = vec![u8::from(IpProtocol::Udp), 0, 0, 1, 0, 0, 0, 7];
    piece.extend(udp(1, 2));
    assert!(!comes_in(&mut fw, &v6("2001:db8::1", "fe80::10", IpProtocol::Ipv6Frag, 64, &piece), 0));
    // A link-local neighbour is on the local network.
    fw.add_receiver(1, FirewallProtocol::Tcp, 22, Binding::Any);
    fw.set_exposure(1, Some(Scope::LocalNetwork {}), "terminal");
    let syn = tcp(40000, 22, SYN);
    assert!(comes_in(&mut fw, &v6("fe80::1", "fe80::10", IpProtocol::Tcp, 64, &syn), 0));
    assert!(!comes_in(&mut fw, &v6("2001:db8::1", "fe80::10", IpProtocol::Tcp, 64, &syn), 0));
}

#[test]
fn the_log_folds_repeats_and_keeps_the_latest() {
    let mut fw = on(|_| {});
    // A scan: probes of many ports, one entry.
    for port in 1..=50 {
        assert!(!comes_in(&mut fw, &syn_from(STRANGER, port), port as u64 * 1000));
    }
    let entries: Vec<_> = fw.log().collect();
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].event.count, entries[0].event.reason), (50, FirewallReason::Probe));
    assert_eq!(entries[0].event.interface, "eth0");
    // A second later, a new entry.
    assert!(!comes_in(&mut fw, &syn_from(STRANGER, 1), 3_000_000));
    assert_eq!(fw.log().count(), 2);
    // No more than LOG_LEN entries; the oldest go first.
    for i in 0..LOG_LEN as u32 + 10 {
        let src = Ipv4Addr::from(0x0a00_0000 + i).to_string();
        comes_in(&mut fw, &syn_from(&src, 1), 4_000_000);
    }
    assert_eq!(fw.log().count(), LOG_LEN);
    assert_eq!(fw.stats().probes, 50 + 1 + LOG_LEN as u64 + 10);
    // Without the log, still counted.
    let mut quiet = on(|c| c.log = false);
    assert!(!comes_in(&mut quiet, &syn_from(STRANGER, 1), 0));
    assert_eq!((quiet.log().count(), quiet.stats().probes), (0, 1));
    // What the network service turns away is logged too.
    quiet.set_config(FirewallConfig::default());
    quiet.note_app_blocked(6, "198.51.100.1:443".parse().unwrap(), "videos", 0);
    let e = &quiet.log().last().unwrap().event;
    assert_eq!((e.reason, e.app.as_str(), e.interface.as_str()), (FirewallReason::AppBlocked, "videos", ""));
}

#[test]
fn rules_name_applications_as_the_system_does() {
    // The settings say which applications are let in; the network
    // service turns that into each socket's exposure.
    let c = FirewallConfig {
        incoming: vec![
            AppRule { app: "music".to_string(), from: Some(Scope::LocalNetwork {}) },
            AppRule { app: "photos".to_string(), from: None },
        ],
        ..FirewallConfig::default()
    };
    let mut fw = on(|x| *x = c.clone());
    fw.add_receiver(1, FirewallProtocol::Tcp, 7000, Binding::Any);
    fw.set_exposure(1, c.incoming_for("music"), "music");
    assert!(comes_in(&mut fw, &syn_from(NEIGHBOUR, 7000), 0));
    fw.add_receiver(2, FirewallProtocol::Tcp, 7001, Binding::Any);
    fw.set_exposure(2, c.incoming_for("editor"), "editor");
    assert!(!comes_in(&mut fw, &syn_from(NEIGHBOUR, 7001), 0));
    // Not let in, as the user answered when asked.
    fw.add_receiver(3, FirewallProtocol::Tcp, 7002, Binding::Any);
    fw.set_exposure(3, c.incoming_for("photos"), "photos");
    assert!(!comes_in(&mut fw, &syn_from(NEIGHBOUR, 7002), 0));
    assert_eq!(fw.log().last().map(|e| e.event.reason), Some(FirewallReason::NotAllowed));
}
