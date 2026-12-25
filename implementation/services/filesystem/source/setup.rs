// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The files before anyone uses them: what each start makes, moves and
//! takes out. There is no one to keep waiting yet, so all of it waits for
//! the disk.

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;

use proto::fs::FsError;

use crate::access::{PACKAGES, PRIVATE};
use crate::home::{Attempt, Home, Kind, Operation, ROOT, Stop};
use crate::renamed::{self, Moved};
use crate::samples::Samples;
use crate::slots::Disk;
use crate::{HOME, TMP, USER};

/// Directories every home has, in the first account's of a new home.
const HOME_DIRS: [&str; 5] = ["Documents", "Pictures", "Music", "Videos", "Desktop"];
/// Bytes of a file written at once.
const PIECE: usize = 1 << 20;
/// Runs of a file's blocks shared at once.
const RUNS: usize = 64;

/// The disk of a home that is in memory alone: it is never asked.
pub struct NoDisk;

impl Disk for NoDisk {
    fn read(&self, _: u64, _: usize) -> Result<Vec<u8>, FsError> {
        Err(FsError::Io)
    }

    fn write(&self, _: u64, _: Vec<u8>) -> Result<(), FsError> {
        Err(FsError::Io)
    }

    fn flush(&self) -> Result<(), FsError> {
        Err(FsError::Io)
    }
}

/// A home that no one uses yet.
pub struct Setup<'a> {
    pub home: &'a mut Home,
    pub disk: &'a dyn Disk,
    /// The directory that its paths begin at.
    pub root: u64,
    /// When the last change was made: no two are at the same time.
    now: i64,
}

/// What the path made of `names` leads to, from the directory `at`.
fn lookup(operation: &mut Operation, at: u64, names: &[&str]) -> Attempt<(u64, Kind)> {
    names.iter().try_fold((at, Kind::Directory), |(at, _), name| operation.lookup(at, name))
}

impl Setup<'_> {
    pub fn new<'a>(home: &'a mut Home, disk: &'a dyn Disk, now: i64) -> Setup<'a> {
        Setup { home, disk, root: ROOT, now }
    }

    pub fn now(&self) -> i64 {
        self.now
    }

    /// Makes one request.
    pub fn run<T>(&mut self, work: impl Fn(&mut Operation) -> Attempt<T>) -> Result<T, FsError> {
        self.now += 1;
        self.home.run(self.disk, self.now, work)
    }

    /// What a path leads to, if anything is there.
    pub fn find(&mut self, names: &[&str]) -> Result<Option<(u64, Kind)>, FsError> {
        let root = self.root;
        match self.run(|operation| lookup(operation, root, names)) {
            Ok(found) => Ok(Some(found)),
            Err(FsError::NotFound | FsError::NotDir) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Makes a directory, and those it is in, if they are not there: its
    /// number. There is room for it on a full disk too.
    pub fn make_directory(&mut self, names: &[&str]) -> Result<u64, FsError> {
        let root = self.root;
        self.run(|operation| {
            operation.may_use_reserve();
            let mut at = root;
            for name in names {
                at = match operation.lookup(at, name) {
                    Ok((object, Kind::Directory)) => object,
                    Ok(_) => return Err(FsError::NotDir.into()),
                    Err(Stop::Failed(FsError::NotFound)) => operation.create(at, name, Kind::Directory)?,
                    Err(stop) => return Err(stop),
                };
            }
            Ok(at)
        })
    }

    /// Writes a file whole, which is made if it is not there, as are the
    /// directories it is in: its number.
    pub fn write(&mut self, names: &[&str], contents: &[u8]) -> Result<u64, FsError> {
        let (name, directories) = names.split_last().ok_or(FsError::Invalid)?;
        let directory = self.make_directory(directories)?;
        let (first, rest) = contents.split_at(contents.len().min(PIECE));
        let object = self.run(|operation| {
            let object = match operation.lookup(directory, name) {
                Ok((object, _)) => object,
                Err(Stop::Failed(FsError::NotFound)) => operation.create(directory, name, Kind::File)?,
                Err(stop) => return Err(stop),
            };
            operation.replace(object, first).map(|()| object)
        })?;
        for (i, piece) in rest.chunks(PIECE).enumerate() {
            self.run(|operation| operation.write(object, ((i + 1) * PIECE) as u64, piece))?;
        }
        Ok(object)
    }

    /// Makes a file that has no name yet, with the contents of another, whose
    /// blocks it shares: its number.
    pub fn copy(&mut self, from: u64) -> Result<u64, FsError> {
        let copy = self.run(|operation| operation.create_unnamed())?;
        let mut next = Some(0);
        while let Some(at) = next {
            next = self.run(|operation| operation.share(from, copy, at, RUNS))?;
        }
        Ok(copy)
    }

    /// Takes away a file, if it is there.
    pub fn remove(&mut self, names: &[&str]) -> Result<(), FsError> {
        let (name, directories) = names.split_last().ok_or(FsError::Invalid)?;
        if self.find(names)?.is_none() {
            return Ok(());
        }
        let root = self.root;
        self.run(|operation| {
            let directory = lookup(operation, root, directories)?.0;
            operation.detach(directory, name)
        })
    }

    /// What a file holds, which is not large.
    pub fn read(&mut self, names: &[&str]) -> Result<Vec<u8>, FsError> {
        let root = self.root;
        self.run(|operation| {
            let object = lookup(operation, root, names)?.0;
            operation.read(object, 0, PIECE)
        })
    }

    /// Takes everything out of the root but `/home`: what was in `/tmp`
    /// before the start, however much, goes on being cleared later.
    fn empty_the_rest(&mut self) -> Result<(), FsError> {
        let mut after = String::new();
        loop {
            let entries = self.run(|operation| operation.list(ROOT, &after, 50))?;
            let Some(last) = entries.last() else { return Ok(()) };
            after.clone_from(&last.name);
            for entry in entries {
                if entry.name != HOME || entry.kind != Kind::Directory {
                    self.run(|operation| operation.detach(ROOT, &entry.name))?;
                }
            }
        }
    }

    /// Makes the files ready for a session: an empty `/tmp`, and in `/home`
    /// what every home has. One that holds nothing yet gets the first
    /// account's home, with the samples.
    pub fn prepare(&mut self, samples: &Samples) -> Result<Prepared, FsError> {
        self.empty_the_rest()?;
        self.make_directory(&[TMP, PRIVATE])?;
        let home = self.make_directory(&[HOME])?;
        let is_new = self.run(|operation| operation.list(home, "", 1))?.is_empty();
        let places = [&[HOME, PACKAGES][..], &[HOME, PRIVATE]];
        let mut has_changed = is_new;
        for place in places {
            // Made before anything else could make something there.
            has_changed |= self.find(place)?.is_none();
            self.make_directory(place)?;
        }
        if is_new {
            for name in HOME_DIRS {
                self.make_directory(&[HOME, USER, name])?;
            }
        }
        // A removed account takes its home with it, and a home that does not
        // say which samples it was given keeps what it has.
        let known = if is_new { Some(BTreeSet::new()) } else { Samples::known(self) };
        if let Some(mut known) = known
            && self.find(&[HOME, USER])?.is_some()
        {
            match samples
                .give(self, &mut known)
                .and_then(|has_new| if has_new { Samples::note(self, &known).map(|()| true) } else { Ok(false) })
            {
                Ok(has_new) => has_changed |= has_new,
                // They come once there is room for them.
                Err(FsError::NoSpace) => has_changed = true,
                Err(error) => return Err(error),
            }
        }
        let moved = renamed::move_private(self);
        has_changed |= moved.iter().any(|moved| moved.result.is_ok());
        Ok(Prepared { is_new, has_changed, moved })
    }
}

/// What a start found and did.
pub struct Prepared {
    /// There was nothing in `/home` yet.
    pub is_new: bool,
    /// Something in `/home` changed.
    pub has_changed: bool,
    /// The private directories of renamed services.
    pub moved: Vec<Moved>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const SONG: &[u8] = b"a song";
    const PHOTO: &[u8] = b"a photo";

    fn samples(files: &[(&'static str, &'static [u8])]) -> Samples {
        Samples::new(files.iter().copied())
    }

    fn new_home() -> Home {
        Home::format(1000, [1; 16], 0).unwrap().0
    }

    fn names(home: &mut Setup, path: &[&str]) -> Vec<String> {
        let directory = home.find(path).unwrap().unwrap().0;
        let entries = home.run(|operation| operation.list(directory, "", 100)).unwrap();
        entries.into_iter().map(|entry| entry.name).collect()
    }

    #[test]
    fn a_new_home_gets_what_every_home_has() {
        let mut home = new_home();
        let mut home = Setup::new(&mut home, &NoDisk, 0);
        let samples = samples(&[("samples/Music/song.qoa", SONG), ("bin/init", b"init")]);
        let made = home.prepare(&samples).unwrap();
        assert!(made.is_new && made.has_changed && made.moved.is_empty());
        assert_eq!(names(&mut home, &[]), ["home", "tmp"]);
        assert_eq!(names(&mut home, &["home"]), [".private", "packages", "user"]);
        assert_eq!(names(&mut home, &["tmp"]), [".private"]);
        assert_eq!(names(&mut home, &["home", "user"]), ["Desktop", "Documents", "Music", "Pictures", "Videos"]);
        assert_eq!(home.read(&["home", "user", "Music", "song.qoa"]).unwrap(), SONG);
        // The next start changes nothing.
        let again = home.prepare(&samples).unwrap();
        assert!(!again.is_new && !again.has_changed);
    }

    /// A sample that was deleted stays deleted, one that was changed stays
    /// changed, and one that is new comes.
    #[test]
    fn samples_come_once() {
        let mut home = new_home();
        let mut home = Setup::new(&mut home, &NoDisk, 0);
        home.prepare(&samples(&[("samples/a", SONG), ("samples/b", SONG)])).unwrap();
        let user = home.find(&["home", "user"]).unwrap().unwrap().0;
        home.run(|operation| operation.unlink(user, "a", false)).unwrap();
        home.write(&["home", "user", "b"], b"mine").unwrap();
        home.write(&["home", "user", "d"], b"mine too").unwrap();
        let later = samples(&[("samples/a", SONG), ("samples/b", SONG), ("samples/c", PHOTO), ("samples/d", PHOTO)]);
        assert!(home.prepare(&later).unwrap().has_changed);
        assert_eq!(home.find(&["home", "user", "a"]), Ok(None));
        for (name, contents) in [("b", &b"mine"[..]), ("c", PHOTO), ("d", b"mine too")] {
            assert_eq!(home.read(&["home", "user", name]).unwrap(), contents);
        }
        // Without its list, or the first account's home, it gets none.
        for path in [&["home", "user"][..], &["home", ".private"]] {
            let (name, above) = path.split_last().unwrap();
            let above = home.find(above).unwrap().unwrap().0;
            home.run(|operation| operation.detach(above, name)).unwrap();
            home.prepare(&samples(&[("samples/e", SONG)])).unwrap();
            assert_eq!(home.find(&["home", "user", "e"]), Ok(None));
        }
    }

    #[test]
    fn nothing_but_the_home_outlives_a_start() {
        let mut home = new_home();
        let mut home = Setup::new(&mut home, &NoDisk, 0);
        home.prepare(&samples(&[])).unwrap();
        home.write(&["tmp", "a", "b"], b"x").unwrap();
        (0..120).for_each(|i| _ = home.write(&[&std::format!("other {i}")], b"x").unwrap());
        home.write(&["home", "alice", "x"], b"x").unwrap();
        assert!(!home.prepare(&samples(&[])).unwrap().has_changed);
        assert_eq!(names(&mut home, &[]), ["home", "tmp"]);
        assert_eq!(names(&mut home, &["tmp"]), [".private"]);
        assert_eq!(home.read(&["home", "alice", "x"]).unwrap(), b"x");
    }

    /// A file larger than what is written at once.
    #[test]
    fn large_files_are_written_whole() {
        let mut home = new_home();
        let mut home = Setup::new(&mut home, &NoDisk, 0);
        let contents: Vec<u8> = (0..600_000u32).flat_map(u32::to_le_bytes).collect();
        let object = home.write(&["home", "large"], &contents).unwrap();
        assert!(home.run(|operation| operation.read(object, 0, contents.len() + 1)).unwrap() == contents);
        home.write(&["home", "large"], b"small").unwrap();
        assert_eq!(home.read(&["home", "large"]).unwrap(), b"small");
    }

    /// A start needs little, which there is on a full disk. A sample that
    /// there is no room for comes later, and no part of it before.
    #[test]
    fn a_full_disk_starts() {
        const LARGE: &[u8] = &[7; 3 * PIECE];
        let mut home = Home::format(2000, [1; 16], 0).unwrap().0;
        let mut home = Setup::new(&mut home, &NoDisk, 0);
        // (One that never had a sample gets none later.)
        home.prepare(&samples(&[("samples/a", SONG)])).unwrap();
        home.write(&["tmp", "a", "b"], b"x").unwrap();
        // Full to the last block that a file may have.
        for size in [50_000, 5000] {
            let mut count = 0;
            let full = loop {
                count += 1;
                if let Err(error) = home.write(&["home", "user", &std::format!("{size} {count}")], &vec![1; size]) {
                    break error;
                }
            };
            assert_eq!(full, FsError::NoSpace);
        }
        let later = samples(&[("samples/large", LARGE), ("samples/song", SONG)]);
        assert!(home.home.free() < 10);
        assert!(home.prepare(&later).is_ok());
        assert_eq!(names(&mut home, &["tmp"]), [".private"]);
        assert_eq!(home.find(&["home", "user", "large"]), Ok(None));
        // Once someone made room, it comes.
        for count in 1..100 {
            home.remove(&["home", "user", &std::format!("50000 {count}")]).unwrap();
        }
        while let Some(object) = home.run(|operation| operation.to_clear(0)).unwrap() {
            while !home.run(|operation| operation.clear(object, 100)).unwrap() {}
        }
        (0..3).for_each(|_| _ = home.home.seal(0).map(|_| home.home.durable()));
        assert!(home.prepare(&later).unwrap().has_changed);
        assert!(home.read(&["home", "user", "large"]).unwrap() == LARGE[..PIECE]);
        assert_eq!(home.read(&["home", "user", "song"]).unwrap(), SONG);
    }
}
