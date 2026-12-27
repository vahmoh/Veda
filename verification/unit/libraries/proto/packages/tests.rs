// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::packages`.

use alloc::string::ToString;
use alloc::vec;

use ipc::{Decode, Decoder, Encode, Encoder};

use super::*;

fn roundtrip<T: Encode + Decode>(v: T) -> T {
    let mut e = Encoder::new();
    v.encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let out = T::decode(&mut d).unwrap();
    d.finish().unwrap();
    out
}

#[test]
fn packages_travel_whole() {
    let plan = Plan {
        steps: vec![PlanStep {
            action: Action::Upgrade,
            name: "hello".into(),
            from: "1.0".into(),
            to: "2.0".into(),
            repository: "system".into(),
            size: 4096,
        }],
        more: 0,
        download: 4096,
        growth: -12,
        world: true,
        digest: Bytes(vec![7; 32]),
        notes: vec!["hello is asked for by name now".into()],
    };
    assert_eq!(roundtrip(plan.clone()), plan);
    for request in [
        Request::Install { packages: vec!["hello (>= 2)".into()] },
        Request::Remove { packages: vec!["hello".into()] },
        Request::Upgrade { packages: vec![] },
    ] {
        assert_eq!(roundtrip(request.clone()), request);
    }
    let change = RepositoryChange::Add {
        name: "extra".into(),
        title: "Extra".into(),
        url: "https://example.org/r".into(),
        keys: vec!["ed25519:x".into()],
    };
    assert_eq!(roundtrip(change.clone()), change);
    let failed: Result<Outcome, Failure> = Err(Failure::new(PackageError::Conflict, "hello has a file at ..."));
    assert_eq!(roundtrip(failed.clone()), failed);
    let progress = Progress { stage: Stage::Download, name: "hello".into(), done: 10, total: 20 };
    assert_eq!(roundtrip(progress.clone()), progress);
}

#[test]
fn failures_say_what_to_do() {
    assert_eq!(Failure::new(PackageError::Busy, "").to_string(), "Another change is under way: wait for it to end.");
    assert_eq!(Failure::new(PackageError::Busy, "Updating.").to_string(), "Updating.");
}

#[test]
fn the_largest_answers_fit_a_message() {
    // A full plan of the longest names and versions.
    let step = PlanStep {
        action: Action::Install,
        name: "n".repeat(64),
        from: "1".repeat(64),
        to: "2".repeat(64),
        repository: "r".repeat(32),
        size: u64::MAX,
    };
    let plan = Plan {
        steps: vec![step; PLAN_STEPS],
        more: 1,
        download: 0,
        growth: 0,
        world: false,
        digest: Bytes(vec![0; 32]),
        notes: Vec::new(),
    };
    let mut e = Encoder::new();
    plan.encode(&mut e);
    assert!(e.bytes.len() + ipc::HEADER_LEN < abi::CHANNEL_MAX_BYTES, "{} bytes", e.bytes.len());
    // A page of the longest summaries.
    let summary = PackageSummary {
        name: "n".repeat(64),
        version: "1".repeat(64),
        summary: "s".repeat(200),
        installed: "1".repeat(64),
        repository: "r".repeat(32),
        explicit: true,
    };
    let mut e = Encoder::new();
    vec![summary; PAGE as usize].encode(&mut e);
    assert!(e.bytes.len() + ipc::HEADER_LEN < abi::CHANNEL_MAX_BYTES, "{} bytes", e.bytes.len());
}
