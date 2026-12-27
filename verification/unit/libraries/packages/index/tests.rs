// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::index`.

use alloc::vec;

use super::*;
use crate::tests::{With, manifest};

fn key(n: u8) -> SecretKey {
    SecretKey::from_seed(&[n; 32])
}

fn offer(label: &str) -> Offer {
    let m = manifest(label);
    let file = alloc::format!("{}-{}.amd64.vpkg", m.name, m.version);
    Offer { manifest: m, file, size: 100, sha256: Digest::of(label.as_bytes()), unpacked: 300 }
}

fn contents(serial: u64, packages: Vec<Offer>) -> Contents {
    Contents { repository: String::from("main"), serial, generated: 1_000, expires: Some(10_000), packages }
}

fn policy(keys: &[PublicKey]) -> Policy<'_> {
    Policy { keys, repository: "main", now: 5_000, must_expire: true, previous: None }
}

#[test]
fn signed_indexes_are_taken() {
    let k = key(1);
    let packages = vec![offer("zed 1.0"), offer("hello 2.0"), offer("hello 1.0").depends("zed")];
    for compress in [false, true] {
        let bytes = sign(contents(3, packages.clone()), &[&k], compress).unwrap();
        let v = verify(&bytes, &policy(&[k.public()])).unwrap();
        let labels: Vec<String> = v.contents.packages.iter().map(|o| o.manifest.label()).collect();
        assert_eq!(labels, ["hello 1.0", "hello 2.0", "zed 1.0"]);
        assert_eq!(v.signed_by, [k.public()]);
        assert_eq!(v.contents.serial, 3);
    }
    // Signing is deterministic: the same index, the same bytes.
    assert_eq!(sign(contents(3, packages.clone()), &[&k], true), sign(contents(3, packages), &[&k], true));
}

#[test]
fn indexes_need_a_trusted_signature() {
    let (k, other) = (key(1), key(2));
    let bytes = sign(contents(1, vec![offer("hello 1.0")]), &[&other], true).unwrap();
    assert_eq!(verify(&bytes, &policy(&[k.public()])).unwrap_err(), Error::Untrusted);
    // Two signatures, one of them trusted: taken.
    let both = sign(contents(1, vec![offer("hello 1.0")]), &[&other, &k], true).unwrap();
    assert_eq!(verify(&both, &policy(&[k.public()])).unwrap().signed_by, [k.public()]);
    // A byte changed anywhere signed: refused.
    for at in [9, 13, 27, both.len() - 1] {
        let mut bent = both.clone();
        bent[at] ^= 1;
        assert!(verify(&bent, &policy(&[k.public()])).is_err(), "byte {at}");
    }
    // A signature moved onto another key's id: refused.
    let mut swapped = bytes.clone();
    swapped[HEADER..HEADER + 32].copy_from_slice(&k.public().id().0);
    assert_eq!(verify(&swapped, &policy(&[k.public()])).unwrap_err(), Error::Untrusted);
}

#[test]
fn indexes_shorter_than_they_say_are_refused() {
    // Room for eight signatures is announced, and a length with which
    // the sum of all that comes round to the file's.
    let mut bytes = [0u8; HEADER + 8];
    bytes[..8].copy_from_slice(&MAGIC);
    bytes[8..12].copy_from_slice(&FORMAT.to_le_bytes());
    bytes[16..20].copy_from_slice(&8u32.to_le_bytes());
    let start = (HEADER + 8 * SIGNATURE) as u64;
    for length in [0, 8, u64::MAX, (bytes.len() as u64).wrapping_sub(start)] {
        bytes[24..32].copy_from_slice(&length.to_le_bytes());
        assert_eq!(verify(&bytes, &policy(&[key(1).public()])).unwrap_err(), Error::Truncated, "{length}");
    }
}

#[test]
fn indexes_are_the_repositorys_and_current() {
    let k = key(1);
    let keys = [k.public()];
    let mut other = contents(1, Vec::new());
    other.repository = String::from("testing");
    let bytes = sign(other, &[&k], true).unwrap();
    assert!(matches!(verify(&bytes, &policy(&keys)), Err(Error::WrongRepository { .. })));
    let bytes = sign(contents(1, Vec::new()), &[&k], true).unwrap();
    let late = Policy { now: 10_000, ..policy(&keys) };
    assert_eq!(verify(&bytes, &late).unwrap_err(), Error::Expired(10_000));
    assert!(Error::Expired(10_000).to_string().contains("1970-01-01"));
    let mut forever = contents(1, Vec::new());
    forever.expires = None;
    let bytes = sign(forever, &[&k], true).unwrap();
    assert_eq!(verify(&bytes, &policy(&keys)).unwrap_err(), Error::NoExpiry);
    // A local repository's index (the system image's) need not expire.
    assert!(verify(&bytes, &Policy { must_expire: false, ..policy(&keys) }).is_ok());
}

#[test]
fn indexes_never_go_back() {
    let k = key(1);
    let keys = [k.public()];
    let five = verify(&sign(contents(5, Vec::new()), &[&k], true).unwrap(), &policy(&keys)).unwrap();
    let previous = Some((5, five.contents_sha256));
    let check = |serial: u64, packages: Vec<Offer>| {
        let bytes = sign(contents(serial, packages), &[&k], true).unwrap();
        verify(&bytes, &Policy { previous, ..policy(&keys) }).map(|v| v.contents.serial)
    };
    assert_eq!(check(4, Vec::new()), Err(Error::Rollback { had: 5, got: 4 }));
    assert_eq!(check(5, Vec::new()), Ok(5));
    assert_eq!(check(5, vec![offer("hello 1.0")]), Err(Error::Changed(5)));
    assert_eq!(check(6, vec![offer("hello 1.0")]), Ok(6));
}

#[test]
fn invalid_contents_are_refused_however_they_are_signed() {
    let k = key(1);
    for (packages, why) in [
        (vec![offer("hello 1.0"), offer("hello 1.00")], "there twice"),
        (vec![Offer { file: String::from("../x.vpkg"), ..offer("hello 1.0") }], "not a path"),
        (vec![Offer { size: limits::ARCHIVE + 1, ..offer("hello 1.0") }], "larger than"),
    ] {
        let e = sign(contents(1, packages), &[&k], true).unwrap_err();
        assert!(e.to_string().contains(why), "{why}: {e}");
    }
    let mut bad_name = contents(1, Vec::new());
    bad_name.repository = String::from("Main");
    assert!(sign(bad_name, &[&k], true).is_err());
    assert!(sign(contents(1, Vec::new()), &[], true).is_err());
    assert_eq!(verify(b"VEDAIDX", &policy(&[k.public()])).unwrap_err(), Error::Truncated);
    assert_eq!(verify(&[0u8; 64], &policy(&[k.public()])).unwrap_err(), Error::NotAnIndex);
}

#[test]
fn package_paths_in_a_repository_are_plain() {
    for good in ["hello-1.0-1.amd64.vpkg", "pool/h/hello_1.0~rc1+b2.vpkg"] {
        assert!(check_file(good), "{good}");
    }
    for bad in ["", "/x.vpkg", "a//b", "./x", "../x", "a/../b", "x?y", "x y", "x%2e"] {
        assert!(!check_file(bad), "{bad:?}");
    }
}
