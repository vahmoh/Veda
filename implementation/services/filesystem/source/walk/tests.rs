// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Paths walked through a home in memory.

use core::cell::RefCell;
use std::format;

use super::*;
use crate::home::{Home, ROOT};
use crate::paths;
use crate::setup::{NoDisk, Setup};

struct Fake {
    home: Home,
    /// Where a path may not lead.
    closed: &'static str,
    /// What was asked for.
    passed: RefCell<Vec<String>>,
}

impl Ground for Fake {
    fn root(&self) -> Node {
        Node { volume: 0, object: ROOT }
    }

    fn lookup(&mut self, directory: Node, name: &str) -> Attempt<(Node, Kind)> {
        let found = Setup::new(&mut self.home, &NoDisk, 0).run(|operation| operation.lookup(directory.object, name));
        found.map(|(object, kind)| (Node { volume: 0, object }, kind)).map_err(Stop::Failed)
    }

    fn target(&mut self, link: Node) -> Attempt<String> {
        Setup::new(&mut self.home, &NoDisk, 0).run(|operation| operation.target(link.object)).map_err(Stop::Failed)
    }

    fn socket(&self, _: Node, name: &str) -> Option<u64> {
        (name == "socket").then_some(7)
    }

    fn is_elsewhere(&self, path: &[&str]) -> bool {
        path.first() == Some(&"system")
    }

    fn may_pass(&self, path: &[&str], _: &Leader) -> Result<(), FsError> {
        let path = path.join("/");
        self.passed.borrow_mut().push(path.clone());
        if path == self.closed { Err(FsError::Denied) } else { Ok(()) }
    }
}

/// Files and directories (which end in `/`), and links.
fn fake(files: &[&str], links: &[(&str, &str)]) -> Fake {
    let mut home = Home::format(1000, [1; 16], 0).unwrap().0;
    let mut to = Setup::new(&mut home, &NoDisk, 0);
    for path in files {
        let names = paths::components(path).unwrap();
        if path.ends_with('/') { to.make_directory(&names).map(|_| ()) } else { to.write(&names, b"x").map(|_| ()) }
            .unwrap();
    }
    for (path, target) in links {
        let names = paths::components(path).unwrap();
        let (name, above) = names.split_last().unwrap();
        let above = to.make_directory(above).unwrap();
        to.run(|operation| operation.create_link(above, name, target)).unwrap();
    }
    Fake { home, closed: "nothing", passed: RefCell::default() }
}

fn go(files: &mut Fake, path: &str, follows: bool) -> Result<Walked, FsError> {
    let path = paths::components(path).unwrap();
    walk(files, &path, follows).map_err(|stop| match stop {
        Stop::Failed(error) => error,
        Stop::Wait => unreachable!("nothing waits for a home in memory"),
    })
}

/// Where a path leads, and what is there.
fn leads(files: &mut Fake, path: &str) -> Result<String, FsError> {
    let walked = go(files, path, true)?;
    let what = match walked.place {
        Place::Object { kind: Kind::Directory, .. } => "directory",
        Place::Object { kind: Kind::File, .. } => "file",
        Place::Object { kind: Kind::Link, .. } => "link",
        Place::Socket { .. } => "socket",
        Place::Free { .. } => "free",
        Place::Elsewhere => "elsewhere",
    };
    Ok(format!("{what} /{}", walked.path.join("/")))
}

#[test]
fn paths_lead_through_links() {
    let mut files = fake(
        &["/home/user/a/file", "/home/user/b/", "/tmp/"],
        &[
            ("/home/user/absolute", "/home/user/a"),
            ("/home/user/relative", "a/./file"),
            ("/home/user/b/up", "../a//file"),
            ("/home/user/b/top", "../../../../tmp/"),
            ("/home/user/chain", "b/up"),
            ("/home/user/free", "b/new"),
            ("/home/user/nowhere", "c/new"),
            ("/home/user/root", "/"),
            ("/home/user/back", "b/.."),
            ("/home/user/library", "/system/lib/x"),
            ("/home/user/out", "/system/lib/../../home/user/a"),
            ("/home/user/inside", "/system/lib/.."),
            ("/home/user/loop", "loop"),
        ],
    );
    for (path, expected) in [
        ("/", Ok("directory /")),
        ("/home/user/a/file", Ok("file /home/user/a/file")),
        ("/home/user/a/file/x", Err(FsError::NotDir)),
        ("/home/user/c/x", Err(FsError::NotFound)),
        ("/home/user/c", Ok("free /home/user/c")),
        ("/home/user/absolute/file", Ok("file /home/user/a/file")),
        ("/home/user/absolute/new", Ok("free /home/user/a/new")),
        ("/home/user/relative", Ok("file /home/user/a/file")),
        ("/home/user/relative/x", Err(FsError::NotDir)),
        ("/home/user/b/up", Ok("file /home/user/a/file")),
        ("/home/user/b/top", Ok("directory /tmp")),
        ("/home/user/chain", Ok("file /home/user/a/file")),
        ("/home/user/free", Ok("free /home/user/b/new")),
        ("/home/user/nowhere", Err(FsError::NotFound)),
        ("/home/user/root", Ok("directory /")),
        ("/home/user/root/tmp", Ok("directory /tmp")),
        ("/home/user/back", Ok("directory /home/user")),
        ("/home/user/back/a", Ok("directory /home/user/a")),
        ("/home/user/library", Ok("elsewhere /system/lib/x")),
        ("/home/user/library/y", Ok("elsewhere /system/lib/x/y")),
        ("/home/user/out/file", Ok("file /home/user/a/file")),
        ("/home/user/inside", Ok("elsewhere /system")),
        ("/home/user/loop", Err(FsError::Loop)),
        ("/system/bin/init", Ok("elsewhere /system/bin/init")),
        ("/home/user/absolute/socket", Ok("socket /home/user/a/socket")),
        ("/home/user/socket/x", Err(FsError::NotDir)),
    ] {
        assert_eq!(leads(&mut files, path).as_deref(), expected.as_ref().map(|path| *path), "{path}");
    }
}

/// The last link is left as it is if it is itself that is asked for, and not
/// one on the way.
#[test]
fn the_last_link_is_followed_only_if_asked() {
    let mut files = fake(&["/a/file"], &[("/link", "/a"), ("/a/link", "file")]);
    let walked = go(&mut files, "/link/link", false).unwrap();
    assert_eq!((walked.names(), &walked.leader), (Vec::from(["a", "link"]), &Some(Leader::Anyone)));
    assert!(matches!(walked.place, Place::Object { kind: Kind::Link, .. }));
    let walked = go(&mut files, "/link", false).unwrap();
    assert_eq!((walked.names(), &walked.leader), (Vec::from(["link"]), &None));
}

/// Who may have made the links on the way is told of where they led.
#[test]
fn it_is_known_who_led() {
    let mut files = fake(
        &["/home/alice/notes/", "/home/packages/", "/home/.private/agent/", "/tmp/"],
        &[
            ("/home/alice/mine", "notes"),
            ("/home/.private/agent/own", "../../alice"),
            ("/home/alice/there", "/tmp/link"),
            ("/tmp/link", "/home/alice/notes"),
            ("/home/packages/link", "/home/alice/mine"),
        ],
    );
    let alice = || Some(Leader::Account("alice".into()));
    for (path, leader) in [
        ("/home/alice/notes", None),
        ("/home/alice/mine", alice()),
        ("/home/.private/agent/own/notes", Some(Leader::Itself)),
        ("/home/.private/agent/own/mine", alice()),
        ("/home/alice/there", Some(Leader::Anyone)),
        ("/home/packages/link", Some(Leader::Anyone)),
    ] {
        assert_eq!(go(&mut files, path, true).unwrap().leader, leader, "{path}");
    }
}

#[test]
fn chains_of_links_have_an_end() {
    let links: Vec<(String, String)> = (0..=MAX_LINKS).map(|i| (format!("/{i}"), format!("{}", i + 1))).collect();
    let links: Vec<(&str, &str)> = links.iter().map(|(path, target)| (path.as_str(), target.as_str())).collect();
    let mut files = fake(&[&format!("/{}", MAX_LINKS + 1)], &links);
    assert_eq!(leads(&mut files, "/1"), Ok(format!("file /{}", MAX_LINKS + 1)));
    assert_eq!(leads(&mut files, "/0"), Err(FsError::Loop));
    // Nor may what is to go grow without one.
    let long = "x/".repeat(MAX_PATH / 2 - 1);
    let mut files = fake(&[], &[("/long", &long)]);
    assert_eq!(leads(&mut files, "/long/yyyy"), Err(FsError::Invalid));
}

/// From the first link on, every place is asked for.
#[test]
fn a_link_leads_nowhere_that_its_path_could_not() {
    let mut files =
        fake(&["/home/alice/secret", "/home/user/"], &[("/home/user/link", "../alice"), ("/home/user/own", "../user")]);
    files.closed = "home/alice";
    // Its own path was asked for before.
    assert_eq!(leads(&mut files, "/home/alice/secret").as_deref(), Ok("file /home/alice/secret"));
    assert!(files.passed.borrow().is_empty());
    for path in ["/home/user/link/secret", "/home/user/link", "/home/user/link/new"] {
        assert_eq!(leads(&mut files, path), Err(FsError::Denied), "{path}");
    }
    files.passed.borrow_mut().clear();
    assert_eq!(leads(&mut files, "/home/user/own/new").as_deref(), Ok("free /home/user/new"));
    assert_eq!(*files.passed.borrow(), ["home/user", "home/user/new"]);
}
