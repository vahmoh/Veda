// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Several names for one file, symbolic links, and directories taken out
//! with all that is in them, next to a plain model of the same.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use std::format;

use proto::fs::{FsError, MAX_PATH};

use super::check::check;
use super::simulation::{SimulatedDisk, new_home, save, start};
use super::{Rng, each_seed};
use crate::home::{Home, Kind, Operation, ROOT, Stop};

#[derive(Debug, Clone, PartialEq)]
enum Node {
    File(u64),
    Directory(BTreeMap<String, u64>),
    Link(String),
}

/// What a home should hold, by the numbers it gives.
type Model = BTreeMap<u64, Node>;

fn names(model: &Model, directory: u64) -> &BTreeMap<String, u64> {
    match model.get(&directory) {
        Some(Node::Directory(names)) => names,
        other => panic!("{directory} is {other:?}"),
    }
}

fn names_mut(model: &mut Model, directory: u64) -> &mut BTreeMap<String, u64> {
    match model.get_mut(&directory) {
        Some(Node::Directory(names)) => names,
        other => panic!("{directory} is {other:?}"),
    }
}

/// Drops what no name leads to any more.
fn forget(model: &mut Model) {
    let (mut reached, mut from) = (BTreeSet::from([ROOT]), Vec::from([ROOT]));
    while let Some(directory) = from.pop() {
        for &object in names(model, directory).values() {
            if reached.insert(object) && matches!(model[&object], Node::Directory(_)) {
                from.push(object);
            }
        }
    }
    model.retain(|object, _| reached.contains(object));
}

/// Whether `object` is `below`, or below it.
fn is_below(model: &Model, object: u64, below: u64) -> bool {
    object == below
        || match &model[&below] {
            Node::Directory(names) => names.values().any(|&next| is_below(model, object, next)),
            _ => false,
        }
}

fn contents(tag: u64) -> Vec<u8> {
    Rng::new(tag).bytes((tag % 12_000) as usize)
}

struct Names {
    rng: Rng,
    home: Home,
    disk: SimulatedDisk,
    model: Model,
}

impl Names {
    fn ask<T>(&mut self, work: impl Fn(&mut Operation) -> Result<T, Stop>) -> Result<T, FsError> {
        self.home.run(&self.disk, 5, work)
    }

    fn any(&mut self, is_wanted: impl Fn(&Node) -> bool) -> Option<u64> {
        let all: Vec<u64> = self.model.iter().filter(|(_, node)| is_wanted(node)).map(|(&object, _)| object).collect();
        (!all.is_empty()).then(|| all[self.rng.below(all.len() as u64) as usize])
    }

    /// A directory, and a name that something in it may have.
    fn place(&mut self) -> (u64, String) {
        let directory = self.any(|node| matches!(node, Node::Directory(_))).unwrap();
        (directory, format!("n{}", self.rng.below(8)))
    }

    fn step(&mut self) -> Result<(), String> {
        let ((from, name), (to, new)) = (self.place(), self.place());
        let there = names(&self.model, from).get(&name).copied();
        let taken = names(&self.model, to).get(&new).copied();
        let (tag, action) = (self.rng.next() >> 1, self.rng.below(100));
        let is = |model: &Model, object: Option<u64>, directory: bool| {
            object.is_some_and(|object| matches!(model[&object], Node::Directory(_)) == directory)
        };
        let (expected, answer) = match action {
            0..=24 => {
                let target = format!("../{tag}");
                let (node, made) = match tag % 5 {
                    0 | 1 => (
                        Node::File(tag),
                        self.ask(|op| {
                            let object = op.create(to, &new, Kind::File)?;
                            op.write(object, 0, &contents(tag)).map(|()| object)
                        }),
                    ),
                    2 | 3 => (Node::Directory(BTreeMap::new()), self.ask(|op| op.create(to, &new, Kind::Directory))),
                    _ => (Node::Link(target.clone()), self.ask(|op| op.create_link(to, &new, &target))),
                };
                if let Ok(object) = made {
                    self.model.insert(object, node);
                    names_mut(&mut self.model, to).insert(new, object);
                }
                (if taken.is_some() { Err(FsError::Exists) } else { Ok(()) }, made.map(|_| ()))
            }
            25..=44 => {
                let Some(object) = self.any(|_| true) else { return Ok(()) };
                let linked = self.ask(|op| op.link(object, to, &new));
                let expected = match taken {
                    _ if is(&self.model, Some(object), true) => Err(FsError::IsDir),
                    Some(_) => Err(FsError::Exists),
                    None => {
                        names_mut(&mut self.model, to).insert(new, object);
                        Ok(())
                    }
                };
                (expected, linked)
            }
            45..=64 => {
                let is_open = tag.is_multiple_of(2);
                let removed = self.ask(|op| op.unlink(from, &name, is_open));
                let expected = match there {
                    None => Err(FsError::NotFound),
                    Some(object) if matches!(&self.model[&object], Node::Directory(names) if !names.is_empty()) => {
                        Err(FsError::NotEmpty)
                    }
                    Some(_) => {
                        names_mut(&mut self.model, from).remove(&name);
                        Ok(())
                    }
                };
                (expected, removed)
            }
            65..=84 => {
                let moved = self.ask(|op| op.rename((from, &name), (to, &new), true, tag.is_multiple_of(2)));
                let expected = match (there, taken) {
                    (None, _) => Err(FsError::NotFound),
                    // Two names of one file, or the same name: nothing to do.
                    (Some(object), Some(taken)) if object == taken => Ok(()),
                    (Some(object), _) if is(&self.model, there, true) && is_below(&self.model, to, object) => {
                        Err(FsError::Invalid)
                    }
                    (Some(_), Some(_)) if is(&self.model, there, false) && is(&self.model, taken, true) => {
                        Err(FsError::IsDir)
                    }
                    (Some(_), Some(_)) if is(&self.model, there, true) && is(&self.model, taken, false) => {
                        Err(FsError::NotDir)
                    }
                    (Some(_), Some(taken)) if matches!(&self.model[&taken], Node::Directory(n) if !n.is_empty()) => {
                        Err(FsError::NotEmpty)
                    }
                    (Some(object), _) => {
                        names_mut(&mut self.model, from).remove(&name);
                        names_mut(&mut self.model, to).insert(new, object);
                        Ok(())
                    }
                };
                (expected, moved)
            }
            85..=87 => {
                let detached = self.ask(|op| op.detach(from, &name));
                names_mut(&mut self.model, from).remove(&name);
                (there.map(|_| ()).ok_or(FsError::NotFound), detached)
            }
            88..=92 => {
                // Written by one of its names, a file is so by all.
                let Some(object) = self.any(|node| matches!(node, Node::File(_))) else { return Ok(()) };
                self.model.insert(object, Node::File(tag));
                (Ok(()), self.ask(|op| op.replace(object, &contents(tag))))
            }
            93..=95 => {
                save(&mut self.home, &mut self.disk);
                if self.rng.chance(50) {
                    // What was to be cleared is so after a start as well.
                    let blocks = self.home.blocks();
                    self.home = start(&mut self.disk, blocks).home;
                }
                (Ok(()), Ok(()))
            }
            _ => {
                let most = 1 + self.rng.below(9) as usize;
                let cleared = self.ask(|op| match op.to_clear(0)? {
                    Some(object) => op.clear(object, most).map(|_| ()),
                    None => Ok(()),
                });
                (Ok(()), cleared)
            }
        };
        forget(&mut self.model);
        if answer != expected {
            return Err(format!("action {action}: {answer:?}, not {expected:?}"));
        }
        Ok(())
    }

    /// Clears all that is to be cleared.
    fn clear(&mut self) -> Result<(), String> {
        while let Some(object) = self.ask(|op| op.to_clear(0)).map_err(|error| format!("{error}"))? {
            self.ask(|op| op.clear(object, 5)).map_err(|error| format!("clearing {object}: {error}"))?;
        }
        Ok(())
    }

    /// The home holds what the model does. A name in a directory that is
    /// being cleared counts to the last.
    fn compare(&mut self) -> Result<(), String> {
        check(&mut self.home, &self.disk)?;
        let is_cleared = self.ask(|op| op.to_clear(0)) == Ok(None);
        for (object, node) in self.model.clone() {
            let details = self.ask(|op| op.details(object)).map_err(|error| format!("{object}: {error}"))?;
            let links = self.model.values().filter_map(|node| match node {
                Node::Directory(names) => Some(names.values().filter(|&&other| other == object).count()),
                _ => None,
            });
            let links = links.sum::<usize>() + usize::from(object == ROOT);
            let is = match &node {
                Node::File(tag) => {
                    let size = contents(*tag).len();
                    let bytes = self.ask(|op| op.read(object, 0, size + 1)).map_err(|error| format!("{error}"))?;
                    if bytes == contents(*tag) { Node::File(*tag) } else { Node::File(0) }
                }
                Node::Link(_) => Node::Link(self.ask(|op| op.target(object)).map_err(|error| format!("{error}"))?),
                Node::Directory(_) => {
                    let entries = self.ask(|op| op.list(object, "", 100)).map_err(|error| format!("{error}"))?;
                    Node::Directory(entries.into_iter().map(|entry| (entry.name, entry.object)).collect())
                }
            };
            let has_links = details.links as usize == links || !is_cleared && details.links as usize > links;
            if is != node || !has_links {
                return Err(format!("{object} is {is:?} with {} names, not {node:?} with {links}", details.links));
            }
        }
        Ok(())
    }
}

#[test]
fn names_lead_where_they_should() {
    let live = |seed: u64| {
        let (home, disk) = new_home(6000);
        let model = [(ROOT, Node::Directory(BTreeMap::new()))].into();
        let mut names = Names { rng: Rng::new(seed), home, disk, model };
        let free = names.home.free();
        for i in 0..400 {
            names.step()?;
            if i % 100 == 99 {
                names.clear()?;
            }
            if i % 20 == 19 {
                names.compare()?;
            }
        }
        // Once all is taken out and cleared, nothing is left of it.
        for name in super::links::names(&names.model, ROOT).clone().into_keys() {
            names.ask(|op| op.detach(ROOT, &name)).map_err(|error| format!("{error}"))?;
        }
        names.clear()?;
        (0..3).for_each(|_| save(&mut names.home, &mut names.disk));
        check(&mut names.home, &names.disk)?;
        if names.home.free() != free {
            return Err(format!("{} blocks are free, not {free}", names.home.free()));
        }
        Ok(())
    };
    let failures = each_seed(1..101, live);
    assert!(failures.is_empty(), "{failures:#?}");
}

/// What a link may lead to, and what is known of one.
#[test]
fn a_link_holds_its_target_as_it_is() {
    let (mut home, disk) = new_home(1000);
    let mut ask = |work: &dyn Fn(&mut Operation) -> Result<u64, Stop>| home.run(&disk, 9, work);
    let long = "t".repeat(MAX_PATH);
    for target in ["", "a\0b", &format!("{long}t")] {
        assert_eq!(ask(&|op| op.create_link(ROOT, "link", target)), Err(FsError::Invalid));
    }
    for (name, target) in [("a", "."), ("b", "/no/such/../place"), ("c", &long), ("d", "#!/not/a/program")] {
        let link = ask(&|op| op.create_link(ROOT, name, target)).unwrap();
        ask(&|op| {
            let details = op.details(link)?;
            assert_eq!((op.target(link)?.as_str(), details.size), (target, target.len() as u64));
            assert_eq!((details.kind, details.permissions(), details.is_executable()), (Kind::Link, 0o777, false));
            // It is no file, and no file is one.
            assert_eq!(op.read(link, 0, 1), Err(FsError::Loop.into()));
            assert_eq!(op.write(link, 0, b"x"), Err(FsError::Loop.into()));
            assert_eq!(op.target(ROOT), Err(FsError::Invalid.into()));
            Ok(0)
        })
        .unwrap();
    }
}

/// The permission bits are what someone set, or else what the kind of the
/// object and its contents say.
#[test]
fn permissions_are_as_given_or_as_usual() {
    let (mut home, disk) = new_home(1000);
    let mut ask = |work: &dyn Fn(&mut Operation) -> Result<u64, Stop>| home.run(&disk, 9, work);
    let file = ask(&|op| op.create(ROOT, "file", Kind::File)).unwrap();
    ask(&|op| {
        let is = |op: &mut Operation| op.details(file).map(|is| (is.permissions(), is.is_executable()));
        assert_eq!((op.details(ROOT)?.permissions(), is(op)?), (0o755, (0o644, false)));
        op.write(file, 0, b"#!/bin/sh")?;
        assert_eq!(is(op)?, (0o755, true));
        // A program that no one may run is none; and what is not a program
        // cannot be run, whatever its bits.
        op.set_attributes(file, Some(0o640), None, None)?;
        assert_eq!(is(op)?, (0o640, false));
        op.set_attributes(file, Some(0o104711), Some(7), None)?;
        assert_eq!(is(op)?, (0o4711, true));
        op.write(file, 0, b"text")?;
        assert_eq!(is(op)?, (0o4711, false));
        op.set_attributes(file, None, None, Some(8))?;
        let details = op.details(file)?;
        assert_eq!((details.mode, details.owner, details.group), (Some(0o4711), 7, 8));
        // A copy has the bits, and belongs to whoever makes it.
        let copy = op.create_unnamed()?;
        while let Some(at) = op.share(file, copy, 0, 8)? {
            assert!(at > 0);
        }
        let copied = op.details(copy)?;
        assert_eq!((copied.permissions(), copied.owner, copied.group), (0o4711, 1000, 1000));
        Ok(0)
    })
    .unwrap();
}
