// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `files::fs`.

use super::*;
use crate::path::{file_name, parent};
use alloc::collections::BTreeMap;
use alloc::string::ToString;
use core::cell::{Cell, RefCell};
use core::ops::Bound;

/// Entries in a page of the fake's listings: few, so that walks page.
const PAGE: usize = 3;

/// When everything in the fake last changed: 2026-12-21 13:45:10, and a
/// part of a second.
const WHEN: u64 = 1_797_860_710_123_456_789;

/// What the fake has at a path.
#[derive(Debug, Clone)]
struct Node {
    /// A file's size (a link's, of the path it holds); none for a folder.
    size: Option<u64>,
    /// The path a symbolic link holds.
    target: Option<String>,
    mode: u32,
    inode: u64,
}

impl Node {
    fn stat(&self, path: &str) -> Stat {
        Stat {
            is_dir: self.size.is_none(),
            size: self.size.unwrap_or(0),
            symlink: self.target.is_some(),
            mode: self.mode,
            inode: self.inode,
            modified: WHEN,
            read_only: is_within(path, "/system"),
            char_device: is_within(path, "/dev") && self.size.is_some(),
            device: if is_within(path, "/other") { 2 } else { 1 },
            ..Default::default()
        }
    }
}

/// A file system in memory, by folder and name. The root is always
/// there. `/system` is read-only, `/dev` holds devices, and `/other` is
/// another file system.
#[derive(Default)]
struct Fake {
    nodes: RefCell<BTreeMap<(String, String), Node>>,
    /// What another program is about to make ([`Fake::made_meanwhile`]).
    rival: RefCell<Option<(String, Option<u64>)>>,
    has_links: Cell<bool>,
    made: Cell<u64>,
}

fn key(path: &str) -> (String, String) {
    (parent(path).to_string(), file_name(path).to_string())
}

impl Fake {
    fn node(&self, path: &str) -> Option<Node> {
        if path == "/" {
            return Some(Node { size: None, target: None, mode: 0o755, inode: 0 });
        }
        self.nodes.borrow().get(&key(path)).cloned()
    }

    fn get(&self, path: &str) -> Option<Option<u64>> {
        self.node(path).map(|node| node.size)
    }

    fn put(&self, path: &str, size: Option<u64>, target: Option<&str>) -> Result<()> {
        // Bounded, as in the VFS: what goes round for ever fails.
        if path.len() > 8192 {
            return Err(Error::Fs(FsError::Invalid));
        }
        self.made.set(self.made.get() + 1);
        let mode = Stat::usual_mode(size.is_none(), false, is_within(path, "/system"));
        let node = Node { size, target: target.map(String::from), mode, inode: self.made.get() };
        self.nodes.borrow_mut().insert(key(path), node);
        Ok(())
    }

    fn add(&self, path: &str, size: Option<u64>) -> Result<()> {
        self.put(path, size, None)
    }

    fn add_link(&self, path: &str, target: &str) {
        self.has_links.set(true);
        self.put(path, Some(target.len() as u64), Some(target)).unwrap();
    }

    /// Has another program make `path` (a folder, or a file of the
    /// size) just before the next `mkdir` of it: after a look for it.
    fn made_meanwhile(&self, path: &str, size: Option<u64>) {
        *self.rival.borrow_mut() = Some((path.to_string(), size));
    }

    /// Every path below `dir`, with what it is: its size, its
    /// permission bits, and the path it holds.
    fn below(&self, dir: &str) -> Vec<(String, Option<u64>, u32, Option<String>)> {
        let mut out: Vec<_> = self
            .nodes
            .borrow()
            .iter()
            .map(|((p, n), node)| (join(p, n), node.clone()))
            .filter(|(path, _)| is_within(path, dir) && path != dir)
            .map(|(path, node)| (path[dir.len()..].to_string(), node.size, node.mode, node.target))
            .collect();
        out.sort();
        out
    }

    /// Where `path` is, without links; one that its last name has is
    /// followed if `follow`.
    fn real(&self, path: &str, follow: bool) -> Result<String> {
        if !self.has_links.get() {
            return Ok(path.to_string());
        }
        let names = |path: &str| path.split('/').rev().map(String::from).collect::<Vec<_>>();
        let (mut to_go, mut at, mut links) = (names(path), "/".to_string(), 0);
        while let Some(name) = to_go.pop() {
            match &name[..] {
                "" | "." => {}
                ".." => at = parent(&at).to_string(),
                name => match self.node(&join(&at, name)).and_then(|node| node.target) {
                    Some(target) if follow || !to_go.is_empty() => {
                        links += 1;
                        if links > 40 {
                            return Err(Error::Fs(FsError::Loop));
                        }
                        if target.starts_with('/') {
                            at = "/".to_string();
                        }
                        to_go.extend(names(&target));
                    }
                    _ => at = join(&at, name),
                },
            }
        }
        Ok(at)
    }

    /// The node `path` leads to, and where it is.
    fn find(&self, path: &str, follow: bool) -> Result<(String, Node)> {
        let at = self.real(path, follow)?;
        let node = self.node(&at).ok_or(Error::Fs(FsError::NotFound))?;
        Ok((at, node))
    }

    /// Where something new at `path` goes.
    fn free(&self, path: &str) -> Result<String> {
        let at = self.real(path, false)?;
        match (self.get(&at), self.get(parent(&at))) {
            (Some(_), _) => Err(Error::Fs(FsError::Exists)),
            (None, Some(None)) => Ok(at),
            _ => Err(Error::Fs(FsError::NotFound)),
        }
    }
}

impl Calls for Fake {
    fn stat(&self, path: &str) -> Result<Stat> {
        self.find(path, true).map(|(at, node)| node.stat(&at))
    }

    fn stat_link(&self, path: &str) -> Result<Stat> {
        self.find(path, false).map(|(at, node)| node.stat(&at))
    }

    fn page(&self, dir: &str, after: &str) -> Result<DirPage> {
        let (dir, node) = self.find(dir, true)?;
        if node.size.is_some() {
            return Err(Error::Fs(FsError::NotDir));
        }
        let nodes = self.nodes.borrow();
        let start = (dir.clone(), after.to_string());
        let mut rest = nodes.range((Bound::Excluded(start), Bound::Unbounded)).take_while(|((p, _), _)| *p == dir);
        let entries = rest
            .by_ref()
            .take(PAGE)
            .map(|((_, name), node)| {
                let stat = node.stat("");
                DirEntry {
                    name: name.clone(),
                    is_dir: stat.is_dir,
                    size: stat.size,
                    modified: stat.modified,
                    inode: stat.inode,
                    symlink: stat.symlink,
                    mode: stat.mode,
                    ..Default::default()
                }
            })
            .collect();
        Ok(DirPage { entries, more: rest.next().is_some() })
    }

    fn mkdir(&self, path: &str) -> Result<()> {
        let rival = self.rival.borrow_mut().take_if(|(made, _)| made == path);
        if let Some((made, size)) = rival {
            self.add(&made, size)?;
        }
        self.add(&self.free(path)?, None)
    }

    fn set_mode(&self, path: &str, mode: u32) -> Result<()> {
        let (at, _) = self.find(path, false)?;
        self.nodes.borrow_mut().get_mut(&key(&at)).unwrap().mode = mode;
        Ok(())
    }

    fn copy_file(&self, from: &str, to: &str) -> Result<()> {
        let (_, node) = self.find(from, true)?;
        match node.size {
            Some(size) => self.add(&self.free(&self.real(to, true)?)?, Some(size)),
            None => Err(Error::Fs(FsError::IsDir)),
        }
    }

    fn symlink(&self, target: &str, path: &str) -> Result<()> {
        self.add_link(&self.free(path)?, target);
        Ok(())
    }

    fn read_link(&self, path: &str) -> Result<String> {
        self.find(path, false)?.1.target.ok_or(Error::Fs(FsError::Invalid))
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        let ((from, node), to) = (self.find(from, false)?, self.free(to)?);
        if node.stat(&from).device != node.stat(&to).device {
            return Err(Error::Fs(FsError::CrossDevice));
        }
        assert!(self.below(&from).is_empty(), "the fake renames single files");
        self.nodes.borrow_mut().remove(&key(&from));
        self.nodes.borrow_mut().insert(key(&to), node);
        Ok(())
    }

    fn remove(&self, path: &str) -> Result<()> {
        let (at, node) = self.find(path, false)?;
        if node.size.is_none() && !self.page(&at, "")?.entries.is_empty() {
            return Err(Error::Fs(FsError::NotEmpty));
        }
        self.nodes.borrow_mut().remove(&key(&at));
        Ok(())
    }

    fn feed(&self, path: &str, take: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let (at, node) = self.find(path, true)?;
        assert!(!node.stat(&at).char_device, "a device has no end");
        match node.size {
            Some(size) => contents(&at, size).chunks(3).try_for_each(take),
            None => Err(Error::Fs(FsError::IsDir)),
        }
    }
}

/// What the fake's file at `path` holds: its path, over and over.
fn contents(path: &str, size: u64) -> Vec<u8> {
    path.bytes().cycle().take(size as usize).collect()
}

/// The names in an archive, in its central directory's order, each
/// with what it unpacks to, and its type and permission bits.
fn unpacked(archive: &[u8]) -> Vec<(String, Vec<u8>, usize)> {
    let u16_at = |at: usize| u16::from_le_bytes([archive[at], archive[at + 1]]) as usize;
    let u32_at = |at: usize| u32::from_le_bytes(archive[at..at + 4].try_into().unwrap()) as usize;
    let end = archive.len() - 22;
    let mut at = u32_at(end + 16);
    let mut entries = Vec::new();
    for _ in 0..u16_at(end + 10) {
        let (packed, name_len, local) = (u32_at(at + 20), u16_at(at + 28), u32_at(at + 42));
        let name = String::from_utf8(archive[at + 46..at + 46 + name_len].to_vec()).unwrap();
        let data = &archive[local + 30 + name_len..local + 30 + name_len + packed];
        let is_deflated = u16_at(at + 10) != 0;
        let contents = if is_deflated { miniz_oxide::inflate::decompress_to_vec(data).unwrap() } else { data.to_vec() };
        // 13:45:10 on 21 December 2026.
        let when = (13 << 11 | 45 << 5 | 5, (2026 - 1980) << 9 | 12 << 5 | 21);
        assert_eq!((u16_at(at + 12), u16_at(at + 14)), when, "{name}");
        entries.push((name, contents, u16_at(at + 40)));
        at += 46 + name_len;
    }
    assert_eq!(at, end);
    entries
}

/// Packs `items` of `fs` into `/out.zip`; the archive's bytes.
fn pack(fs: &Fake, items: &[&str], hook: Hook) -> Result<(Vec<u8>, Progress)> {
    pack_to(fs, items, "/out.zip", hook)
}

/// Packs `items` of `fs` into `archive`; the archive's bytes.
fn pack_to(fs: &Fake, items: &[&str], archive: &str, hook: Hook) -> Result<(Vec<u8>, Progress)> {
    let items: Vec<String> = items.iter().map(|i| i.to_string()).collect();
    let mut out = Vec::new();
    let progress = pack_tree(
        fs,
        &items,
        archive,
        &mut |bytes| {
            out.extend_from_slice(bytes);
            Ok(())
        },
        hook,
    )?;
    Ok((out, progress))
}

#[test]
fn a_file_is_another_once_it_or_its_contents_changed() {
    let fs = Fake::default();
    fs.add("/notes.txt", Some(10)).unwrap();
    let stat = fs.stat("/notes.txt").unwrap();
    let known = Some(Stamp::of(&stat));
    assert!(!Stamp::is_another(Some(Stamp::of(&stat)), known));
    // Written again: longer, or as long but later.
    assert!(Stamp::is_another(Some(Stamp::of(&Stat { size: 11, ..stat })), known));
    assert!(Stamp::is_another(Some(Stamp::of(&Stat { modified: WHEN + 1, ..stat })), known));
    // Another file has its name: one put in its place, or on another
    // file system.
    fs.add("/notes.txt", Some(10)).unwrap();
    assert!(Stamp::is_another(Some(Stamp::of(&fs.stat("/notes.txt").unwrap())), known));
    assert!(Stamp::is_another(Some(Stamp::of(&Stat { device: 2, ..stat })), known));
    // Read, or its permissions changed: what it holds is what it was.
    assert!(!Stamp::is_another(Some(Stamp::of(&Stat { mode: 0o600, ..stat })), known));
    // It is there where there was none; one that is gone is none.
    assert!(Stamp::is_another(known, None));
    assert!(!Stamp::is_another(None, known));
    assert!(!Stamp::is_another(None, None));
}

#[test]
fn packing_takes_files_and_whole_folders() {
    let fs = sample();
    fs.add("/notes.md", Some(40)).unwrap();
    let mut seen = Vec::new();
    let (archive, packed) = pack(&fs, &["/src", "/notes.md"], &mut log(&mut seen)).unwrap();
    // As a count of the tree says, and the file beside it.
    assert_eq!(packed, Progress { items: 19, bytes: 62 });
    assert_eq!(seen.last().unwrap().1, packed);
    let entries = unpacked(&archive);
    let names: Vec<&str> = entries.iter().map(|(n, ..)| n.as_str()).collect();
    // Each under its own name, a folder before what is in it, an
    // empty folder kept.
    assert_eq!(names.len(), 19);
    assert_eq!(&names[..3], ["src/", "src/a.txt", "src/b/"]);
    assert!(names.contains(&"src/b/empty/") && names.contains(&"src/b/d/e") && names.contains(&"src/many/9"));
    assert_eq!(names[18], "notes.md");
    assert!(
        names.iter().position(|n| *n == "src/b/d/").unwrap() < names.iter().position(|n| *n == "src/b/d/e").unwrap()
    );
    for (name, held, mode) in &entries {
        assert_eq!(*mode, if name.ends_with('/') { 0o040_755 } else { 0o100_644 }, "{name}");
        if !name.ends_with('/') {
            let path = alloc::format!("/{name}");
            assert_eq!(*held, contents(&path, fs.get(&path).unwrap().unwrap()), "{name}");
        }
    }
    // The same again is the same archive.
    assert_eq!(pack(&fs, &["/src", "/notes.md"], &mut to_the_end).unwrap().0, archive);
}

#[test]
fn packing_refuses_what_an_archive_cannot_hold() {
    let fs = sample();
    fs.add("/other", None).unwrap();
    fs.add("/other/a.txt", Some(1)).unwrap();
    // Two items of one name would be one entry.
    assert_eq!(
        pack(&fs, &["/src/a.txt", "/other/a.txt"], &mut to_the_end).unwrap_err(),
        Error::Archive(zip::Error::Twice)
    );
    assert_eq!(pack(&fs, &["/nothing"], &mut to_the_end).unwrap_err(), Error::Fs(FsError::NotFound));
    assert_eq!(pack(&fs, &["/"], &mut to_the_end).unwrap_err(), Error::Archive(zip::Error::Name));
    // The archive is not packed into itself, wherever it is made.
    fs.add("/out.zip", Some(9)).unwrap();
    let (archive, packed) = pack(&fs, &["/out.zip", "/other"], &mut to_the_end).unwrap();
    assert_eq!(packed.items, 2);
    assert_eq!(unpacked(&archive).len(), 2);
    // Stopped when told, after the item it was on.
    let mut stop = |_: &str, p: Progress| if p.items == 4 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) };
    assert_eq!(pack(&fs, &["/src"], &mut stop).unwrap_err(), Error::Cancelled);
}

#[test]
fn checksums_are_listed_by_the_names_below_the_list() {
    let fs = sample();
    let items = ["/src/a.txt".to_string(), "/src/b".to_string()];
    let mut seen = Vec::new();
    let (text, summed) = sum_tree(&fs, &items, "/src/SHA256SUMS", &mut log(&mut seen)).unwrap();
    // Files alone: the one named, and those in the folder.
    assert_eq!(summed, Progress { items: 3, bytes: 12 });
    let sum = |path: &str| {
        let mut s = Sum::new();
        s.update(&contents(path, fs.get(path).unwrap().unwrap()));
        s.finish()
    };
    assert_eq!(
        text,
        alloc::format!(
            "{}{}{}",
            sums::line(&sum("/src/a.txt"), "a.txt"),
            sums::line(&sum("/src/b/c.txt"), "b/c.txt"),
            sums::line(&sum("/src/b/d/e"), "b/d/e")
        )
    );
    // The list itself is no file of its own list.
    fs.add("/src/SHA256SUMS", Some(5)).unwrap();
    let (again, _) = sum_tree(&fs, &["/src".to_string()], "/src/SHA256SUMS", &mut to_the_end).unwrap();
    assert_eq!(again.lines().count(), 13);
    assert!(!again.contains("SHA256SUMS"));
    // A file elsewhere has no name in this list.
    fs.add("/elsewhere", Some(1)).unwrap();
    assert_eq!(
        sum_tree(&fs, &["/elsewhere".to_string()], "/src/SHA256SUMS", &mut to_the_end).unwrap_err(),
        Error::Outside
    );
    assert_eq!(
        sum_tree(&fs, &["/srcs".to_string()], "/src/SHA256SUMS", &mut to_the_end).unwrap_err(),
        Error::Fs(FsError::NotFound)
    );
    // No more files than a list holds.
    fs.add("/big", None).unwrap();
    for i in 0..=sums::MAX_FILES {
        fs.add(&alloc::format!("/big/{i}"), Some(0)).unwrap();
    }
    assert_eq!(sum_tree(&fs, &["/big".to_string()], "/big/SHA256SUMS", &mut to_the_end).unwrap_err(), Error::TooMany);
}

/// Puts links into [`sample`]'s tree: to a file and to the folder above
/// in it, to a folder outside it, a device and nothing.
fn link_sample(fs: &Fake) {
    fs.add("/outside", None).unwrap();
    fs.add("/outside/kept", Some(1000)).unwrap();
    fs.add("/dev", None).unwrap();
    fs.add("/dev/zero", Some(0)).unwrap();
    for (path, target) in [
        ("/src/b/file", "../a.txt"),
        ("/src/b/up", ".."),
        ("/src/folder", "/outside"),
        ("/src/zero", "/dev/zero"),
        ("/src/nowhere", "gone"),
    ] {
        fs.add_link(path, target);
    }
}

#[test]
fn links_are_not_followed_out_of_a_tree_or_round_in_it() {
    let fs = sample();
    link_sample(&fs);
    // The 18 items there were, and 5 links of the paths they hold.
    let all = Progress { items: 23, bytes: 22 + 8 + 2 + 8 + 9 + 4 };
    let mut seen = Vec::new();
    assert_eq!(copy_tree(&fs, "/src", "/dst", &mut log(&mut seen)), Ok(all));
    assert_eq!(fs.below("/dst"), fs.below("/src"));
    assert_eq!(fs.read_link("/dst/b/file").unwrap(), "../a.txt");
    assert_eq!(measure_tree(&fs, "/dst", &mut to_the_end), Ok(all));
    assert_eq!(remove_tree(&fs, "/dst", &mut to_the_end), Ok(all));
    assert!(fs.get("/dst").is_none());
    // The same of a link itself, whether it leads to a folder or nowhere.
    for (link, bytes) in [("/src/folder", 8), ("/src/nowhere", 4)] {
        let one = Progress { items: 1, bytes };
        assert_eq!(measure_tree(&fs, link, &mut to_the_end), Ok(one));
        assert_eq!(copy_tree(&fs, link, "/copy", &mut to_the_end), Ok(one));
        assert_eq!(fs.read_link("/copy"), fs.read_link(link));
        assert_eq!(copy_tree(&fs, link, "/copy", &mut to_the_end), Err(Error::Fs(FsError::Exists)));
        assert_eq!(remove_tree(&fs, "/copy", &mut to_the_end), Ok(one));
        assert!(fs.get("/copy").is_none() && fs.get(link).is_some());
    }
    // What the links led to is as it was.
    assert_eq!(fs.get("/outside/kept"), Some(Some(1000)));
    assert_eq!(fs.get("/src/a.txt"), Some(Some(3)));
    // A path that leads through a link is followed up to its last name.
    assert_eq!(remove_tree(&fs, "/src/folder/kept", &mut to_the_end), Ok(Progress { items: 1, bytes: 1000 }));
    assert!(fs.below("/outside").is_empty());
}

#[test]
fn a_folder_is_not_copied_into_itself_through_a_link() {
    let fs = sample();
    fs.add_link("/way", "/src/b/d");
    assert_eq!(copy_tree(&fs, "/src", "/way/copy", &mut to_the_end), Err(Error::IntoItself));
    // Beside what is copied, there is no harm in it.
    fs.add_link("/beside", "/src/many");
    assert_eq!(copy_tree(&fs, "/src/a.txt", "/beside/a", &mut to_the_end).map(|p| p.items), Ok(1));
    assert_eq!(copy_tree(&fs, "/src/b/empty", "/beside/b", &mut to_the_end).map(|p| p.items), Ok(1));
    assert_eq!(fs.get("/src/many/b"), Some(None));
    // Another file system has numbers of its own.
    fs.add("/other", None).unwrap();
    let next = fs.made.get() + 1;
    fs.nodes.borrow_mut().get_mut(&key("/src/b")).unwrap().inode = next;
    assert!(copy_tree(&fs, "/src", "/other/src", &mut to_the_end).is_ok());
}

#[test]
fn folders_are_copied_with_their_permission_bits() {
    let fs = sample();
    for (path, mode) in [("/src", 0o700), ("/src/b", 0o2775), ("/src/b/empty", 0o555)] {
        fs.set_mode(path, mode).unwrap();
    }
    copy_tree(&fs, "/src", "/dst", &mut to_the_end).unwrap();
    assert_eq!(fs.below("/dst"), fs.below("/src"));
    assert_eq!(fs.node("/dst").unwrap().mode, 0o700);
    // Those of the system image say that nobody writes to it. Copies
    // are the user's to change.
    fs.add("/system", None).unwrap();
    fs.add("/system/share", None).unwrap();
    fs.add("/system/share/fonts", None).unwrap();
    assert_eq!(fs.node("/system/share").unwrap().mode, 0o555);
    copy_tree(&fs, "/system/share", "/share", &mut to_the_end).unwrap();
    assert_eq!((fs.node("/share").unwrap().mode, fs.node("/share/fonts").unwrap().mode), (0o755, 0o755));
}

#[test]
fn a_move_to_another_file_system_copies_and_removes() {
    let fs = sample();
    link_sample(&fs);
    fs.add("/other", None).unwrap();
    let (count, tree) = (measure_tree(&fs, "/src", &mut to_the_end), fs.below("/src"));
    assert_eq!(move_tree(&fs, "/src", "/other/src", &mut to_the_end), count);
    assert_eq!(fs.below("/other/src"), tree);
    assert!(fs.get("/src").is_none() && fs.get("/outside/kept").is_some());
    // Within one, the item moves in one step, a link itself.
    let link = "/other/src/nowhere";
    assert_eq!(move_tree(&fs, link, "/other/moved", &mut to_the_end).map(|p| p.items), Ok(1));
    assert_eq!((fs.read_link("/other/moved").unwrap(), fs.get(link)), ("gone".to_string(), None));
    // Nothing is removed that was not copied whole.
    let mut stop = |_: &str, p: Progress| if p.items == 9 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) };
    assert_eq!(move_tree(&fs, "/other/src", "/back", &mut stop), Err(Error::Cancelled));
    assert_eq!(fs.below("/other/src").len(), tree.len() - 1);
    assert_eq!(move_tree(&fs, "/other/src", "/other/src/x", &mut to_the_end), Err(Error::IntoItself));
}

#[test]
fn an_archive_holds_links_as_links() {
    let fs = sample();
    link_sample(&fs);
    fs.set_mode("/src/b", 0o700).unwrap();
    fs.set_mode("/src/a.txt", 0o600).unwrap();
    let (archive, packed) = pack(&fs, &["/src", "/src/nowhere"], &mut to_the_end).unwrap();
    assert_eq!(packed.items, 24);
    let entries = unpacked(&archive);
    let held = |name: &str| {
        let (_, contents, mode) = entries.iter().find(|(n, ..)| n == name).unwrap();
        (core::str::from_utf8(contents).unwrap(), *mode)
    };
    assert_eq!(held("src/b/file"), ("../a.txt", 0o120_777));
    assert_eq!(held("src/b/up"), ("..", 0o120_777));
    assert_eq!(held("src/folder"), ("/outside", 0o120_777));
    assert_eq!(held("nowhere"), ("gone", 0o120_777));
    assert_eq!(held("src/a.txt"), ("/sr", 0o100_600));
    assert_eq!(held("src/b/"), ("", 0o040_700));
    // What the system image lets nobody write is not so in an archive.
    fs.add("/system", None).unwrap();
    fs.add("/system/motd", Some(4)).unwrap();
    assert_eq!(unpacked(&pack(&fs, &["/system/motd"], &mut to_the_end).unwrap().0)[0].2, 0o100_644);

    // An archive made in what it packs is left out, though the paths do
    // not say that it is there.
    fs.add_link("/way", "/src/b");
    fs.add("/src/b/out.zip", Some(50)).unwrap();
    let (archive, again) = pack_to(&fs, &["/src"], "/way/out.zip", &mut to_the_end).unwrap();
    assert_eq!(again.items, 23);
    assert!(!unpacked(&archive).iter().any(|(name, ..)| name.ends_with("out.zip")));
    assert_eq!(pack_to(&fs, &["/src/b/out.zip"], "/way/out.zip", &mut to_the_end).unwrap().1.items, 0);
}

#[test]
fn checksums_are_of_what_links_to_files_lead_to() {
    let fs = sample();
    link_sample(&fs);
    let list = |items: &[&str]| {
        let items: Vec<String> = items.iter().map(|i| i.to_string()).collect();
        sum_tree(&fs, &items, "/src/SHA256SUMS", &mut to_the_end)
    };
    let line = |path: &str, size: u64, name: &str| {
        let mut sum = Sum::new();
        sum.update(&contents(path, size));
        sums::line(&sum.finish(), name)
    };
    let (text, summed) = list(&["/src"]).unwrap();
    // The 13 files, and the one link to a file.
    assert_eq!((text.lines().count(), summed), (14, Progress { items: 14, bytes: 22 + 3 }));
    assert!(text.contains(&line("/src/a.txt", 3, "a.txt")));
    assert!(text.contains(&line("/src/a.txt", 3, "b/file")));
    // A link that is asked for by name leads to a whole folder.
    assert_eq!(list(&["/src/folder"]).unwrap().0, line("/outside/kept", 1000, "folder/kept"));
    assert_eq!(list(&["/src/nowhere"]).unwrap_err(), Error::Fs(FsError::NotFound));
}

#[test]
fn folders_are_made_where_links_lead() {
    let fs = Fake::default();
    fs.add("/data", None).unwrap();
    fs.add_link("/home", "data");
    assert_eq!(make_tree(&fs, "/home/user/x"), Ok(()));
    assert_eq!(fs.get("/data/user/x"), Some(None));
    // The name of a link that leads nowhere is taken.
    fs.add_link("/data/user/gone", "nowhere");
    assert_eq!(make_tree(&fs, "/home/user/gone/x"), Err(Error::Fs(FsError::Exists)));
    assert_eq!(fs.get("/data/user/nowhere"), None);
}

/// A tree with folders in folders, and a folder of many files.
fn sample() -> Fake {
    let fs = Fake::default();
    fs.add("/src", None).unwrap();
    fs.add("/src/a.txt", Some(3)).unwrap();
    fs.add("/src/b", None).unwrap();
    fs.add("/src/b/c.txt", Some(4)).unwrap();
    fs.add("/src/b/d", None).unwrap();
    fs.add("/src/b/d/e", Some(5)).unwrap();
    fs.add("/src/b/empty", None).unwrap();
    fs.add("/src/many", None).unwrap();
    for i in 0..10 {
        fs.add(&alloc::format!("/src/many/{i}"), Some(1)).unwrap();
    }
    fs
}

/// A hook that keeps what it was told.
fn log(seen: &mut Vec<(String, Progress)>) -> impl FnMut(&str, Progress) -> ControlFlow<()> + '_ {
    |path, p| {
        seen.push((path.to_string(), p));
        ControlFlow::Continue(())
    }
}

fn position(seen: &[(String, Progress)], path: &str) -> usize {
    seen.iter().position(|(p, _)| p == path).unwrap()
}

#[test]
fn walks_copy_count_and_remove_whole_trees() {
    let fs = sample();
    let mut seen = Vec::new();
    let copied = copy_tree(&fs, "/src", "/dst", &mut log(&mut seen)).unwrap();
    assert_eq!(fs.below("/dst"), fs.below("/src"));
    // The folder and the 17 items in it.
    assert_eq!(copied, Progress { items: 18, bytes: 22 });
    assert_eq!(seen.last().unwrap().1, copied);
    // Each folder before what is in it.
    assert!(position(&seen, "/dst/b") < position(&seen, "/dst/b/d/e"));
    assert_eq!(measure_tree(&fs, "/dst", &mut to_the_end), Ok(copied));
    assert_eq!(measure_tree(&fs, "/dst/a.txt", &mut to_the_end), Ok(Progress { items: 1, bytes: 3 }));
    let mut seen = Vec::new();
    assert_eq!(remove_tree(&fs, "/src", &mut log(&mut seen)), Ok(copied));
    assert!(fs.get("/src").is_none() && fs.below("/src").is_empty());
    // Each folder after what was in it.
    assert!(position(&seen, "/src/b/d/e") < position(&seen, "/src/b/d"));
    assert_eq!(seen.last().unwrap().0, "/src");
    assert_eq!(remove_tree(&fs, "/dst/a.txt", &mut to_the_end), Ok(Progress { items: 1, bytes: 3 }));
    assert!(fs.get("/dst/a.txt").is_none() && fs.get("/dst/b/c.txt").is_some());
}

#[test]
fn copies_go_nowhere_taken() {
    let fs = sample();
    assert_eq!(copy_tree(&fs, "/src", "/src/b/x", &mut to_the_end), Err(Error::IntoItself));
    fs.add("/dst", None).unwrap();
    assert_eq!(copy_tree(&fs, "/src", "/dst", &mut to_the_end), Err(Error::Fs(FsError::Exists)));
    assert_eq!(copy_tree(&fs, "/src/a.txt", "/dst/x/a", &mut to_the_end), Err(Error::Fs(FsError::NotFound)));
    assert_eq!(copy_tree(&fs, "/nothing", "/x", &mut to_the_end), Err(Error::Fs(FsError::NotFound)));
    assert!(fs.below("/dst").is_empty());
    // A link that leads nowhere has its name, and no copy goes on from
    // it.
    fs.add_link("/link", "dst/new");
    for from in ["/src", "/src/a.txt"] {
        assert_eq!(copy_tree(&fs, from, "/link", &mut to_the_end), Err(Error::Fs(FsError::Exists)), "{from}");
    }
    assert!(fs.below("/dst").is_empty());
}

#[test]
fn folders_made_meanwhile_will_do() {
    let fs = Fake::default();
    fs.add("/home", None).unwrap();
    fs.add("/home/user", None).unwrap();
    // Another program makes `/home/user/.config` between this one's
    // look for it and its `mkdir`, as two saving their settings at
    // once on a new home do.
    fs.made_meanwhile("/home/user/.config", None);
    assert_eq!(make_tree(&fs, "/home/user/.config/wlan"), Ok(()));
    assert_eq!(fs.get("/home/user/.config/wlan"), Some(None));
    // Making it again finds it all there.
    assert_eq!(make_tree(&fs, "/home/user/.config/wlan"), Ok(()));
    // A file is no folder, whether it was there or made meanwhile.
    fs.add("/home/user/notes", Some(1)).unwrap();
    assert_eq!(make_tree(&fs, "/home/user/notes/x"), Err(Error::Fs(FsError::NotDir)));
    fs.made_meanwhile("/home/user/.config/editor", Some(1));
    assert_eq!(make_tree(&fs, "/home/user/.config/editor/x"), Err(Error::Fs(FsError::Exists)));
    assert_eq!(fs.get("/home/user/.config/editor/x"), None);
}

#[test]
fn walks_stop_when_told() {
    let fs = sample();
    let stop_at = |n: u64| {
        move |_: &str, p: Progress| if p.items == n { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    };
    assert_eq!(copy_tree(&fs, "/src", "/dst", &mut stop_at(5)), Err(Error::Cancelled));
    // What it did before it stopped stays done: the folder and 4 items.
    assert_eq!(fs.below("/dst").len(), 4);
    assert_eq!(remove_tree(&fs, "/src", &mut stop_at(3)), Err(Error::Cancelled));
    assert_eq!(fs.below("/src").len(), 17 - 3);
    assert_eq!(measure_tree(&fs, "/src", &mut stop_at(1)), Err(Error::Cancelled));
}

#[test]
fn walks_follow_any_depth_on_a_small_stack() {
    // Far deeper than a walk that recursed could go on this stack.
    std::thread::Builder::new()
        .stack_size(128 << 10)
        .spawn(|| {
            let fs = Fake::default();
            let mut path = String::from("/deep");
            fs.add(&path, None).unwrap();
            for _ in 0..3_000 {
                path.push_str("/d");
                fs.add(&path, None).unwrap();
            }
            fs.add(&join(&path, "end"), Some(7)).unwrap();
            let all = Progress { items: 3_002, bytes: 7 };
            assert_eq!(copy_tree(&fs, "/deep", "/copy", &mut to_the_end), Ok(all));
            assert_eq!(measure_tree(&fs, "/copy", &mut to_the_end), Ok(all));
            assert_eq!(remove_tree(&fs, "/deep", &mut to_the_end), Ok(all));
            assert!(fs.get("/deep").is_none());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn errors_flatten() {
    assert_eq!(flat(Ok::<_, IpcError>(Ok::<u8, FsError>(1))), Ok(1));
    assert_eq!(flat::<u8>(Ok(Err(FsError::NotFound))), Err(Error::Fs(FsError::NotFound)));
    assert_eq!(flat::<u8>(Err(IpcError::PeerClosed)), Err(Error::Ipc));
    assert_eq!(flat::<u8>(Err(IpcError::Kernel(abi::Error::TimedOut))), Err(Error::Ipc));
    // What could not be asked, or answered, is not a VFS gone silent.
    assert_eq!(flat::<u8>(Err(IpcError::TooLarge)), Err(Error::Fs(FsError::Invalid)));
    assert_eq!(flat::<u8>(Err(IpcError::Refused(ipc::Refusal::Malformed))), Err(Error::Fs(FsError::Invalid)));
    assert_eq!(Error::Cancelled.to_string(), "it was stopped");
}

#[test]
fn transfers_get_time_for_their_size() {
    assert_eq!(transfer_timeout(0), TIMEOUT_NS);
    assert_eq!(transfer_timeout(1 << 20), TIMEOUT_NS + NS_PER_MIB);
    // 2 GiB, the largest file, at 8 MiB/s.
    assert_eq!(transfer_timeout(2 << 30), TIMEOUT_NS + 256_000_000_000);
    assert_eq!(transfer_timeout(u64::MAX), u64::MAX);
}

#[test]
fn hooks_count_and_stop() {
    let mut seen = Vec::new();
    let mut hook = |path: &str, p: Progress| {
        seen.push((path.to_string(), p));
        if p.items == 2 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    };
    let mut p = Progress::default();
    assert_eq!(done(&mut hook, "/a", &mut p, 10), Ok(()));
    assert_eq!(done(&mut hook, "/a/b", &mut p, 5), Err(Error::Cancelled));
    assert_eq!(p, Progress { items: 2, bytes: 15 });
    assert_eq!(seen[0], ("/a".to_string(), Progress { items: 1, bytes: 10 }));
    assert_eq!(Progress { items: 1, bytes: 2 } + Progress { items: 3, bytes: 4 }, Progress { items: 4, bytes: 6 });
}
