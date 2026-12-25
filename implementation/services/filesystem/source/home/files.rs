// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Files, directories and symbolic links: what is known of each, and the
//! names that lead to them.
//!
//! Each is an *object*, with a number that is never used again. A name is
//! an item under its directory that leads to an object. Several may lead to
//! one file. A symbolic link holds a path, its target: this module gives it
//! as it is, and whoever looks a path up follows it.
//!
//! An object that no name leads to any more goes at once if it is small and
//! no one has it open. Else it goes on the list *to clear*, which is on the
//! disk too, and is cleared a piece at a time ([`Operation::clear`]): a
//! large file is removed in one small step, a directory with all that is
//! in it in another ([`Operation::detach`]), and a power cut loses no room.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use proto::fs::{FsError, MAX_PATH};

use super::contents::{MOST_BYTES, Run};
use super::items::{CLEAR, DETAILS, HOME, Item, NAME, RUN, key, split};
use super::operation::Operation;
use super::{Attempt, FEW, Stop, array, set, u16_at, u32_at, u64_at};
use crate::paths::MAX_NAME;

/// The root directory, which `/home` and `/tmp` are in.
pub const ROOT: u64 = 1;
/// The longest path from the root on.
const LONGEST: usize = MAX_PATH;
/// The most names that may lead to a file.
const MOST_LINKS: u32 = 1 << 16;
/// Names that cannot be names, passed over in one listing at the most.
const MOST_WRONG: usize = 1000;

/// What an object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File = 1,
    Directory = 2,
    /// A symbolic link.
    Link = 3,
}

impl Kind {
    fn read(byte: u8) -> Result<Kind, FsError> {
        match byte {
            1 => Ok(Kind::File),
            2 => Ok(Kind::Directory),
            3 => Ok(Kind::Link),
            _ => Err(FsError::Io),
        }
    }
}

/// What is known of an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    pub kind: Kind,
    /// Its contents are in the tree itself, or it has none.
    pub(super) is_small: bool,
    /// It can be run: an ELF executable, or a script that names its
    /// interpreter.
    pub is_program: bool,
    /// Its permission bits, if someone gave it any
    /// ([`permissions`](Self::permissions)).
    pub mode: Option<u16>,
    /// Names that lead to it.
    pub links: u32,
    pub owner: u32,
    pub group: u32,
    /// Bytes of a file or of a link's target, or names in a directory.
    pub size: u64,
    /// Blocks its contents take (0 for a directory).
    pub blocks: u64,
    /// When its contents changed, when it or its details did, and when it
    /// was made: in nanoseconds of UTC since 1970.
    pub modified: i64,
    pub changed: i64,
    pub created: i64,
    /// The object that its contents are items of (0 for a directory).
    pub(super) contents: u64,
    /// The directory it is in; of a file, the one it was last put in.
    pub(super) parent: u64,
    /// Of a directory, the bytes of its name, and how much longer than its
    /// own the longest path in it may be.
    pub(super) name: u32,
    pub(super) below: u32,
}

impl Details {
    const BYTES: usize = 72;
    const SMALL: u8 = 1;
    const PROGRAM: u8 = 2;
    const MODE: u8 = 4;

    /// Those of a new object, made at `now`.
    pub(super) fn new(kind: Kind, contents: u64, parent: u64, now: i64) -> Details {
        Details {
            kind,
            is_small: true,
            is_program: false,
            mode: None,
            links: 1,
            owner: 1000,
            group: 1000,
            size: 0,
            blocks: 0,
            modified: now,
            changed: now,
            created: now,
            contents,
            parent,
            name: 0,
            below: 0,
        }
    }

    /// Its permission bits: those it was given, or else those that every
    /// such object has, by which programs can be run.
    pub fn permissions(&self) -> u16 {
        self.mode.unwrap_or(match self.kind {
            Kind::Directory => 0o755,
            Kind::File if self.is_program => 0o755,
            Kind::File => 0o644,
            Kind::Link => 0o777,
        })
    }

    /// Whether it is a program that someone may run.
    pub fn is_executable(&self) -> bool {
        self.kind == Kind::File && self.is_program && self.permissions() & 0o111 != 0
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        let mut bytes = [0; Details::BYTES].to_vec();
        bytes[0] = self.kind as u8;
        let flags = [
            (self.is_small, Details::SMALL),
            (self.is_program, Details::PROGRAM),
            (self.mode.is_some(), Details::MODE),
        ];
        bytes[1] = flags.into_iter().filter(|(is, _)| *is).map(|(_, flag)| flag).sum();
        set(&mut bytes, 2, &self.mode.unwrap_or(0).to_le_bytes());
        for (i, number) in [self.links, self.owner, self.group].into_iter().enumerate() {
            set(&mut bytes, 4 + 4 * i, &number.to_le_bytes());
        }
        let blocks = match self.kind {
            Kind::File | Kind::Link => self.blocks,
            Kind::Directory => u64::from(self.name) << 32 | u64::from(self.below),
        };
        let times = [self.modified, self.changed, self.created].map(|time| time as u64);
        let numbers = [self.size, blocks].into_iter().chain(times).chain([self.contents, self.parent]);
        for (i, number) in numbers.enumerate() {
            set(&mut bytes, 16 + 8 * i, &number.to_le_bytes());
        }
        bytes
    }

    pub(super) fn read(bytes: &[u8]) -> Result<Details, FsError> {
        if bytes.len() != Details::BYTES {
            return Err(FsError::Io);
        }
        let (small, long) = (|i: usize| u32_at(bytes, 4 + 4 * i), |i: usize| u64_at(bytes, 16 + 8 * i));
        let kind = Kind::read(bytes[0])?;
        let (blocks, name, below) = match kind {
            Kind::File | Kind::Link => (long(1), 0, 0),
            Kind::Directory => (0, u32_at(bytes, 28), u32_at(bytes, 24)),
        };
        let details = Details {
            kind,
            is_small: bytes[1] & Details::SMALL != 0,
            is_program: bytes[1] & Details::PROGRAM != 0,
            mode: (bytes[1] & Details::MODE != 0).then(|| u16_at(bytes, 2)),
            links: small(0),
            owner: small(1),
            group: small(2),
            size: long(0),
            blocks,
            modified: long(2) as i64,
            changed: long(3) as i64,
            created: long(4) as i64,
            contents: long(5),
            parent: long(6),
            name,
            below,
        };
        if details.size.max(details.blocks) > MOST_BYTES { Err(FsError::Io) } else { Ok(details) }
    }
}

/// A name in a directory, and what it leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub object: u64,
    pub kind: Kind,
    /// `None` if they cannot be read: the rest of the directory still can.
    pub details: Option<Details>,
}

/// Whether an object may have this name.
fn is_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && name.len() <= MAX_NAME && !name.contains(['/', '\0'])
}

/// Whether a symbolic link may lead to this path.
fn is_target(target: &str) -> bool {
    !target.is_empty() && target.len() <= MAX_PATH && !target.contains('\0')
}

/// What a name leads to.
fn read_name(value: &[u8]) -> Result<(u64, Kind), FsError> {
    if value.len() != 9 {
        return Err(FsError::Io);
    }
    Ok((u64_at(value, 0), Kind::read(value[8])?))
}

impl Operation<'_> {
    /// What is known of an object.
    pub fn details(&mut self, object: u64) -> Attempt<Details> {
        let bytes = self.get(&key(object, DETAILS, &[]))?.ok_or(FsError::NotFound)?;
        Ok(Details::read(&bytes)?)
    }

    pub(super) fn set_details(&mut self, object: u64, details: &Details) {
        self.put(key(object, DETAILS, &[]), details.bytes());
    }

    /// The details of a file.
    pub(super) fn file(&mut self, object: u64) -> Attempt<Details> {
        let details = self.details(object)?;
        match details.kind {
            Kind::File => Ok(details),
            Kind::Directory => Err(FsError::IsDir.into()),
            // Whoever looks a path up follows a link, and never gets here.
            Kind::Link => Err(FsError::Loop.into()),
        }
    }

    /// The details of a directory.
    fn directory(&mut self, object: u64) -> Attempt<Details> {
        let details = self.details(object)?;
        if details.kind == Kind::Directory { Ok(details) } else { Err(FsError::NotDir.into()) }
    }

    /// The number of a new object.
    pub(super) fn new_object(&mut self) -> u64 {
        self.next_object += 1;
        self.next_object - 1
    }

    /// What `name` in a directory leads to.
    pub fn lookup(&mut self, directory: u64, name: &str) -> Attempt<(u64, Kind)> {
        if let Some(value) = self.get(&key(directory, NAME, name.as_bytes()))? {
            return Ok(read_name(&value)?);
        }
        self.directory(directory)?;
        Err(FsError::NotFound.into())
    }

    /// What the path made of `names` leads to, from the root. No symbolic
    /// link on the way is followed.
    pub fn find(&mut self, names: &[&str]) -> Attempt<(u64, Kind)> {
        let mut found = (ROOT, Kind::Directory);
        for name in names {
            if found.1 != Kind::Directory {
                return Err(FsError::NotDir.into());
            }
            found = self.lookup(found.0, name)?;
        }
        Ok(found)
    }

    /// Whether a name can be given in a directory: `Exists` if it is taken.
    fn is_vacant(&mut self, directory: u64, name: &str) -> Attempt<()> {
        if !is_name(name) {
            return Err(FsError::Invalid.into());
        }
        match self.lookup(directory, name) {
            Ok(_) => Err(FsError::Exists.into()),
            Err(Stop::Failed(FsError::NotFound)) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Gives an object this name in a directory, in which it is vacant.
    fn add_name(&mut self, directory: u64, name: &str, object: u64, details: &mut Details) -> Attempt<()> {
        let mut above = self.directory(directory)?;
        if above.links == 0 {
            // It was removed, and someone has it open. Nothing would ever
            // clear what this name leads to.
            return Err(FsError::NotFound.into());
        }
        above.size += 1;
        (above.modified, above.changed) = (self.now, self.now);
        self.set_details(directory, &above);
        details.parent = directory;
        if details.kind == Kind::Directory {
            details.name = name.len() as u32;
        }
        self.set_details(object, details);
        let mut value = object.to_le_bytes().to_vec();
        value.push(details.kind as u8);
        self.put(key(directory, NAME, name.as_bytes()), value);
        self.lengthen(directory, details.below.saturating_add(name.len() as u32 + 1))
    }

    /// Takes a name out of a directory.
    fn take_name(&mut self, directory: u64, name: &str) -> Attempt<()> {
        let mut details = self.directory(directory)?;
        details.size = details.size.saturating_sub(1);
        (details.modified, details.changed) = (self.now, self.now);
        self.set_details(directory, &details);
        self.remove(key(directory, NAME, name.as_bytes()));
        Ok(())
    }

    /// Notes that paths in a directory are up to `most` bytes longer than
    /// its own, and so in those it is in, as far up as that is news.
    /// `Invalid` if one would be too long: every file can be named by its
    /// path, and a directory that moves need not be looked through for it.
    fn lengthen(&mut self, directory: u64, most: u32) -> Attempt<()> {
        let (mut at, mut most) = (directory, most);
        loop {
            if most as usize > LONGEST {
                return Err(FsError::Invalid.into());
            }
            let mut details = self.directory(at)?;
            if details.below >= most {
                return Ok(());
            }
            details.below = most;
            self.set_details(at, &details);
            if at == ROOT {
                return Ok(());
            }
            most += details.name.min(MAX_NAME as u32) + 1;
            at = details.parent;
        }
    }

    /// Makes an empty file or directory: its number.
    pub fn create(&mut self, directory: u64, name: &str, kind: Kind) -> Attempt<u64> {
        self.is_vacant(directory, name)?;
        let object = self.new_object();
        let contents = if kind == Kind::Directory { HOME } else { self.new_object() };
        self.add_name(directory, name, object, &mut Details::new(kind, contents, directory, self.now))?;
        Ok(object)
    }

    /// Makes a symbolic link to `target`, whatever is there, if anything:
    /// its number.
    pub fn create_link(&mut self, directory: u64, name: &str, target: &str) -> Attempt<u64> {
        if !is_target(target) {
            return Err(FsError::Invalid.into());
        }
        let object = self.create(directory, name, Kind::Link)?;
        let mut details = self.details(object)?;
        self.write_into(&mut details, 0, target.as_bytes())?;
        details.is_program = false;
        self.set_details(object, &details);
        Ok(object)
    }

    /// Where a symbolic link leads.
    pub fn target(&mut self, object: u64) -> Attempt<String> {
        let details = self.details(object)?;
        if details.kind != Kind::Link {
            return Err(FsError::Invalid.into());
        }
        let bytes = self.read_from(&details, 0, MAX_PATH)?;
        let target = String::from_utf8(bytes).ok().filter(|target| is_target(target));
        Ok(target.ok_or(FsError::Io)?)
    }

    /// Gives a file or a symbolic link one name more.
    pub fn link(&mut self, object: u64, directory: u64, name: &str) -> Attempt<()> {
        let mut details = self.details(object)?;
        match details.links {
            _ if details.kind == Kind::Directory => return Err(FsError::IsDir.into()),
            // It was removed, and someone has it open.
            0 => return Err(FsError::NotFound.into()),
            MOST_LINKS.. => return Err(FsError::TooMany.into()),
            _ => {}
        }
        self.is_vacant(directory, name)?;
        details.links += 1;
        details.changed = self.now;
        self.add_name(directory, name, object, &mut details)
    }

    /// Gives an object other permission bits, or says that another owner or
    /// group has it.
    pub fn set_attributes(
        &mut self,
        object: u64,
        mode: Option<u16>,
        owner: Option<u32>,
        group: Option<u32>,
    ) -> Attempt<()> {
        let mut details = self.details(object)?;
        details.mode = mode.map(|mode| mode & 0o7777).or(details.mode);
        details.owner = owner.unwrap_or(details.owner);
        details.group = group.unwrap_or(details.group);
        details.changed = self.now;
        self.set_details(object, &details);
        Ok(())
    }

    /// Makes an empty file that no name leads to yet, for work that is done
    /// in pieces. It is on the list to clear until [`name`](Self::name)
    /// gives it a name, so that what a power cut leaves of it goes.
    pub fn create_unnamed(&mut self) -> Attempt<u64> {
        let (object, contents) = (self.new_object(), self.new_object());
        self.set_details(object, &Details { links: 0, ..Details::new(Kind::File, contents, HOME, self.now) });
        self.put(key(HOME, CLEAR, &object.to_be_bytes()), Vec::new());
        Ok(object)
    }

    /// The details of a file that has no name yet.
    pub(super) fn unnamed(&mut self, object: u64) -> Attempt<Details> {
        let details = self.file(object)?;
        if details.links == 0 { Ok(details) } else { Err(FsError::Invalid.into()) }
    }

    /// Gives a file that has no name yet one.
    pub fn name(&mut self, object: u64, directory: u64, name: &str) -> Attempt<()> {
        let mut details = self.unnamed(object)?;
        self.is_vacant(directory, name)?;
        details.links = 1;
        (details.modified, details.changed) = (self.now, self.now);
        self.add_name(directory, name, object, &mut details)?;
        self.remove(key(HOME, CLEAR, &object.to_be_bytes()));
        Ok(())
    }

    fn is_empty(&mut self, directory: u64) -> Attempt<bool> {
        Ok(self.next_of(directory, NAME, &[], true)?.is_none())
    }

    /// Takes a name out of its directory, and with the last what it led to:
    /// a file, a link or an empty directory. One that is open (`is_open`)
    /// goes on the list to clear, and stays readable until it is cleared.
    pub fn unlink(&mut self, directory: u64, name: &str, is_open: bool) -> Attempt<()> {
        self.leaves = 0;
        let (object, kind) = self.lookup(directory, name)?;
        if kind == Kind::Directory && !self.is_empty(object)? {
            return Err(FsError::NotEmpty.into());
        }
        self.take_name(directory, name)?;
        self.drop_link(object, is_open)
    }

    /// Takes a name out of its directory, and what it led to with it, also a
    /// directory with all that is in it, however much. Nothing of it may be
    /// open.
    pub fn detach(&mut self, directory: u64, name: &str) -> Attempt<()> {
        self.leaves = 0;
        let (object, kind) = self.lookup(directory, name)?;
        self.take_name(directory, name)?;
        self.drop_link(object, kind == Kind::Directory)
    }

    /// One name less leads to an object. If none does, it goes, or on the
    /// list to clear if it has to stay for now.
    fn drop_link(&mut self, object: u64, stays: bool) -> Attempt<()> {
        let mut details = self.details(object)?;
        details.links = details.links.checked_sub(1).ok_or(FsError::Io)?;
        details.changed = self.now;
        if details.links == 0 {
            if !stays && self.clear_few(details.contents)? && self.clear_few(object)? {
                return Ok(());
            }
            self.put(key(HOME, CLEAR, &object.to_be_bytes()), Vec::new());
        }
        self.set_details(object, &details);
        Ok(())
    }

    /// Takes all items of an object out, if they are few: whether they were.
    pub(super) fn clear_few(&mut self, object: u64) -> Attempt<bool> {
        let is_nearly_full = self.home.is_nearly_full();
        let mut items = Vec::new();
        let mut after = key(object, 0, &[]);
        while let Some((key, value)) = self.next_under(object, &after)? {
            // Blocks take the most room to let go.
            let is_run = matches!(split(&key), Some((_, RUN, _)));
            if items.len() == FEW || is_run && is_nearly_full {
                return Ok(false);
            }
            after.clone_from(&key);
            items.push((key, value));
        }
        for (key, value) in items {
            self.clear_item(key, &value)?;
        }
        Ok(true)
    }

    /// The first item of an object after `after`, whatever its kind. There
    /// is none under the number that stands for no object: those are the
    /// home's own.
    fn next_under(&mut self, object: u64, after: &[u8]) -> Attempt<Option<Item>> {
        let next = self.next(after, false)?;
        Ok(next.filter(|(key, _)| object != HOME && key.starts_with(&object.to_be_bytes())))
    }

    /// Takes an item out, with the blocks or the object it leads to.
    fn clear_item(&mut self, key: Vec<u8>, value: &[u8]) -> Attempt<()> {
        match split(&key) {
            Some((_, RUN, rest)) => {
                let run = Run::read(self.home, rest, value)?;
                self.release(run.start, run.count())?;
            }
            Some((_, NAME, _)) => self.clear_name(value)?,
            _ => {}
        }
        self.remove(key);
        Ok(())
    }

    /// What a name in a directory that is being cleared leads to has one
    /// name less. A directory in it waits for its own turn, so that
    /// directories in directories take no more room at once.
    fn clear_name(&mut self, value: &[u8]) -> Attempt<()> {
        let Ok((object, _)) = read_name(value) else { return Ok(()) };
        match self.details(object) {
            Ok(details) if details.links > 0 => self.drop_link(object, details.kind == Kind::Directory),
            // In a damaged home a name may lead to nothing, or to what no
            // name should lead to any more.
            Ok(_) | Err(Stop::Failed(_)) => Ok(()),
            Err(Stop::Wait) => Err(Stop::Wait),
        }
    }

    /// The next object after `after` on the list to clear.
    pub fn to_clear(&mut self, after: u64) -> Attempt<Option<u64>> {
        let next = self.next_of(HOME, CLEAR, &after.to_be_bytes(), false)?;
        Ok(next.filter(|(rest, _)| rest.len() == 8).map(|(rest, _)| u64::from_be_bytes(array(&rest, 0))))
    }

    /// Clears up to `most` items of an object on the list to clear: whether
    /// it is gone.
    pub fn clear(&mut self, object: u64, most: usize) -> Attempt<bool> {
        self.leaves = 0;
        for _ in 0..self.home.at_once(most) {
            let Some((found, value)) = self.next_under(object, &key(object, 0, &[]))? else {
                self.remove(key(HOME, CLEAR, &object.to_be_bytes()));
                return Ok(true);
            };
            if found == key(object, DETAILS, &[]) {
                // Its contents are the next to clear.
                let contents = Details::read(&value)?.contents;
                if contents != HOME {
                    self.put(key(HOME, CLEAR, &contents.to_be_bytes()), Vec::new());
                }
            }
            self.clear_item(found, &value)?;
        }
        Ok(false)
    }

    /// Moves an object to a new name, or to another directory. What is there
    /// already goes, if `replaces`: a file or a link for one of these, an
    /// empty directory for a directory (`is_open` as in
    /// [`unlink`](Self::unlink)).
    pub fn rename(
        &mut self,
        (from, name): (u64, &str),
        (to, new_name): (u64, &str),
        replaces: bool,
        is_open: bool,
    ) -> Attempt<()> {
        // It takes little room, and what it takes comes back.
        self.leaves /= 2;
        let (object, kind) = self.lookup(from, name)?;
        if !is_name(new_name) || to == object {
            return Err(FsError::Invalid.into());
        }
        if kind == Kind::Directory {
            self.is_outside(to, object)?;
        }
        let there = match self.lookup(to, new_name) {
            Ok(there) => Some(there),
            Err(Stop::Failed(FsError::NotFound)) => None,
            Err(error) => return Err(error),
        };
        if let Some((there, there_kind)) = there {
            if there == object {
                return Ok(());
            }
            match (kind, there_kind) {
                _ if !replaces => return Err(FsError::Exists.into()),
                (Kind::File | Kind::Link, Kind::Directory) => return Err(FsError::IsDir.into()),
                (Kind::Directory, Kind::File | Kind::Link) => return Err(FsError::NotDir.into()),
                (Kind::Directory, Kind::Directory) if !self.is_empty(there)? => {
                    return Err(FsError::NotEmpty.into());
                }
                _ => {
                    self.take_name(to, new_name)?;
                    self.drop_link(there, is_open)?;
                }
            }
        }
        self.take_name(from, name)?;
        let mut details = self.details(object)?;
        details.changed = self.now;
        self.add_name(to, new_name, object, &mut details)
    }

    /// `Invalid` if a directory is below `other`.
    fn is_outside(&mut self, directory: u64, other: u64) -> Attempt<()> {
        let mut at = directory;
        // No path is longer, so only a damaged tree has more above it.
        for _ in 0..=LONGEST / 2 {
            if at == ROOT {
                return Ok(());
            }
            at = self.directory(at)?.parent;
            if at == other {
                return Err(FsError::Invalid.into());
            }
        }
        Err(FsError::Io.into())
    }

    /// Up to `most` names of a directory after `after`, in the order of
    /// their bytes, with what each leads to.
    pub fn list(&mut self, directory: u64, after: &str, most: usize) -> Attempt<Vec<Entry>> {
        self.directory(directory)?;
        let (mut entries, mut wrong) = (Vec::new(), 0);
        let mut after = after.as_bytes().to_vec();
        while entries.len() < most {
            let Some((name, value)) = self.next_of(directory, NAME, &after, false)? else { break };
            // Only a damaged directory has a name that cannot be one, or
            // that leads nowhere: it is passed over.
            if let Some(name) = core::str::from_utf8(&name).ok().filter(|name| is_name(name))
                && let Ok((object, kind)) = read_name(&value)
            {
                entries.push(Entry { name: name.to_string(), object, kind, details: None });
            } else if wrong == MOST_WRONG {
                return Err(FsError::Io.into());
            } else {
                wrong += 1;
            }
            after = name;
        }
        // All that is missing is asked for at once.
        let mut is_waiting = false;
        for entry in &mut entries {
            match self.details(entry.object) {
                Ok(details) => entry.details = Some(details),
                Err(Stop::Wait) => is_waiting = true,
                Err(Stop::Failed(_)) => {}
            }
        }
        if is_waiting { Err(Stop::Wait) } else { Ok(entries) }
    }

    /// Says when an object's contents changed.
    pub fn set_modified(&mut self, object: u64, time: i64) -> Attempt<()> {
        let mut details = self.details(object)?;
        (details.modified, details.changed) = (time, self.now);
        self.set_details(object, &details);
        Ok(())
    }
}
