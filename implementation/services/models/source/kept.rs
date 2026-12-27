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
#[path = "../../../../verification/unit/services/models/kept/tests.rs"]
mod tests;
