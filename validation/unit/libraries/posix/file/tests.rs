// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::file`.

use super::*;

#[test]
fn record_sizes() {
    assert_eq!(record_len(1), 24);
    assert_eq!(record_len(4), 24);
    assert_eq!(record_len(5), 32);
    assert_eq!(record_len(255), 280);
}

fn entry(name: &str) -> Entry {
    Entry { inode: 2, kind: dt::REG, name: name.into() }
}

/// Reads entries from `l` until the end; the names, and how many pages
/// were fetched.
fn read_all(l: &mut Listing, names: &[String], pages: &mut usize) -> Vec<String> {
    let mut read = Vec::new();
    while l.reach(dots, |after| fetch(names, after, pages)).unwrap() {
        read.push(l.entries[l.pos - l.first].name.clone());
        l.pos += 1;
    }
    read
}

fn dots() -> Result<[Entry; 2], isize> {
    Ok([entry("."), entry("..")])
}

/// Pages of three of `names`.
fn fetch(names: &[String], after: &str, pages: &mut usize) -> Result<(Vec<Entry>, bool), isize> {
    *pages += 1;
    let rest: Vec<&String> = names.iter().filter(|n| n.as_str() > after).collect();
    Ok((rest.iter().take(3).map(|n| entry(n)).collect(), rest.len() > 3))
}

#[test]
fn directories_are_read_a_page_at_a_time() {
    let names: Vec<String> = (0..10).map(|i| alloc::format!("f{i}")).collect();
    let mut l = Listing::default();
    let mut pages = 0;
    let read = read_all(&mut l, &names, &mut pages);
    let mut expected = alloc::vec![String::from("."), String::from("..")];
    expected.extend(names.iter().cloned());
    assert_eq!(read, expected);
    assert_eq!(pages, 4);
    // A page at a time is held.
    assert!(l.entries.len() <= 3);
    // Going back lists afresh up to where it goes; going on skips.
    for (pos, name) in [(4, "f2"), (11, "f9"), (0, "."), (7, "f5")] {
        l.pos = pos;
        assert!(l.reach(dots, |after| fetch(&names, after, &mut pages)).unwrap());
        assert_eq!(l.entries[l.pos - l.first].name, name, "{pos}");
    }
    l.pos = 12;
    assert!(!l.reach(dots, |after| fetch(&names, after, &mut pages)).unwrap());
    // An empty directory has `.` and `..`.
    let mut l = Listing::default();
    assert_eq!(read_all(&mut l, &[], &mut pages), [".", ".."]);
}

#[test]
fn failures_leave_the_listing_where_it_was() {
    let names: Vec<String> = (0..5).map(|i| alloc::format!("f{i}")).collect();
    let mut l = Listing::default();
    let mut pages = 0;
    l.pos = 3;
    assert!(l.reach(dots, |after| fetch(&names, after, &mut pages)).unwrap());
    l.pos = 5;
    assert_eq!(l.reach(dots, |_| Err(EINVAL)), Err(EINVAL));
    assert!(l.reach(dots, |after| fetch(&names, after, &mut pages)).unwrap());
    assert_eq!(l.entries[l.pos - l.first].name, "f3");
}

#[test]
fn access_modes() {
    assert_eq!(access_mode(open_flags::READ), linux::o::RDONLY);
    assert_eq!(access_mode(open_flags::WRITE | open_flags::CREATE), linux::o::WRONLY);
    assert_eq!(access_mode(open_flags::WRITE | open_flags::APPEND), linux::o::WRONLY);
    // Appending is not writing: O_RDONLY | O_APPEND reads only.
    assert_eq!(access_mode(open_flags::READ | open_flags::APPEND), linux::o::RDONLY);
}

#[test]
fn reads_trust_no_reply_length() {
    let file: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
    // As a file system that keeps to the protocol.
    let mut buf = alloc::vec![0u8; 150_000];
    let n = read_chunks(&mut buf, |done, want| Ok(file[done..done + want as usize].to_vec())).unwrap();
    assert_eq!((n, &buf[..]), (150_000, &file[..150_000]));
    // The end of the file comes in the middle of a read.
    let n =
        read_chunks(&mut buf, |done, want| Ok(file[done + 100_000..][..(want as usize).min(100_000 - done)].to_vec()));
    assert_eq!(n, Ok(100_000));
    // More than asked: refused, or the end of what came before.
    assert_eq!(read_chunks(&mut buf, |_, want| Ok(alloc::vec![1; want as usize + 1])), Err(EIO));
    let mut calls = 0;
    let n = read_chunks(&mut buf, |_, want| {
        calls += 1;
        Ok(alloc::vec![2; want as usize + if calls == 2 { 7 } else { 0 }])
    });
    assert_eq!(n, Ok(MAX_IO as usize));
    // An error after some bytes ends the read with them.
    let mut calls = 0;
    let n = read_chunks(&mut buf, |_, want| {
        calls += 1;
        if calls == 1 { Ok(alloc::vec![3; want as usize]) } else { Err(EIO) }
    });
    assert_eq!(n, Ok(MAX_IO as usize));
    assert_eq!(read_chunks(&mut buf, |_, _| Err(EINVAL)), Err(EINVAL));
}

#[test]
fn writes_count_what_was_written() {
    let data = alloc::vec![5u8; 3 * MAX_IO as usize + 10];
    let mut written = Vec::new();
    let n = write_chunks(&data, |done, piece| {
        assert_eq!(done, written.len());
        written.extend_from_slice(piece);
        Ok(piece.len() as u32)
    });
    assert_eq!((n, written.len()), (Ok(data.len()), data.len()));
    // The file system fills up in the second piece.
    let n = write_chunks(&data, |done, piece| Ok(if done == 0 { piece.len() as u32 } else { 100 }));
    assert_eq!(n, Ok(MAX_IO as usize + 100));
    // It fails in the third: what went before counts.
    let n =
        write_chunks(&data, |done, piece| if done < 2 * MAX_IO as usize { Ok(piece.len() as u32) } else { Err(28) });
    assert_eq!(n, Ok(2 * MAX_IO as usize));
    assert_eq!(write_chunks(&data, |_, _| Err(28)), Err(28));
    // A count larger than the piece.
    assert_eq!(write_chunks(&data, |_, piece| Ok(piece.len() as u32 + 1)), Err(EIO));
    // Nothing to write makes no call.
    assert_eq!(write_chunks(&[], |_, _| panic!("a call for nothing")), Ok(0));
}
