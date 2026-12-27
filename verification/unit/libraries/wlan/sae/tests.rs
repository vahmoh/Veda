// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::sae`.

use super::*;
use crate::crypto::tests::hex;
use crate::handshake::tests::TestRandom;

fn mac(s: &str) -> Mac {
    hex(s).try_into().unwrap()
}

fn scalar(s: &str) -> Scalar {
    let b: [u8; 32] = hex(s).try_into().unwrap();
    Option::<Scalar>::from(Scalar::from_repr(b.into())).unwrap()
}

/// IEEE 802.11-2020, Annex J.10 (as used by hostap's SAE tests):
/// hunting and pecking, commit, keys.
#[test]
fn annex_j10_hunting_and_pecking() {
    let addr1 = mac("4d3f2fffe387");
    let addr2 = mac("a5d8aa958e3c");
    let pwe = pwe_hunting_and_pecking(&addr1, &addr2, b"mekmitasdigoat", None).unwrap();
    let rand = scalar("992465fd3daa3c60aa6565b7f62a2a7f2e12dd12f198faf4fbed89d7ff1ace94");
    let mask = scalar("9507a90f777a044d6a0830b91ea3d5dd70bece44e1acffb86983b5e1bf9fb322");
    let mut sae = Sae::with_values(pwe, false, rand, mask).unwrap();
    let expected_commit = hex("1300 2e2c0f0db52440ad146d967114ce005ce1eab0aa2c2e5c2871b774f6c2575c65
             d5ad9e00829707aa36ba8b859738fc961d08243505f47c035376d7ac4bc8d7b9
             5083bf43827d0fc31ed778dd3671fd21a46d1091d64b6f9a1e1272621325dbe1");
    assert_eq!(sae.commit(None), expected_commit);
    let peer_commit = hex("1300 591b96f3397fb945100848e7b550543b6720d88337ee93fc49fd6df7e08b5223
             e71b9bb048d3873f20556953a96c91536fd8ee6ca9b4a68a148b056a909be03e
             83ae208f60f8ef5537858074db06687032399862999b511e0a1552a5fea317c2");
    sae.process_commit(&peer_commit, 0).unwrap();
    assert_eq!(
        sae.kck().unwrap().as_slice(),
        hex("1e733f6d9bd53256287304338831b09a39406d121017073a5c30db36f36cb81a").as_slice()
    );
    let (pmk, pmkid) = sae.keys().unwrap();
    assert_eq!(pmk.as_slice(), hex("4e4dfab1a2dd8ac1a91790f953faaa452ae5c6873ab75b63605ba663f8a7fe59").as_slice());
    assert_eq!(pmkid.as_slice(), hex("8747a600eea3f9f22475df58ca1e5498").as_slice());
}

/// IEEE 802.11-2020, Annex J.10: hash-to-element PT and PWE.
#[test]
fn annex_j10_hash_to_element() {
    let pt = derive_pt(b"byteme", b"mekmitasdigoat", Some(b"psk4internet"));
    let pwe = pwe_from_pt(&pt, &mac("00095b66ec1e"), &mac("000b6bd90246")).unwrap().to_affine();
    assert_eq!(
        point_bytes(&pwe).as_slice(),
        hex("c93049b9e64000f848201649e999f2b5c22dea69b5632c9df4d633b8aa1f6c1e
                 73634e94b53d82e7383a8d258199d9dc1a5ee8269d060382ccbf33e614ff59a0")
        .as_slice()
    );
}

/// Runs a whole exchange between two peers; returns both PMKs.
fn exchange(pw_a: &[u8], pw_b: &[u8], h2e: bool) -> Result<([u8; 32], [u8; 32]), SaeError> {
    let (a, b) = ([2u8, 0, 0, 0, 0, 1], [2u8, 0, 0, 0, 0, 2]);
    let mut rng = TestRandom(42);
    let (pwe_a, pwe_b) = if h2e {
        let pa = derive_pt(b"VedaNet", pw_a, None);
        let pb = derive_pt(b"VedaNet", pw_b, None);
        (pwe_from_pt(&pa, &a, &b)?, pwe_from_pt(&pb, &b, &a)?)
    } else {
        (pwe_hunting_and_pecking(&a, &b, pw_a, None)?, pwe_hunting_and_pecking(&b, &a, pw_b, None)?)
    };
    let mut sa = Sae::new(pwe_a, h2e, &mut rng);
    let mut sb = Sae::new(pwe_b, h2e, &mut rng);
    let (ca, cb) = (sa.commit(None), sb.commit(None));
    sa.process_commit(&cb, 0)?;
    sb.process_commit(&ca, 0)?;
    let (fa, fb) = (sa.confirm()?, sb.confirm()?);
    sb.verify_confirm(&fa)?;
    sa.verify_confirm(&fb)?;
    Ok((sa.keys().unwrap().0, sb.keys().unwrap().0))
}

#[test]
fn peers_agree_with_the_same_password() {
    for h2e in [false, true] {
        let (ka, kb) = exchange(b"correct horse battery", b"correct horse battery", h2e).unwrap();
        assert_eq!(ka, kb);
    }
}

#[test]
fn different_passwords_fail_the_confirm() {
    for h2e in [false, true] {
        assert_eq!(exchange(b"password one", b"password two", h2e), Err(SaeError::BadConfirm));
    }
}

#[test]
fn invalid_commits_are_refused() {
    let (a, b) = ([2u8, 0, 0, 0, 0, 1], [2u8, 0, 0, 0, 0, 2]);
    let mut rng = TestRandom(9);
    let pwe = pwe_hunting_and_pecking(&a, &b, b"secret", None).unwrap();
    let mut s = Sae::new(pwe, false, &mut rng);
    let own = s.commit(None);
    // Our own commit sent back.
    assert_eq!(s.process_commit(&own, 0), Err(SaeError::Reflected));
    let mut bad = own.clone();
    bad[0] = 20;
    assert_eq!(s.process_commit(&bad, 0), Err(SaeError::UnsupportedGroup));
    // Scalar of zero, one, and the group order.
    for v in [U256::ZERO, U256::ONE, *NistP256::ORDER] {
        let mut m = own.clone();
        m[2..34].copy_from_slice(&v.to_be_byte_array());
        assert_eq!(s.process_commit(&m, 0), Err(SaeError::BadScalar));
    }
    // An element off the curve.
    let mut off = own.clone();
    off[97] ^= 1;
    assert_eq!(s.process_commit(&off, 0), Err(SaeError::BadElement));
    assert_eq!(s.process_commit(&own[..50], 0), Err(SaeError::Malformed));
    assert_eq!(s.confirm(), Err(SaeError::State));
    let mut seed = 77u32;
    for n in 0..2000usize {
        let mut junk = own.clone();
        for _ in 0..(n % 4) + 1 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let pos = seed as usize % junk.len();
            junk[pos] = (seed >> 8) as u8;
        }
        let _ = s.process_commit(&junk, 0);
    }
}

#[test]
fn anti_clogging_tokens_are_placed_correctly() {
    let (a, b) = ([2u8, 0, 0, 0, 0, 1], [2u8, 0, 0, 0, 0, 2]);
    let mut rng = TestRandom(3);
    let pwe = pwe_hunting_and_pecking(&a, &b, b"secret", None).unwrap();
    let s = Sae::new(pwe, false, &mut rng);
    let m = s.commit(Some(b"TOKEN"));
    assert_eq!(&m[2..7], b"TOKEN");
    assert_eq!(m.len(), COMMIT_LEN + 5);
    let mut peer = Sae::new(pwe_hunting_and_pecking(&b, &a, b"secret", None).unwrap(), false, &mut rng);
    peer.process_commit(&m, 5).unwrap();
    let h = Sae::new(pwe, true, &mut rng);
    let m = h.commit(Some(b"TOKEN"));
    assert_eq!(&m[m.len() - 5..], b"TOKEN");
    assert_eq!(m[COMMIT_LEN], crate::ie::id::EXTENSION);
}
