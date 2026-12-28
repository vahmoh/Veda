// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What programs ask for, made of a home and of the tree in memory that
//! keeps `/home` today ([`crate::tree`]): both have to answer the same.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use std::format;

use proto::fs::FsError;

use super::Rng;
use super::model::{self, Data, NodeId, Tree};
use crate::home::{Attempt, BLOCK, Home, Kind, Operation, ROOT, Stop};
use crate::is_program;
use crate::paths::{MAX_NAME, components};
use crate::slots::Disk;

std::thread_local! {
    /// The time that the tree of this thread has.
    static NOW: Cell<u64> = const { Cell::new(0) };
}

/// A tree in memory, whose time is what [`set_time`] says.
pub fn new_tree() -> Tree {
    Tree::new(false, 1, || NOW.get())
}

pub fn set_time(now: i64) {
    NOW.set(now as u64);
}

/// A file's bytes, told by what they are made from, to be short.
#[derive(Debug, Clone, Copy)]
pub struct Contents {
    pub seed: u64,
    pub size: usize,
}

impl Contents {
    pub fn bytes(self) -> Vec<u8> {
        let mut bytes = Rng::new(self.seed).bytes(self.size);
        // Some are programs.
        if self.seed.is_multiple_of(4) && self.size > 2 {
            bytes[..2].copy_from_slice(b"#!");
        }
        bytes
    }
}

#[derive(Debug, Clone)]
pub enum Request {
    /// Makes an empty file, or a directory if so.
    Create(String, bool),
    /// Writes a file whole, which is made if it is not there.
    Replace(String, Contents),
    Write(String, u64, Contents),
    /// Writes a little at each of many places, the first of them this: what
    /// is between them has no blocks.
    Scatter(String, u64),
    Resize(String, u64),
    Copy(String, String),
    Remove(String),
    /// Moves something, over what is there if so.
    Rename(String, String, bool),
    SetModified(String, i64),
    Read(String, u64, usize),
    List(String, String, usize),
}

/// A path of the state, at random: a file's, or a directory's.
pub fn any_path(rng: &mut Rng, state: &State, is_directory: bool) -> Option<String> {
    let paths: Vec<_> = state.iter().filter(|(_, (_, contents))| contents.is_none() == is_directory).collect();
    (!paths.is_empty()).then(|| paths[rng.below(paths.len() as u64) as usize].0.clone())
}

/// A path in a directory that is there, for a name that may be too. What
/// every name begins with is `names`.
pub fn new_path(rng: &mut Rng, names: &str, state: &State) -> String {
    let directory = any_path(rng, state, true).unwrap_or_default();
    // The longest have 255 bytes, with the number.
    let room = (MAX_NAME - names.len() - 2) / 4;
    let name = match rng.below(20) {
        0 => "long".repeat(rng.below(room as u64 + 1) as usize),
        1 => "é\u{1F33F}".into(),
        _ => String::new(),
    };
    format!("{directory}/{names}{}{name}", rng.below(40))
}

pub fn any_contents(rng: &mut Rng) -> Contents {
    let size = match rng.below(20) {
        0..=7 => rng.below(1_200),
        8..=14 => rng.below(20_000),
        15..=17 => rng.below(200_000),
        18 => 4096 * rng.below(5),
        _ => 0,
    };
    Contents { seed: rng.next(), size: size as usize }
}

/// A request at random, about what a home that holds this has.
pub fn any_request(rng: &mut Rng, names: &str, state: &State) -> Request {
    let path = match rng.below(10) {
        0 => new_path(rng, names, state),
        1 => any_path(rng, state, true).unwrap_or_default() + "/none/n1",
        2 => any_path(rng, state, false).unwrap_or_default() + "/n1",
        3 | 4 => any_path(rng, state, true).unwrap_or_default(),
        _ => any_path(rng, state, false).unwrap_or_default(),
    };
    let new = new_path(rng, names, state);
    let size = state.get(&path).and_then(|(_, contents)| contents.as_ref()).map_or(0, |bytes| bytes.len() as u64);
    match rng.below(100) {
        0..=19 => Request::Replace(new, any_contents(rng)),
        20..=39 => {
            let at = if rng.chance(40) { size } else { rng.below(size + 9_000) };
            Request::Write(path, at, any_contents(rng))
        }
        40..=47 => {
            let size = match rng.below(4) {
                0 => 0,
                1 => size + rng.below(20_000),
                _ => rng.below(size + 1),
            };
            Request::Resize(path, size)
        }
        48..=61 if !path.is_empty() => Request::Remove(path),
        62..=69 if new.matches('/').count() < 6 => Request::Create(new, true),
        70..=72 => Request::Create(new, false),
        73..=83 if !path.is_empty() => Request::Rename(path, new, rng.chance(70)),
        84..=90 => Request::Copy(path, new),
        91 => Request::SetModified(path, rng.next() as i64 >> 2),
        92..=94 => Request::Read(path, rng.below(size + 100), rng.below(60_000) as usize),
        95..=97 => Request::Scatter(path, rng.below(9_000)),
        _ => Request::List(path, format!("{names}{}", rng.below(40)), rng.below(30) as usize),
    }
}

/// What a listing says of a name: whether it is a directory's, its size,
/// whether it is a program's, and when it changed.
type Listed = (String, bool, u64, bool, i64);

#[derive(Debug, PartialEq)]
pub enum Answer {
    Done,
    Bytes(Vec<u8>),
    Entries(Vec<Listed>),
}

/// The directory that a path's last name is in, and that name.
pub fn place<'a>(operation: &mut Operation, path: &'a str) -> Attempt<(u64, &'a str)> {
    let names = components(path)?;
    let (name, directories) = names.split_last().ok_or(FsError::Invalid)?;
    Ok((operation.find(directories)?.0, name))
}

/// The object that a path leads to.
pub fn object(operation: &mut Operation, path: &str) -> Attempt<u64> {
    Ok(operation.find(&components(path)?)?.0)
}

/// What a name leads to, if anything.
pub fn there(operation: &mut Operation, directory: u64, name: &str) -> Attempt<Option<u64>> {
    match operation.lookup(directory, name) {
        Ok((object, _)) => Ok(Some(object)),
        Err(Stop::Failed(FsError::NotFound)) => Ok(None),
        Err(stop) => Err(stop),
    }
}

/// The contents of a file of the tree, to change.
fn data(tree: &mut Tree, id: NodeId) -> Result<&mut Data, FsError> {
    match tree.node_mut(id).map(|node| &mut node.kind) {
        Some(model::Kind::File(data)) => Ok(data),
        Some(_) => Err(FsError::IsDir),
        None => Err(FsError::NotFound),
    }
}

/// Makes a file of the tree as long as this.
pub fn resize_in_tree(tree: &mut Tree, id: NodeId, size: usize) -> Result<(), FsError> {
    data(tree, id)?.resize(size);
    tree.touch(id);
    Ok(())
}

/// Writes into a file of the tree.
pub fn write_in_tree(tree: &mut Tree, id: NodeId, at: usize, bytes: &[u8]) -> Result<(), FsError> {
    let data = data(tree, id)?;
    if !bytes.is_empty() {
        let size = data.bytes().len().max(at + bytes.len());
        data.resize(size)[at..at + bytes.len()].copy_from_slice(bytes);
    }
    tree.touch(id);
    Ok(())
}

/// Gives a file of the tree other contents, or makes it.
pub fn replace_in_tree(tree: &mut Tree, path: &str, contents: Data) -> Result<(), FsError> {
    let names = components(path)?;
    match tree.lookup(&names) {
        Ok(id) => {
            *data(tree, id)? = contents;
            tree.touch(id);
        }
        Err(FsError::NotFound) => _ = tree.create(&names, model::Kind::File(contents))?,
        Err(error) => return Err(error),
    }
    Ok(())
}

/// The places that a [`Request::Scatter`] writes at, more than what is
/// cleared at once has.
fn scattered(first: u64) -> impl Iterator<Item = u64> {
    (0..20).map(move |i| first + 2 * i * BLOCK as u64)
}

/// What was taken out of the tree goes, unless it is open.
fn forget(tree: &mut Tree, id: NodeId, open: &[NodeId]) {
    if !open.contains(&id) {
        tree.forget(id);
    }
}

impl Request {
    /// Makes the request of a home, in which the files `open` are open.
    pub fn of_home(&self, operation: &mut Operation, open: &[u64]) -> Attempt<Answer> {
        match self {
            Request::Create(path, is_directory) => {
                let (directory, name) = place(operation, path)?;
                operation.create(directory, name, if *is_directory { Kind::Directory } else { Kind::File })?;
            }
            Request::Replace(path, contents) => {
                let (directory, name) = place(operation, path)?;
                let object = match there(operation, directory, name)? {
                    Some(object) => object,
                    None => operation.create(directory, name, Kind::File)?,
                };
                operation.replace(object, &contents.bytes())?;
            }
            Request::Write(path, at, contents) => {
                let object = object(operation, path)?;
                operation.write(object, *at, &contents.bytes())?;
            }
            Request::Scatter(path, first) => {
                let object = object(operation, path)?;
                scattered(*first).try_for_each(|at| operation.write(object, at, b"here"))?;
            }
            Request::Resize(path, size) => {
                let object = object(operation, path)?;
                while !operation.resize(object, *size, 5)? {}
            }
            Request::Copy(from, to) => {
                let from = object(operation, from)?;
                let copy = operation.create_unnamed()?;
                let mut next = Some(0);
                while let Some(at) = next {
                    next = operation.share(from, copy, at, 3)?;
                }
                let (directory, name) = place(operation, to)?;
                operation.name(copy, directory, name)?;
            }
            Request::Remove(path) => {
                let (directory, name) = place(operation, path)?;
                let is_open = there(operation, directory, name)?.is_some_and(|object| open.contains(&object));
                operation.unlink(directory, name, is_open)?;
            }
            Request::Rename(from, to, replaces) => {
                object(operation, from)?;
                let from = place(operation, from)?;
                let to = place(operation, to)?;
                let is_open = there(operation, to.0, to.1)?.is_some_and(|object| open.contains(&object));
                operation.rename(from, to, *replaces, is_open)?;
            }
            Request::SetModified(path, time) => {
                let object = object(operation, path)?;
                operation.set_modified(object, *time)?;
            }
            Request::Read(path, at, count) => {
                let object = object(operation, path)?;
                return Ok(Answer::Bytes(operation.read(object, *at, *count)?));
            }
            Request::List(path, after, most) => {
                let object = object(operation, path)?;
                let entries = operation.list(object, after, *most)?.into_iter().map(|entry| {
                    let details = entry.details.ok_or(FsError::Io)?;
                    let is_directory = entry.kind == Kind::Directory;
                    Ok((entry.name, is_directory, details.size, details.is_program, details.modified))
                });
                return Ok(Answer::Entries(entries.collect::<Result<_, FsError>>()?));
            }
        }
        Ok(Answer::Done)
    }

    /// Makes the request of the tree in memory, of which `open` are open.
    pub fn of_tree(&self, tree: &mut Tree, open: &[NodeId]) -> Result<Answer, FsError> {
        match self {
            Request::Create(path, is_directory) => {
                let kind = if *is_directory { model::Kind::dir() } else { model::Kind::file() };
                tree.create(&components(path)?, kind)?;
            }
            Request::Replace(path, contents) => replace_in_tree(tree, path, Data::owned(contents.bytes()))?,
            Request::Write(path, at, contents) => {
                let id = tree.lookup(&components(path)?)?;
                write_in_tree(tree, id, *at as usize, &contents.bytes())?;
            }
            Request::Scatter(path, first) => {
                let id = tree.lookup(&components(path)?)?;
                scattered(*first).try_for_each(|at| write_in_tree(tree, id, at as usize, b"here"))?;
            }
            Request::Resize(path, size) => {
                let id = tree.lookup(&components(path)?)?;
                resize_in_tree(tree, id, *size as usize)?;
            }
            Request::Copy(from, to) => {
                let from = tree.lookup(&components(from)?)?;
                let contents = data(tree, from)?.clone();
                tree.create(&components(to)?, model::Kind::File(contents))?;
            }
            Request::Remove(path) => {
                let id = tree.unlink(&components(path)?)?;
                forget(tree, id, open);
            }
            Request::Rename(from, to, replaces) => {
                if let Some(id) = tree.rename(&components(from)?, &components(to)?, *replaces)? {
                    forget(tree, id, open);
                }
            }
            Request::SetModified(path, time) => {
                let id = tree.lookup(&components(path)?)?;
                tree.set_modified(id, *time as u64);
            }
            Request::Read(path, at, count) => {
                let id = tree.lookup(&components(path)?)?;
                let bytes = data(tree, id)?.bytes();
                let start = bytes.len().min(*at as usize);
                return Ok(Answer::Bytes(bytes[start..bytes.len().min(start + count)].to_vec()));
            }
            Request::List(path, after, most) => {
                let id = tree.lookup(&components(path)?)?;
                let mut entries = Vec::new();
                for (name, id) in tree.children(id)?.iter().filter(|(name, _)| *name > after).take(*most) {
                    let stat = tree.stat(*id)?;
                    entries.push((name.clone(), stat.is_dir, stat.size, stat.executable, stat.modified as i64));
                }
                return Ok(Answer::Entries(entries));
            }
        }
        Ok(Answer::Done)
    }
}

/// All that is under a root: for each path, when it changed, and a file's
/// contents (`None`: a directory).
pub type State = BTreeMap<String, (i64, Option<Rc<Vec<u8>>>)>;

/// What a home holds, read as programs do. What the disk lost is left out,
/// if it `may_miss` some.
pub fn state_of_home(home: &mut Home, disk: &dyn Disk, may_miss: bool) -> Result<State, String> {
    let root = match home.run(disk, 0, |operation| operation.details(ROOT)) {
        Ok(root) => root,
        Err(FsError::Io) if may_miss => return Ok(State::new()),
        Err(error) => return Err(format!("the root: {error}")),
    };
    let mut state: State = [(String::new(), (root.modified, None))].into();
    let mut directories = Vec::from([(ROOT, String::new())]);
    let mut seen = BTreeSet::new();
    while let Some((directory, path)) = directories.pop() {
        if !seen.insert(directory) {
            return Err(format!("{path} is a directory that has another place"));
        }
        let mut after = String::new();
        loop {
            let entries = match home.run(disk, 0, |operation| operation.list(directory, &after, 7)) {
                Ok(entries) => entries,
                Err(FsError::Io) if may_miss => break,
                Err(error) => return Err(format!("listing {path}/: {error}")),
            };
            let Some(last) = entries.last() else { break };
            after.clone_from(&last.name);
            for entry in entries {
                let path = format!("{path}/{}", entry.name);
                let Some(details) = entry.details else {
                    if may_miss {
                        continue;
                    }
                    return Err(format!("{path} has no details"));
                };
                if entry.kind == Kind::Directory {
                    state.insert(path.clone(), (details.modified, None));
                    directories.push((entry.object, path));
                    continue;
                }
                match read_whole(home, disk, entry.object, details.size) {
                    Ok(bytes) if details.is_program != is_program(&bytes) => {
                        return Err(format!("{path} is a program, or is not: {}", details.is_program));
                    }
                    Ok(bytes) => _ = state.insert(path, (details.modified, Some(Rc::new(bytes)))),
                    Err(FsError::Io) if may_miss => {}
                    Err(error) => return Err(format!("reading {path}: {error}")),
                }
            }
        }
    }
    Ok(state)
}

/// A file's bytes, read a piece at a time.
pub fn read_whole(home: &mut Home, disk: &dyn Disk, object: u64, size: u64) -> Result<Vec<u8>, FsError> {
    // No test writes more, and a size that is wrong may be any number.
    if size > 16 << 20 {
        return Err(FsError::NoSpace);
    }
    let mut bytes = Vec::new();
    while (bytes.len() as u64) < size {
        let piece = home.run(disk, 0, |operation| operation.read(object, bytes.len() as u64, 48 << 10))?;
        if piece.is_empty() {
            return Err(FsError::Invalid);
        }
        bytes.extend(piece);
    }
    Ok(bytes)
}

/// What the tree holds.
pub fn state_of_tree(tree: &Tree) -> State {
    let mut state = State::new();
    let mut nodes = Vec::from([(model::ROOT, String::new())]);
    while let Some((id, path)) = nodes.pop() {
        let Some(node) = tree.node(id) else { continue };
        let contents = match &node.kind {
            model::Kind::File(Data(bytes)) => Some(bytes.clone()),
            model::Kind::Dir(children) => {
                nodes.extend(children.iter().map(|(name, id)| (*id, format!("{path}/{name}"))));
                None
            }
        };
        state.insert(path, (node.modified as i64, contents));
    }
    state
}

/// A tree that holds this.
pub fn tree_of(state: &State) -> Tree {
    let mut tree = new_tree();
    // A directory comes before what is in it.
    for (path, (_, contents)) in state.iter().filter(|(path, _)| !path.is_empty()) {
        let kind = contents.as_ref().map_or_else(model::Kind::dir, |bytes| model::Kind::File(Data(bytes.clone())));
        tree.create(&components(path).unwrap(), kind).unwrap();
    }
    for (path, (modified, _)) in state {
        let id = tree.lookup(&components(path).unwrap()).unwrap();
        tree.set_modified(id, *modified as u64);
    }
    tree
}

/// How what is there differs from what should be, if it does. If it
/// `may_miss` some of that, only what is there and should not be counts.
pub fn difference(is: &State, should_be: &State, may_miss: bool) -> Option<String> {
    let show = |entry: Option<&(i64, Option<Rc<Vec<u8>>>)>| {
        entry.map(|(time, contents)| (*time, contents.as_ref().map(|bytes| bytes.len())))
    };
    let paths = is.keys().chain(should_be.keys().filter(|_| !may_miss));
    paths.into_iter().find(|path| is.get(*path) != should_be.get(*path)).map(|path| {
        let (is, should_be) = (is.get(path), should_be.get(path));
        let same_size = if show(is) == show(should_be) { ", with other bytes" } else { "" };
        format!("{path}: {:?}, not {:?}{same_size}", show(is), show(should_be))
    })
}
