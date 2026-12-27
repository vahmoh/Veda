// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Links, permission bits, owners and times, as the VFS keeps them: which
//! requests are about a symbolic link and which about what it leads to,
//! files of several names, that a link opens no place to anyone, and what
//! the walks of the `files` library do with links. What POSIX programs see
//! of all this, `verification/c/posix.c` checks.
//!
//! Each test runs in `/tmp` and in the home, as both keep files.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use files::fs::{Error, Fs};
use files::trash::Trash;
use ipc::{Bytes, IpcError};
use proto::fs::{Attributes, DirEntry, FsError, MAX_LINKS, MAX_PATH, Place, Stat, file, open_flags, vfs};
use runtime::object::Vmo;
use runtime::process::UID;
use runtime::time::{Duration, sleep};

use crate::posix::run_c;
use crate::{TestResult, check, vfs_client};

const READ: u32 = open_flags::READ;
const WRITE: u32 = open_flags::WRITE;
const CREATE: u32 = open_flags::CREATE;
const NEW: u32 = CREATE | open_flags::EXCLUSIVE;
const NO_FOLLOW: u32 = open_flags::NO_FOLLOW;

type Answer<T> = Result<Result<T, FsError>, IpcError>;

/// What the VFS answered to `what`, which it is to have done.
pub(crate) fn done<T>(what: &str, answer: Answer<T>) -> Result<T, String> {
    answer.map_err(|e| format!("{what}: {e}"))?.map_err(|e| format!("{what}: {e}"))
}

/// Checks that the VFS did not do `what`, for this reason.
pub(crate) fn refused<T>(what: &str, answer: Answer<T>, why: FsError) -> TestResult {
    match answer.map_err(|e| format!("{what}: {e}"))? {
        Err(e) if e == why => Ok(()),
        Err(e) => Err(format!("{what}: {e}, and not: {why}")),
        Ok(_) => Err(format!("{what} was done")),
    }
}

/// Checks what the `files` library did.
fn walked<T>(what: &str, result: Result<T, Error>) -> Result<T, String> {
    result.map_err(|e| format!("{what}: {e}"))
}

/// A connection to the VFS, and a directory that names are from.
pub(crate) struct Files {
    pub(crate) fs: vfs::Client,
    dir: &'static str,
}

impl Files {
    pub(crate) fn at(&self, name: &str) -> String {
        format!("{}/{name}", self.dir)
    }

    fn put(&self, name: &str, text: &str) -> TestResult {
        let vmo = Vmo::create(text.len().max(1)).map_err(|e| e.to_string())?;
        vmo.write(0, text.as_bytes()).map_err(|e| e.to_string())?;
        done(name, self.fs.write_file(self.at(name), vmo, text.len() as u64))
    }

    fn text(&self, name: &str) -> Result<String, String> {
        let (vmo, len) = done(name, self.fs.read_file(self.at(name)))?;
        let mut bytes = alloc::vec![0; len as usize];
        vmo.read(0, &mut bytes).map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Checks that `name` leads to a file that holds `text`.
    fn holds(&self, name: &str, text: &str) -> TestResult {
        let held = self.text(name)?;
        check(held == text, &format!("{name} holds {held:?}, and not {text:?}"))
    }

    fn mkdir(&self, name: &str) -> TestResult {
        done(name, self.fs.mkdir(self.at(name)))
    }

    fn symlink(&self, target: &str, name: &str) -> TestResult {
        done(name, self.fs.symlink(target.into(), self.at(name)))
    }

    fn stat(&self, name: &str) -> Result<Stat, String> {
        done(name, self.fs.stat(self.at(name)))
    }

    fn stat_link(&self, name: &str) -> Result<Stat, String> {
        done(name, self.fs.stat_link(self.at(name)))
    }

    /// Checks that a symbolic link that holds `target` is at `name`.
    fn is_link(&self, name: &str, target: &str) -> TestResult {
        let held = done(name, self.fs.read_link(self.at(name)))?;
        let is_link = self.stat_link(name)?.symlink;
        check(is_link && held == target, &format!("{name} holds the path {held:?}, and not {target:?}"))
    }

    /// Checks that nothing is at `name`, not even a link.
    fn is_free(&self, name: &str) -> TestResult {
        refused(name, self.fs.stat_link(self.at(name)), FsError::NotFound)
    }

    pub(crate) fn open(&self, name: &str, flags: u32) -> Answer<file::Client> {
        self.fs.open_file(self.at(name), flags).map(|r| r.map(|(channel, _)| file::Client::new(channel)))
    }

    fn set(&self, name: &str, follow: bool, changes: Attributes) -> TestResult {
        done(name, self.fs.set_attributes(self.at(name), follow, changes))
    }

    fn list(&self, name: &str) -> Result<Vec<DirEntry>, String> {
        done(name, self.fs.read_dir(self.at(name)))
    }

    /// Checks that directory `name` holds these, in the order of their
    /// names.
    fn has(&self, name: &str, expected: &[&str]) -> TestResult {
        let names: Vec<String> = self.list(name)?.into_iter().map(|e| e.name).collect();
        check(names == expected, &format!("{name:?} holds {names:?}, and not {expected:?}"))
    }

    pub(crate) fn remove(&self, name: &str) -> TestResult {
        done(name, self.fs.remove(self.at(name)))
    }
}

/// Runs `test` in a new directory of `/tmp`, and in one of the home.
pub(crate) fn everywhere(test: impl Fn(&Files) -> TestResult) -> TestResult {
    for dir in ["/tmp/systest-links", "/home/user/Documents/systest-links"] {
        // What an earlier run left there, if it failed.
        let all = Fs::connect();
        if all.has_item(dir) {
            walked(dir, all.remove_all(dir))?;
        }
        let files = Files { fs: vfs_client()?, dir };
        files.mkdir("")?;
        test(&files).map_err(|e| format!("in {dir}: {e}"))?;
        walked(dir, all.remove_all(dir))?;
    }
    Ok(())
}

/// A symbolic link is what it is to the requests that are about links and
/// names, and what it leads to for all others.
pub fn test_symbolic_links() -> TestResult {
    everywhere(what_a_link_is)?;
    everywhere(names_of_links)?;
    everywhere(links_that_lead_nowhere)?;
    everywhere(links_to_directories)?;
    everywhere(links_that_go_round)?;
    everywhere(paths_that_links_hold)
}

fn what_a_link_is(t: &Files) -> TestResult {
    t.put("file", "text")?;
    t.symlink("file", "link")?;
    let (file, link) = (t.stat("file")?, t.stat_link("link")?);
    let is_told = link.symlink && !link.is_dir && !link.executable && link.size == 4 && link.links == 1;
    check(is_told, &format!("a link is told of as {link:?}"))?;
    check(link.inode != file.inode && link.device == file.device, "a link is no file of its own")?;
    check(!file.symlink && t.stat("link")? == file, "a link does not lead to its file")?;
    check(t.stat_link("file")? == file, "stat_link says something else of a file")?;
    t.is_link("link", "file")?;
    refused("the path a file holds", t.fs.read_link(t.at("file")), FsError::Invalid)?;
    refused("the path nothing holds", t.fs.read_link(t.at("none")), FsError::NotFound)?;
    // A listing tells of the link too.
    let listed = t.list("")?;
    let entry = listed.iter().find(|e| e.name == "link").ok_or("the link is not listed")?;
    let same = (entry.size, entry.inode, entry.mode, entry.links, entry.modified, entry.changed)
        == (link.size, link.inode, link.mode, link.links, link.modified, link.changed);
    check(entry.symlink && !entry.is_dir && same, &format!("{entry:?} is listed, and there is {link:?}"))?;

    // Its contents and its times are the file's.
    t.holds("link", "text")?;
    t.put("link", "whole")?;
    t.holds("file", "whole")?;
    let open = done("the link opened", t.open("link", WRITE | open_flags::TRUNCATE))?;
    done("the file written", open.write(Bytes(b"open".to_vec())))?;
    t.holds("file", "open")?;
    let fd = done("the link opened", t.fs.open(t.at("link"), READ))?;
    check(done("the file read", t.fs.read(fd, 0, 100))?.0 == b"open", "it reads something else by the link")?;
    done("the file closed", t.fs.close(fd))?;
    done("the file's time", t.fs.set_modified(t.at("link"), 5_000_000_123))?;
    let (file, now) = (t.stat("file")?, t.stat_link("link")?);
    check(file.modified == 5_000_000_123 && now.modified == link.modified, "the time of the link was set")?;
    // And a copy is of the file.
    done("a copy", t.fs.copy_file(t.at("link"), t.at("copy")))?;
    check(!t.stat_link("copy")?.symlink, "the link was copied")?;
    t.holds("copy", "open")?;
    t.is_link("link", "file")
}

fn names_of_links(t: &Files) -> TestResult {
    t.put("file", "text")?;
    t.symlink("file", "link")?;
    for name in ["file", "link"] {
        refused("a link where something is", t.fs.symlink("x".into(), t.at(name)), FsError::Exists)?;
        refused("a directory where something is", t.fs.mkdir(t.at(name)), FsError::Exists)?;
        refused("a new file where something is", t.open(name, WRITE | NEW), FsError::Exists)?;
    }
    refused("a link opened", t.open("link", READ | NO_FOLLOW), FsError::Loop)?;
    refused("a link opened", t.open("link", WRITE | CREATE | NO_FOLLOW), FsError::Loop)?;
    refused("a link opened", t.fs.open(t.at("link"), READ | NO_FOLLOW), FsError::Loop)?;
    done("no link opened", t.open("file", READ | NO_FOLLOW))?;

    // The link is renamed, not the file.
    done("a new name", t.fs.rename(t.at("link"), t.at("moved")))?;
    t.is_free("link")?;
    t.is_link("moved", "file")?;
    refused("the name of a link", t.fs.rename(t.at("file"), t.at("moved")), FsError::Exists)?;
    // It takes a file's place, and a file takes its place.
    t.put("other", "other")?;
    done("a link in a file's place", t.fs.replace(t.at("moved"), t.at("other")))?;
    t.is_free("moved")?;
    t.is_link("other", "file")?;
    t.put("new", "new")?;
    done("a file in a link's place", t.fs.replace(t.at("new"), t.at("other")))?;
    check(!t.stat_link("other")?.symlink, "the file went where the link led")?;
    t.holds("other", "new")?;
    t.holds("file", "text")?;
    // No directory takes its place, nor does it take a directory's.
    t.mkdir("folder")?;
    t.symlink("folder", "link")?;
    refused("a directory in a link's place", t.fs.replace(t.at("folder"), t.at("link")), FsError::NotDir)?;
    refused("a link in a directory's place", t.fs.replace(t.at("link"), t.at("folder")), FsError::IsDir)?;
    // It is removed, and what it led to stays.
    t.remove("link")?;
    t.is_free("link")?;
    check(t.stat("folder")?.is_dir, "the directory was removed by a link")
}

fn links_that_lead_nowhere(t: &Files) -> TestResult {
    t.symlink("missing", "broken")?;
    t.is_link("broken", "missing")?;
    let bits = Attributes { mode: Some(0o600), ..Attributes::default() };
    refused("a stat of nothing", t.fs.stat(t.at("broken")), FsError::NotFound)?;
    refused("nothing read", t.fs.read_file(t.at("broken")), FsError::NotFound)?;
    refused("nothing opened", t.open("broken", READ), FsError::NotFound)?;
    refused("nothing listed", t.fs.read_dir(t.at("broken")), FsError::NotFound)?;
    refused("the bits of nothing", t.fs.set_attributes(t.at("broken"), true, bits), FsError::NotFound)?;
    refused("the time of nothing", t.fs.set_modified(t.at("broken"), 0), FsError::NotFound)?;
    refused("a link opened", t.open("broken", WRITE | CREATE | NO_FOLLOW), FsError::Loop)?;
    // Its name is taken, though nothing is where it leads.
    refused("a new file where a link is", t.open("broken", WRITE | NEW), FsError::Exists)?;
    refused("a directory where a link is", t.fs.mkdir(t.at("broken")), FsError::Exists)?;
    refused("a link where a link is", t.fs.symlink("x".into(), t.at("broken")), FsError::Exists)?;
    t.is_free("missing")?;
    // A file that need not be new is made where it leads.
    let open = done("a file made by a link", t.open("broken", WRITE | CREATE))?;
    done("the file written", open.write(Bytes(b"made".to_vec())))?;
    t.holds("missing", "made")?;
    t.is_link("broken", "missing")?;
    t.symlink("folder/file", "deeper")?;
    refused("a file in no directory", t.open("deeper", WRITE | CREATE), FsError::NotFound)
}

fn links_to_directories(t: &Files) -> TestResult {
    t.mkdir("folder")?;
    t.mkdir("folder/deep")?;
    t.put("folder/inside", "inside")?;
    t.put("beside", "beside")?;
    t.symlink("folder", "way")?;
    check(t.stat("way")?.is_dir && !t.stat_link("way")?.is_dir, "a link does not lead to its directory")?;
    t.holds("way/inside", "inside")?;
    t.has("way", &["deep", "inside"])?;
    t.put("way/made", "made")?;
    t.holds("folder/made", "made")?;
    t.remove("way/made")?;
    t.has("folder", &["deep", "inside"])?;
    refused("a directory opened by a link", t.open("way", READ), FsError::IsDir)?;

    // What a link holds is from its own directory, however it is come to.
    t.symlink("../beside", "folder/up")?;
    t.holds("folder/up", "beside")?;
    t.holds("way/up", "beside")?;
    // `..` climbs from where the names before it led.
    t.symlink("folder/deep", "far")?;
    t.symlink("far/../inside", "climbing")?;
    t.holds("climbing", "inside")?;
    t.symlink(&t.at("way/deep/.."), "absolute")?;
    t.holds("absolute/inside", "inside")?;
    t.symlink("./folder//deep/.././inside", "untidy")?;
    t.holds("untidy", "inside")?;
    t.symlink("../../../../../../../../../../../system", "root")?;
    check(t.stat("root")?.inode == done("/system", t.fs.stat("/system".into()))?.inode, "not out of the root")?;

    // Below something that is no directory is nothing.
    refused("a name below a file", t.fs.stat(t.at("climbing/x")), FsError::NotDir)?;
    t.symlink("missing", "broken")?;
    refused("a name below nothing", t.fs.stat(t.at("broken/x")), FsError::NotFound)?;
    // The names in a directory change by a link to it, and the link by its
    // own name.
    done("into the directory", t.fs.rename(t.at("beside"), t.at("absolute/moved")))?;
    t.holds("folder/moved", "beside")?;
    done("a link renamed", t.fs.rename(t.at("way"), t.at("folder/way")))?;
    t.is_link("folder/way", "folder")?;
    refused("where it leads now", t.fs.stat(t.at("folder/way")), FsError::NotFound)?;
    t.has("folder", &["deep", "inside", "moved", "up", "way"])
}

fn links_that_go_round(t: &Files) -> TestResult {
    t.symlink("self", "self")?;
    t.symlink("there", "here")?;
    t.symlink("here", "there")?;
    for name in ["self", "here", "there/below", "self/below/it"] {
        refused(name, t.fs.stat(t.at(name)), FsError::Loop)?;
        refused(name, t.open(name, READ), FsError::Loop)?;
        refused(name, t.fs.read_dir(t.at(name)), FsError::Loop)?;
    }
    refused("a file made", t.open("self", WRITE | CREATE), FsError::Loop)?;
    t.is_link("self", "self")?;
    t.remove("self")?;
    t.is_free("self")?;

    // A path leads through so many of them, one after another ...
    t.put("link-0", "end")?;
    for i in 0..=MAX_LINKS {
        t.symlink(&format!("link-{i}"), &format!("link-{}", i + 1))?;
    }
    t.holds(&format!("link-{MAX_LINKS}"), "end")?;
    refused("one link more", t.fs.stat(t.at(&format!("link-{}", MAX_LINKS + 1))), FsError::Loop)?;
    t.is_link(&format!("link-{}", MAX_LINKS + 1), &format!("link-{MAX_LINKS}"))?;
    // ... and wherever in it they are.
    t.mkdir("d")?;
    t.symlink("..", "d/u")?;
    t.holds(&format!("{}link-0", "d/u/".repeat(MAX_LINKS)), "end")?;
    let more = format!("{}link-1", "d/u/".repeat(MAX_LINKS));
    refused("one link more", t.fs.stat(t.at(&more)), FsError::Loop)?;
    t.is_link(&more, "link-0")
}

fn paths_that_links_hold(t: &Files) -> TestResult {
    refused("a link that holds nothing", t.fs.symlink(String::new(), t.at("empty")), FsError::Invalid)?;
    let too_long = "x".repeat(MAX_PATH + 1);
    refused("a link that holds too much", t.fs.symlink(too_long, t.at("long")), FsError::Invalid)?;
    t.has("", &[])?;
    // Any other path comes back as it was given.
    let long = format!("{}y", "x/".repeat(MAX_PATH / 2 - 1));
    for target in ["/", "..", "a//b/./", " \n\t", "Übergrößen/日本語", &long] {
        t.symlink(target, "link")?;
        t.is_link("link", target)?;
        check(t.stat_link("link")?.size == target.len() as u64, "a link has another size than its path")?;
        t.remove("link")?;
    }
    refused("a link in /system", t.fs.symlink("x".into(), "/system/link".into()), FsError::ReadOnly)?;
    refused("the path a file holds", t.fs.read_link("/system/etc/version".into()), FsError::Invalid)
}

/// A file may have several names, all alike, and is there as long as one is
/// left or it is open.
pub fn test_names_of_files() -> TestResult {
    everywhere(|t| {
        t.put("file", "text")?;
        t.mkdir("folder")?;
        done("a second name", t.fs.link(t.at("file"), t.at("folder/name")))?;
        let (file, name) = (t.stat("file")?, t.stat("folder/name")?);
        check(file == name && file.links == 2 && !file.symlink, &format!("two names: {file:?} and {name:?}"))?;
        check(t.list("folder")?[0].links == 2, "a listing says otherwise")?;
        let open = done("the file opened", t.open("file", WRITE))?;
        done("the file written", open.write_at(0, Bytes(b"TEXT".to_vec())))?;
        t.holds("folder/name", "TEXT")?;

        refused("a name that is taken", t.fs.link(t.at("file"), t.at("folder/name")), FsError::Exists)?;
        refused("another name of nothing", t.fs.link(t.at("none"), t.at("new")), FsError::NotFound)?;
        refused("a name in no directory", t.fs.link(t.at("file"), t.at("none/new")), FsError::NotFound)?;
        refused("another name of a directory", t.fs.link(t.at("folder"), t.at("new")), FsError::IsDir)?;
        for (from, to) in
            [(t.at("file"), "/dev/shm/systest-new".to_string()), ("/system/etc/version".to_string(), t.at("new"))]
        {
            refused("a name in another file system", t.fs.link(from, to), FsError::CrossDevice)?;
        }
        t.has("", &["file", "folder"])?;
        check(t.stat("file")?.links == 2, "a name that was not given counts")?;

        // Renamed over another name of its own, a file keeps both.
        done("one name over the other", t.fs.replace(t.at("file"), t.at("folder/name")))?;
        check(t.stat("file")? == t.stat("folder/name")?, "one name is gone")?;
        check(t.stat("file")?.links == 2, "a name less")?;
        // Another file put in the place of one name leaves the other.
        t.put("other", "other")?;
        done("another file", t.fs.replace(t.at("other"), t.at("file")))?;
        t.holds("file", "other")?;
        t.holds("folder/name", "TEXT")?;
        check(t.stat("folder/name")?.links == 1, "a name that is gone counts")?;
        t.remove("folder/name")?;
        t.is_free("folder/name")?;
        let left = done("the open file", open.stat())?;
        check(left.links == 0 && left.size == 4, &format!("open still, there is {left:?}"))?;

        // A symbolic link may have several names as well.
        t.symlink("nowhere", "soft")?;
        done("a second name of a link", t.fs.link(t.at("soft"), t.at("softer")))?;
        t.is_link("softer", "nowhere")?;
        let (soft, softer) = (t.stat_link("soft")?, t.stat_link("softer")?);
        check(soft == softer && soft.links == 2, &format!("two names: {soft:?} and {softer:?}"))
    })
}

/// Permission bits, owners and groups are kept as they are given, and
/// decide for the VFS only whether a program may be run.
pub fn test_attributes() -> TestResult {
    let mode = |mode| Attributes { mode: Some(mode), ..Attributes::default() };
    everywhere(|t| {
        // What nobody gave any has the usual ones, and is the user's.
        t.put("text", "text")?;
        t.put("program", "#!/system/bin/none\n")?;
        t.mkdir("folder")?;
        t.symlink("text", "link")?;
        for (name, bits, executable) in [("text", 0o644, false), ("program", 0o755, true), ("folder", 0o755, false)] {
            let st = t.stat(name)?;
            let is_usual = (st.mode, st.executable, st.owner, st.group) == (bits, executable, UID, UID);
            check(is_usual && !st.read_only, &format!("{name} is told of as {st:?}"))?;
        }
        let link = t.stat_link("link")?;
        check((link.owner, link.group) == (UID, UID), &format!("a link is told of as {link:?}"))?;

        // Each is changed alone, by a link too, and stays.
        let all = Attributes { mode: Some(0o6751), owner: Some(7), group: Some(u32::MAX - 1) };
        t.set("link", true, all)?;
        let own = |st: &Stat| (st.mode, st.owner, st.group);
        check(own(&t.stat("text")?) == (0o6751, 7, u32::MAX - 1), &format!("{:?}", t.stat("text")?))?;
        t.set("text", true, mode(0o600))?;
        t.set("text", true, Attributes { group: Some(8), ..Attributes::default() })?;
        t.set("text", true, Attributes::default())?;
        t.put("text", "other text")?;
        check(own(&t.stat("text")?) == (0o600, 7, 8), &format!("{:?}", t.stat("text")?))?;
        let listed = t.list("")?;
        let entry = listed.iter().find(|e| e.name == "text").ok_or("the text is not listed")?;
        check((entry.mode, entry.owner, entry.group) == (0o600, 7, 8), &format!("{entry:?} is listed"))?;
        // Those of a link itself are its own.
        check(own(&t.stat_link("link")?) == own(&link), "the link's changed")?;
        t.set("link", false, Attributes { owner: Some(9), ..Attributes::default() })?;
        check(t.stat_link("link")?.owner == 9 && t.stat("text")?.owner == 7, "a link's owner is another's")?;
        // An open file has them by whatever name, and with none.
        let open = done("the text opened", t.open("text", READ))?;
        done("its bits", open.set_attributes(mode(0o444)))?;
        check(t.stat("text")?.mode == 0o444, "an open file's bits are its own")?;
        t.remove("text")?;
        done("its bits", open.set_attributes(mode(0o400)))?;
        check(own(&done("the open file", open.stat())?) == (0o400, 7, 8), "a file without a name lost some")?;

        // A program runs if its bits let anyone run it. No bits make one.
        for (bits, runs) in [(0o644, false), (0o744, true), (0o654, true), (0o645, true), (0o000, false)] {
            t.set("program", true, mode(bits))?;
            let st = t.stat("program")?;
            check((st.mode, st.executable) == (bits, runs), &format!("with bits {bits:o}: {st:?}"))?;
        }
        t.put("text", "text")?;
        t.set("text", true, mode(0o755))?;
        check(!t.stat("text")?.executable, "bits made a program of a text")?;
        // They keep nobody from a file: that is decided otherwise.
        t.set("program", true, mode(0))?;
        t.holds("program", "#!/system/bin/none\n")?;
        t.put("program", "#!/system/bin/other\n")?;
        check(t.stat("program")?.mode == 0, "new contents changed the bits")?;
        // A copy has a file's bits, and is the user's.
        t.set("program", true, Attributes { mode: Some(0o710), owner: Some(7), group: Some(7) })?;
        done("a copy", t.fs.copy_file(t.at("program"), t.at("copy")))?;
        check(own(&t.stat("copy")?) == (0o710, UID, UID), &format!("a copy is {:?}", t.stat("copy")?))?;

        refused("the bits of nothing", t.fs.set_attributes(t.at("none"), true, mode(0)), FsError::NotFound)?;
        let version = "/system/etc/version".to_string();
        check(done("the image", t.fs.stat(version.clone()))?.mode == 0o444, "the system image has other bits")?;
        refused("the bits of the image", t.fs.set_attributes(version, true, mode(0o644)), FsError::ReadOnly)
    })
}

/// When a file was made and last changed: each time says what the protocol
/// has it say, and no more.
pub fn test_times_of_files() -> TestResult {
    // Longer than a clock takes to go on.
    let wait = || sleep(Duration::from_millis(5));
    everywhere(|t| {
        let start = runtime::time::unix_time_ns();
        t.put("file", "text")?;
        let made = t.stat("file")?;
        let end = runtime::time::unix_time_ns();
        let is_now = (start..=end).contains(&made.created) && (made.created..=end).contains(&made.modified);
        check(is_now && made.changed >= made.modified, &format!("made between {start} and {end}: {made:?}"))?;
        wait();
        t.holds("file", "text")?;
        check(t.stat("file")? == made, "reading changed something")?;

        // Its contents, by which it is another file.
        let open = done("the file opened", t.open("file", WRITE))?;
        done("the file written", open.write(Bytes(b"more".to_vec())))?;
        let written = t.stat("file")?;
        let is_later = written.modified > made.modified && written.changed > made.changed;
        check(is_later && written.created == made.created, &format!("written: {made:?}, {written:?}"))?;
        // What is known of it, by which it is not.
        let mut last = written;
        for what in ["bits", "name", "time"] {
            wait();
            match what {
                "bits" => t.set("file", true, Attributes { mode: Some(0o600), ..Attributes::default() })?,
                "name" => done(what, t.fs.link(t.at("file"), t.at("name")))?,
                _ => done(what, t.fs.set_modified(t.at("file"), 1_000_000_007))?,
            }
            let now = t.stat("file")?;
            let modified = if what == "time" { 1_000_000_007 } else { written.modified };
            check(now.changed > last.changed, &format!("{what}: {last:?}, {now:?}"))?;
            check((now.modified, now.created) == (modified, made.created), &format!("{what}: {last:?}, {now:?}"))?;
            last = now;
        }
        // 0 is now.
        done("the time", t.fs.set_modified(t.at("file"), 0))?;
        check(t.stat("file")?.modified > written.modified, "the time was not set to now")?;

        // A directory changes as names in it do.
        t.mkdir("folder")?;
        let folder = |t: &Files| t.stat("folder").map(|st| st.modified);
        let mut last = folder(t)?;
        for what in ["file", "link", "rename", "remove"] {
            wait();
            match what {
                "file" => t.put("folder/file", "text")?,
                "link" => t.symlink("file", "folder/link")?,
                "rename" => done(what, t.fs.rename(t.at("folder/file"), t.at("folder/other")))?,
                _ => t.remove("folder/link")?,
            }
            let now = folder(t)?;
            check(now > last, &format!("{what}: a directory changed at {last}, and at {now}"))?;
            last = now;
        }
        wait();
        t.put("folder/other", "other text")?;
        check(folder(t)? == last, "a directory changed with what a file in it holds")
    })
}

/// A connection reaches by a link only what it reaches without: neither
/// other accounts' homes, nor the services' private directories.
pub fn test_links_open_nothing() -> TestResult {
    everywhere(|t| {
        t.put("own", "own")?;
        for (target, below) in [
            ("/home/.private", "wlan/networks"),
            ("/home/someone", "Documents/notes.txt"),
            ("/tmp/.private", "compute/driver/record"),
            ("/system/.private", "agent/tests/anthropic-key"),
            ("/home/user/../.private", "agent/key"),
        ] {
            t.symlink(target, "way")?;
            t.symlink(&format!("way/{below}"), "file")?;
            for name in ["way", "file", &format!("way/{below}")] {
                let at = || t.at(name);
                let say = |what: &str| format!("{what} {name}, a link to {target}");
                let denied = FsError::Denied;
                let bits = Attributes { mode: Some(0o777), ..Attributes::default() };
                refused(&say("a stat of"), t.fs.stat(at()), denied)?;
                refused(&say("a listing of"), t.fs.read_dir(at()), denied)?;
                refused(&say("reading"), t.fs.read_file(at()), denied)?;
                refused(&say("opening"), t.open(name, READ), denied)?;
                refused(&say("making"), t.open(name, WRITE | CREATE), denied)?;
                refused(&say("writing"), t.fs.write_file(at(), Vmo::create(1).map_err(|e| e.to_string())?, 1), denied)?;
                refused(&say("copying"), t.fs.copy_file(at(), t.at("stolen")), denied)?;
                refused(&say("the bits of"), t.fs.set_attributes(at(), true, bits), denied)?;
                refused(&say("the time of"), t.fs.set_modified(at(), 1), denied)?;
            }
            // Nor are names there anyone's to change.
            let planted = t.at("way/planted");
            refused("a file moved there", t.fs.rename(t.at("own"), planted.clone()), FsError::Denied)?;
            refused("a file linked there", t.fs.link(t.at("own"), planted.clone()), FsError::Denied)?;
            refused("a directory made there", t.fs.mkdir(planted.clone()), FsError::Denied)?;
            refused("a link made there", t.fs.symlink("x".into(), planted), FsError::Denied)?;
            let there = t.at(&format!("way/{below}"));
            refused("a file taken from there", t.fs.rename(there.clone(), t.at("stolen")), FsError::Denied)?;
            refused("a file linked from there", t.fs.link(there.clone(), t.at("stolen")), FsError::Denied)?;
            refused("a file removed there", t.fs.remove(there), FsError::Denied)?;
            // The links are whose they are.
            t.is_link("way", target)?;
            t.remove("way")?;
            t.remove("file")?;
        }
        t.has("", &["own"])
    })
}

/// A confined connection reaches by a link what is in its places, as each
/// of them says, and nothing else.
pub fn test_links_in_a_confined_view() -> TestResult {
    everywhere(|t| {
        for (dir, text) in [("mine", "mine"), ("read", "read"), ("out", "out")] {
            t.mkdir(dir)?;
            t.put(&format!("{dir}/file"), text)?;
        }
        t.symlink("file", "mine/own")?;
        t.symlink("../read/file", "mine/read")?;
        t.symlink("../out/file", "mine/out")?;
        t.symlink("../out/new", "mine/new")?;
        t.symlink("../out", "mine/way")?;
        t.symlink("../mine/file", "out/in")?;
        let c = Files { fs: vfs_client()?, dir: t.dir };
        let place = |name: &str, write| Place { path: t.at(name), write };
        done("the view", c.fs.confine(Vec::from([place("mine", true), place("read", false)])))?;
        c.holds("mine/own", "mine")?;
        c.holds("mine/read", "read")?;
        c.put("mine/own", "mine still")?;
        t.holds("mine/file", "mine still")?;
        // What it only reads it changes by no link.
        let bits = Attributes { mode: Some(0o777), ..Attributes::default() };
        refused("writing by a link", c.open("mine/read", WRITE), FsError::Denied)?;
        refused("the bits by a link", c.fs.set_attributes(c.at("mine/read"), true, bits), FsError::Denied)?;
        // Nor may it have another name there, by which it could.
        refused("a name to write by", c.fs.link(c.at("read/file"), c.at("mine/stolen")), FsError::Denied)?;
        // What is in none of them is not there.
        for name in ["mine/out", "mine/way", "mine/way/file", "out/in"] {
            refused(name, c.fs.stat(c.at(name)), FsError::NotFound)?;
            refused(name, c.fs.read_file(c.at(name)), FsError::NotFound)?;
            refused(name, c.open(name, READ), FsError::NotFound)?;
            refused(name, c.open(name, WRITE | CREATE), FsError::NotFound)?;
            refused(name, c.fs.set_attributes(c.at(name), true, bits), FsError::NotFound)?;
        }
        refused("a file made outside", c.open("mine/new", WRITE | CREATE), FsError::NotFound)?;
        refused("a file moved out", c.fs.rename(c.at("mine/file"), c.at("mine/way/new")), FsError::NotFound)?;
        refused("a file taken in", c.fs.link(c.at("mine/way/file"), c.at("mine/stolen")), FsError::NotFound)?;
        // The links are its own to look at, make and remove. They lead it no
        // further.
        c.is_link("mine/out", "../out/file")?;
        c.symlink("/system/etc/version", "mine/version")?;
        check(!t.stat("mine/version")?.is_dir, "its link leads nowhere")?;
        refused("its own link", c.fs.stat(c.at("mine/version")), FsError::NotFound)?;
        c.remove("mine/out")?;
        t.has("out", &["file", "in"])?;
        t.holds("out/file", "out")?;

        // A place that a link names is where it led then, too.
        t.symlink("out", "place")?;
        let c = Files { fs: vfs_client()?, dir: t.dir };
        done("the view", c.fs.confine(Vec::from([place("place", false)])))?;
        c.holds("place/file", "out")?;
        c.holds("out/file", "out")?;
        t.symlink("read", "other")?;
        done("the link changed", t.fs.replace(t.at("other"), t.at("place")))?;
        t.holds("place/file", "read")?;
        refused("a place changed meanwhile", c.fs.read_file(c.at("place/file")), FsError::NotFound)?;

        // The same of one that is lent. A home is lent by no name.
        t.symlink("read", "lent")?;
        let loan = done("a loan", t.fs.lend(t.at("lent")))?;
        done("the loan taken", c.fs.borrow(c.at("lent"), Bytes(loan.0.clone())))?;
        c.holds("lent/file", "read")?;
        done("the loan taken back", t.fs.take_back(loan))?;
        refused("a place taken back", c.fs.read_file(c.at("lent/file")), FsError::NotFound)?;
        refused("a place taken back", c.fs.read_file(c.at("read/file")), FsError::NotFound)?;
        t.symlink("/home/user", "home")?;
        refused("a home lent", t.fs.lend(t.at("home")), FsError::Denied)
    })
}

/// The walks of the `files` library go through a tree without being led out
/// of it, or round in it: they copy, move, throw away and remove links as
/// links.
pub fn test_walks_and_links() -> TestResult {
    everywhere(|t| {
        let fs = Fs::connect();
        for dir in ["tree", "tree/folder", "elsewhere"] {
            t.mkdir(dir)?;
        }
        t.put("tree/folder/file", "text")?;
        t.set("tree/folder/file", true, Attributes { mode: Some(0o640), ..Attributes::default() })?;
        t.set("tree/folder", true, Attributes { mode: Some(0o700), ..Attributes::default() })?;
        t.put("elsewhere/file", "kept")?;
        let links = [("../elsewhere", "out"), (".", "round"), ("nowhere", "broken"), ("folder/file", "in")];
        for (target, name) in links {
            t.symlink(target, &format!("tree/{name}"))?;
        }
        // Whether the whole tree is at `name`, with the links as they were.
        let is_whole = |name: &str| -> TestResult {
            for (target, link) in links {
                t.is_link(&format!("{name}/{link}"), target)?;
            }
            t.has(name, &["broken", "folder", "in", "out", "round"])?;
            t.holds(&format!("{name}/in"), "text")?;
            let (folder, file) = (t.stat(&format!("{name}/folder"))?.mode, t.stat(&format!("{name}/in"))?.mode);
            check((folder, file) == (0o700, 0o640), &format!("{name} has bits {folder:o} and {file:o}"))?;
            t.holds("elsewhere/file", "kept")
        };
        let mut to_the_end = |_: &str, _| core::ops::ControlFlow::Continue(());
        let all = walked("a count", fs.measure(&t.at("tree"), &mut to_the_end))?;
        check(all.items == 7, &format!("{} items are in the tree", all.items))?;
        let copied = walked("a copy", fs.copy_with(&t.at("tree"), &t.at("copy"), &mut to_the_end))?;
        check(copied == all, &format!("copied {copied:?} of {all:?}"))?;
        is_whole("copy")?;
        // (By a link that its path does not say leads there.)
        t.symlink(".", "here")?;
        let inside = fs.copy(&t.at("tree"), &t.at("here/tree/folder/copy"));
        check(inside == Err(Error::IntoItself), &format!("a copy into itself by a link: {inside:?}"))?;
        walked("the rest of it", fs.remove_all(&t.at("tree/folder/copy")))?;
        walked("a removal", fs.remove_all(&t.at("copy")))?;
        t.is_free("copy")?;
        is_whole("tree")?;

        // To the home's Trash and back, by a link as well.
        let trash = Trash::mine();
        for at in [t.at("tree"), t.at("here/tree/out")] {
            let name = walked("throwing away", trash.put(&fs, &at))?;
            check(!fs.has_item(&at) && fs.has_item(&trash.path(&name)), &format!("{at} is still there"))?;
            t.holds("elsewhere/file", "kept")?;
            walked("putting back", trash.restore(&fs, &name))?;
            is_whole("tree")?;
        }
        let name = walked("throwing away", trash.put(&fs, &t.at("tree")))?;
        walked("deleting", trash.delete(&fs, &name))?;
        check(!fs.has_item(&trash.path(&name)), "it is in the Trash still")?;
        t.has("", &["elsewhere", "here"])?;
        t.holds("elsewhere/file", "kept")
    })
}

/// A program that is started in a directory named by a link is in the one
/// that the link leads to: so it says, and there `..` leads out of.
pub fn test_directory_by_a_link() -> TestResult {
    if !vfs_client()?.stat("/system/tests/c/posix".into()).is_ok_and(|st| st.is_ok()) {
        runtime::println!("a directory by a link: no c programs in this image (no cross toolchain was built)");
        return Ok(());
    }
    everywhere(|t| {
        t.mkdir("folder")?;
        t.mkdir("folder/deep")?;
        t.symlink("folder/deep", "way")?;
        let (code, out) = run_c("/system/tests/c/posix", &["child", "directory"], &t.at("way"))?;
        let expected = format!("{} {}\n", t.at("folder/deep"), t.at("folder"));
        check(code == 0 && out == expected, &format!("it is in {out:?} (exit code {code}), and not in {expected:?}"))
    })
}
