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
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    use alloc::vec::Vec;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Node {
        Dir,
        File,
        Link(String),
    }

    /// A tree of files, which it follows the links of itself, in its own
    /// way: what is at each path that no link is on the way to.
    #[derive(Default)]
    struct Tree {
        nodes: BTreeMap<String, Node>,
        /// What it was asked of ([`Tree::look`]).
        looks: core::cell::RefCell<Vec<String>>,
    }

    impl Tree {
        /// A tree of `dirs`, `files` and `links` (each with what it holds).
        fn new(dirs: &[&str], files: &[&str], links: &[(&str, &str)]) -> Tree {
            let mut tree = Tree::default();
            for &d in dirs {
                tree.nodes.insert(d.into(), Node::Dir);
            }
            for &f in files {
                tree.nodes.insert(f.into(), Node::File);
            }
            for &(l, target) in links {
                tree.nodes.insert(l.into(), Node::Link(target.into()));
            }
            tree
        }

        fn at(&self, path: &str) -> Option<&Node> {
            if path == "/" { Some(&Node::Dir) } else { self.nodes.get(path) }
        }

        /// Where `path` (absolute) leads: to a path no link is on the way
        /// to, `..` being the parent of where the walk is, as POSIX has it.
        fn real(&self, path: &str, follow_last: bool, depth: usize) -> Result<String, isize> {
            self.real_from("/", path, follow_last, depth)
        }

        fn real_from(&self, dir: &str, path: &str, follow_last: bool, depth: usize) -> Result<String, isize> {
            if depth > MAX_LINKS {
                return Err(ELOOP);
            }
            let mut here = String::from(if path.starts_with('/') { "/" } else { dir });
            let names: Vec<&str> = path.split('/').filter(|n| !n.is_empty()).collect();
            for (i, name) in names.iter().enumerate() {
                match self.at(&here) {
                    Some(Node::Dir) => {}
                    Some(_) => return Err(ENOTDIR),
                    None => return Err(ENOENT),
                }
                match *name {
                    "." => {}
                    ".." => here = parent(&here).into(),
                    name => {
                        let next = format!("{}/{name}", here.trim_end_matches('/'));
                        let last = i + 1 == names.len();
                        here = match self.at(&next) {
                            Some(Node::Link(target)) if !last || follow_last => {
                                self.real_from(&here, target, true, depth + 1)?
                            }
                            _ => next,
                        };
                    }
                }
            }
            Ok(here)
        }

        /// What the VFS says of `path`: it follows the links but the last
        /// name's.
        fn look(&self, path: &str) -> Result<Found, isize> {
            self.looks.borrow_mut().push(path.into());
            assert!(path.starts_with('/') && !path.split('/').any(|c| c == "." || c == ".."), "{path}");
            match self.at(&self.real(path, false, 0)?) {
                Some(Node::Dir) => Ok(Found::Directory),
                Some(Node::Link(target)) => Ok(Found::Link(target.clone())),
                Some(Node::File) => Ok(Found::Other),
                None => Err(ENOENT),
            }
        }

        fn resolve(&self, base: &str, name: &str, follow: Follow) -> Result<Resolved, isize> {
            self.looks.borrow_mut().clear();
            resolve_in(None, Base { path: base, real: true }, name.as_bytes(), follow, |p| self.look(p))
        }

        fn path(&self, base: &str, name: &str) -> Result<String, isize> {
            self.resolve(base, name, Follow::Climbs).map(|r| r.path)
        }

        /// How many looks the last [`resolve`](Self::resolve) took.
        fn looks(&self) -> usize {
            self.looks.borrow().len()
        }
    }

    /// A home with links in it, and a system image.
    fn tree() -> Tree {
        Tree::new(
            &[
                "/home",
                "/home/user",
                "/home/user/src",
                "/home/user/src/deep",
                "/home/user/work",
                "/home/user/work/one",
                "/tmp",
                "/system",
                "/system/lib",
                "/system/lib/gcc",
                "/system/lib/gcc/14",
            ],
            &["/home/user/a.c", "/home/user/work/notes", "/system/lib/gcc/14/cc1"],
            &[
                ("/home/user/current", "work/one"),
                ("/home/user/away", "/tmp"),
                ("/home/user/again", "current"),
                ("/home/user/src/up", "../work"),
                ("/home/user/round", "round"),
                ("/home/user/gone", "missing"),
                ("/home/user/doc", "a.c"),
                ("/home/user/gcc", "/system/lib/gcc/14"),
            ],
        )
    }

    #[test]
    fn resolves_relative_and_absolute_names() {
        let t = tree();
        let r = |base: &str, name: &str| t.resolve(base, name, Follow::Climbs).map(|r| (r.path, r.ends));
        assert_eq!(r("/home/user", "a.c"), Ok(("/home/user/a.c".into(), Ends::Name)));
        assert_eq!(r("/home/user", "src/../b.c"), Ok(("/home/user/b.c".into(), Ends::Name)));
        assert_eq!(r("/home/user", "/system//bin/./gcc"), Ok(("/system/bin/gcc".into(), Ends::Name)));
        assert_eq!(r("/", ".."), Ok(("/".into(), Ends::DotDot)));
        assert_eq!(r("/", "x"), Ok(("/x".into(), Ends::Name)));
        assert_eq!(r("/home/user", "../../../.."), Ok(("/".into(), Ends::DotDot)));
        assert_eq!(r("/tmp", "."), Ok(("/tmp".into(), Ends::Dot)));
        assert_eq!(r("/tmp", "dir/"), Ok(("/tmp/dir".into(), Ends::Slash)));
        assert_eq!(r("/tmp", "dir/.//"), Ok(("/tmp/dir".into(), Ends::Dot)));
        assert_eq!(r("/tmp", "//"), Ok(("/".into(), Ends::Root)));
        let r = t.resolve("/tmp", "dir/", Follow::Climbs).unwrap();
        assert!(r.dir_only() && r.is_entry());
        let r = t.resolve("/tmp", "..", Follow::Climbs).unwrap();
        assert!(r.dir_only() && !r.is_entry());
        assert!(!t.resolve("/tmp", "dir", Follow::Climbs).unwrap().dir_only());
    }

    #[test]
    fn dot_dot_after_a_link_is_where_the_link_leads() {
        let t = tree();
        let p = |name: &str| t.path("/home/user", name);
        // The parent of `work/one`, not of `current`.
        assert_eq!(p("current/../notes"), Ok("/home/user/work/notes".into()));
        assert_eq!(p("again/../notes"), Ok("/home/user/work/notes".into()));
        assert_eq!(p("away/../x"), Ok("/x".into()));
        assert_eq!(p("src/up/../a.c"), Ok("/home/user/a.c".into()));
        assert_eq!(p("current/../../a.c"), Ok("/home/user/a.c".into()));
        // A link on the way that no `..` climbs out of is the VFS's to
        // follow.
        assert_eq!(p("again/x/y"), Ok("/home/user/again/x/y".into()));
        assert_eq!(p("src/up/one/../notes"), Ok("/home/user/src/up/notes".into()));
        // What is no directory has no parent, nor has what is not there.
        assert_eq!(p("a.c/.."), Err(ENOTDIR));
        assert_eq!(p("doc/.."), Err(ENOTDIR));
        assert_eq!(p("missing/../a.c"), Err(ENOENT));
        assert_eq!(p("gone/../a.c"), Err(ENOENT));
        assert_eq!(p("round/.."), Err(ELOOP));
    }

    #[test]
    fn looks_only_where_a_link_could_be() {
        let t = tree();
        let looks = |base: &str, name: &str| t.path(base, name).map(|_| t.looks()).unwrap();
        // Nothing for a name without `..`, however it is written, nor for
        // one that climbs out of the working directory.
        assert_eq!(looks("/home/user", "again/x/./y/"), 0);
        assert_eq!(looks("/home/user/src/deep", "../../a.c"), 0);
        // One for each `..` out of a name given.
        assert_eq!(looks("/home/user", "src/../a.c"), 1);
        assert_eq!(looks("/home/user", "src/deep/../../a.c"), 2);
        assert_eq!(looks("/", "/home/user/src/../../user/a.c"), 2);
        // Two for a link: what it is, then where it leads.
        assert_eq!(looks("/home/user", "current/../notes"), 2);
        // In the system image one for each climb, as GCC names its files.
        assert_eq!(looks("/", "/system/lib/gcc/14/../../../lib/gcc"), 1);
        assert_eq!(t.path("/", "/system/lib/gcc/14/../../../lib/gcc"), Ok("/system/lib/gcc".into()));
        assert_eq!(t.path("/", "/system/lib/none/../gcc"), Err(ENOENT));
        // The base's own names count for nothing if a link may be there.
        let r = |name: &str| {
            t.looks.borrow_mut().clear();
            let base = Base { path: "/home/user/current", real: false };
            resolve_in(None, base, name.as_bytes(), Follow::Climbs, |p| t.look(p)).map(|r| (r.path, t.looks()))
        };
        assert_eq!(r("x"), Ok(("/home/user/current/x".into(), 0)));
        assert_eq!(r("../notes"), Ok(("/home/user/work/notes".into(), 2)));
    }

    #[test]
    fn goes_through_every_link_when_asked() {
        let t = tree();
        let all = |name: &str| t.resolve("/home/user", name, Follow::All).map(|r| r.path);
        assert_eq!(all("again"), Ok("/home/user/work/one".into()));
        assert_eq!(all("again/."), Ok("/home/user/work/one".into()));
        assert_eq!(all("src/up/one"), Ok("/home/user/work/one".into()));
        assert_eq!(all("gcc/cc1"), Ok("/system/lib/gcc/14/cc1".into()));
        assert_eq!(all("doc"), Ok("/home/user/a.c".into()));
        // The last name may be missing, a link's too; one before may not.
        assert_eq!(all("work/new"), Ok("/home/user/work/new".into()));
        assert_eq!(all("gone"), Ok("/home/user/missing".into()));
        assert_eq!(all("gone/x"), Err(ENOENT));
        assert_eq!(all("a.c/x"), Err(ENOTDIR));
        assert_eq!(all("round"), Err(ELOOP));
        // All but the last.
        let directories = |name: &str| t.resolve("/home/user", name, Follow::Directories).map(|r| r.path);
        assert_eq!(directories("again"), Ok("/home/user/again".into()));
        assert_eq!(directories("src/up/one"), Ok("/home/user/work/one".into()));
        assert_eq!(directories("round/x"), Err(ELOOP));
        // One looked at already is climbed out of for nothing.
        t.looks.borrow_mut().clear();
        assert_eq!((all("src/../a.c"), t.looks()), (Ok("/home/user/a.c".into()), 2));
        // The base's names too, if a link may be among them.
        let base = Base { path: "/home/user/again", real: false };
        let r = resolve_in(None, base, b".", Follow::All, |p| t.look(p)).unwrap();
        assert_eq!(r.path, "/home/user/work/one");
    }

    #[test]
    fn follows_so_many_links_and_no_more() {
        let names: Vec<String> = (0..=MAX_LINKS).map(|i| format!("/l{i}")).collect();
        let holds: Vec<String> = (1..=MAX_LINKS + 1).map(|i| format!("l{i}")).collect();
        let links: Vec<(&str, &str)> = names.iter().zip(&holds).map(|(l, t)| (l.as_str(), t.as_str())).collect();
        let end = format!("/l{}", MAX_LINKS + 1);
        let t = Tree::new(&[&end], &[], &links);
        assert_eq!(t.path("/", "l1/.."), Ok("/".into()));
        assert_eq!(t.path("/", "l0/.."), Err(ELOOP));
    }

    #[test]
    fn refuses_bad_names() {
        let t = tree();
        assert_eq!(t.path("/", ""), Err(ENOENT));
        let bad = resolve_in(None, Base { path: "/", real: true }, b"\xff", Follow::Climbs, |p| t.look(p));
        assert_eq!(bad, Err(EILSEQ));
        assert_eq!(t.path("/", &"x".repeat(256)), Err(ENAMETOOLONG));
        assert_eq!(t.path("/", &"a/".repeat(2100)), Err(ENAMETOOLONG));
        assert_eq!(t.path("/", &"./".repeat(2100)), Err(ENAMETOOLONG));
        // Short names, but a path too long with what they start from, if
        // only on the way.
        assert_eq!(t.path(&"/abc".repeat(1000), &"d/".repeat(60)), Err(ENAMETOOLONG));
        assert_eq!(t.path(&"/abc".repeat(1000), &format!("{}/..", "d".repeat(200))), Err(ENAMETOOLONG));
        // A link that holds nothing leads nowhere.
        let empty = |_: &str| Ok(Found::Link(String::new()));
        let nowhere = resolve_in(None, Base { path: "/", real: true }, b"empty", Follow::All, empty);
        assert_eq!(nowhere, Err(ENOENT));
    }

    /// Names made at random, in a tree with links made at random: what the
    /// path is to the VFS, which follows its links, is what POSIX says of
    /// the name.
    #[test]
    fn random_names_mean_what_posix_says() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (mut same, mut failed) = (0, 0);
        for _ in 0..300 {
            let mut t = Tree::new(&["/a", "/a/a", "/a/b", "/b", "/b/a", "/a/a/b"], &["/b/c", "/a/a/c"], &[]);
            for _ in 0..4 {
                let dir = ["", "/a", "/a/a", "/a/b", "/b", "/b/a"][random(6)];
                let link = format!("{dir}/{}", ["a", "b", "c", "d"][random(4)]);
                let target = ["a", "..", "../b", "/a", "/a/a/b", "b/..", "d", "../../a/.", "/b/c", "c/a"][random(10)];
                t.nodes.entry(link).or_insert(Node::Link(target.into()));
            }
            for _ in 0..40 {
                let mut name = String::from(if random(4) == 0 { "/" } else { "" });
                for _ in 0..=random(6) {
                    name.push_str(["a", "b", "c", "d", ".", "..", "..", "a"][random(8)]);
                    name.push_str(["/", "/", "//"][random(3)]);
                }
                if random(3) != 0 {
                    name.truncate(name.trim_end_matches('/').len().max(1));
                }
                let base = ["/", "/a", "/a/a", "/b"][random(4)];
                // As POSIX has it, a slash after the last name follows it.
                for follow_last in [true, name.ends_with('/')] {
                    let says = t.real_from(base, &name, follow_last, 0);
                    let given = t.resolve(base, &name, Follow::Climbs);
                    let means = given.and_then(|r| {
                        // Where a name can only be a directory's, a call
                        // looks for one, at the end of a link too.
                        let path = t.real(&r.path, follow_last || r.dir_only(), 0)?;
                        if r.is_entry() || t.at(&path) == Some(&Node::Dir) { Ok(path) } else { Err(ENOTDIR) }
                    });
                    match (&says, &means) {
                        (Ok(_), _) => assert_eq!(says, means, "{name} from {base} in {:?}", t.nodes),
                        // What stops the way there may be met in another
                        // order.
                        (Err(_), _) => assert!(means.is_err(), "{name} from {base} in {:?}", t.nodes),
                    }
                    if says.is_ok() {
                        same += 1
                    } else {
                        failed += 1
                    }
                    let follow = if follow_last { Follow::All } else { Follow::Directories };
                    let by_hand = t.resolve(base, &name, follow).map(|r| r.path);
                    assert_eq!(by_hand.is_ok(), says.is_ok(), "{name} from {base} in {:?}", t.nodes);
                    if says.is_ok() {
                        assert_eq!(by_hand, says, "{name} from {base} in {:?}", t.nodes);
                    }
                }
            }
        }
        // Both happened often enough to mean something.
        assert!(same > 5_000 && failed > 2_000, "{same} {failed}");
    }

    #[test]
    fn namespaces_resolve_in_the_programs_tree() {
        // `/` of the program's is `/r`, but for `/home`.
        fn to_vfs(p: &str) -> String {
            if p == "/home" || p.starts_with("/home/") {
                p.into()
            } else {
                format!("/r{}", if p == "/" { "" } else { p })
            }
        }
        fn to_program(p: &str) -> String {
            match p.strip_prefix("/r") {
                Some("") => "/".into(),
                Some(rest) if rest.starts_with('/') => rest.into(),
                _ => p.into(),
            }
        }
        let ns = Namespace { to_vfs, to_program };
        let t = Tree::new(
            &["/r", "/r/a", "/r/usr", "/r/usr/lib", "/home", "/home/user"],
            &["/r/usr/lib/libc.so"],
            &[("/r/lib", "usr/lib"), ("/r/lib64", "/usr/lib"), ("/home/user/libs", "/usr/lib")],
        );
        let r = |base: &str, name: &str, follow: Follow| {
            resolve_in(Some(&ns), Base { path: base, real: true }, name.as_bytes(), follow, |p| t.look(p))
                .map(|r| r.path)
        };
        assert_eq!(r("/r/usr", "../../../etc", Follow::Climbs), Ok("/r/etc".into()));
        assert_eq!(r("/r/usr", "/lib/x", Follow::Climbs), Ok("/r/lib/x".into()));
        assert_eq!(r("/home/user", "../../usr", Follow::Climbs), Ok("/r/usr".into()));
        assert_eq!(r("/r", "a/../b", Follow::Climbs), Ok("/r/b".into()));
        // A link's absolute path starts at the program's root.
        assert_eq!(r("/r", "lib64/../x", Follow::Climbs), Ok("/r/usr/x".into()));
        assert_eq!(r("/r", "/lib64/libc.so", Follow::All), Ok("/r/usr/lib/libc.so".into()));
        assert_eq!(r("/r", "/home/user/libs/libc.so", Follow::Directories), Ok("/r/usr/lib/libc.so".into()));
        // Too long only as the VFS has it.
        assert_eq!(r("/r", &"/abc".repeat(1023), Follow::Climbs).map(|path| path.len()), Ok(4094));
        assert_eq!(r("/r", &format!("{}/ab", "/abc".repeat(1023)), Follow::Climbs), Err(ENAMETOOLONG));
        // By its text alone, for what the VFS does not have.
        let textual = |name: &str| {
            walk(Some(&ns), Base { path: "/r/usr", real: true }, name, Follow::Climbs, |_| Ok(Found::Directory))
        };
        assert_eq!(textual("../proc/self/../cpuinfo"), Ok("/proc/cpuinfo".into()));
    }

    #[test]
    fn splits_paths() {
        assert_eq!(parent("/home/user/a.c"), "/home/user");
        assert_eq!(parent("/home"), "/");
        assert_eq!(parent("/"), "/");
        assert_eq!(file_name("/home/user/a.c"), "a.c");
        assert_eq!(file_name("/"), "");
    }
}
