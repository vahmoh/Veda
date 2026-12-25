// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Where the files that can be changed are kept, as the service starts.
//!
//! They are on the home disk ([`disk`](crate::disk)). There they are as the
//! last save left them, whatever happened then. A disk that never held a
//! home gets one, and one of a version up to 0.2 is moved to the format of
//! today (`filesystem::moving`).
//!
//! If something is wrong with the disk, nothing on it is written that may be
//! someone's files. A home that is damaged, or too large to be moved, can be
//! read then, and the rest is in memory. One that cannot be read at all, or
//! is encrypted and was not unlocked, is left as it is, and all of the files
//! are in memory, as in a live system: nothing is kept.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;

use encryption::Key;
use proto::fs::{FsError, Trouble};
use runtime::println;

use filesystem::HOME;
use filesystem::files::Files;
use filesystem::home::{BLOCK, Home, Unopened};
use filesystem::moving::{self, Found, Moment, Ready, Unusable};
use filesystem::samples::Samples;
use filesystem::setup::{NoDisk, Prepared, Setup};
use filesystem::volume::Volume;

use crate::disk::{self, HomeDisk, Tasks};
use crate::reserve::Cache;
use crate::{key, memory_left};

/// Blocks of the home disk in memory: a part of all memory, within these
/// bounds, and in the memory that is free otherwise more.
const CACHE_PART: u64 = 16;
const LEAST_CACHE: u64 = 32 << 20;
const MOST_CACHE: u64 = 512 << 20;
const RESERVE_PART: u64 = 4;
const MOST_RESERVE: u64 = 4 << 30;

/// Where `/home` is to be, as the service's arguments say (the kernel
/// command line's).
enum Where {
    /// In memory, without looking for a disk: a live system (`live`).
    Memory,
    /// On the home disk that a development machine gives Veda, if it has one.
    Disk,
    /// On the home partition of an installed Veda (`home=<GUID>`): the
    /// service its disk's driver serves it as.
    Partition(String),
    /// `home=` names no partition: in memory, not on whatever disk there may
    /// be.
    Unknown,
}

impl Where {
    fn read() -> Where {
        let arguments = runtime::env::args();
        if arguments.iter().any(|argument| argument == "live") {
            return Where::Memory;
        }
        let Some(text) = arguments.iter().find_map(|argument| argument.strip_prefix("home=")) else {
            return Where::Disk;
        };
        proto::block::partition_service(text).map_or_else(
            || {
                println!("home={} names no partition", text);
                Where::Unknown
            },
            Where::Partition,
        )
    }

    /// The disk, or why there is none.
    fn disk(&self) -> Result<HomeDisk, NotKept> {
        let (found, why) = match self {
            Where::Memory => (None, NotKept { why: "live system".into(), trouble: None }),
            Where::Disk => (disk::connect(None), NotKept { why: "no home disk".into(), trouble: None }),
            Where::Partition(service) => (disk::connect(Some(service)), NOT_FOUND.into()),
            Where::Unknown => (None, NOT_FOUND.into()),
        };
        found.ok_or(why)
    }
}

const NOT_FOUND: &str = "the home partition was not found";

/// Why nothing in `/home` is kept, for the log, and whether that is something
/// that a person should know.
struct NotKept {
    why: String,
    trouble: Option<Trouble>,
}

impl From<&str> for NotKept {
    fn from(why: &str) -> NotKept {
        NotKept { why: format!("{why}: nothing is kept"), trouble: Some(Trouble::NotOpened) }
    }
}

/// The files, ready for a session.
pub struct Started {
    pub files: Files,
    /// What is in `/home` is there after the next start too.
    pub is_home_kept: bool,
    /// What is wrong with it.
    pub trouble: Option<Trouble>,
    /// The disk that one of their volumes is on.
    pub disk: Option<Tasks>,
}

/// How far local time is ahead of UTC, in nanoseconds: a whole number of
/// minutes. (The kernel's clocks stay as far apart as they are at first.)
pub fn ahead_of_utc() -> i64 {
    const MINUTE: i64 = 60_000_000_000;
    let ahead = runtime::time::unix_time_ns() as i64 - runtime::time::utc_time_ns() as i64;
    (ahead + MINUTE / 2).div_euclid(MINUTE) * MINUTE
}

fn utc() -> i64 {
    runtime::time::utc_time_ns() as i64
}

fn total_memory() -> u64 {
    runtime::object::system_info().map_or(0, |info| info.total_memory)
}

/// What a home and its disk are to become.
struct Opened {
    volume: Volume,
    disk: Option<Tasks>,
    trouble: Option<Trouble>,
    /// If it can only be read, the number of its `/home`.
    only_read: Option<u64>,
}

/// Makes the files ready: with everyone's home from where it is kept, or,
/// failing that, a new one with the samples among the system image's `files`.
pub fn start(files: impl Iterator<Item = (&'static str, &'static [u8])>) -> Started {
    let samples = Samples::new(files);
    // Taken in any case: it is wiped where it came, and here in the end.
    let key = key::take();
    let opened = Where::read().disk().and_then(|disk| open(disk, key.as_ref(), &samples));
    let opened = match opened {
        Ok(Opened { volume, disk, trouble, only_read: None }) => {
            return Started { files: Files::new(volume, None, utc, memory_left), is_home_kept: true, trouble, disk };
        }
        Ok(opened) => Ok(opened),
        Err(NotKept { why, trouble }) => {
            println!("home directory in memory ({})", why);
            Err(trouble)
        }
    };
    let mut home = in_memory();
    let prepared = Setup::new(&mut home, &NoDisk, utc()).prepare(&samples);
    if let Err(error) = prepared {
        println!("cannot make /tmp and /home: {}", error);
    }
    let volume = Volume::in_memory(home, utc);
    let (home, disk, trouble) = match opened {
        Ok(Opened { volume, disk, trouble, only_read }) => (only_read.map(|home| (volume, home)), disk, trouble),
        Err(trouble) => (None, None, trouble),
    };
    Started { is_home_kept: home.is_some(), files: Files::new(volume, home, utc, memory_left), trouble, disk }
}

/// An empty home that is on no disk, as large as memory.
fn in_memory() -> Home {
    let mut blocks = total_memory() / BLOCK as u64;
    loop {
        // (No memory is too small for one, but for one that has no size.)
        match Home::format(blocks, [0; 16], utc()) {
            Some((home, _)) => return home,
            None => blocks = blocks.max(256) * 2,
        }
    }
}

/// Opens the home on a disk, with its key if it is encrypted, or says why it
/// is left as it is.
fn open(disk: HomeDisk, key: Option<&Key>, samples: &Samples) -> Result<Opened, NotKept> {
    let moment = Moment { now: utc(), ahead: ahead_of_utc() };
    // Random, or at least another than at any other time.
    let mut id = [0; 16];
    id[..8].copy_from_slice(&moment.now.to_le_bytes());
    let _ = runtime::object::try_random_bytes(&mut id);
    let mut ignored = |slot, why| println!("home snapshot in slot {} {}", slot, why);
    let ready = moving::open(&disk, disk.sectors, key, (id, moment), samples, &mut ignored);
    let old = match ready {
        Ok(ready) => return take_up(ready, disk, samples),
        Err(Unusable::Full(old)) => old,
        Err(Unusable::Unopened(Unopened::Locked)) => {
            let why = "the home disk is encrypted, and was not unlocked: nothing is kept".into();
            return Err(NotKept { why, trouble: Some(Trouble::Locked) });
        }
        Err(Unusable::Unopened(Unopened::Newer)) => {
            return Err("the home disk holds a home of a newer version of Veda, and is left as it is".into());
        }
        Err(Unusable::Unopened(_)) => {
            return Err("the home disk holds a home that could not be read, and is left as it is".into());
        }
        Err(Unusable::Small) => return Err("the home disk is too small".into()),
        Err(Unusable::Failed(error)) => return Err((&*format!("the home disk failed ({error})")).into()),
    };
    // One of an older version, which there is no room to move.
    let mut home = in_memory();
    if let Err(why) = moving::load(&disk, &old, &mut home, moment, samples, memory_left) {
        return Err((&*format!("the home disk holds a home of an older version that {why}")).into());
    }
    let at = home_of(&mut home, &NoDisk).ok_or("the home disk holds no files")?;
    println!("home directory restored from the home disk");
    println!("the home disk has too little room to move the home to today's format: it can only be read");
    let volume = Volume::in_memory(home, utc);
    Ok(Opened { volume, disk: None, trouble: Some(Trouble::ReadOnly), only_read: Some(at) })
}

/// The number of the directory `/home`, if it can be read.
fn home_of(home: &mut Home, disk: &dyn filesystem::slots::Disk) -> Option<u64> {
    let found = Setup::new(home, disk, utc()).find(&[HOME]);
    found.ok().flatten().map(|(object, _)| object)
}

/// Makes a home that was opened ready for a session.
fn take_up(ready: Ready, disk: HomeDisk, samples: &Samples) -> Result<Opened, NotKept> {
    let Ready { mut home, cover, mut steps, found } = ready;
    let prepared = if home.is_read_only() {
        Err(FsError::ReadOnly)
    } else {
        let covered = filesystem::home::Covered { disk: &disk, cover: cover.as_ref() };
        Setup::new(&mut home, &covered, utc()).prepare(samples)
    };
    let only_read = match &prepared {
        Ok(_) => None,
        Err(error) => {
            // Nothing is written to it then.
            home.only_read();
            steps.clear();
            let covered = filesystem::home::Covered { disk: &disk, cover: cover.as_ref() };
            let at = home_of(&mut home, &covered);
            Some(at.ok_or_else(|| NotKept::from(&*format!("the home disk holds a home that is damaged ({error})")))?)
        }
    };
    // (The installer leaves an encrypted home with nothing in it.)
    let is_new = prepared.as_ref().is_ok_and(|prepared| prepared.is_new);
    println!("home directory {}", if is_new { "new, on the home disk" } else { "restored from the home disk" });
    match found {
        Found::New | Found::Whole => {}
        Found::Older => println!("the disk had lost some of the last save: the home directory is as of the one before"),
        Found::Moved(count) => println!("moved the home directory to today's format: {} files and directories", count),
    }
    if let Err(error) = &prepared {
        println!("the home directory can only be read: {}", error);
    }
    let total = total_memory();
    let cache = (total / CACHE_PART).clamp(LEAST_CACHE, MOST_CACHE) as usize / BLOCK;
    let mut volume = Volume::new(home, cover, steps, cache, utc);
    if let Some(reserve) = Cache::new((total / RESERVE_PART).min(MOST_RESERVE) as usize / BLOCK) {
        volume.set_reserve(Box::new(reserve));
    }
    if let Ok(prepared) = prepared {
        say(&prepared);
        if prepared.has_changed {
            volume.changed(runtime::time::now_ns());
        }
    }
    let trouble = match found {
        _ if only_read.is_some() => Some(Trouble::ReadOnly),
        Found::Older => Some(Trouble::Older),
        Found::New | Found::Whole | Found::Moved(_) => None,
    };
    let tasks = Tasks::new(disk, usize::from(only_read.is_some()));
    Ok(Opened { volume, disk: Some(tasks), trouble, only_read })
}

/// Says which services' private directories were moved.
fn say(prepared: &Prepared) {
    for moved in &prepared.moved {
        let (from, to) = (moved.from, moved.to);
        match moved.result {
            Ok(()) => println!("moved /home/.private/{} to /home/.private/{}, its service's new name", from, to),
            Err(error) => println!("cannot move /home/.private/{} to /home/.private/{}: {}", from, to, error),
        }
    }
}
