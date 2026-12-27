// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::handshake`.

use super::authenticator::{Authenticator, AuthenticatorConfig, GroupKeys, MAX_ATTEMPTS};
use super::*;
use crate::ap::ap_rsne;
use crate::eapol;
use crate::rsn::{Security, select};

/// A deterministic stand-in for the system's random generator.
pub struct TestRandom(pub u8);

impl Random for TestRandom {
    fn fill(&mut self, buf: &mut [u8]) {
        for b in buf.iter_mut() {
            self.0 = self.0.wrapping_mul(29).wrapping_add(7);
            *b = self.0;
        }
    }
}

const AA: Mac = [0x02, 0, 0, 0, 0, 0xAA];
const SPA: Mac = [0x02, 0, 0, 0, 0, 0x5A];

fn group(id: u8, fill: u8) -> GroupKeys {
    GroupKeys { gtk_id: id, gtk: [fill; 16], gtk_pn: 5, igtk: Some((4, [fill ^ 0xFF; 16], 9)) }
}

/// A supplicant and an authenticator for a network of `sec`, with the
/// given PMKs on each side.
fn pair(sec: Security, sta_pmk: [u8; 32], ap_pmk: [u8; 32]) -> (Supplicant, Authenticator) {
    let ap = ap_rsne(sec, false).unwrap();
    let sel = select(&ap, true).unwrap();
    let algo = sel.akm.key_algo().unwrap();
    let version = eapol::descriptor_version(sel.akm);
    let sta = Supplicant::new(SupplicantConfig {
        algo,
        descriptor_version: version,
        pmk: sta_pmk,
        aa: AA,
        spa: SPA,
        own_rsne: sel.own_rsne.clone(),
        own_rsnxe: None,
        ap_rsne: ap.element(),
        ap_rsnxe: None,
        pmf: true,
    });
    let auth = Authenticator::new(AuthenticatorConfig {
        algo,
        descriptor_version: version,
        pmk: ap_pmk,
        aa: AA,
        spa: SPA,
        ap_rsne: ap.element(),
        ap_rsnxe: None,
        sta_rsne: sel.own_rsne,
    });
    (sta, auth)
}

fn sent(events: &[Event]) -> Vec<u8> {
    events
        .iter()
        .find_map(|e| match e {
            Event::Send(f) => Some(f.clone()),
            _ => None,
        })
        .expect("a frame to send")
}

/// Runs the 4-way handshake; returns the supplicant's events of
/// message 3.
fn run(sta: &mut Supplicant, auth: &mut Authenticator, rng: &mut TestRandom) -> Vec<Event> {
    let m1 = auth.start(group(1, 0x61), rng);
    let m2 = sent(&sta.receive(&m1, rng).unwrap());
    let m3 = sent(&auth.receive(&m2).unwrap());
    let ev = sta.receive(&m3, rng).unwrap();
    let m4 = sent(&ev);
    let done = auth.receive(&m4).unwrap();
    assert!(done.contains(&Event::Completed));
    ev
}

#[test]
fn handshake_completes_for_each_akm() {
    for sec in [Security::Wpa2Personal, Security::Wpa3Personal] {
        let mut rng = TestRandom(1);
        let (mut sta, mut auth) = pair(sec, [7; 32], [7; 32]);
        let ev = run(&mut sta, &mut auth, &mut rng);
        assert!(sta.is_complete() && auth.is_complete());
        let tk = sta.ptk().unwrap().tk;
        assert_eq!(auth.tk(), Some(tk));
        assert!(ev.contains(&Event::InstallPtk { tk }));
        assert!(ev.contains(&Event::InstallGtk { key_id: 1, key: alloc::vec![0x61; 16], rsc: 5 }));
        assert!(ev.iter().any(|e| matches!(e, Event::InstallIgtk { key_id: 4, ipn: 9, .. })));
        assert!(ev.contains(&Event::Completed));
    }
}

#[test]
fn different_pmks_do_not_complete() {
    let mut rng = TestRandom(2);
    let (mut sta, mut auth) = pair(Security::Wpa2Personal, [1; 32], [2; 32]);
    let m1 = auth.start(group(1, 0x61), &mut rng);
    let m2 = sent(&sta.receive(&m1, &mut rng).unwrap());
    assert_eq!(auth.receive(&m2), Err(HandshakeError::BadMic));
    // The authenticator retries message 1 a few times, then gives up.
    let mut retries = 0;
    loop {
        match auth.retransmit() {
            Ok(Some(m)) => {
                retries += 1;
                let m2 = sent(&sta.receive(&m, &mut rng).unwrap());
                assert_eq!(auth.receive(&m2), Err(HandshakeError::BadMic));
            }
            Ok(None) => panic!("nothing to retransmit"),
            Err(e) => {
                assert_eq!(e, HandshakeError::Timeout);
                break;
            }
        }
    }
    assert_eq!(retries, MAX_ATTEMPTS - 1);
    assert!(!sta.is_complete() && !auth.is_complete());
}

#[test]
fn retransmitted_messages_are_handled() {
    let mut rng = TestRandom(3);
    let (mut sta, mut auth) = pair(Security::Wpa2Personal, [5; 32], [5; 32]);
    // Message 1 is sent twice; the supplicant answers both with the
    // same SNonce, and the second message 2 is the one used.
    let _first = auth.start(group(1, 0x61), &mut rng);
    let m1b = auth.retransmit().unwrap().unwrap();
    let m2 = sent(&sta.receive(&m1b, &mut rng).unwrap());
    let m3 = sent(&auth.receive(&m2).unwrap());
    let ev = sta.receive(&m3, &mut rng).unwrap();
    assert!(ev.contains(&Event::Completed));
    // The AP did not get message 4 and sends message 3 again: the
    // supplicant answers, but installs nothing a second time.
    let m3b = auth.retransmit().unwrap().unwrap();
    let ev = sta.receive(&m3b, &mut rng).unwrap();
    assert_eq!(ev.len(), 1);
    assert!(matches!(ev[0], Event::Send(_)));
    // An exact copy of an accepted message is refused.
    assert_eq!(sta.receive(&m3b, &mut rng), Err(HandshakeError::Replay));
}

#[test]
fn group_rekey_installs_new_keys_once() {
    let mut rng = TestRandom(4);
    let (mut sta, mut auth) = pair(Security::Wpa2Personal, [6; 32], [6; 32]);
    run(&mut sta, &mut auth, &mut rng);
    let g1 = auth.rekey_group(group(2, 0x62)).unwrap();
    let ev = sta.receive(&g1, &mut rng).unwrap();
    assert!(ev.contains(&Event::InstallGtk { key_id: 2, key: alloc::vec![0x62; 16], rsc: 5 }));
    auth.receive(&sent(&ev)).unwrap();
    // The same keys sent again with a fresh counter: answered, not
    // reinstalled.
    let again = auth.rekey_group(group(2, 0x62)).unwrap();
    let ev = sta.receive(&again, &mut rng).unwrap();
    assert!(ev.iter().all(|e| matches!(e, Event::Send(_))));
}

#[test]
fn message_3_must_match_the_advertised_rsn_element() {
    let mut rng = TestRandom(5);
    let (mut sta, _) = pair(Security::Wpa2Personal, [8; 32], [8; 32]);
    // The authenticator puts a different RSN element into message 3
    // than the one the supplicant saw in the beacon.
    let other = ap_rsne(Security::Wpa2Wpa3Personal, false).unwrap();
    let sel = select(&ap_rsne(Security::Wpa2Personal, false).unwrap(), true).unwrap();
    let mut auth = Authenticator::new(AuthenticatorConfig {
        algo: KeyAlgo::Sha1,
        descriptor_version: 2,
        pmk: [8; 32],
        aa: AA,
        spa: SPA,
        ap_rsne: other.element(),
        ap_rsnxe: None,
        sta_rsne: sel.own_rsne,
    });
    let m1 = auth.start(group(1, 0x61), &mut rng);
    let m2 = sent(&sta.receive(&m1, &mut rng).unwrap());
    let m3 = sent(&auth.receive(&m2).unwrap());
    assert_eq!(sta.receive(&m3, &mut rng), Err(HandshakeError::RsnMismatch));
    assert!(!sta.is_complete());
}

#[test]
fn message_3_must_match_the_advertised_rsn_extension_both_ways() {
    let rsnxe = alloc::vec![crate::ie::id::RSNX, 1, crate::ie::rsnx::SAE_H2E];
    // Advertised but left out of message 3, and the other way round.
    for (advertised, in_msg3) in [(Some(rsnxe.clone()), None), (None, Some(rsnxe.clone()))] {
        let mut rng = TestRandom(7);
        let (mut sta, mut auth) = pair(Security::Wpa2Personal, [3; 32], [3; 32]);
        sta.cfg.ap_rsnxe = advertised;
        auth.cfg.ap_rsnxe = in_msg3;
        let m1 = auth.start(group(1, 0x61), &mut rng);
        let m2 = sent(&sta.receive(&m1, &mut rng).unwrap());
        let m3 = sent(&auth.receive(&m2).unwrap());
        assert_eq!(sta.receive(&m3, &mut rng), Err(HandshakeError::RsnMismatch));
    }
    // Advertised and sent: fine.
    let mut rng = TestRandom(8);
    let (mut sta, mut auth) = pair(Security::Wpa2Personal, [3; 32], [3; 32]);
    sta.cfg.ap_rsnxe = Some(rsnxe.clone());
    auth.cfg.ap_rsnxe = Some(rsnxe);
    let m1 = auth.start(group(1, 0x61), &mut rng);
    let m2 = sent(&sta.receive(&m1, &mut rng).unwrap());
    let m3 = sent(&auth.receive(&m2).unwrap());
    assert!(sta.receive(&m3, &mut rng).unwrap().contains(&Event::Completed));
}

#[test]
fn wrong_descriptor_version_and_garbage_are_refused() {
    let mut rng = TestRandom(6);
    let (mut sta, mut auth) = pair(Security::Wpa3Personal, [9; 32], [9; 32]);
    let m1 = auth.start(group(1, 0x61), &mut rng);
    let mut f = KeyFrame::parse(&m1).unwrap();
    f.info = (f.info & !info::VERSION_MASK) | 2;
    assert_eq!(sta.receive(&f.encode(), &mut rng), Err(HandshakeError::BadVersion));
    assert_eq!(sta.receive(&[1, 2, 3], &mut rng), Err(HandshakeError::Malformed));
    let mut seed = 11u32;
    for n in 0..3000usize {
        let mut junk = m1.clone();
        for _ in 0..(n % 5) + 1 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let pos = seed as usize % junk.len();
            junk[pos] = (seed >> 8) as u8;
        }
        let _ = sta.receive(&junk, &mut rng);
    }
}
