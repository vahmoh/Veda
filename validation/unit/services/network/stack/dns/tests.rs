// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `network::stack::dns`.

use super::*;
use alloc::vec;

/// Builds a response to `query` with the given rcode and records
/// (name, type, ttl, rdata) in the answer section and optional
/// authority records.
pub fn response(
    query: &[u8],
    rcode: u8,
    answers: &[(&str, u16, u32, Vec<u8>)],
    authority: &[(&str, u16, u32, Vec<u8>)],
) -> Vec<u8> {
    // Header + question from the query (without its OPT record).
    let qend = 12 + skip_name(&query[12..]).map(|r| query.len() - 12 - r.len()).unwrap() + 4;
    let mut m = query[..qend].to_vec();
    m[2] = 0x81; // QR, RD
    m[3] = 0x80 | rcode; // RA
    m[6..8].copy_from_slice(&(answers.len() as u16).to_be_bytes());
    m[8..10].copy_from_slice(&(authority.len() as u16).to_be_bytes());
    m[10..12].copy_from_slice(&0u16.to_be_bytes());
    for (name, ty, ttl, data) in answers.iter().chain(authority.iter()) {
        for label in name.split('.') {
            m.push(label.len() as u8);
            m.extend_from_slice(label.as_bytes());
        }
        m.push(0);
        m.extend_from_slice(&ty.to_be_bytes());
        m.extend_from_slice(&1u16.to_be_bytes());
        m.extend_from_slice(&ttl.to_be_bytes());
        m.extend_from_slice(&(data.len() as u16).to_be_bytes());
        m.extend_from_slice(data);
    }
    m
}

pub fn encode_name(name: &str) -> Vec<u8> {
    let mut v = Vec::new();
    for label in name.split('.') {
        v.push(label.len() as u8);
        v.extend_from_slice(label.as_bytes());
    }
    v.push(0);
    v
}

#[test]
fn names_are_validated_and_normalised() {
    assert_eq!(validate_name("Example.COM."), Ok("example.com".into()));
    assert_eq!(validate_name("a-b.c_d.e"), Ok("a-b.c_d.e".into()));
    assert!(validate_name("").is_err());
    assert!(validate_name("bad..name").is_err());
    assert!(validate_name("-lead.example").is_err());
    assert!(validate_name("sp ace.example").is_err());
    assert!(validate_name(&"a".repeat(64)).is_err());
    assert!(validate_name(&["abc"; 70].join(".")).is_err());
}

#[test]
fn query_layout() {
    let q = build_query(0xBEEF, "example.com", TYPE_A);
    assert_eq!(&q[0..2], &[0xBE, 0xEF]);
    assert_eq!(&q[4..6], &[0, 1]);
    assert_eq!(&q[12..25], b"\x07example\x03com\x00");
    assert_eq!(&q[25..29], &[0, 1, 0, 1]);
    // EDNS OPT record at the end.
    assert_eq!(&q[29..32], &[0, 0, 41]);
}

#[test]
fn parses_addresses_and_follows_cnames() {
    let q = build_query(7, "www.example.com", TYPE_A);
    let r = response(
        &q,
        0,
        &[
            ("www.example.com", 5, 300, encode_name("cdn.example.net")),
            ("cdn.example.net", 1, 60, vec![93, 184, 215, 14]),
            ("cdn.example.net", 1, 120, vec![93, 184, 215, 15]),
            // Not the type asked for.
            ("cdn.example.net", 28, 30, "2001:db8::1".parse::<core::net::Ipv6Addr>().unwrap().octets().to_vec()),
            ("unrelated.example", 1, 10, vec![1, 2, 3, 4]),
        ],
        &[],
    );
    let a = parse_response(&r, 7, "www.example.com", TYPE_A).unwrap();
    assert_eq!(
        a,
        Answer::Addresses {
            addrs: vec!["93.184.215.14".parse().unwrap(), "93.184.215.15".parse().unwrap()],
            ttl_s: 60,
            canonical: "cdn.example.net".into(),
        }
    );
}

#[test]
fn rejects_mismatched_answers() {
    let q = build_query(7, "example.com", TYPE_A);
    let r = response(&q, 0, &[("example.com", 1, 60, vec![1, 1, 1, 1])], &[]);
    assert_eq!(parse_response(&r, 8, "example.com", TYPE_A), Err(Reject::Ignore));
    assert_eq!(parse_response(&r, 7, "other.com", TYPE_A), Err(Reject::Ignore));
    assert_eq!(parse_response(&r, 7, "example.com", TYPE_AAAA), Err(Reject::Ignore));
    // A query (QR clear) is not an answer.
    assert_eq!(parse_response(&q, 7, "example.com", TYPE_A), Err(Reject::Ignore));
    // Records for other names are not taken.
    let r2 = response(&q, 0, &[("evil.example", 1, 60, vec![6, 6, 6, 6])], &[]);
    assert_eq!(parse_response(&r2, 7, "example.com", TYPE_A), Ok(Answer::NoData { ttl_s: DEFAULT_NEGATIVE_TTL_S }));
}

#[test]
fn negative_answers_use_the_soa_minimum() {
    let q = build_query(9, "nope.example.com", TYPE_A);
    let mut soa = encode_name("ns.example.com");
    soa.extend(encode_name("admin.example.com"));
    for v in [1u32, 7200, 3600, 1209600, 300] {
        soa.extend_from_slice(&v.to_be_bytes());
    }
    let r = response(&q, 3, &[], &[("example.com", 6, 900, soa)]);
    assert_eq!(parse_response(&r, 9, "nope.example.com", TYPE_A), Ok(Answer::NxDomain { ttl_s: 300 }));
    let servfail = response(&q, 2, &[], &[]);
    assert_eq!(parse_response(&servfail, 9, "nope.example.com", TYPE_A), Err(Reject::ServerFailure));
}

#[test]
fn compression_pointers_and_loops() {
    let q = build_query(1, "a.example", TYPE_A);
    let mut r = response(&q, 0, &[], &[]);
    r[6..8].copy_from_slice(&1u16.to_be_bytes());
    // Answer: name = pointer to the question name (offset 12).
    r.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 30, 0, 4, 10, 0, 0, 1]);
    assert_eq!(
        parse_response(&r, 1, "a.example", TYPE_A),
        Ok(Answer::Addresses { addrs: vec!["10.0.0.1".parse().unwrap()], ttl_s: 30, canonical: "a.example".into() })
    );
    // A self-referencing pointer must not hang or panic.
    let mut bad = response(&q, 0, &[], &[]);
    bad[6..8].copy_from_slice(&1u16.to_be_bytes());
    let at = bad.len() as u8;
    bad.extend_from_slice(&[0xC0, at, 0, 1, 0, 1, 0, 0, 0, 30, 0, 4, 10, 0, 0, 1]);
    assert!(matches!(parse_response(&bad, 1, "a.example", TYPE_A), Ok(Answer::NoData { .. })));
}

#[test]
fn garbage_never_panics() {
    let mut seed = 0x1234_5678u32;
    let q = build_query(5, "fuzz.example", TYPE_A);
    let good = response(&q, 0, &[("fuzz.example", 1, 60, vec![1, 2, 3, 4])], &[]);
    for i in 0..20_000 {
        let mut m = good.clone();
        for _ in 0..(i % 6) + 1 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let pos = seed as usize % m.len();
            m[pos] = (seed >> 8) as u8;
        }
        m.truncate(seed as usize % (m.len() + 1));
        let _ = parse_response(&m, 5, "fuzz.example", TYPE_A);
    }
}
