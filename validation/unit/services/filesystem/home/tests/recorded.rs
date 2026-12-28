// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A home as Veda itself wrote it, with the power cut: all that its driver
//! gave the disk, as QEMU recorded it (its block driver `blklogwrites`, in
//! the form of Linux's `dm-log-writes`), from an empty disk on.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use std::format;

use super::check::{check, gather};
use super::{Rng, SimulatedDisk};
use crate::home::contents::Run;
use crate::home::items::{RUN, split};
use crate::home::superblock::Superblock;
use crate::home::{BLOCK, Home, Step, Unopened, checksum, page, u32_at, u64_at};

const MAGIC: u64 = 0x6a_7366_7773_6872;
/// What an entry says of itself.
const FLUSH: u64 = 1;
const DISCARD: u64 = 4;
/// Times that the power is cut at each flush, and in a thousand of the
/// other entries.
const CUTS: usize = 3;
const BETWEEN: u64 = 20;

enum Entry {
    Step(Step),
    /// So many blocks from this one on hold nothing any more.
    Discard(u64, u64),
}

/// What was recorded, one after another.
fn entries(bytes: &[u8]) -> Vec<Entry> {
    let (count, sector) = (u64_at(bytes, 16), u32_at(bytes, 24) as usize);
    assert_eq!((u64_at(bytes, 0), u64_at(bytes, 8)), (MAGIC, 1), "nothing recorded is there");
    let (mut entries, mut at) = (Vec::new(), sector);
    for _ in 0..count {
        let [start, len, flags] = [0, 8, 16].map(|field| u64_at(bytes, at + field));
        at += sector;
        let (start, len) = (start * sector as u64, len * sector as u64);
        let block = |byte: u64| byte / BLOCK as u64;
        assert!((start | len).is_multiple_of(BLOCK as u64), "{len} bytes at {start} are not blocks");
        if flags & FLUSH != 0 {
            entries.push(Entry::Step(Step::Flush));
        }
        if flags & DISCARD != 0 {
            entries.push(Entry::Discard(block(start), block(len)));
        } else {
            let data = bytes[at..at + len as usize].chunks(BLOCK);
            let writes = (block(start)..).zip(data).map(|(at, data)| Step::Write(at, page(data).unwrap()));
            entries.extend(writes.map(Entry::Step));
            at += len as usize;
        }
    }
    entries
}

/// The number of the newest commit that a disk has for good.
fn newest(disk: &SimulatedDisk, blocks: u64) -> u64 {
    let read = |block| Some(Superblock::read(disk.kept.get(&block)?, blocks)?.0.generation);
    [0, blocks - 1].into_iter().filter_map(read).max().unwrap_or(0)
}

/// Opens what a cut left, which has at least this commit, and looks at every
/// item and block of it.
fn look(disk: &SimulatedDisk, blocks: u64, commit: u64) -> Result<(), String> {
    let found = match Home::open(disk, blocks) {
        Err(Unopened::Empty) if commit == 0 => return Ok(()),
        found => found.map_err(|error| format!("the disk {error}"))?,
    };
    let mut home = found.home;
    if newest(disk, blocks) < commit || found.is_older || home.is_read_only() {
        return Err(format!("it is not as of commit {commit} or a later one"));
    }
    check(&mut home, disk)?;
    for (key, value) in gather(&mut home, disk)?.1 {
        if let Some((object, RUN, rest)) = split(&key) {
            let run = Run::read(&home, rest, &value).map_err(|error| error.to_string())?;
            for (block, sum) in (run.start..).zip(value[8..].chunks(4)) {
                if checksum(&disk.page(block)) != u32_at(sum, 0) {
                    return Err(format!("{object} has lost what was in block {block}"));
                }
            }
        }
    }
    Ok(())
}

/// Cuts the power at every flush of what the file `RECORDED` holds, and
/// between them.
#[test]
#[ignore = "needs what Veda wrote, recorded by QEMU"]
fn what_veda_wrote_is_whole_wherever_the_power_is_cut() {
    let file = std::env::var("RECORDED").expect("RECORDED names what was recorded");
    let entries = entries(&std::fs::read(file).unwrap());
    let first = entries.iter().find_map(|entry| match entry {
        Entry::Step(Step::Write(0, page)) => Superblock::read(page, u64::MAX),
        _ => None,
    });
    let blocks = first.expect("no home was made").0.blocks;
    let seed = std::env::var("FIRST").ok().and_then(|value| value.parse().ok()).unwrap_or(0);
    let (mut rng, mut disk) = (Rng::new(seed), SimulatedDisk::default());
    let (mut commit, mut flushes, mut cuts) = (0, 0, 0);
    for entry in &entries {
        let is_flush = matches!(entry, Entry::Step(Step::Flush));
        for _ in 0..if is_flush { CUTS } else { usize::from(rng.below(1000) < BETWEEN) } {
            let percent = rng.below(101);
            let left = disk.cut(&mut rng, percent);
            look(&left, blocks, commit).unwrap_or_else(|error| panic!("cut {cuts}, after {flushes} flushes: {error}"));
            cuts += 1;
        }
        match entry {
            Entry::Step(step) => disk.apply(step).unwrap(),
            Entry::Discard(first, count) => disk.discard(*first, *count),
        }
        if is_flush {
            flushes += 1;
            commit = newest(&disk, blocks);
        }
    }
    std::println!("{} entries, {flushes} flushes, {commit} commits, the power cut {cuts} times", entries.len());
}
