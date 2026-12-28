// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::installer`.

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
fn disks_and_progress_travel_whole() {
    let disk = Disk {
        id: "S4EWNX0N".into(),
        model: "Samsung SSD 980".into(),
        size: 500 << 30,
        table: Table::Gpt,
        parts: vec![
            Part {
                owner: Owner::Firmware,
                label: "EFI system partition".into(),
                name: "EFI".into(),
                start: 1 << 20,
                size: 100 << 20,
                new: false,
            },
            Part {
                owner: Owner::Free,
                label: "Free space".into(),
                name: String::new(),
                start: 101 << 20,
                size: 40 << 30,
                new: false,
            },
        ],
        systems: vec!["Windows".into()],
        bitlocker: true,
        beside: Some(Room { least: 7 << 30, most: 40 << 30 }),
        beside_why: String::new(),
        whole: true,
        whole_why: String::new(),
        renew: false,
        renew_why: String::new(),
        token: 0xDEAD_BEEF_0BAD_F00D,
    };
    assert_eq!(roundtrip(disk.clone()), disk);

    let request =
        Request { disk: "S4EWNX0N".into(), mode: Mode::Beside, space: 20 << 30, first: true, token: disk.token };
    assert_eq!(roundtrip(request.clone()), request);

    let progress = Progress {
        stage: Stage::Failed,
        stoppable: true,
        done: 5,
        total: 9,
        failure: Some(Failure::new(InstallError::Disk, "the disk stopped answering")),
        outcome: Some(Outcome {
            systems: vec!["Linux".into()],
            first: false,
            grub: true,
            home: 1,
            models: 0,
            encrypted: true,
        }),
    };
    assert_eq!(roundtrip(progress.clone()), progress);
    assert_eq!(roundtrip(Progress::idle()).stage, Stage::Idle);
}

#[test]
fn failures_say_what_and_why() {
    assert_eq!(
        Failure::new(InstallError::Unsuitable, "it is too small").to_string(),
        "the disk cannot take Veda this way: it is too small"
    );
    assert_eq!(Failure::new(InstallError::Busy, "").to_string(), "an installation is under way already");
}
