// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::rsn`.

use super::*;
use crate::ap::ap_rsne;

fn parse(b: &[u8]) -> Result<Rsne, RsnError> {
    // Strip the element header used in hostap's test strings.
    Rsne::parse(&b[2..])
}

/// Cases from hostap's rsn_ie_parse tests (where both agree that the
/// element is valid or invalid).
#[test]
fn hostap_parse_cases() {
    assert!(Rsne::parse(b"").is_err());
    assert!(parse(b"\x30\x02\x01\x00").is_ok());
    assert_eq!(parse(b"\x30\x02\x00\x00"), Err(RsnError::BadVersion));
    assert_eq!(parse(b"\x30\x02\x02\x00"), Err(RsnError::BadVersion));
    assert_eq!(parse(b"\x30\x03\x01\x00\x00"), Err(RsnError::Truncated));
    assert!(parse(b"\x30\x06\x01\x00\x00\x0f\xac\x04").is_ok());
    assert_eq!(parse(b"\x30\x07\x01\x00\x00\x0f\xac\x04\x00"), Err(RsnError::Truncated));
    assert_eq!(parse(b"\x30\x08\x01\x00\x00\x0f\xac\x04\x00\x00"), Err(RsnError::NoPairwise));
    assert_eq!(parse(b"\x30\x08\x01\x00\x00\x0f\xac\x04\x00\x01"), Err(RsnError::Truncated));
    assert!(parse(b"\x30\x0c\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04").is_ok());
    assert!(parse(b"\x30\x0c\x01\x00\x00\x0f\xac\x04\x00\x01\x00\x0f\xac\x04").is_err());
    assert_eq!(parse(b"\x30\x0c\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x06"), Err(RsnError::BadPairwise));
    assert!(parse(b"\x30\x10\x01\x00\x00\x0f\xac\x04\x02\x00\x00\x0f\xac\x04\x00\x0f\xac\x08").is_ok());
    assert_eq!(parse(b"\x30\x0d\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x00"), Err(RsnError::Truncated));
    assert_eq!(parse(b"\x30\x0e\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x00\x00"), Err(RsnError::NoAkm));
    assert_eq!(parse(b"\x30\x0e\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x00\x01"), Err(RsnError::Truncated));
    let r = parse(b"\x30\x16\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x02\x00\x00\x0f\xac\x01\x00\x0f\xac\x02")
        .unwrap();
    assert_eq!(r.akms, alloc::vec![Akm::Ieee8021x, Akm::Psk]);
    assert!(parse(b"\x30\x14\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x01\x00\x00").is_ok());
    assert_eq!(
        parse(b"\x30\x16\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x01\x00\x00\x01\x00"),
        Err(RsnError::Truncated)
    );
    assert_eq!(
        parse(b"\x30\x1a\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x01\x00\x00\x00\x00\x00\x00\x00\x00"),
        Err(RsnError::BadGroupMgmt)
    );
    let r = parse(b"\x30\x1a\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x01\x00\x00\x00\x00\x00\x0f\xac\x06").unwrap();
    assert_eq!(r.group_mgmt, Some(Cipher::BipCmac128));
}

#[test]
fn encode_round_trip() {
    for sec in [Security::Wpa2Personal, Security::Wpa3Personal, Security::Wpa2Wpa3Personal] {
        let r = ap_rsne(sec, false).unwrap();
        assert_eq!(Rsne::parse(&r.body()).unwrap(), r);
        assert_eq!(classify(true, Some(&r), false), sec);
    }
    let mut r = ap_rsne(Security::Wpa2Personal, false).unwrap();
    r.group_mgmt = Some(Cipher::BipCmac128);
    r.pmkids.push([7; 16]);
    assert_eq!(Rsne::parse(&r.body()).unwrap(), r);
}

#[test]
fn classification() {
    assert_eq!(classify(false, None, false), Security::Open);
    assert_eq!(classify(true, None, false), Security::Wep);
    assert_eq!(classify(true, None, true), Security::WpaTkip);
    let mut r = ap_rsne(Security::Wpa2Personal, false).unwrap();
    r.group = Cipher::Tkip;
    assert_eq!(classify(true, Some(&r), true), Security::WpaTkip);
    r.group = Cipher::Ccmp128;
    r.akms = alloc::vec![Akm::Ieee8021x];
    assert_eq!(classify(true, Some(&r), false), Security::Enterprise);
    r.akms = alloc::vec![Akm::Owe];
    assert_eq!(classify(true, Some(&r), false), Security::Owe);
}

/// Whatever an access point says, it is classified as what it is joined
/// with: [`crate::policy`] keeps a network where WPA3 was used from WPA2
/// by that.
#[test]
fn a_network_is_said_to_be_what_it_is_joined_with() {
    let akms = [Akm::Psk, Akm::PskSha256, Akm::FtPsk, Akm::Sae, Akm::SaeExtKey, Akm::FtSae];
    let (mut with_sae, mut with_psk) = (0, 0);
    for offered in 1..1u32 << akms.len() {
        for capabilities in [0, caps::MFPC, caps::MFPC | caps::MFPR] {
            for group_mgmt in [None, Some(Cipher::BipCmac128), Some(Cipher::BipGmac256)] {
                let mut ap = ap_rsne(Security::Wpa2Wpa3Personal, false).unwrap();
                ap.akms = akms.iter().enumerate().filter(|(i, _)| offered & 1 << i != 0).map(|(_, a)| *a).collect();
                (ap.capabilities, ap.group_mgmt) = (capabilities, group_mgmt);
                let said = classify(true, Some(&ap), false);
                match select(&ap, true).map(|s| s.akm) {
                    Ok(Akm::Sae) => {
                        assert!(matches!(said, Security::Wpa3Personal | Security::Wpa2Wpa3Personal), "{ap:?}");
                        with_sae += 1;
                    }
                    Ok(_) => {
                        assert_eq!(said, Security::Wpa2Personal, "{ap:?}");
                        with_psk += 1;
                    }
                    Err(_) => {}
                }
            }
        }
    }
    assert!(with_sae > 0 && with_psk > 0);
}

#[test]
fn selection() {
    let wpa2 = ap_rsne(Security::Wpa2Personal, false).unwrap();
    let s = select(&wpa2, true).unwrap();
    assert_eq!((s.akm, s.pmf), (Akm::Psk, Pmf::On));
    let own = Rsne::parse(&s.own_rsne[2..]).unwrap();
    assert!(own.mfpc() && !own.mfpr());
    let wpa3 = ap_rsne(Security::Wpa3Personal, false).unwrap();
    let s = select(&wpa3, true).unwrap();
    assert_eq!(s.akm, Akm::Sae);
    assert!(Rsne::parse(&s.own_rsne[2..]).unwrap().mfpr());
    // Transition mode: WPA3 unless SAE is not allowed.
    let mixed = ap_rsne(Security::Wpa2Wpa3Personal, false).unwrap();
    assert_eq!(select(&mixed, true).unwrap().akm, Akm::Sae);
    assert_eq!(select(&mixed, false).unwrap().akm, Akm::Psk);
    // SAE without management frame protection is invalid.
    let mut bad = wpa3.clone();
    bad.capabilities = 0;
    assert_eq!(select(&bad, true), Err(SelectError::Invalid));
    // Unsupported ciphers.
    let mut gcmp = wpa2.clone();
    gcmp.pairwise = alloc::vec![Cipher::Gcmp256];
    assert_eq!(select(&gcmp, true), Err(SelectError::Unsupported));
    // An AP without PMF support: no PMF.
    let mut legacy = wpa2.clone();
    legacy.capabilities = 0;
    assert_eq!(select(&legacy, true).unwrap().pmf, Pmf::Off);
}
