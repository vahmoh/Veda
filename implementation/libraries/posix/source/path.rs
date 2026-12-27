// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Paths: resolving what a program names against its working directory.
//!
//! The file system service takes absolute, normalised UTF-8 paths. POSIX
//! paths are bytes, relative to the working directory (or a directory
//! descriptor), and may hold `.`, `..` and repeated or trailing slashes.
//!
//! **Symbolic links.** The service follows the links in a path itself, so
//! a name goes to it in one request, links or none. What it does not see is
//! `..`: after a link, `..` is the parent of the directory the link leads
//! to, which the text of the name does not say. So [`resolve`] looks at
//! what each `..` climbs out of (one request each; `missing/..` and
//! `file/..` are no paths either) and puts what a link holds in the link's
//! place. It need not look where it knows the names to be no links': in the
//! working directory, which is kept so ([`Base::real`]), and in the system
//! image, which has none.
//!
//! **Namespaces.** A program's paths are the VFS's, unless it runs in a
//! namespace of its own ([`Namespace`]): a Linux program's root is a
//! directory of the VFS's, which Veda's Linux compatibility arranges. Its
//! names are resolved in its own tree, where `..` stops at its root and a
//! link's absolute path starts there, and then become the VFS's; the layer
//! keeps the VFS's paths (the working directory, a directory's descriptor),
//! and gives the program its own ([`program_path`]).

use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use core::ops::Range;
use core::sync::atomic::{AtomicPtr, Ordering};

use proto::fs::MAX_LINKS;

use crate::linux::errno::{EILSEQ, ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR};

/// Where a program's paths are in the VFS's tree, when the program has a
/// tree of its own: two maps between absolute, normalised paths, each the
/// other's inverse on the paths the program can name.
pub struct Namespace {
    /// The VFS's path of the program's path.
    pub to_vfs: fn(&str) -> String,
    /// The program's path of the VFS's path.
    pub to_program: fn(&str) -> String,
}

/// The program's namespace, if it has one of its own.
static NAMESPACE: AtomicPtr<Namespace> = AtomicPtr::new(core::ptr::null_mut());

/// Gives the program the tree `ns` describes, from now on: before it
/// names any path.
pub fn set_namespace(ns: &'static Namespace) {
    NAMESPACE.store(ns as *const Namespace as *mut Namespace, Ordering::Release);
}

fn namespace() -> Option<&'static Namespace> {
    // SAFETY: only `set_namespace` stores here, a reference that lives for
    // ever.
    unsafe { NAMESPACE.load(Ordering::Acquire).as_ref() }
}

/// Whether the program has a tree of its own, in which a link's absolute
/// path leads elsewhere than in the VFS's.
pub fn has_namespace() -> bool {
    namespace().is_some()
}

/// The program's path for the VFS's `path` (the same, unless it has a
/// namespace of its own).
pub fn program_path(path: &str) -> String {
    match namespace() {
        Some(ns) => (ns.to_program)(path),
        None => String::from(path),
    }
}

/// The VFS's path for the program's absolute, normalised `path`.
pub fn vfs_path(path: &str) -> String {
    match namespace() {
        Some(ns) => (ns.to_vfs)(path),
        None => String::from(path),
    }
}

/// Longest path accepted (`PATH_MAX`, with its NUL).
pub const PATH_MAX: usize = 4096;
/// Longest name of a directory entry (`NAME_MAX`).
pub const NAME_MAX: usize = 255;

/// The directory a relative name starts from.
#[derive(Debug, Clone, Copy)]
pub struct Base<'a> {
    /// The VFS's path.
    pub path: &'a str,
    /// No name in it is a symbolic link's: a `..` climbs out of it by its
    /// text alone.
    pub real: bool,
}

/// What is at a path of the VFS's, a symbolic link there not followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Directory,
    /// A symbolic link, and the path it holds.
    Link(String),
    Other,
}

/// Which names of a path [`resolve`] looks at, to put what a link holds in
/// its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Follow {
    /// Those a `..` climbs out of. The VFS follows the links left.
    Climbs,
    /// All but the last: the path is one of a directory's own entries.
    Directories,
    /// All: no name in the path is a link's.
    All,
}

/// How a name ends, which says what it can name: all but a plain name only
/// a directory, and the last three not an entry to make, move or remove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends {
    Name,
    /// A name and a slash.
    Slash,
    Dot,
    DotDot,
    /// The name is the root's: slashes alone.
    Root,
}

/// What a name means: a path, and how the name ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The VFS's path: absolute, normalised.
    pub path: String,
    pub ends: Ends,
}

impl Resolved {
    /// Whether only a directory can be there: the name ends with a slash,
    /// or with `.` or `..`.
    pub fn dir_only(&self) -> bool {
        self.ends != Ends::Name
    }

    /// Whether the name is an entry's, which can be made, moved or removed:
    /// not `.`, `..` or the root.
    pub fn is_entry(&self) -> bool {
        matches!(self.ends, Ends::Name | Ends::Slash)
    }
}

/// Resolves `name` from `base`, in the program's namespace. `look` says
/// what is at a path of the VFS's, and is asked of the names `follow` says.
/// That the last name is not there is no error.
pub fn resolve(
    base: Base,
    name: &[u8],
    follow: Follow,
    look: impl FnMut(&str) -> Result<Found, isize>,
) -> Result<Resolved, isize> {
    resolve_in(namespace(), base, name, follow, look)
}

/// The program's own path for `name` from the directory `base` (the VFS's
/// path), in its namespace, by its text alone: as it names what the VFS
/// does not have (`/proc`).
pub fn resolve_program(base: &str, name: &[u8]) -> Result<String, isize> {
    walk(namespace(), Base { path: base, real: true }, text(name)?, Follow::Climbs, |_| Ok(Found::Directory))
}

fn resolve_in(
    ns: Option<&Namespace>,
    base: Base,
    name: &[u8],
    follow: Follow,
    look: impl FnMut(&str) -> Result<Found, isize>,
) -> Result<Resolved, isize> {
    let name = text(name)?;
    let path = to_vfs(ns, walk(ns, base, name, follow, look)?);
    if path.len() >= PATH_MAX {
        return Err(ENAMETOOLONG);
    }
    Ok(Resolved { path, ends: ends(name) })
}

/// The bytes of a name as text, if a path can be so named.
fn text(name: &[u8]) -> Result<&str, isize> {
    if name.is_empty() {
        return Err(ENOENT);
    }
    if name.len() >= PATH_MAX {
        return Err(ENAMETOOLONG);
    }
    core::str::from_utf8(name).map_err(|_| EILSEQ)
}

fn ends(name: &str) -> Ends {
    let bare = name.trim_end_matches('/');
    match file_name(bare) {
        "" => Ends::Root,
        "." => Ends::Dot,
        ".." => Ends::DotDot,
        _ if bare.len() < name.len() => Ends::Slash,
        _ => Ends::Name,
    }
}

/// The VFS's path of `path` in the tree of `ns`.
fn to_vfs(ns: Option<&Namespace>, path: String) -> String {
    match ns {
        Some(ns) => (ns.to_vfs)(&path),
        None => path,
    }
}

/// Whether the VFS's `path` is in the system image, which has no symbolic
/// links: a directory there is reached by no link's name.
pub fn in_system_image(path: &str) -> bool {
    path.starts_with("/system/")
}

/// The path of `name` from `base` in the tree of `ns`, name by name.
fn walk(
    ns: Option<&Namespace>,
    base: Base,
    name: &str,
    follow: Follow,
    mut look: impl FnMut(&str) -> Result<Found, isize>,
) -> Result<String, isize> {
    // How far the walk has got (nothing for the root), and how much of
    // that is known to be directories, by their own names.
    let mut path = String::new();
    let mut known = 0;
    // What is left to walk, from byte `at`.
    let mut rest = Cow::Borrowed(name);
    let mut at = 0;
    if !name.starts_with('/') {
        let start = ns.map_or_else(|| String::from(base.path), |ns| (ns.to_program)(base.path));
        if base.real {
            path.push_str(start.trim_end_matches('/'));
            known = path.len();
        } else {
            // The base's names are looked at with the rest.
            rest = Cow::Owned(format!("{start}/{name}"));
        }
    }
    let mut links = 0;
    let mut found = |path: &str| {
        let there = to_vfs(ns, String::from(if path.is_empty() { "/" } else { path }));
        look(&there).map(|found| (found, in_system_image(&there)))
    };
    while let Some(next) = next_name(&rest, at) {
        // A link met: what it holds, and where the walk goes on after it.
        let mut link = None;
        match &rest[next.clone()] {
            "." => {}
            ".." if path.len() <= known => {
                climb(&mut path);
                known = path.len();
            }
            ".." => match found(&path)? {
                (Found::Directory, no_links_there) => {
                    climb(&mut path);
                    if no_links_there {
                        known = path.len();
                    }
                }
                // The `..` is still to come, out of where the link leads.
                (Found::Link(target), _) => link = Some((target, next.start)),
                (Found::Other, _) => return Err(ENOTDIR),
            },
            c if c.len() > NAME_MAX => return Err(ENAMETOOLONG),
            c => {
                path.push('/');
                path.push_str(c);
                if path.len() >= PATH_MAX {
                    return Err(ENAMETOOLONG);
                }
                let last = next_name(&rest, next.end).is_none();
                if follow == Follow::All || (follow == Follow::Directories && !last) {
                    match found(&path) {
                        Ok((Found::Directory, _)) => known = path.len(),
                        Ok((Found::Link(target), _)) => link = Some((target, next.end)),
                        Ok((Found::Other, _)) if !last => return Err(ENOTDIR),
                        Ok((Found::Other, _)) => {}
                        Err(ENOENT) if last => {}
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        match link {
            None => at = next.end,
            Some((target, after)) => {
                links += 1;
                if links > MAX_LINKS {
                    return Err(ELOOP);
                }
                if target.is_empty() {
                    return Err(ENOENT);
                }
                if target.starts_with('/') {
                    path.clear()
                } else {
                    climb(&mut path)
                }
                known = known.min(path.len());
                rest = Cow::Owned(format!("{target}/{}", &rest[after..]));
                at = 0;
            }
        }
    }
    if path.is_empty() {
        path.push('/');
    }
    Ok(path)
}

/// Where the next name of `path` is, from byte `at`: past the slashes
/// before it.
fn next_name(path: &str, at: usize) -> Option<Range<usize>> {
    let left = path[at..].trim_start_matches('/');
    let start = path.len() - left.len();
    let len = left.find('/').unwrap_or(left.len());
    (len > 0).then_some(start..start + len)
}

/// Takes the last name off `path` (nothing for the root, which stays).
fn climb(path: &mut String) {
    path.truncate(path.rfind('/').unwrap_or(0));
}

/// The directory holding `path` (`/` for `/` itself).
pub fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &path[..i],
    }
}

/// The last component of `path` (empty for `/`).
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/posix/path/tests.rs"]
mod tests;
