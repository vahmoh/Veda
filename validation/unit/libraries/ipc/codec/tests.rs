// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ipc::codec`.

use super::*;
use abi::HandleBasicInfo;
use alloc::string::ToString;
use alloc::vec;

crate::message! {
    #[derive(Debug, Clone, PartialEq)]
    pub struct Sample { pub id: u32, pub name: String, pub tags: Vec<String>, pub ratio: f32, pub parent: Option<u64> }
}

crate::enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Color { Red = 1, Green = 2 }
}

crate::union! {
    #[derive(Debug, PartialEq)]
    pub enum Shape {
        1 => Circle { r: f32 },
        2 => Rect { w: u32, h: u32 },
        3 => Empty {},
    }
}

fn roundtrip<T: Encode + Decode>(v: T) -> T {
    let mut e = Encoder::new();
    v.encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let out = T::decode(&mut d).unwrap();
    d.finish().unwrap();
    out
}

#[test]
fn primitives_and_containers() {
    assert_eq!(roundtrip(0xDEAD_BEEFu32), 0xDEAD_BEEF);
    assert_eq!(roundtrip(-5i64), -5);
    assert_eq!(roundtrip(1.5f64), 1.5);
    assert!(roundtrip(true));
    assert_eq!(roundtrip("héllo".to_string()), "héllo");
    assert_eq!(roundtrip(vec![1u16, 2, 3]), vec![1, 2, 3]);
    assert_eq!(roundtrip(Some(7u8)), Some(7));
    assert_eq!(roundtrip::<Result<u32, u8>>(Err(3)), Err(3));
    assert_eq!(roundtrip((1u8, "a".to_string(), 2u64)), (1, "a".to_string(), 2));
    assert_eq!(roundtrip(Bytes(vec![9; 1000])), Bytes(vec![9; 1000]));
}

#[test]
fn network_addresses() {
    use core::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    let v4: IpAddr = Ipv4Addr::new(10, 0, 2, 15).into();
    let v6: IpAddr = "fe80::5054:ff:fe12:3456".parse::<Ipv6Addr>().unwrap().into();
    assert_eq!(roundtrip(v4), v4);
    assert_eq!(roundtrip(v6), v6);
    let s4: SocketAddr = "93.184.215.14:443".parse().unwrap();
    let s6: SocketAddr = "[2001:db8::1]:8080".parse().unwrap();
    assert_eq!(roundtrip(s4), s4);
    assert_eq!(roundtrip(s6), s6);
    let mut d = Decoder::new(&[5, 1, 2, 3, 4], Vec::new());
    assert_eq!(IpAddr::decode(&mut d), Err(DecodeError::BadTag(5)));
    let mut d = Decoder::new(&[6, 1, 2, 3], Vec::new());
    assert_eq!(IpAddr::decode(&mut d), Err(DecodeError::Truncated));
}

#[test]
fn macros() {
    let s = Sample { id: 4, name: "x".into(), tags: vec!["a".into(), "b".into()], ratio: 0.25, parent: Some(9) };
    assert_eq!(roundtrip(s.clone()), s);
    assert_eq!(roundtrip(Color::Green), Color::Green);
    assert_eq!(roundtrip(Shape::Rect { w: 3, h: 4 }), Shape::Rect { w: 3, h: 4 });
    assert_eq!(roundtrip(Shape::Empty {}), Shape::Empty {});
}

#[test]
fn rejects_malformed_input() {
    let mut d = Decoder::new(&[5, 0, 0, 0, b'a'], Vec::new());
    assert_eq!(String::decode(&mut d), Err(DecodeError::TooLarge));
    let mut d = Decoder::new(&[9, 0, 0, 0], Vec::new());
    assert_eq!(Color::decode(&mut d), Err(DecodeError::BadTag(9)));
    let mut d = Decoder::new(&[0xFF, 0xFF, 0xFF, 0x7F], Vec::new());
    assert!(Vec::<u64>::decode(&mut d).is_err());
    let mut d = Decoder::new(&[0, 0, 0, 0], Vec::new());
    assert_eq!(Handle::decode(&mut d).map(|h| h.into_raw()), Err(DecodeError::MissingHandle));
}

#[test]
fn a_handle_is_what_the_message_says_or_nothing() {
    let info = |to: ObjectType, rights: Rights| HandleBasicInfo { koid: 1, object_type: to as u32, rights: rights.0 };
    let channel = Rights::IO | Rights::WAIT;
    let is_channel = |i: &HandleBasicInfo| i.is_to(ObjectType::Channel, channel);
    assert!(is_channel(&info(ObjectType::Channel, channel | Rights::TRANSFER)));
    // Something else, or an end that cannot be waited on.
    assert!(!is_channel(&info(ObjectType::Vmo, Rights::ALL)));
    assert!(!is_channel(&info(ObjectType::Channel, Rights::IO)));
    // Memory that may not be written is memory still.
    assert!(info(ObjectType::Vmo, Rights::READ).is_to(ObjectType::Vmo, Rights::NONE));
}
