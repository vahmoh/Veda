// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the engine keeps for itself between two starts.
//!
//! The engine's CUDA backend is built once for every card of NVIDIA's,
//! as code NVIDIA's driver compiles for the card it finds. That takes
//! the better part of a minute, twice (when the model is loaded, and
//! into the first answer), unless the driver finds what it compiled the
//! last time: it keeps that in a folder of files it is told the place of
//! (`CUDA_CACHE_PATH`), with an index it reads and rewrites, under names
//! it chooses.
//!
//! That folder is [`Folder`]: files and folders in memory, which the
//! engine in the GPU VM reads and writes as any others, through the
//! models service. Between starts it is one file where models are kept
//! ([`NAME`]): the folder packed ([`Folder::pack`]), written whole when
//! the engine has changed it and read whole when the engine is started.
//! The model disk keeps a few large files that do not change, not many
//! small ones that do (`store`), and a folder of some tens of megabytes
//! is small beside any model.
//!
//! What the folder holds is the engine's, written inside the GPU VM,
//! and is read back as such: a packed folder that does not check is an
//! empty one, a path is a few plain names and nothing else, and the
//! folder never grows beyond [`MAX_BYTES`] and [`MAX_FILES`], whatever
//! is written to it. Nothing but the engine's own next start reads what
//! is in the files.

use std::collections::BTreeMap;

/// The folder's name where models are kept. No model's file and none of
/// NVIDIA's libraries is called so.
pub const NAME: &str = "engine-kept";

/// The most the folder holds: more than NVIDIA's driver is told to keep
/// ([`DRIVER_BYTES`]), by what it writes before it drops something.
pub const MAX_BYTES: u64 = 320 << 20;
/// What NVIDIA's driver is told to keep at most (`CUDA_CACHE_MAXSIZE`).
pub const DRIVER_BYTES: u64 = 256 << 20;
/// The most files and folders in it.
pub const MAX_FILES: usize = 2048;
/// The most names in a path, and bytes in a name.
const MAX_DEPTH: usize = 6;
const MAX_PART: usize = 80;

const MAGIC: [u8; 8] = *b"VedaKept";
const VERSION: u32 = 1;

/// Why the folder refuses something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The path is none the folder takes.
    Invalid,
    NotFound,
    Exists,
    IsFolder,
    NotFolder,
    NotEmpty,
    /// The folder is as large as it gets.
    Full,
}

/// A file or a folder in it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    File { data: Vec<u8>, modified: u64 },
    Folder,
}

/// What is said of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct About {
    pub folder: bool,
    /// A file's bytes; a folder's entries.
    pub size: u64,
    pub modified: u64,
    /// A number of its own while it is there.
    pub number: u64,
}

/// The folder: its files and folders by their paths in it (`a/b/name`),
/// with the numbers they are known by.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Folder {
    nodes: BTreeMap<String, (u64, Node)>,
    bytes: u64,
    next: u64,
    changed: bool,
}

/// A path in the folder from what a caller wrote (`a/b/name`, `""` for
/// the folder itself): a few names of letters, digits, `.`, `_` and `-`,
/// none of them `.` or `..`.
pub fn path(text: &str) -> Option<String> {
    if text.is_empty() {
        return Some(String::new());
    }
    let plain = |part: &str| {
        !part.is_empty()
            && part.len() <= MAX_PART
            && part != "."
            && part != ".."
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    (text.split('/').count() <= MAX_DEPTH && text.split('/').all(plain)).then(|| text.to_string())
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// How many bytes the folder, which holds `held`, does once a file in it
/// that has `before` has `after`: any number, as the engine asks for it.
fn held_once(held: u64, before: u64, after: u64) -> Result<u64, Refused> {
    let others = held - before;
    others.checked_add(after).filter(|&bytes| bytes <= MAX_BYTES).ok_or(Refused::Full)
}

impl Folder {
    fn is_folder(&self, path: &str) -> bool {
        path.is_empty() || matches!(self.nodes.get(path), Some((_, Node::Folder)))
    }

    /// The paths directly in `folder`.
    fn children<'a>(&'a self, folder: &'a str) -> impl Iterator<Item = (&'a str, &'a (u64, Node))> + 'a {
        let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
        let from = prefix.clone();
        self.nodes
            .range(from..)
            .take_while(move |(path, _)| path.starts_with(&prefix))
            .filter(move |(path, _)| !path[folder.len()..].trim_start_matches('/').contains('/'))
            .map(move |(path, node)| (path[folder.len()..].trim_start_matches('/'), node))
    }

    /// What is at `path`, if anything.
    pub fn about(&self, path: &str) -> Option<About> {
        if path.is_empty() {
            return Some(About { folder: true, size: self.children("").count() as u64, modified: 0, number: 1 });
        }
        let (number, node) = self.nodes.get(path)?;
        Some(match node {
            Node::File { data, modified } => {
                About { folder: false, size: data.len() as u64, modified: *modified, number: *number }
            }
            Node::Folder => {
                About { folder: true, size: self.children(path).count() as u64, modified: 0, number: *number }
            }
        })
    }

    /// The names in `folder`, in their order, each with what it is.
    pub fn list(&self, folder: &str) -> Result<Vec<(String, About)>, Refused> {
        if !self.is_folder(folder) {
            return Err(if self.nodes.contains_key(folder) { Refused::NotFolder } else { Refused::NotFound });
        }
        let named = |name: &str| if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") };
        Ok(self.children(folder).filter_map(|(name, _)| Some((name.to_string(), self.about(&named(name))?))).collect())
    }

    /// How many bytes its files hold.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Whether it has changed since this was last asked.
    pub fn take_changed(&mut self) -> bool {
        core::mem::take(&mut self.changed)
    }

    fn number(&mut self) -> u64 {
        // 1 is the folder's own.
        self.next = self.next.max(1) + 1;
        self.next
    }

    /// Where something new may go: a path of the folder's, in a folder
    /// that is there, with room for one more.
    fn room(&self, path: &str) -> Result<(), Refused> {
        if path.is_empty() {
            return Err(Refused::Exists);
        }
        if !self.is_folder(parent(path)) {
            return Err(if self.nodes.contains_key(parent(path)) { Refused::NotFolder } else { Refused::NotFound });
        }
        if self.nodes.len() >= MAX_FILES {
            return Err(Refused::Full);
        }
        Ok(())
    }

    pub fn make_folder(&mut self, path: &str) -> Result<(), Refused> {
        if self.nodes.contains_key(path) {
            return Err(Refused::Exists);
        }
        self.room(path)?;
        let number = self.number();
        self.nodes.insert(path.to_string(), (number, Node::Folder));
        self.changed = true;
        Ok(())
    }

    /// Makes the file at `path` an empty one, unless it is there.
    pub fn create(&mut self, path: &str, now: u64) -> Result<(), Refused> {
        match self.nodes.get(path) {
            Some((_, Node::File { .. })) => return Ok(()),
            Some((_, Node::Folder)) => return Err(Refused::IsFolder),
            None => {}
        }
        self.room(path)?;
        let number = self.number();
        self.nodes.insert(path.to_string(), (number, Node::File { data: Vec::new(), modified: now }));
        self.changed = true;
        Ok(())
    }

    fn file(&mut self, path: &str) -> Result<(&mut Vec<u8>, &mut u64), Refused> {
        match self.nodes.get_mut(path) {
            Some((_, Node::File { data, modified })) => Ok((data, modified)),
            Some((_, Node::Folder)) => Err(Refused::IsFolder),
            None if path.is_empty() => Err(Refused::IsFolder),
            None => Err(Refused::NotFound),
        }
    }

    /// The bytes of the file at `path` from `offset`, `len` of them at
    /// most.
    pub fn read(&self, path: &str, offset: u64, len: usize) -> Result<&[u8], Refused> {
        match self.nodes.get(path) {
            Some((_, Node::File { data, .. })) => {
                let from = (offset.min(data.len() as u64)) as usize;
                Ok(&data[from..data.len().min(from.saturating_add(len))])
            }
            Some((_, Node::Folder)) => Err(Refused::IsFolder),
            None if path.is_empty() => Err(Refused::IsFolder),
            None => Err(Refused::NotFound),
        }
    }

    /// Makes the file at `path` `len` bytes long: cut, or filled with
    /// zeros.
    pub fn resize(&mut self, path: &str, len: u64, now: u64) -> Result<(), Refused> {
        let held = self.bytes;
        let (data, modified) = self.file(path)?;
        let holds = held_once(held, data.len() as u64, len)?;
        data.resize(len as usize, 0);
        data.shrink_to_fit();
        *modified = now;
        self.bytes = holds;
        self.changed = true;
        Ok(())
    }

    /// Writes `bytes` into the file at `path` from `offset`, which may be
    /// beyond its end (the gap reads as zeros).
    pub fn write(&mut self, path: &str, offset: u64, bytes: &[u8], now: u64) -> Result<(), Refused> {
        let end = offset.checked_add(bytes.len() as u64).ok_or(Refused::Full)?;
        let held = self.bytes;
        let (data, modified) = self.file(path)?;
        let before = data.len() as u64;
        let after = before.max(end);
        let holds = held_once(held, before, after)?;
        if after > before {
            data.resize(after as usize, 0);
        }
        data[offset as usize..end as usize].copy_from_slice(bytes);
        *modified = now;
        self.bytes = holds;
        self.changed = true;
        Ok(())
    }

    pub fn set_modified(&mut self, path: &str, when: u64) -> Result<(), Refused> {
        if self.is_folder(path) {
            return Ok(());
        }
        *self.file(path)?.1 = when;
        self.changed = true;
        Ok(())
    }

    /// Removes the file, or the empty folder, at `path`.
    pub fn remove(&mut self, path: &str) -> Result<(), Refused> {
        match self.nodes.get(path) {
            None => return Err(if path.is_empty() { Refused::Invalid } else { Refused::NotFound }),
            Some((_, Node::Folder)) if self.children(path).next().is_some() => return Err(Refused::NotEmpty),
            Some(_) => {}
        }
        if let Some((_, Node::File { data, .. })) = self.nodes.remove(path) {
            self.bytes -= data.len() as u64;
        }
        self.changed = true;
        Ok(())
    }

    /// Gives what is at `from` the path `to`: a file, or a folder with
    /// all that is in it. What is at `to` is in the way unless `replace`
    /// says to put it aside, which goes for a file, or for an empty
    /// folder where a folder comes.
    pub fn rename(&mut self, from: &str, to: &str, replace: bool) -> Result<(), Refused> {
        let moved_folder = match self.nodes.get(from) {
            Some((_, node)) => *node == Node::Folder,
            None => return Err(if from.is_empty() { Refused::Invalid } else { Refused::NotFound }),
        };
        if from == to {
            return Ok(());
        }
        if to.is_empty() || to.starts_with(&format!("{from}/")) {
            return Err(Refused::Invalid);
        }
        if !self.is_folder(parent(to)) {
            return Err(Refused::NotFound);
        }
        let inside = format!("{from}/");
        let moved: Vec<String> =
            self.nodes.keys().filter(|path| *path == from || path.starts_with(&inside)).cloned().collect();
        // A folder moved deeper takes what is in it deeper.
        let deeper = to.split('/').count().saturating_sub(from.split('/').count());
        if moved.iter().any(|path| path.split('/').count() + deeper > MAX_DEPTH) {
            return Err(Refused::Invalid);
        }
        match self.nodes.get(to) {
            None => {}
            Some(_) if !replace => return Err(Refused::Exists),
            Some((_, Node::Folder)) if !moved_folder => return Err(Refused::IsFolder),
            Some((_, Node::File { .. })) if moved_folder => return Err(Refused::NotFolder),
            Some(_) => self.remove(to)?,
        }
        for path in moved {
            if let Some(node) = self.nodes.remove(&path) {
                self.nodes.insert(format!("{to}{}", &path[from.len()..]), node);
            }
        }
        self.changed = true;
        Ok(())
    }

    /// The folder as one run of bytes: every file with its path, its
    /// time and its bytes. Folders with nothing in them are not kept.
    pub fn pack(&self) -> Vec<u8> {
        let files = || {
            self.nodes.iter().filter_map(|(path, (_, node))| match node {
                Node::File { data, modified } => Some((path, data, *modified)),
                Node::Folder => None,
            })
        };
        let mut packed = Vec::with_capacity(16 + self.bytes as usize + files().count() * (MAX_PART + 18));
        packed.extend_from_slice(&MAGIC);
        packed.extend_from_slice(&VERSION.to_le_bytes());
        packed.extend_from_slice(&(files().count() as u32).to_le_bytes());
        for (path, data, modified) in files() {
            packed.extend_from_slice(&(path.len() as u16).to_le_bytes());
            packed.extend_from_slice(path.as_bytes());
            packed.extend_from_slice(&modified.to_le_bytes());
            packed.extend_from_slice(&(data.len() as u64).to_le_bytes());
            packed.extend_from_slice(data);
        }
        packed
    }

    /// The folder that was packed into `packed`; `None` for bytes that
    /// are no folder of this kind, whole and within its bounds.
    pub fn unpack(packed: &[u8]) -> Option<Folder> {
        fn take<'a>(rest: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
            let (taken, after) = rest.split_at_checked(len)?;
            *rest = after;
            Some(taken)
        }
        let mut rest = packed;
        if take(&mut rest, 8)? != MAGIC || take(&mut rest, 4)? != VERSION.to_le_bytes() {
            return None;
        }
        let count = u32::from_le_bytes(take(&mut rest, 4)?.try_into().ok()?) as usize;
        let mut folder = Folder::default();
        for _ in 0..count {
            let len = u16::from_le_bytes(take(&mut rest, 2)?.try_into().ok()?) as usize;
            let at = path(core::str::from_utf8(take(&mut rest, len)?).ok()?).filter(|at| !at.is_empty())?;
            let modified = u64::from_le_bytes(take(&mut rest, 8)?.try_into().ok()?);
            let size = u64::from_le_bytes(take(&mut rest, 8)?.try_into().ok()?);
            let data = take(&mut rest, usize::try_from(size).ok()?)?;
            // The folders it is in, the outermost first.
            let mut within = String::new();
            for part in parent(&at).split('/').filter(|part| !part.is_empty()) {
                if !within.is_empty() {
                    within.push('/');
                }
                within.push_str(part);
                match folder.make_folder(&within) {
                    Ok(()) | Err(Refused::Exists) if folder.is_folder(&within) => {}
                    _ => return None,
                }
            }
            if folder.nodes.contains_key(&at) {
                return None;
            }
            folder.create(&at, modified).ok()?;
            folder.write(&at, 0, data, modified).ok()?;
        }
        if !rest.is_empty() {
            return None;
        }
        folder.changed = false;
        Some(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_a_few_plain_names() {
        assert_eq!(path(""), Some(String::new()));
        assert_eq!(path("index").as_deref(), Some("index"));
        assert_eq!(path("2/9/a8fe8ee42a7bd7").as_deref(), Some("2/9/a8fe8ee42a7bd7"));
        assert_eq!(path(".fuse_hidden0000001200000003").as_deref(), Some(".fuse_hidden0000001200000003"));
        for none in ["/index", "index/", "a//b", ".", "..", "a/../b", "a/./b", "a b", "a\0", "é", "a/b/c/d/e/f/g"] {
            assert_eq!(path(none), None, "{none:?}");
        }
        assert_eq!(path(&"n".repeat(MAX_PART)).map(|p| p.len()), Some(MAX_PART));
        assert_eq!(path(&"n".repeat(MAX_PART + 1)), None);
    }

    /// The folder as NVIDIA's driver leaves it: an index, and what it
    /// compiled two folders down.
    fn used() -> Folder {
        let mut folder = Folder::default();
        folder.create("index", 5).unwrap();
        folder.write("index", 0, b"index of two", 6).unwrap();
        folder.make_folder("2").unwrap();
        folder.make_folder("2/9").unwrap();
        folder.create("2/9/a8fe", 7).unwrap();
        folder.write("2/9/a8fe", 0, &[7u8; 5000], 8).unwrap();
        folder.make_folder("c").unwrap();
        folder.make_folder("c/f").unwrap();
        folder.create("c/f/3173", 9).unwrap();
        folder.write("c/f/3173", 0, b"kernels", 9).unwrap();
        folder
    }

    #[test]
    fn files_are_written_read_and_listed() {
        let mut folder = used();
        assert!(folder.take_changed());
        assert!(!folder.take_changed());
        assert_eq!(folder.bytes(), 12 + 5000 + 7);
        assert_eq!(folder.read("index", 0, 100), Ok(&b"index of two"[..]));
        assert_eq!(folder.read("index", 6, 2), Ok(&b"of"[..]));
        assert_eq!(folder.read("index", 100, 2), Ok(&b""[..]));
        assert_eq!(folder.read("2", 0, 1), Err(Refused::IsFolder));
        assert_eq!(folder.read("", 0, 1), Err(Refused::IsFolder));
        assert_eq!(folder.read("absent", 0, 1), Err(Refused::NotFound));
        let names = |folder: &Folder, at: &str| -> Vec<String> {
            folder.list(at).unwrap().into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names(&folder, ""), ["2", "c", "index"]);
        assert_eq!(names(&folder, "2"), ["9"]);
        assert_eq!(names(&folder, "2/9"), ["a8fe"]);
        assert_eq!(folder.list("index"), Err(Refused::NotFolder));
        assert_eq!(folder.list("absent"), Err(Refused::NotFound));
        let about = folder.about("2/9/a8fe").unwrap();
        assert_eq!((about.folder, about.size, about.modified), (false, 5000, 8));
        assert_eq!(folder.about("2").map(|a| (a.folder, a.size)), Some((true, 1)));
        assert_eq!(folder.about("").map(|a| (a.folder, a.size, a.number)), Some((true, 3, 1)));
        // Every file and folder has a number of its own.
        let mut numbers: Vec<u64> = ["", "index", "2", "2/9", "2/9/a8fe", "c", "c/f", "c/f/3173"]
            .iter()
            .map(|at| folder.about(at).unwrap().number)
            .collect();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), 8);

        // A write beyond the end leaves zeros between; a file is cut.
        folder.write("index", 14, b"!", 10).unwrap();
        assert_eq!(folder.read("index", 10, 10), Ok(&b"wo\0\0!"[..]));
        folder.resize("index", 5, 11).unwrap();
        assert_eq!(folder.read("index", 0, 10), Ok(&b"index"[..]));
        folder.resize("index", 7, 11).unwrap();
        assert_eq!(folder.read("index", 0, 10), Ok(&b"index\0\0"[..]));
        assert_eq!(folder.bytes(), 7 + 5000 + 7);
        assert!(folder.take_changed());
        // Creating what is there leaves it as it is.
        folder.create("index", 12).unwrap();
        assert_eq!(folder.about("index").map(|a| (a.size, a.modified)), Some((7, 11)));
        assert_eq!(folder.create("2", 12), Err(Refused::IsFolder));
        assert_eq!(folder.create("absent/file", 12), Err(Refused::NotFound));
        assert_eq!(folder.create("index/file", 12), Err(Refused::NotFolder));
        assert_eq!(folder.make_folder("2"), Err(Refused::Exists));
        assert!(!folder.take_changed());
    }

    #[test]
    fn files_are_removed_and_renamed() {
        let mut folder = used();
        assert_eq!(folder.remove("2"), Err(Refused::NotEmpty));
        assert_eq!(folder.remove("absent"), Err(Refused::NotFound));
        assert_eq!(folder.remove(""), Err(Refused::Invalid));
        folder.remove("c/f/3173").unwrap();
        folder.remove("c/f").unwrap();
        folder.remove("c").unwrap();
        assert_eq!(folder.bytes(), 12 + 5000);
        assert_eq!(folder.about("c"), None);

        // A file takes another name, in another folder; what is in the
        // way stays unless it is to be replaced.
        folder.create("new", 1).unwrap();
        folder.write("new", 0, b"new index", 1).unwrap();
        assert_eq!(folder.rename("new", "index", false), Err(Refused::Exists));
        let number = folder.about("new").unwrap().number;
        folder.rename("new", "index", true).unwrap();
        assert_eq!(folder.read("index", 0, 100), Ok(&b"new index"[..]));
        assert_eq!(folder.about("index").unwrap().number, number);
        assert_eq!(folder.about("new"), None);
        assert_eq!(folder.bytes(), 9 + 5000);
        assert_eq!(folder.rename("index", "2", true), Err(Refused::IsFolder));
        assert_eq!(folder.rename("index", "absent/index", false), Err(Refused::NotFound));
        assert_eq!(folder.rename("absent", "there", false), Err(Refused::NotFound));
        folder.rename("index", "2/9/index", false).unwrap();
        assert_eq!(folder.read("2/9/index", 0, 3), Ok(&b"new"[..]));

        // A folder goes with what is in it, not into itself, and not
        // deeper than paths go.
        assert_eq!(folder.rename("2", "2/9/2", false), Err(Refused::Invalid));
        folder.rename("2", "two", false).unwrap();
        assert_eq!(folder.read("two/9/a8fe", 0, 1), Ok(&[7u8][..]));
        assert_eq!(folder.about("2"), None);
        folder.make_folder("a").unwrap();
        folder.make_folder("a/b").unwrap();
        folder.make_folder("a/b/c").unwrap();
        folder.make_folder("a/b/c/d").unwrap();
        assert_eq!(folder.rename("two", "a/b/c/d/two", false), Err(Refused::Invalid));
        // What it was to replace is still there.
        folder.make_folder("a/b/c/d/e").unwrap();
        assert_eq!(folder.rename("two", "a/b/c/d/e", true), Err(Refused::Invalid));
        folder.remove("a/b/c/d/e").unwrap();
        assert_eq!(folder.rename("two", "a/b", true), Err(Refused::NotEmpty));
        folder.rename("two", "a/b/c/d", true).unwrap();
        assert_eq!(folder.read("a/b/c/d/9/a8fe", 0, 1), Ok(&[7u8][..]));
        assert_eq!(folder.rename("a/b/c/d/9/a8fe", "a", true), Err(Refused::IsFolder));
    }

    #[test]
    fn the_folder_does_not_grow_without_end() {
        let mut folder = Folder::default();
        folder.create("large", 1).unwrap();
        assert_eq!(folder.write("large", MAX_BYTES, b"1", 1), Err(Refused::Full));
        assert_eq!(folder.resize("large", MAX_BYTES + 1, 1), Err(Refused::Full));
        assert_eq!(folder.write("large", u64::MAX, b"1", 1), Err(Refused::Full));
        assert_eq!(folder.bytes(), 0);
        // Nor where the sum of its files' bytes would go round.
        folder.create("small", 1).unwrap();
        folder.write("small", 0, b"some", 1).unwrap();
        for all_but in 0..8 {
            assert_eq!(folder.resize("large", u64::MAX - all_but, 1), Err(Refused::Full));
            assert_eq!(folder.write("large", u64::MAX - 1 - all_but, b"1", 1), Err(Refused::Full));
        }
        assert_eq!((folder.bytes(), folder.about("large").map(|a| a.size)), (4, Some(0)));
        folder.remove("small").unwrap();
        folder.make_folder("many").unwrap();
        for i in 0..MAX_FILES - 2 {
            folder.create(&format!("many/{i}"), 1).unwrap();
        }
        assert_eq!(folder.create("one-more", 1), Err(Refused::Full));
        assert_eq!(folder.make_folder("one-more"), Err(Refused::Full));
        folder.remove("many/0").unwrap();
        folder.create("one-more", 1).unwrap();
    }

    #[test]
    fn a_folder_is_packed_and_read_back() {
        let mut folder = used();
        folder.make_folder("empty").unwrap();
        let packed = folder.pack();
        let mut back = Folder::unpack(&packed).unwrap();
        assert!(!back.take_changed());
        assert_eq!(back.bytes(), folder.bytes());
        assert_eq!(back.read("2/9/a8fe", 0, 5000), folder.read("2/9/a8fe", 0, 5000));
        assert_eq!(back.about("index").map(|a| (a.size, a.modified)), Some((12, 6)));
        assert_eq!(back.about("c/f").map(|a| a.folder), Some(true));
        // A folder with nothing in it is not kept.
        assert_eq!(back.about("empty"), None);
        assert_eq!(back.pack(), packed);
        assert_eq!(Folder::unpack(&Folder::default().pack()), Some(Folder::default()));

        // What is not a packed folder, whole, is none.
        assert_eq!(Folder::unpack(b""), None);
        assert_eq!(Folder::unpack(b"VedaKept"), None);
        assert_eq!(Folder::unpack(&packed[..packed.len() - 1]), None);
        let mut longer = packed.clone();
        longer.push(0);
        assert_eq!(Folder::unpack(&longer), None);
        let mut other = packed.clone();
        other[8] = 2;
        assert_eq!(Folder::unpack(&other), None);
        // A path that is none of the folder's, a file twice, a file in a
        // file, a size beyond what is there.
        let one = |at: &str, size: u64, data: &[u8]| {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&(at.len() as u16).to_le_bytes());
            bytes.extend_from_slice(at.as_bytes());
            bytes.extend_from_slice(&0u64.to_le_bytes());
            bytes.extend_from_slice(&size.to_le_bytes());
            bytes.extend_from_slice(data);
            bytes
        };
        let of = |files: &[Vec<u8>]| {
            let mut bytes = MAGIC.to_vec();
            bytes.extend_from_slice(&VERSION.to_le_bytes());
            bytes.extend_from_slice(&(files.len() as u32).to_le_bytes());
            bytes.extend(files.iter().flatten());
            bytes
        };
        assert!(Folder::unpack(&of(&[one("a/b", 1, b"1")])).is_some());
        assert_eq!(Folder::unpack(&of(&[one("../b", 1, b"1")])), None);
        assert_eq!(Folder::unpack(&of(&[one("", 1, b"1")])), None);
        assert_eq!(Folder::unpack(&of(&[one("a", 1, b"1"), one("a", 1, b"2")])), None);
        assert_eq!(Folder::unpack(&of(&[one("a", 1, b"1"), one("a/b", 1, b"2")])), None);
        assert_eq!(Folder::unpack(&of(&[one("a", 2, b"1")])), None);
        assert_eq!(Folder::unpack(&of(&[one("a", u64::MAX, b"1")])), None);
        let mut claims = of(&[one("a", 1, b"1")]);
        claims[12] = 9;
        assert_eq!(Folder::unpack(&claims), None);
    }
}
