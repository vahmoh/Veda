// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::store`.

use super::*;

#[test]
fn it_round_trips() {
    let mut s = State { volume: 85, muted: true, ..State::default() };
    assert!(s.remember("/home/user/Videos/A b.mkv", 65_000, 600_000, 1234, 99, 1_700_000_000));
    assert!(s.remember("/home/user/Videos/End.mp4", 595_000, 600_000, 1, 2, 1_700_000_100));
    assert!(s.remember("/home/user/Videos/Later.mp4", 595_000, 600_000, 1, 2, 1_700_000_200));
    let text = s.to_text();
    assert_eq!(State::parse(&text), s);
    assert_eq!(s.resume_at("/home/user/Videos/A b.mkv", 1234, 99), Some(65_000));
    assert_eq!(s.resume_at("/home/user/Videos/A b.mkv", 1235, 99), None, "another file of that name");
    assert!(s.is_watched("/home/user/Videos/End.mp4"));
    assert!(text.ends_with("watched\t/home/user/Videos/Later.mp4\nwatched\t/home/user/Videos/End.mp4\n"));
}

#[test]
fn what_is_worth_remembering() {
    let mut s = State::default();
    assert!(!s.remember("/v.mkv", 5_000, 600_000, 0, 0, 1), "barely begun");
    assert!(s.remember("/v.mkv", 30_000, 600_000, 0, 0, 1));
    assert!(!s.remember("/v.mkv", 30_000, 600_000, 0, 0, 1), "the same again");
    assert!(s.remember("/v.mkv", 590_000, 600_000, 0, 0, 2), "near the end: watched");
    assert!(s.resume_count() == 0 && s.is_watched("/v.mkv"));
    assert!(!s.remember("bad\tpath", 30_000, 600_000, 0, 0, 1));
    assert!(s.remember("/w.mkv", 30_000, 0, 0, 0, 5), "no duration known: remembered");
    let v = s.version();
    assert!(s.forget("/w.mkv") && !s.forget("/w.mkv"));
    assert_eq!(s.version(), v + 1, "a change counts once");
    assert!(!s.remember("/x.mkv", u64::MAX, 600_000, 0, 0, 1) || s.is_watched("/x.mkv"));
}

#[test]
fn damaged_files_and_limits() {
    let s = State::parse("volume 250\nmuted x\nresume\t1\t2\nresume\tx\t2\t3\t4\t5\t/p\nwatched\nnoise\n");
    assert_eq!(s, State { volume: 100, ..State::default() });
    let mut s = State::default();
    for i in 0..MAX_RESUME as u64 + 10 {
        s.remember(&format!("/v{i}.mkv"), 20_000, 600_000, 0, 0, i);
    }
    assert_eq!(s.resume_count(), MAX_RESUME);
    assert!(s.resume_of("/v0.mkv").is_none(), "the least recent went");
    assert!(s.resume_of(&format!("/v{}.mkv", MAX_RESUME + 9)).is_some());
    for i in 0..MAX_WATCHED as u64 + 3 {
        s.remember(&format!("/w{i}.mkv"), 600_000, 600_000, 0, 0, i);
    }
    assert!(!s.is_watched("/w0.mkv") && s.is_watched(&format!("/w{}.mkv", MAX_WATCHED + 2)));
    assert_eq!(State::parse(&s.to_text()), s);
}
