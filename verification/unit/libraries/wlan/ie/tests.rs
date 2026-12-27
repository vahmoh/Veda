// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::ie`.

use super::*;

#[test]
fn parses_known_elements() {
    let list = Builder::new()
        .ssid(b"VedaNet")
        .rates(&RATES_G)
        .ds_channel(6)
        .element(id::RSN, &[1, 0, 0, 0x0F, 0xAC, 4])
        .element(id::RSNX, &[rsnx::SAE_H2E])
        .element(id::VENDOR, &[0x00, 0x50, 0xF2, 2, 0, 1])
        .extension(ext::ANTI_CLOGGING_TOKEN, b"token")
        .build();
    let e = Elements::parse(&list).unwrap();
    assert_eq!(e.ssid, Some(&b"VedaNet"[..]));
    assert_eq!(e.rates, RATES_G.to_vec());
    assert_eq!(e.channel(), Some(6));
    assert_eq!(e.rsn, Some(&[1, 0, 0, 0x0F, 0xAC, 4][..]));
    assert!(e.sae_h2e() && e.wmm && !e.wpa1);
    assert_eq!(e.anti_clogging_token, Some(&b"token"[..]));
}

#[test]
fn each_band_has_its_rates() {
    // 2.4 GHz: 802.11b's rates basic; 5 GHz: OFDM only, 6, 12 and 24
    // Mbit/s basic (what a station there must support).
    let basic = |r: &[u8]| r.iter().filter(|&&b| b & 0x80 != 0).map(|&b| b & 0x7F).collect::<Vec<u8>>();
    assert_eq!(basic(rates_for(11)), [2, 4, 11, 22]);
    assert_eq!(basic(rates_for(36)), [12, 24, 48]);
    assert!(rates_for(165).iter().all(|&b| b & 0x7F >= 12));
    let e = Elements::parse(&Builder::new().rates(rates_for(44)).build()).unwrap().rates;
    assert_eq!(e, RATES_A.to_vec());
}

#[test]
fn rejects_overruns_and_keeps_first_ssid() {
    // From hostap's element parser tests.
    assert_eq!(Elements::parse(b" "), Err(IeError::Truncated));
    assert_eq!(Elements::parse(b"\xff\x01"), Err(IeError::Truncated));
    assert!(Elements::parse(b"").is_ok());
    assert!(Elements::parse(b"\xff\x00").is_ok());
    assert!(Elements::parse(b"\xdd\x03\x01\x02\x03").is_ok());
    let two = [0u8, 1, b'a', 0, 1, b'b'];
    assert_eq!(Elements::parse(&two).unwrap().ssid, Some(&b"a"[..]));
    // An over-long SSID is ignored rather than trusted.
    let mut long = alloc::vec![0u8, 33];
    long.extend_from_slice(&[b'x'; 33]);
    assert_eq!(Elements::parse(&long).unwrap().ssid, None);
}

#[test]
fn random_lists_never_panic() {
    let mut s = 0x2545_F491u32;
    for _ in 0..50_000 {
        let mut buf = [0u8; 64];
        let n = (s % 64) as usize;
        for b in buf[..n].iter_mut() {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            *b = s as u8;
        }
        let _ = Elements::parse(&buf[..n]);
        s = s.wrapping_add(0x9E37_79B9);
    }
}
