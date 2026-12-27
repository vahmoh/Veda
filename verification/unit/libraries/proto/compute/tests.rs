// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::compute`.

use alloc::string::ToString;
use alloc::vec;

use ipc::{Decode, Decoder, Encode, Encoder};

use super::*;

fn round_trip<T: Encode + Decode + Clone + PartialEq + fmt::Debug>(value: T) {
    let mut e = Encoder::new();
    value.clone().encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    assert_eq!(T::decode(&mut d).ok(), Some(value));
    assert!(d.finish().is_ok());
}

fn card() -> Card {
    Card { address: "01:00.0".to_string(), device: 0x2520, chip: 0x1760_A100, screen: false, given: true }
}

#[test]
fn what_is_said_of_cards_travels_whole() {
    round_trip(card());
    round_trip((VmState::Failed, "it keeps ending".to_string()));
    round_trip(Device {
        address: "01:00.0".to_string(),
        name: "NVIDIA GeForce RTX 3060".into(),
        memory: 12288,
        used: 1,
    });
    round_trip(Status {
        cards: vec![CardStatus { card: card(), support: Support::Driven, name: "chip 176".into(), memory: 0, used: 0 }],
        release: "620.73.04".into(),
        driver: Driver::Fetching,
        size: 412_406_429,
        done: 1 << 20,
        vm: VmState::Off,
        programs: 0,
        problem: String::new(),
        usable: true,
    });
    round_trip(Progress { stage: Stage::Unpack, done: 1, total: 2 });
    round_trip(stream::Ended { status: 1, signal: 0, problem: String::new() });
    round_trip(Failure::new(ComputeError::Download, "download.nvidia.com did not answer"));
}

#[test]
fn a_failure_reads_as_a_sentence() {
    assert_eq!(Failure::new(ComputeError::NoCard, "").to_string(), "no graphics card that NVIDIA's driver drives");
    assert_eq!(
        Failure::new(ComputeError::Download, "the file is not NVIDIA's").to_string(),
        "the driver could not be fetched: the file is not NVIDIA's"
    );
}
