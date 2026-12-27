// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The home that a disk holds, as a start finds it ([`open`]). One of
//! versions up to 0.2 ([`Old`]) is moved to the format of today first
//! (documentation/FILESYSTEM.md).
//!
//! The new home is made beside the old one, in the rest of the disk, and
//! nothing of the old one is touched until the new one is whole and on the
//! disk. The guard then takes the place of the old home's header, or that is
//! cleared, and the new one counts. A power cut before that leaves the old
//! home, and the next start begins again. The files are read and written as
//! a stream, so that a home larger than memory is moved too.
//!
//! An old home holds local time, as the clock was when it was written, and a
//! new one UTC.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use encryption::Key;
use proto::fs::FsError;

use crate::HOME;
use crate::home::{BLOCK, Cover, GROUP, Home, Kind, Operation, ROOT, Step, Stop, Unopened};
use crate::samples::Samples;
use crate::setup::{NoDisk, Setup};
use crate::slots::{self, Disk, Ignored, Old};
use crate::snapshot::{ReadError, Records};

/// The directory that an old home comes in until all of it is there.
const MOVING: &str = "moving";
/// Blocks that wait in memory at the most, before the move saves them (the
/// tests' homes are small).
const UNSAVED: usize = if cfg!(test) { 50 } else { 8192 };
/// Bytes that each file, directory and piece of contents may take besides
/// its contents, at the most, as far as an estimate goes.
const EACH: u64 = 600;
/// Bytes of contents that lie in one place, at least, in a new home.
const PIECE: u64 = 128 << 10;

/// A home ready for a session.
pub struct Ready {
    pub home: Home,
    /// What its blocks are encrypted with, if they are.
    pub cover: Option<Cover>,
    /// What the disk is to be given before anything else.
    pub steps: Vec<Step>,
    pub found: Found,
}

/// Where a home came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// The disk was a new one, and this is its first home.
    New,
    /// It is as it was last saved.
    Whole,
    /// The disk had lost some of the last save, or may have, and this is as
    /// of the one before.
    Older,
    /// It was an old home, which was moved: so many files and directories.
    Moved(u64),
}

/// Why a disk gives no home that can be changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// It holds no home that can be opened. It is not to be written.
    Unopened(Unopened),
    /// It has too little room for a home.
    Small,
    /// It holds this old home, which can be read, but there is too little
    /// room to move it.
    Full(Old),
    /// The disk failed while a home was made or moved.
    Failed(FsError),
}

/// When a home is opened.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    /// In nanoseconds of UTC since 1970.
    pub now: i64,
    /// How far local time is ahead of it.
    pub ahead: i64,
}

/// Opens the home on a disk of `sectors` sectors, with its key if it is
/// encrypted. A disk that never held one gets one, whose number is `id`; an
/// old one is moved. `ignored` is told of slots that hold something that is
/// not used.
pub fn open(
    disk: &dyn Disk,
    sectors: u64,
    key: Option<&Key>,
    (id, moment): ([u8; 16], Moment),
    samples: &Samples,
    ignored: &mut dyn FnMut(u64, Ignored),
) -> Result<Ready, Unusable> {
    let blocks = sectors / (BLOCK / slots::SECTOR) as u64;
    let is_guarded = Home::is_guarded(disk).ok_or(Unusable::Unopened(Unopened::Unreadable))?;
    let mut is_old = false;
    if !is_guarded {
        let (found, passed_over) = slots::find(disk, sectors);
        is_old = !found.is_empty() || !passed_over.is_empty();
        // One that the disk does not give now may be whole all the same.
        let mut is_unread = false;
        for (slot, why) in passed_over {
            is_unread |= why == Ignored::Unread;
            ignored(slot, why);
        }
        for old in found {
            let mut size = Size { samples, sampled: BTreeSet::new(), contents: 0, records: 0, pieces: 0 };
            match old.read(disk, &mut size) {
                Ok(()) => return move_home(disk, blocks, old, &size, (id, moment)),
                Err(why) => {
                    is_unread |= why == Ignored::Unread;
                    ignored(old.slot, why);
                }
            }
        }
        if is_unread {
            return Err(Unusable::Unopened(Unopened::Unreadable));
        }
    }
    let mut opened = match Home::open_with(disk, blocks, key) {
        Ok(opened) => opened,
        Err(Unopened::Empty) if !is_old => {
            let (home, steps) = Home::format(blocks, id, moment.now).ok_or(Unusable::Small)?;
            return Ok(Ready { home, cover: None, steps, found: Found::New });
        }
        Err(Unopened::Empty) => return Err(Unusable::Unopened(Unopened::Unreadable)),
        Err(why) => return Err(Unusable::Unopened(why)),
    };
    // One that an old home was being moved to counts if all of it came.
    if is_old && !is_whole(&mut opened.home, disk) {
        return Err(Unusable::Unopened(Unopened::Unreadable));
    }
    let found = if opened.is_older { Found::Older } else { Found::Whole };
    Ok(Ready { home: opened.home, cover: opened.cover, steps: opened.steps, found })
}

/// Whether a home that an old one was moved to has all of it.
fn is_whole(home: &mut Home, disk: &dyn Disk) -> bool {
    let mut home = Setup::new(home, disk, 0);
    matches!(home.find(&[HOME]), Ok(Some(_))) && matches!(home.find(&[MOVING]), Ok(None))
}

/// Moves an old home, which was read through and takes so much, to a new
/// home beside it, which takes its place once it is whole.
fn move_home(
    disk: &dyn Disk,
    blocks: u64,
    old: Old,
    size: &Size,
    (id, moment): ([u8; 16], Moment),
) -> Result<Ready, Unusable> {
    let now = moment.now;
    let (mut home, steps) = Home::format_beside(old.blocks(), blocks, GROUP, id, now)
        .filter(|(home, _)| home.free() > size.blocks())
        .ok_or(Unusable::Full(old))?;
    let why = |error| if error == FsError::NoSpace { Unusable::Full(old) } else { Unusable::Failed(error) };
    Home::put_steps(disk, &steps).map_err(Unusable::Failed)?;
    let mut target = Setup::new(&mut home, disk, now);
    target.root = target.make_directory(&[MOVING]).map_err(why)?;
    fill(&mut target, disk, &old, size.samples, (moment.ahead, None)).map_err(|error| match error {
        Ignored::Unrestored(ReadError::Stopped(error)) => why(error),
        _ => Unusable::Unopened(Unopened::Unreadable),
    })?;
    // It gets its place with the last save.
    let from = target.root;
    target
        .run(|operation| {
            operation.rename((from, HOME), (ROOT, HOME), false, false)?;
            operation.unlink(ROOT, MOVING, false)
        })
        .map_err(why)?;
    save(target.home, disk, now).map_err(Unusable::Failed)?;
    Home::put_steps(disk, &home.take_over(old.blocks())).map_err(Unusable::Failed)?;
    Ok(Ready { home, cover: None, steps: Vec::new(), found: Found::Moved(size.records) })
}

/// Reads an old home into one in memory, for a disk with too little room to
/// move it: `home` can only be read then. `NoSpace` if it takes more memory
/// than `memory_left` says there is.
pub fn load(
    disk: &dyn Disk,
    old: &Old,
    home: &mut Home,
    moment: Moment,
    samples: &Samples,
    memory_left: fn() -> u64,
) -> Result<(), Ignored> {
    fill(&mut Setup::new(home, &NoDisk, moment.now), disk, old, samples, (moment.ahead, Some(memory_left)))?;
    home.only_read();
    Ok(())
}

/// Saves what a home has so far.
fn save(home: &mut Home, disk: &dyn Disk, now: i64) -> Result<(), FsError> {
    let steps = home.seal(now).ok_or(FsError::Io)?;
    Home::put_steps(disk, &steps)?;
    home.durable();
    Ok(())
}

/// Reads an old home, whose times are `ahead` of UTC, into a new one, which
/// is saved as it fills, or stays in the memory that is left.
fn fill(
    target: &mut Setup,
    disk: &dyn Disk,
    old: &Old,
    samples: &Samples,
    (ahead, memory_left): (i64, Option<fn() -> u64>),
) -> Result<(), Ignored> {
    let stopped = |error: FsError| Ignored::Unrestored(ReadError::Stopped(error));
    let (given, sampled, times) = (BTreeSet::new(), BTreeMap::new(), Vec::new());
    let mut filling =
        Filling { target, samples, ahead, memory_left, given, sampled, directory: None, file: None, times };
    old.read(disk, &mut filling)?;
    let Filling { target, given, times, .. } = filling;
    // Also if there was nothing in it.
    target.make_directory(&[HOME]).and_then(|_| Samples::note(target, &given)).map_err(stopped)?;
    // What came into a directory changed its time.
    let set = |operation: &mut Operation, few: &[(u64, i64)]| {
        few.iter().try_for_each(|&(object, time)| operation.set_modified(object, time))
    };
    times.chunks(64).try_for_each(|few| target.run(|operation| set(operation, few))).map_err(stopped)
}

/// What an old home takes in one of today.
struct Size<'a> {
    samples: &'a Samples,
    /// Those that files in it have.
    sampled: BTreeSet<String>,
    contents: u64,
    records: u64,
    pieces: u64,
}

impl Size<'_> {
    /// The blocks that it needs, at the most, and as much again of what is
    /// not contents, as a home that is full could not be changed.
    fn blocks(&self) -> u64 {
        self.contents + 2 * ((self.records + self.pieces) * EACH).div_ceil(BLOCK as u64)
    }
}

impl Records for Size<'_> {
    fn known_sample(&mut self, _: &str) -> Result<(), FsError> {
        Ok(())
    }

    fn directory(&mut self, _: &[&str], _: i64) -> Result<(), FsError> {
        self.records += 1;
        Ok(())
    }

    fn file(&mut self, _: &[&str], _: i64, size: u64) -> Result<(), FsError> {
        self.records += 1;
        self.contents += size.div_ceil(BLOCK as u64);
        self.pieces += size.div_ceil(PIECE);
        Ok(())
    }

    fn contents(&mut self, _: &[u8]) -> Result<(), FsError> {
        Ok(())
    }

    fn sample_file(&mut self, _: &[&str], _: i64, sample: &str) -> Result<(), FsError> {
        let size = self.samples.get(sample).map_or(0, |contents| contents.len() as u64);
        self.records += 1;
        self.pieces += size.div_ceil(PIECE);
        // All that have it share its blocks.
        if self.sampled.insert(sample.into()) {
            self.contents += size.div_ceil(BLOCK as u64);
        }
        Ok(())
    }
}

/// An old home's records on their way into a new home.
struct Filling<'a, 'b> {
    target: &'a mut Setup<'b>,
    samples: &'a Samples,
    /// How far the times of the records are ahead of UTC.
    ahead: i64,
    /// How much memory is left, if it stays in memory. One on a disk is saved
    /// from time to time.
    memory_left: Option<fn() -> u64>,
    given: BTreeSet<String>,
    /// The first file that has each sample's contents.
    sampled: BTreeMap<String, u64>,
    /// The last file's directory: its path, and its number.
    directory: Option<(Vec<String>, u64)>,
    /// The file whose contents come, how much of them did, and its time;
    /// `None` if it was left out.
    file: Option<(u64, u64, i64)>,
    /// The directories' times.
    times: Vec<(u64, i64)>,
}

impl Filling<'_, '_> {
    /// The time of a record in UTC. 0 is one that is not known.
    fn utc(&self, time: i64) -> i64 {
        if time == 0 { 0 } else { time.saturating_sub(self.ahead) }
    }

    /// Makes a file, unless something is in its way.
    fn make(&mut self, path: &[&str]) -> Result<Option<u64>, FsError> {
        let Some((name, above)) = path.split_last() else { return Ok(None) };
        let directory = match &self.directory {
            Some((names, object)) if names == above => *object,
            _ => match left_out(self.target.make_directory(above))? {
                Some(object) => object,
                None => return Ok(None),
            },
        };
        self.directory = Some((above.iter().map(|name| String::from(*name)).collect(), directory));
        left_out(self.target.run(|operation| operation.create(directory, name, Kind::File)))
    }

    /// Changes the new home, and saves it if much waits.
    fn change(&mut self, work: impl Fn(&mut Operation) -> Result<(), Stop>) -> Result<(), FsError> {
        self.target.run(work)?;
        match self.memory_left {
            Some(memory_left) if memory_left() == 0 => Err(FsError::NoSpace),
            None if self.target.home.stuck() > UNSAVED => save(self.target.home, self.target.disk, self.target.now()),
            _ => Ok(()),
        }
    }
}

/// What cannot go where its record says (a file is in the way of a
/// directory) is left out: `None`.
fn left_out<T>(result: Result<T, FsError>) -> Result<Option<T>, FsError> {
    match result {
        Ok(made) => Ok(Some(made)),
        Err(FsError::Exists | FsError::NotDir | FsError::IsDir | FsError::NotFound | FsError::Invalid) => Ok(None),
        Err(error) => Err(error),
    }
}

impl Records for Filling<'_, '_> {
    fn known_sample(&mut self, sample: &str) -> Result<(), FsError> {
        self.given.insert(sample.into());
        Ok(())
    }

    fn directory(&mut self, path: &[&str], modified: i64) -> Result<(), FsError> {
        let made = left_out(self.target.make_directory(path))?;
        self.times.extend(made.map(|object| (object, self.utc(modified))));
        Ok(())
    }

    fn file(&mut self, path: &[&str], modified: i64, _: u64) -> Result<(), FsError> {
        let modified = self.utc(modified);
        self.file = self.make(path)?.map(|object| (object, 0, modified));
        let Some((object, ..)) = self.file else { return Ok(()) };
        self.change(|operation| operation.set_modified(object, modified))
    }

    fn contents(&mut self, bytes: &[u8]) -> Result<(), FsError> {
        let Some((object, at, modified)) = self.file else { return Ok(()) };
        self.file = Some((object, at + bytes.len() as u64, modified));
        self.change(|operation| {
            operation.write(object, at, bytes)?;
            operation.set_modified(object, modified)
        })
    }

    /// A sample that is no longer in the system image is left out. The files
    /// that have the same one share its blocks, as they shared the image's.
    fn sample_file(&mut self, path: &[&str], modified: i64, sample: &str) -> Result<(), FsError> {
        let Some(contents) = self.samples.get(sample) else { return Ok(()) };
        self.file(path, modified, contents.len() as u64)?;
        let Some((object, _, modified)) = self.file else { return Ok(()) };
        if let Some(&first) = self.sampled.get(sample) {
            let copy = self.target.copy(first)?;
            return self.change(|operation| {
                operation.replace_with(object, copy)?;
                operation.set_modified(object, modified)
            });
        }
        self.sampled.insert(sample.into(), object);
        contents.chunks(BLOCK * 64).try_for_each(|piece| self.contents(piece))
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/moving/tests.rs"]
mod tests;
