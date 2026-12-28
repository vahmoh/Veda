// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::instance`.

use super::*;
use alloc::vec;

fn request(path: &str) -> runtime::Message {
    let mut e = ipc::Encoder::with_header(1, 5, ipc::FLAG_REQUEST);
    ipc::Encode::encode(path, &mut e);
    runtime::Message { bytes: e.bytes, handles: vec![] }
}

fn answer(accept: &impl Fn(&str) -> bool, path: &str) -> (bool, Vec<String>) {
    let mut files = Vec::new();
    let reply = instance::dispatch(&mut Handler { accept, files: &mut files }, request(path)).unwrap();
    let mut msg = runtime::Message { bytes: reply.bytes, handles: vec![] };
    let (_, mut d) = ipc::open(&mut msg).unwrap();
    (<bool as ipc::Decode>::decode(&mut d).unwrap(), files)
}

#[test]
fn only_absolute_paths_the_application_takes_are_opened() {
    let videos = |p: &str| p.ends_with(".mkv");
    assert_eq!(answer(&videos, "/home/user/Videos/a.mkv"), (true, vec![String::from("/home/user/Videos/a.mkv")]));
    assert_eq!(answer(&videos, "a.mkv"), (false, vec![]), "not an absolute path");
    assert_eq!(answer(&videos, "/home/user/song.qoa"), (false, vec![]), "not one it takes");
}
