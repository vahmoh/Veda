// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Trash: what the user deletes goes here rather than away, and can be
//! put back where it was or deleted for good.
//!
//! The layout is the home trash of freedesktop.org's Trash specification,
//! as Linux desktops keep it, in each home ([`Trash::of`]): its `files`
//! holds the items, and its `info` a `NAME.trashinfo` for each, saying
//! where it was and when it was deleted (in local time):
//!
//! ```text
//! [Trash Info]
//! Path=/home/user/Documents/Notes%20for%20Monday.txt
//! DeletionDate=2026-10-08T14:03:12
//! ```
//!
//! Every account has its own, in its home, which its programs reach and no
//! other's: the module's functions are the Trash of the account the
//! program runs as ([`Trash::mine`]); a program of the system's that acts
//! for whoever is signed in (the desktop shell) takes theirs by their home.
//!
//! An item keeps its name in the Trash unless an item there has it already
//! (then `notes (2).txt`). Its info is written first, as a file that must
//! not exist yet, which reserves the name against another program trashing
//! at the same time; then the item is renamed into `files` in one step
//! (`/home` and `/tmp` are one file system). Items in `files` without info
//! (put there some other way) have no known origin; info without an item
//! is ignored, and cleared away when the Trash is emptied.
//!
//! A symbolic link goes to the Trash itself, with the path it holds, and
//! comes back as it was; what it leads to stays where it is. Nothing here
//! goes into an item by a link, so that deleting it deletes only what is
//! in the Trash.
//!
//! Info is a file any program can write, and items are restored for the
//! user by programs that may reach more than the user's files (the agent,
//! a system service). So an item is put back only somewhere in its Trash's
//! home or `/tmp`, outside the Trash and any `.private` folder
//! ([`Trash::restorable`]), and only a bounded record is read.
//!
//! The parts that only handle text (info records, their paths and dates)
//! are pure and unit-tested on the host.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::ControlFlow;

use proto::fs::DirEntry;
use runtime::time::DateTime;

use alloc::boxed::Box;

use crate::fs::{Error, Fs, FsError, Hook, Progress, Result};
use crate::path::{TMP, file_name, home, is_within, join, natural_cmp, normalize, parent, unique_name};

const INFO_SUFFIX: &str = ".trashinfo";
const NS_PER_SEC: u64 = 1_000_000_000;
/// Names tried before giving up when other programs keep taking them.
const ATTEMPTS: usize = 64;
/// The largest info record read: a path (at most `MAX_PATH` bytes, each
/// escaped as three) and a date, with room to spare.
const MAX_INFO: usize = 3 * proto::fs::MAX_PATH + 1024;

/// Where an item in the Trash was, and when it was deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// Its path before it was deleted.
    pub origin: String,
    /// When it was deleted: nanoseconds since the epoch, local time (0 if
    /// not known).
    pub deleted: u64,
}

/// An item in the Trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Its name in the Trash's `files`.
    pub name: String,
    pub is_dir: bool,
    /// Bytes for a file, entries for a folder (as `DirEntry::size`).
    pub size: u64,
    /// `None` for an item put in the Trash without its info.
    pub info: Option<Info>,
}

impl Item {
    /// The name it had before it was deleted.
    pub fn original_name(&self) -> &str {
        self.info.as_ref().map(|i| file_name(&i.origin)).filter(|n| !n.is_empty()).unwrap_or(&self.name)
    }

    /// When it was deleted (0 if not known).
    pub fn deleted(&self) -> u64 {
        self.info.as_ref().map_or(0, |i| i.deleted)
    }
}

/// A home's Trash (see the module's comment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trash {
    home: String,
    /// `<home>/.local/share/Trash`, its items, and what is known of each.
    dir: String,
    files: String,
    info: String,
}

impl Trash {
    /// The Trash of the home `home`.
    pub fn of(home: &str) -> Trash {
        let dir = join(home, ".local/share/Trash");
        Trash { home: home.into(), files: join(&dir, "files"), info: join(&dir, "info"), dir }
    }

    /// The Trash of the account this program runs as.
    pub fn mine() -> &'static Trash {
        static MINE: runtime::sync::Mutex<Option<&'static Trash>> = runtime::sync::Mutex::new(None);
        let mut mine = MINE.lock();
        mine.get_or_insert_with(|| Box::leak(Box::new(Trash::of(home()))))
    }

    /// The Trash itself.
    pub fn dir(&self) -> &str {
        &self.dir
    }

    /// The folder of its items.
    pub fn files(&self) -> &str {
        &self.files
    }

    /// The path of its item called `name`.
    pub fn path(&self, name: &str) -> String {
        join(&self.files, name)
    }

    /// True for a path in the Trash, and for the folder of its items itself.
    pub fn contains(&self, path: &str) -> bool {
        is_within(path, &self.files)
    }

    /// The name of the item in the Trash that `path` is or lies within.
    pub fn item_name<'a>(&self, path: &'a str) -> Option<&'a str> {
        let rest = path.strip_prefix(self.files.as_str())?.strip_prefix('/')?;
        rest.split('/').next().filter(|n| !n.is_empty())
    }

    fn info_path(&self, name: &str) -> String {
        format!("{}/{name}{INFO_SUFFIX}", self.info)
    }

    /// Makes the Trash's folders if they are missing.
    pub fn ensure(&self, fs: &Fs) -> Result<()> {
        fs.mkdir_all(&self.files)?;
        fs.mkdir_all(&self.info)
    }

    /// Moves `path` to the Trash; returns its name there.
    pub fn put(&self, fs: &Fs, path: &str) -> Result<String> {
        if is_within(path, &self.dir) {
            return Err(Error::InTrash);
        }
        if is_within(&self.dir, path) {
            return Err(Error::HoldsTrash);
        }
        if fs.stat_link(path)?.read_only {
            return Err(Error::Fs(FsError::ReadOnly));
        }
        self.ensure(fs)?;
        let record = info_text(path, runtime::time::unix_time_ns());
        for _ in 0..ATTEMPTS {
            let name = unique_name(file_name(path), |n| fs.has_item(&self.path(n)) || fs.has_item(&self.info_path(n)));
            match fs.create_new(&self.info_path(&name), record.as_bytes()) {
                Ok(()) => {}
                Err(Error::Fs(FsError::Exists)) => continue,
                Err(e) => return Err(e),
            }
            match fs.rename(path, &self.path(&name)) {
                Ok(()) => return Ok(name),
                Err(e) => {
                    let _ = fs.remove(&self.info_path(&name));
                    if e != Error::Fs(FsError::Exists) {
                        return Err(e);
                    }
                }
            }
        }
        Err(Error::Fs(FsError::Exists))
    }

    /// What is known about the item called `name`.
    pub fn info(&self, fs: &Fs, name: &str) -> Option<Info> {
        let bytes = fs.read_limited(&self.info_path(name), MAX_INFO).ok()?;
        parse_info(core::str::from_utf8(&bytes).ok()?)
    }

    /// The items in the Trash, most recently deleted first.
    pub fn items(&self, fs: &Fs) -> Result<Vec<Item>> {
        let mut items: Vec<Item> = self
            .entries(fs)?
            .into_iter()
            .map(|e| Item { info: self.info(fs, &e.name), name: e.name, is_dir: e.is_dir, size: e.size })
            .collect();
        items.sort_by(|a, b| b.deleted().cmp(&a.deleted()).then_with(|| natural_cmp(&a.name, &b.name)));
        Ok(items)
    }

    /// What its folder of items has in it: nothing if there is none yet.
    fn entries(&self, fs: &Fs) -> Result<Vec<DirEntry>> {
        match fs.read_dir_links(&self.files) {
            Err(Error::Fs(FsError::NotFound)) => Ok(Vec::new()),
            entries => entries,
        }
    }

    /// How many items are in the Trash (from the size of its folder of
    /// items, which is its number of entries: one call, however full the
    /// Trash).
    pub fn count(&self, fs: &Fs) -> usize {
        fs.stat(&self.files).map_or(0, |s| if s.is_dir { s.size as usize } else { 0 })
    }

    /// Where an item whose info says it was at `origin` may be restored to:
    /// that path, normalised, if it is in the Trash's home or `/tmp`, and
    /// neither in the Trash nor in any `.private` folder (see the module's
    /// overview).
    pub fn restorable(&self, origin: &str) -> Option<String> {
        if !origin.starts_with('/') {
            return None;
        }
        let path = normalize(origin);
        let inside = [self.home.as_str(), TMP].iter().any(|place| is_within(&path, place) && path != *place);
        let private = path.split('/').any(|c| c == ".private");
        (inside && !private && !is_within(&path, &self.dir)).then_some(path)
    }

    /// Puts the item called `name` back where it was: under a free name
    /// like its own if that one is taken now, in its folder made again if
    /// that is gone. Returns its path. An item whose info names no place it
    /// may go back to ([`Trash::restorable`]) has an unknown origin.
    pub fn restore(&self, fs: &Fs, name: &str) -> Result<String> {
        fs.stat_link(&self.path(name))?;
        let origin = self.info(fs, name).and_then(|i| self.restorable(&i.origin)).ok_or(Error::UnknownOrigin)?;
        self.restore_to(fs, name, parent(&origin), file_name(&origin))
    }

    /// Moves the item called `name` out of the Trash into the folder `dir`,
    /// as `base` or a free name like it. Returns its path.
    pub fn restore_to(&self, fs: &Fs, name: &str, dir: &str, base: &str) -> Result<String> {
        let from = self.path(name);
        if is_within(dir, &from) {
            return Err(Error::IntoItself);
        }
        fs.mkdir_all(dir)?;
        for _ in 0..ATTEMPTS {
            let to = join(dir, &fs.unique_name(dir, base));
            match fs.rename(&from, &to) {
                Ok(()) => {
                    let _ = fs.remove(&self.info_path(name));
                    return Ok(to);
                }
                Err(Error::Fs(FsError::Exists)) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(Error::Fs(FsError::Exists))
    }

    /// Deletes the item called `name` for good.
    pub fn delete(&self, fs: &Fs, name: &str) -> Result<()> {
        self.delete_with(fs, name, &mut |_, _| ControlFlow::Continue(())).map(|_| ())
    }

    /// Deletes the item called `name` for good, telling `hook` of
    /// everything deleted. Stopped, it leaves the rest of the item in the
    /// Trash.
    pub fn delete_with(&self, fs: &Fs, name: &str, hook: Hook) -> Result<Progress> {
        // The item goes before its info: info left alone is ignored.
        let progress = match fs.remove_all_with(&self.path(name), hook) {
            Ok(progress) => progress,
            Err(Error::Fs(FsError::NotFound)) => Progress::default(),
            Err(e) => return Err(e),
        };
        match fs.remove(&self.info_path(name)) {
            Ok(()) | Err(Error::Fs(FsError::NotFound)) => Ok(progress),
            Err(e) => Err(e),
        }
    }

    /// Deletes everything in the Trash for good; returns how many items
    /// went. Whatever cannot be deleted stays, and the first error is
    /// returned.
    pub fn empty(&self, fs: &Fs) -> Result<usize> {
        self.empty_with(fs, &mut |_, _| ControlFlow::Continue(()))
    }

    /// Deletes everything in the Trash for good as [`Trash::empty`] does,
    /// telling `hook` of everything deleted (the progress counting from the
    /// first item). Stopped, it leaves the rest in the Trash and fails with
    /// [`Error::Cancelled`].
    pub fn empty_with(&self, fs: &Fs, hook: Hook) -> Result<usize> {
        let mut first = None;
        let mut gone = 0;
        let mut so_far = Progress::default();
        for e in self.entries(fs)? {
            let base = so_far;
            let r = fs.remove_all_with(&self.path(&e.name), &mut |path, p| {
                so_far = base + p;
                hook(path, so_far)
            });
            match r {
                Ok(_) => gone += 1,
                Err(Error::Cancelled) => {
                    first = Some(Error::Cancelled);
                    break;
                }
                Err(err) => {
                    first.get_or_insert(err);
                }
            }
        }
        // Info goes unless its item stayed: all of it stays while nobody
        // can say which did.
        match self.entries(fs) {
            Ok(left) => {
                for e in fs.read_dir_links(&self.info).unwrap_or_default() {
                    let item = e.name.strip_suffix(INFO_SUFFIX);
                    if item.is_none_or(|n| !left.iter().any(|l| l.name == n)) {
                        let _ = fs.remove(&join(&self.info, &e.name));
                    }
                }
            }
            Err(e) => _ = first.get_or_insert(e),
        }
        match first {
            Some(e) => Err(e),
            None => Ok(gone),
        }
    }
}

// ---- the account's own -------------------------------------------------------
//
// The Trash of the account the program runs as, for the programs that work
// in its home alone (applications): `Trash::mine`'s.

/// The folder of the account's Trash's items.
pub fn files() -> &'static str {
    Trash::mine().files()
}

/// True for a path in the account's Trash, and for the folder of its items.
pub fn contains(path: &str) -> bool {
    Trash::mine().contains(path)
}

/// The name of the item in the account's Trash that `path` is or lies
/// within.
pub fn item_name(path: &str) -> Option<&str> {
    Trash::mine().item_name(path)
}

/// Makes the account's Trash's folders if they are missing.
pub fn ensure(fs: &Fs) -> Result<()> {
    Trash::mine().ensure(fs)
}

/// Moves `path` to the account's Trash; returns its name there.
pub fn put(fs: &Fs, path: &str) -> Result<String> {
    Trash::mine().put(fs, path)
}

/// What is known about the item called `name` in the account's Trash.
pub fn info(fs: &Fs, name: &str) -> Option<Info> {
    Trash::mine().info(fs, name)
}

/// The items in the account's Trash, most recently deleted first.
pub fn items(fs: &Fs) -> Result<Vec<Item>> {
    Trash::mine().items(fs)
}

/// Puts the item called `name` of the account's Trash back where it was.
pub fn restore(fs: &Fs, name: &str) -> Result<String> {
    Trash::mine().restore(fs, name)
}

/// Moves the item called `name` out of the account's Trash into `dir`.
pub fn restore_to(fs: &Fs, name: &str, dir: &str, base: &str) -> Result<String> {
    Trash::mine().restore_to(fs, name, dir, base)
}

/// Deletes the item called `name` of the account's Trash for good.
pub fn delete(fs: &Fs, name: &str) -> Result<()> {
    Trash::mine().delete(fs, name)
}

/// Deletes everything in the account's Trash for good.
pub fn empty(fs: &Fs) -> Result<usize> {
    Trash::mine().empty(fs)
}

// ---- info records ------------------------------------------------------------

/// The info record of an item deleted from `origin` at `deleted`
/// (nanoseconds since the epoch, local time).
pub fn info_text(origin: &str, deleted: u64) -> String {
    let d = DateTime::from_unix(deleted / NS_PER_SEC);
    format!(
        "[Trash Info]\nPath={}\nDeletionDate={:04}-{:02}-{:02}T{:02}:{:02}:{:02}\n",
        escape(origin),
        d.year,
        d.month,
        d.day,
        d.hour,
        d.minute,
        d.second
    )
}

/// Reads an info record: `None` if it is not one, or names no path. A
/// missing or unreadable date is 0.
pub fn parse_info(text: &str) -> Option<Info> {
    let mut in_group = false;
    let (mut origin, mut deleted) = (None, 0);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_group = line == "[Trash Info]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| in_group) else { continue };
        match key.trim() {
            "Path" => origin = Some(unescape(value.trim())),
            "DeletionDate" => deleted = parse_date(value.trim()).unwrap_or(0),
            _ => {}
        }
    }
    Some(Info { origin: origin.filter(|o| !o.is_empty())?, deleted })
}

/// A path as info records hold it: bytes other than letters, digits, `-`,
/// `.`, `_`, `~` and `/` escaped as `%XX`, as in URLs.
fn escape(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The path an info record holds, `%XX` decoded (a `%` that starts no
/// escape stays as it is).
fn unescape(s: &str) -> String {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A deletion date (`2026-10-08T14:03:12`, local time) in nanoseconds since
/// the epoch. Anything after the seconds (a fraction, a zone) is ignored.
fn parse_date(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |from: usize, to: usize| {
        b[from..to].iter().try_fold(0u64, |n, &c| c.is_ascii_digit().then(|| n * 10 + (c - b'0') as u64))
    };
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60
    {
        return None;
    }
    // From 1970 on (checked above): never negative.
    let days = runtime::time::days_from_civil(year as i32, month as u8, day as u8) as u64;
    Some(((days * 86_400) + hour * 3_600 + minute * 60 + second) * NS_PER_SEC)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    const DAY: u64 = 86_400 * NS_PER_SEC;

    #[test]
    fn info_records_round_trip() {
        let t = (20_369 * 86_400 + 14 * 3_600 + 3 * 60 + 12) * NS_PER_SEC + 999;
        let text = info_text("/home/user/Documents/Notes for Monday.txt", t);
        assert_eq!(
            text,
            "[Trash Info]\nPath=/home/user/Documents/Notes%20for%20Monday.txt\nDeletionDate=2025-10-08T14:03:12\n"
        );
        let info = parse_info(&text).unwrap();
        assert_eq!(info.origin, "/home/user/Documents/Notes for Monday.txt");
        // Records keep whole seconds.
        assert_eq!(info.deleted, t - 999);
    }

    #[test]
    fn paths_are_escaped_as_in_urls() {
        assert_eq!(escape("/home/user/a-b_c.d~e"), "/home/user/a-b_c.d~e");
        assert_eq!(escape("/tmp/100% ü#?.txt"), "/tmp/100%25%20%C3%BC%23%3F.txt");
        assert_eq!(unescape("/tmp/100%25%20%C3%BC%23%3F.txt"), "/tmp/100% ü#?.txt");
        // Lower-case digits, and a % that starts no escape.
        assert_eq!(unescape("/a%c3%bc"), "/aü");
        assert_eq!(unescape("/50%zz/%4"), "/50%zz/%4");
        for p in ["/home/user/x y", "/home/user/日本語 (2).txt", "/tmp/%41"] {
            assert_eq!(unescape(&escape(p)), p);
        }
    }

    #[test]
    fn reading_info_records() {
        let text = "[Desktop Entry]\nPath=/elsewhere\n[Trash Info]\nDeletionDate = 1970-01-02T01:05:00\n \
                    Path = /home/user/a%20b \nOther=1\n";
        let info = parse_info(text).unwrap();
        assert_eq!(info.origin, "/home/user/a b");
        assert_eq!(info.deleted, DAY + 3_900 * NS_PER_SEC);
        // A date that cannot be read is unknown; a record without a path is
        // none.
        assert_eq!(parse_info("[Trash Info]\nPath=/a\nDeletionDate=yesterday").unwrap().deleted, 0);
        assert_eq!(parse_info("[Trash Info]\nDeletionDate=2026-10-08T14:03:12"), None);
        assert_eq!(parse_info("Path=/a"), None);
        assert_eq!(parse_info(""), None);
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date("1970-01-01T00:00:00"), Some(0));
        assert_eq!(parse_date("1970-03-01T00:00:00"), Some(59 * DAY));
        assert_eq!(parse_date("2000-02-29T12:00:00.25+02:00"), Some(11_016 * DAY + DAY / 2));
        for days in [0, 58, 59, 365, 10_957, 11_016, 20_369, 24_837, 47_482] {
            let t = days * 86_400 + 45_296;
            let d = DateTime::from_unix(t);
            let text =
                format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", d.year, d.month, d.day, d.hour, d.minute, d.second);
            assert_eq!(parse_date(&text), Some(t * NS_PER_SEC), "{text}");
        }
        for bad in [
            "",
            "2026-10-08",
            "2026-10-08 14:03:12",
            "2026-13-01T00:00:00",
            "1969-12-31T23:59:59",
            "+026-10-08T14:03:12",
        ] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn places_in_the_trash() {
        let t = Trash::of("/home/user");
        let files = t.files();
        assert_eq!((t.dir(), files), ("/home/user/.local/share/Trash", "/home/user/.local/share/Trash/files"));
        assert!(t.contains(files));
        assert!(t.contains(&join(files, "a.txt")));
        assert!(
            !t.contains(t.dir()) && !t.contains("/home/user/.local/share/Trash/info") && !t.contains("/home/user/x")
        );
        assert_eq!(t.item_name(&join(files, "a.txt")), Some("a.txt"));
        assert_eq!(t.item_name(&format!("{files}/Trips/Beacon.jpg")), Some("Trips"));
        assert_eq!(t.item_name(files), None);
        assert_eq!(t.item_name(&format!("{files}x/a")), None);
        assert_eq!(t.item_name("/home/user/a"), None);
        assert_eq!(t.path("notes (2).txt"), format!("{files}/notes (2).txt"));
        // The program's own is its account's (here, as given no home, the
        // first account's).
        assert_eq!(Trash::mine(), &t);
        assert_eq!(files_of_mine(), files);
    }

    fn files_of_mine() -> &'static str {
        super::files()
    }

    #[test]
    fn each_home_has_its_own() {
        let alice = Trash::of("/home/alice");
        assert_eq!(alice.files(), "/home/alice/.local/share/Trash/files");
        assert!(!alice.contains("/home/user/.local/share/Trash/files/x"));
        // Its items go back only into its own home.
        assert_eq!(alice.restorable("/home/alice/notes.txt").as_deref(), Some("/home/alice/notes.txt"));
        assert_eq!(alice.restorable("/home/user/notes.txt"), None);
        assert_eq!(alice.restorable("/tmp/x").as_deref(), Some("/tmp/x"));
    }

    #[test]
    fn items_go_back_only_to_the_users_places() {
        let t = Trash::of("/home/user");
        let restorable = |origin: &str| t.restorable(origin);
        assert_eq!(restorable("/home/user/Documents/a.txt").as_deref(), Some("/home/user/Documents/a.txt"));
        assert_eq!(restorable("/tmp/x").as_deref(), Some("/tmp/x"));
        assert_eq!(restorable("/home/user//Music/./b.qoa").as_deref(), Some("/home/user/Music/b.qoa"));
        for bad in [
            // A service's private directory, however the path reaches it.
            "/home/.private/agent/permissions",
            "/home/user/../.private/agent/timers",
            "/home/user/Documents/../../.private/agent",
            // Any `.private` folder, and places outside the user's.
            "/home/user/.private/x",
            "/home/other/x",
            "/system/bin/init",
            "/etc/x",
            "/home/user",
            "/tmp",
            "/home",
            "/",
            // The Trash itself, and paths that are not absolute.
            "/home/user/.local/share/Trash/files/x",
            "home/user/x",
            "",
        ] {
            assert_eq!(restorable(bad), None, "{bad}");
        }
        // A record naming somewhere private names no place to go back to.
        let planted = parse_info("[Trash Info]\nPath=/home/user/%2E%2E/.private/agent/permissions\n").unwrap();
        assert_eq!(restorable(&planted.origin), None);
    }

    #[test]
    fn items_know_their_original_names() {
        let info = Info { origin: "/home/user/notes.txt".to_string(), deleted: 5 };
        let item = Item { name: "notes (2).txt".to_string(), is_dir: false, size: 3, info: Some(info) };
        assert_eq!(item.original_name(), "notes.txt");
        assert_eq!(item.deleted(), 5);
        let stray = Item { name: "x".to_string(), is_dir: true, size: 0, info: None };
        assert_eq!(stray.original_name(), "x");
        assert_eq!(stray.deleted(), 0);
    }
}
