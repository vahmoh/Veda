// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::net`.

use super::*;
use alloc::string::ToString;
use alloc::vec;
use ipc::{Decode, Decoder, Encode, Encoder};

fn roundtrip<T: Encode + Decode>(v: T) -> T {
    let mut e = Encoder::new();
    v.encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let out = T::decode(&mut d).unwrap();
    d.finish().unwrap();
    out
}

#[test]
fn socket_messages_round_trip() {
    let dest: SocketAddr = "10.0.2.3:53".parse().unwrap();
    let r = roundtrip(SocketRequest::SendTo { dest, data: Bytes(vec![1, 2, 3]) });
    assert!(matches!(&r, SocketRequest::SendTo { dest: to, data } if *to == dest && data.0 == [1, 2, 3]), "{r:?}");
    let e = SocketEvent::EchoReply { from: "1.1.1.1".parse().unwrap(), seq: 7, size: 56, rtt_us: 12_345 };
    let mut enc = Encoder::new();
    e.encode(&mut enc);
    let mut d = Decoder::new(&enc.bytes, Vec::new());
    assert!(matches!(
        SocketEvent::decode(&mut d).unwrap(),
        SocketEvent::EchoReply { seq: 7, size: 56, rtt_us: 12_345, .. }
    ));
    let f = ResolveResult::Found {
        addresses: vec!["2001:db8::1".parse().unwrap(), "192.0.2.1".parse().unwrap()],
        ttl_s: 300,
        canonical: "example.com".into(),
    };
    assert_eq!(roundtrip(f.clone()), f);
}

fn rules() -> FirewallConfig {
    FirewallConfig {
        enabled: true,
        block_incoming: false,
        stealth: false,
        ping: Some(Scope::LocalNetwork {}),
        log: true,
        incoming: vec![
            AppRule { app: "music".to_string(), from: Some(Scope::LocalNetwork {}) },
            AppRule {
                app: "terminal".to_string(),
                from: Some(Scope::Prefix { address: "2001:db8::".parse().unwrap(), len: 32 }),
            },
            AppRule { app: "photos".to_string(), from: None },
        ],
        blocked: vec!["videos".to_string()],
        ports: vec![PortRule {
            protocol: FirewallProtocol::Tcp,
            first: 8000,
            last: 8080,
            from: Scope::Anywhere {},
            allow: true,
        }],
    }
}

#[test]
fn firewall_settings_round_trip_and_are_checked() {
    let c = rules();
    assert_eq!(roundtrip(c.clone()), c);
    assert_eq!(c.check(), Ok(()));
    let e = FirewallEvent {
        at: 1_790_000_000,
        reason: FirewallReason::Probe,
        interface: "eth0".to_string(),
        protocol: 6,
        remote: "198.51.100.7:40000".parse().unwrap(),
        port: 22,
        app: String::new(),
        count: 3,
    };
    assert_eq!(roundtrip(e.clone()), e);
    let bad = |f: &dyn Fn(&mut FirewallConfig)| {
        let mut c = rules();
        f(&mut c);
        c.check()
    };
    assert_eq!(bad(&|c| c.blocked.push(String::new())), Err(NetError::InvalidArgument));
    assert_eq!(bad(&|c| c.blocked.push("a\nb".to_string())), Err(NetError::InvalidArgument));
    assert_eq!(bad(&|c| c.blocked.push("x".repeat(MAX_APP_NAME + 1))), Err(NetError::InvalidArgument));
    assert_eq!(bad(&|c| c.ports[0].first = 0), Err(NetError::InvalidArgument));
    assert_eq!(bad(&|c| c.ports[0].last = 7999), Err(NetError::InvalidArgument));
    assert_eq!(
        bad(&|c| c.ping = Some(Scope::Prefix { address: "10.0.0.0".parse().unwrap(), len: 33 })),
        Err(NetError::InvalidArgument)
    );
    assert_eq!(bad(&|c| c.blocked = vec!["x".to_string(); MAX_FIREWALL_RULES + 1]), Err(NetError::InvalidArgument));
    assert_eq!(
        bad(&|c| c.incoming[1].from = Some(Scope::Prefix { address: "2001:db8::".parse().unwrap(), len: 129 })),
        Err(NetError::InvalidArgument)
    );
    let q = FirewallQuestion { app: "terminal".to_string(), protocol: FirewallProtocol::Udp, port: 5353, at: 7 };
    assert_eq!(roundtrip(q.clone()), q);
    let asked = FirewallNotice::Asked { question: q };
    assert_eq!(roundtrip(asked.clone()), asked);
    let settled = FirewallNotice::Settled { app: "terminal".to_string() };
    assert_eq!(roundtrip(settled.clone()), settled);
}

#[test]
fn the_default_firewall_lets_nothing_in_and_answers_nothing() {
    let d = FirewallConfig::default();
    assert!(d.enabled && d.stealth && d.log && !d.block_incoming);
    assert_eq!(d.ping, None);
    assert!(d.incoming.is_empty() && d.ports.is_empty() && d.blocked.is_empty());
    assert_eq!(d.incoming_for("music"), None);
    assert!(d.allows_network("music"));
}

#[test]
fn applications_are_let_in_and_kept_out_by_name() {
    let mut c = rules();
    assert_eq!(c.incoming_for("music"), Some(Scope::LocalNetwork {}));
    assert_eq!(c.incoming_for("editor"), None);
    // Not let in, as the user answered.
    assert_eq!(c.incoming_for("photos"), None);
    assert!(!c.allows_network("videos") && c.allows_network("music"));
    // Kept off the network: nothing comes in for it either.
    c.blocked.push("music".to_string());
    assert_eq!(c.incoming_for("music"), None);
    // The firewall off keeps no one off.
    c.enabled = false;
    assert!(c.allows_network("videos"));
    let r = &c.ports[0];
    assert!(r.covers(FirewallProtocol::Tcp, 8000) && r.covers(FirewallProtocol::Tcp, 8080));
    assert!(!r.covers(FirewallProtocol::Tcp, 8081) && !r.covers(FirewallProtocol::Udp, 8000));
}

#[test]
fn the_user_is_asked_only_about_applications_the_settings_say_nothing_of() {
    let mut c = rules();
    // A rule either way, or kept off the network: decided.
    for app in ["music", "terminal", "photos", "videos"] {
        assert!(!c.undecided(app), "{app}");
    }
    assert!(c.undecided("editor"));
    // Nothing comes in whatever the answer: no question.
    c.block_incoming = true;
    assert!(!c.undecided("editor"));
    c.block_incoming = false;
    c.enabled = false;
    assert!(!c.undecided("editor"));
}

#[test]
fn scopes_read_and_print() {
    assert_eq!(Scope::parse("any"), Some(Scope::Anywhere {}));
    assert_eq!(Scope::parse("local"), Some(Scope::LocalNetwork {}));
    let p = Scope::parse("192.0.2.0/24").unwrap();
    assert_eq!(p, Scope::Prefix { address: "192.0.2.0".parse().unwrap(), len: 24 });
    assert_eq!(p.to_string(), "192.0.2.0/24");
    assert_eq!(Scope::parse("2001:db8::1"), Some(Scope::Prefix { address: "2001:db8::1".parse().unwrap(), len: 128 }));
    assert_eq!(Scope::parse("10.0.0.0/33"), None);
    assert_eq!(Scope::parse("somewhere"), None);
    assert_eq!(Scope::LocalNetwork {}.to_string(), "the local network");
}

#[test]
fn events_encode_straight_from_slices() {
    let from: SocketAddr = "[2001:db8::1]:5353".parse().unwrap();
    let payload = vec![7u8; MAX_DATAGRAM];
    let mut e = Encoder::with_header(0, 0, ipc::FLAG_EVENT);
    SocketEvent::encode_datagram(from, &payload, &mut e);
    // The largest datagram, from the longest address, fits a message.
    assert!(e.bytes.len() <= abi::CHANNEL_MAX_BYTES);
    let mut d = Decoder::new(&e.bytes[ipc::HEADER_LEN..], Vec::new());
    match SocketEvent::decode(&mut d).unwrap() {
        SocketEvent::Datagram { from: f, data } => assert_eq!((f, data.0), (from, payload.clone())),
        other => panic!("{other:?}"),
    }
    let mut e = Encoder::new();
    SocketEvent::encode_data(b"hello", &mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    assert!(matches!(SocketEvent::decode(&mut d).unwrap(), SocketEvent::Data { data } if data.0 == b"hello"));
    // And a request to send the largest datagram fits too.
    let mut e = Encoder::with_header(0, 0, ipc::FLAG_EVENT);
    SocketRequest::SendTo { dest: from, data: Bytes(payload.clone()) }.encode(&mut e);
    assert!(e.bytes.len() <= abi::CHANNEL_MAX_BYTES);
    // Requests encoded from slices are the requests themselves.
    let mut e = Encoder::new();
    SocketRequest::encode_send_to(from, &payload, &mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let r = SocketRequest::decode(&mut d).unwrap();
    assert!(matches!(&r, SocketRequest::SendTo { dest, data } if *dest == from && data.0 == payload), "{r:?}");
    let mut e = Encoder::new();
    SocketRequest::encode_send(b"hello", &mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let r = SocketRequest::decode(&mut d).unwrap();
    assert!(matches!(&r, SocketRequest::Send { data } if data.0 == b"hello"), "{r:?}");
}

#[test]
fn macs_are_formatted() {
    assert_eq!(format_mac(&[2, 0, 0, 0x57, 0x4c, 1]), "02:00:00:57:4c:01");
}

#[test]
fn errors_have_descriptions() {
    assert_eq!(NetError::ConnectionRefused.to_string(), "connection refused");
    assert_eq!(roundtrip(NetError::TimeExceeded), NetError::TimeExceeded);
}

#[test]
fn interface_info_round_trips() {
    let info = InterfaceInfo {
        name: "wlan0".into(),
        kind: InterfaceKind::Wireless,
        mac: [2, 0, 0, 0x57, 0x4c, 1],
        mtu: 1500,
        link_up: true,
        driver: "wlan".into(),
        config: IpConfig::Dhcp {},
        addresses: vec![AddressInfo {
            address: "10.0.2.15".parse().unwrap(),
            prefix_len: 24,
            origin: AddressOrigin::Dhcp,
            valid_s: 86400,
        }],
        gateways: vec!["10.0.2.2".parse().unwrap()],
        dns: vec!["10.0.2.3".parse().unwrap()],
        dhcp: DhcpInfo { state: DhcpState::Bound, server: Some("10.0.2.2".parse().unwrap()), lease_s: 86400, age_s: 5 },
        metric: 600,
        stats: InterfaceStats::default(),
    };
    assert_eq!(roundtrip(info.clone()), info);
}
