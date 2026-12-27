// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Where a path leads ([`walk`]), name by name, through symbolic links.
//!
//! What a connection may reach was asked of the path that it gave. A link
//! may lead anywhere, so from the first one on it is asked again of every
//! place on the way ([`Ground::may_pass`]): a link never leads where its
//! path alone could not, nor a service where whoever may have made the link
//! could not go ([`Leader`]).
//!
//! `/system` and `/dev` have no links, and are looked up apart: a path that
//! leads there ends there ([`Place::Elsewhere`]).

use alloc::collections::VecDeque;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use proto::fs::{FsError, MAX_LINKS, MAX_PATH};

use crate::HOME;
use crate::access::Leader;
use crate::home::{Attempt, Kind, Stop};

/// An object, and the volume that it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Node {
    pub volume: usize,
    pub object: u64,
}

/// What a walk goes through.
pub trait Ground {
    /// The directory that paths begin at.
    fn root(&self) -> Node;
    /// What a name in a directory leads to.
    fn lookup(&mut self, directory: Node, name: &str) -> Attempt<(Node, Kind)>;
    /// What a symbolic link leads to.
    fn target(&mut self, link: Node) -> Attempt<String>;
    /// The socket that has a name in a directory, if one does.
    fn socket(&self, directory: Node, name: &str) -> Option<u64>;
    /// Whether a path that starts like this is in another file system.
    fn is_elsewhere(&self, path: &[&str]) -> bool;
    /// Whether whoever asks may go through this place, once these links led
    /// on.
    fn may_pass(&self, path: &[&str], leader: &Leader) -> Result<(), FsError>;
}

/// What is where a path leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// This, in this directory (for the root, itself).
    Object { node: Node, kind: Kind, directory: Node },
    /// A socket in this directory.
    Socket { id: u64, directory: Node },
    /// Nothing: the name is free in this directory.
    Free { directory: Node },
    /// Something in another file system, or nothing.
    Elsewhere,
}

/// Where a path leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Walked {
    /// The names on the way there from the root, without any link.
    pub path: Vec<String>,
    pub place: Place,
    /// Who may have made the links that were followed, if there were any:
    /// what may be reached is to be asked of this path then.
    pub leader: Option<Leader>,
}

impl Walked {
    /// A path in another file system that no link led to.
    pub fn elsewhere(path: &[&str]) -> Walked {
        Walked { path: path.iter().map(|name| name.to_string()).collect(), place: Place::Elsewhere, leader: None }
    }

    pub fn names(&self) -> Vec<&str> {
        self.path.iter().map(String::as_str).collect()
    }

    /// The last name on the way, and the directory that it is in; `None` for
    /// the root, and in another file system.
    pub fn name(&self) -> Option<(Node, &str)> {
        let directory = match self.place {
            Place::Object { directory, .. } | Place::Socket { directory, .. } | Place::Free { directory } => directory,
            Place::Elsewhere => return None,
        };
        self.path.last().map(|name| (directory, name.as_str()))
    }

    /// Whether it is in `/home`.
    pub fn is_in_home(&self) -> bool {
        self.path.first().is_some_and(|name| name == HOME)
    }
}

/// Goes where `path` leads, whose names are none of them `.` or `..`. If its
/// last name is that of a link, that is followed too only if `follows`.
pub fn walk(files: &mut dyn Ground, path: &[&str], follows: bool) -> Attempt<Walked> {
    let mut to_go: VecDeque<String> = path.iter().map(|name| name.to_string()).collect();
    let mut path: Vec<String> = Vec::new();
    // The root, and what the names so far lead to, as far as it is here.
    let mut nodes = Vec::from([files.root()]);
    let mut links = 0;
    let mut leader: Option<Leader> = None;
    while let Some(name) = to_go.pop_front() {
        // Only what a link leads to has these.
        if name == ".." {
            if path.pop().is_some() && nodes.len() > path.len() + 1 {
                nodes.pop();
            }
            continue;
        }
        path.push(name);
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        if let Some(leader) = &leader {
            files.may_pass(&names, leader)?;
        }
        if files.is_elsewhere(&names) {
            if to_go.is_empty() {
                return Ok(Walked { path, place: Place::Elsewhere, leader });
            }
            continue;
        }
        let name = names[names.len() - 1];
        let directory = nodes[nodes.len() - 1];
        let (place, is_last) = match files.lookup(directory, name) {
            Ok((link, Kind::Link)) if follows || !to_go.is_empty() => {
                links += 1;
                if links > MAX_LINKS {
                    return Err(FsError::Loop.into());
                }
                let target = files.target(link)?;
                leader = Some(Leader::after(leader, &names));
                if target.starts_with('/') {
                    path.clear();
                    nodes.truncate(1);
                } else {
                    path.pop();
                }
                for name in target.split('/').rev().filter(|name| !matches!(*name, "" | ".")) {
                    to_go.push_front(name.into());
                }
                if to_go.iter().map(|name| name.len() + 1).sum::<usize>() > MAX_PATH {
                    return Err(FsError::Invalid.into());
                }
                continue;
            }
            Ok((node, kind)) => {
                nodes.push(node);
                (Place::Object { node, kind, directory }, kind != Kind::Directory)
            }
            Err(Stop::Failed(FsError::NotFound)) => match files.socket(directory, name) {
                Some(id) => (Place::Socket { id, directory }, true),
                None if to_go.is_empty() => (Place::Free { directory }, true),
                None => return Err(FsError::NotFound.into()),
            },
            Err(stop) => return Err(stop),
        };
        if to_go.is_empty() {
            return Ok(Walked { path, place, leader });
        }
        if is_last {
            return Err(FsError::NotDir.into());
        }
    }
    // The root, or a directory that `..` led back to.
    let names: Vec<&str> = path.iter().map(String::as_str).collect();
    if let Some(leader) = &leader {
        files.may_pass(&names, leader)?;
    }
    if files.is_elsewhere(&names) {
        return Ok(Walked { path, place: Place::Elsewhere, leader });
    }
    let node = nodes[nodes.len() - 1];
    let directory = nodes[nodes.len().saturating_sub(2)];
    Ok(Walked { path, place: Place::Object { node, kind: Kind::Directory, directory }, leader })
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/walk/tests.rs"]
mod tests;
