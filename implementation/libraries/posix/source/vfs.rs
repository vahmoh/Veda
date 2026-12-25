// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The file system service, the working directory and file metadata.
//!
//! **Permission bits, owners and groups** are the VFS's to keep: a program
//! sees those a file was given (`chmod`, `chown`, the mode it was made
//! with), and every other program sees them too. They are not enforced: who
//! reaches a file is decided by account and program, not by its bits, and
//! the one user counts as the owner of every file. They decide two things,
//! as programs count on: what `access` says, and what can be run ([`allows`]).
//!
//! **Times** are the VFS's in local time, and a program's in UTC. Of a
//! file's last reading nothing is kept: a program is told the time of its
//! last change.

use alloc::string::String;
use alloc::vec::Vec;

use ipc::IpcError;
use proto::fs::{FsError, Stat, vfs};
use runtime::sync::Mutex;

use crate::error;
use crate::fd::{self, Object};
use crate::linux::errno::{EIO, ENOENT, ENOTDIR};
use crate::linux::{self, at, mode};
use crate::path::{self, Base, Follow, Found, Resolved};

/// The connection to the VFS, made on first use.
static VFS: Mutex<Option<vfs::Client>> = Mutex::new(None);

/// What a process's calls on names go by, which its threads share and a
/// child gets a copy of (Linux's `fs_struct`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    /// The working directory: the VFS's path, absolute and normalised
    /// (empty: the root).
    pub directory: String,
    /// No name in it is a symbolic link's ([`Base::real`]). So is one the
    /// program went to; the one it started in is as whoever started it
    /// named it, until someone asks ([`real_cwd`]).
    pub real: bool,
    /// The permission bits its new files do not get (`umask`).
    pub umask: u32,
}

/// The `umask` of a program that inherits none.
pub const USUAL_UMASK: u32 = 0o022;

impl Context {
    /// The directory names start from.
    pub fn base(&self) -> Base<'_> {
        Base { path: if self.directory.is_empty() { "/" } else { &self.directory }, real: self.real }
    }
}

/// The process's.
static CONTEXT: Mutex<Context> = Mutex::new(Context { directory: String::new(), real: true, umask: USUAL_UMASK });

/// The secret by which this process owns record locks, once the VFS has
/// drawn it for the connection (`vfs::lock_owner`).
static LOCK_OWNER: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// In a process `fork` made: its working directory and `umask` are
/// `context`'s, the original's, and it connects to the VFS as it first
/// needs to, as its own process (the original's connection is not its; nor
/// are its record locks, which its own secret owns, as on Linux).
///
/// # Safety
/// As `runtime::sync::Mutex::reset_after_fork`: in the copy, before it has
/// another thread.
pub unsafe fn forked(context: Context) {
    // SAFETY: per the caller.
    unsafe {
        VFS.reset_after_fork(None);
        CONTEXT.reset_after_fork(context);
        LOCK_OWNER.reset_after_fork(None);
    }
}

/// Runs `f` with the VFS connection. Calls from several threads take turns.
pub fn with<R>(f: impl FnOnce(&vfs::Client) -> R) -> Result<R, isize> {
    let mut slot = VFS.lock();
    if slot.is_none() {
        let channel = proto::connect(vfs::NAME).map_err(|_| EIO)?;
        *slot = Some(vfs::Client::new(channel));
    }
    Ok(f(slot.as_ref().unwrap()))
}

/// The secret by which this process owns record locks: the VFS draws it
/// for the connection, which lasts as long as the process, so that its
/// locks go as it ends.
pub fn lock_owner() -> Result<Vec<u8>, isize> {
    let mut slot = LOCK_OWNER.lock();
    if let Some(secret) = &*slot {
        return Ok(secret.clone());
    }
    let secret = error::ipc(with(|c| c.lock_owner(crate::process::koid()))?)?.0;
    *slot = Some(secret.clone());
    Ok(secret)
}

/// Runs `f` with the calling thread's [`Context`]: the process's, or that of a
/// child `vfork` made which has its own (`crate::own`).
fn with_context<R>(f: impl FnOnce(&mut Context) -> R) -> R {
    match crate::own::current().as_ref().and_then(|o| o.context.as_ref()) {
        Some(own) => f(&mut own.lock()),
        None => f(&mut CONTEXT.lock()),
    }
}

/// A copy of the calling thread's [`Context`].
pub fn context() -> Context {
    with_context(|c| c.clone())
}

/// The program starts in the directory, and with the `umask`, that
/// `context` says.
pub fn start(context: Context) {
    with_context(|c| *c = context);
}

/// The working directory, with no symbolic link's name in it, as `getcwd`
/// gives it; as it is, if nothing is there any more.
pub fn real_cwd() -> String {
    let Context { directory, real, .. } = context();
    if real {
        return if directory.is_empty() { String::from("/") } else { directory };
    }
    let Ok(found) = self::real(&directory) else { return directory };
    with_context(|c| {
        // Unless another thread went elsewhere meanwhile.
        if c.directory == directory {
            c.directory.clone_from(&found);
            c.real = true;
        }
    });
    found
}

/// Makes `directory` the working directory, a path no name in which is a
/// symbolic link's.
pub fn set_cwd(directory: String) {
    with_context(|c| {
        c.directory = directory;
        c.real = true;
    });
}

/// Sets the bits new files do not get; returns those it was.
pub fn set_umask(umask: u32) -> u32 {
    with_context(|c| core::mem::replace(&mut c.umask, umask & 0o777))
}

/// The bits a new file gets for `mode`, those its program asks for.
pub fn new_mode(mode: u32) -> u32 {
    mode & 0o7777 & !with_context(|c| c.umask)
}

/// The directory that `name` starts from for `dirfd` (`AT_FDCWD`: the
/// working directory): its path, and whether it is known to be real.
fn base_at(dirfd: i32, name: &[u8]) -> Result<(String, bool), isize> {
    if name.first() == Some(&b'/') {
        return Ok((String::from("/"), true));
    }
    if dirfd == at::FDCWD {
        let Context { directory, real, .. } = context();
        return Ok((directory, real));
    }
    let desc = fd::get(dirfd)?;
    let Object::Dir(d) = &desc.object else { return Err(ENOTDIR) };
    Ok((d.path.clone(), false))
}

/// The program's own path for `name` against the directory `dirfd`
/// (`AT_FDCWD`: the working directory), in its namespace
/// (`path::Namespace`), by its text alone: what it calls the file, as
/// `/proc` is named.
pub fn program_path_at(dirfd: i32, name: &[u8]) -> Result<String, isize> {
    path::resolve_program(&base_at(dirfd, name)?.0, name)
}

/// Resolves `name` against the directory `dirfd` (`AT_FDCWD`: the working
/// directory), the symbolic links in it as `follow` says; the VFS follows
/// those left in the path.
pub fn resolve_at(dirfd: i32, name: &[u8], follow: Follow) -> Result<Resolved, isize> {
    let (path, real) = base_at(dirfd, name)?;
    path::resolve(Base { path: &path, real }, name, follow, look)
}

/// Resolves `name` from the directory `base`, as [`resolve_at`].
pub fn resolve_from(base: Base, name: &[u8], follow: Follow) -> Result<Resolved, isize> {
    path::resolve(base, name, follow, look)
}

/// Where the VFS's `path` leads: a path with no symbolic link's name in it.
pub fn real(path: &str) -> Result<String, isize> {
    // Each of its names is looked at, but in the system image, which has no
    // links.
    if path::in_system_image(path) { Ok(path.into()) } else { by_hand(path, Follow::All) }
}

/// Where the directory `name` from `base` is, as [`real`] says it: what a
/// working directory is kept as.
pub fn real_directory(base: Base, name: &[u8]) -> Result<String, isize> {
    let path = path::resolve(base, name, Follow::All, look)?.path;
    if stat(&path)?.is_dir { Ok(path) } else { Err(ENOTDIR) }
}

/// Follows the links in the VFS's `path`, all those `follow` says, one by
/// one, in the program's tree.
fn by_hand(path: &str, follow: Follow) -> Result<String, isize> {
    let root = Base { path: "/", real: true };
    path::resolve(root, path::program_path(path).as_bytes(), follow, look).map(|r| r.path)
}

/// What is at `path`, for [`path::resolve`].
fn look(path: &str) -> Result<Found, isize> {
    let mut path = String::from(path);
    let st = ask(&mut path, false, |c, path| c.stat_link(path))?;
    Ok(if st.is_dir {
        Found::Directory
    } else if st.symlink {
        Found::Link(ask(&mut path, false, |c, path| c.read_link(path))?)
    } else {
        Found::Other
    })
}

/// What the VFS replies.
type Reply<T> = Result<Result<T, FsError>, IpcError>;

/// Makes the request `call` about `path`, which becomes the path it was
/// answered for. The VFS follows the symbolic links in the path itself (the
/// last name's too, if `follow` says that of the request), each absolute one
/// from its own root. A program with a tree of its own means its own root
/// by them: where the VFS finds nothing for it, the links are followed by
/// hand, and the request made again if they lead elsewhere.
pub fn ask<T>(path: &mut String, follow: bool, call: impl Fn(&vfs::Client, String) -> Reply<T>) -> Result<T, isize> {
    match error::ipc(with(|c| call(c, path.clone()))?) {
        Err(ENOENT) if leads_elsewhere(path, follow)? => error::ipc(with(|c| call(c, path.clone()))?),
        answer => answer,
    }
}

/// As [`ask`], a request about two paths, neither's last name followed.
pub fn ask_of_two<T>(
    a: &mut String,
    b: &mut String,
    call: impl Fn(&vfs::Client, String, String) -> Reply<T>,
) -> Result<T, isize> {
    match error::ipc(with(|c| call(c, a.clone(), b.clone()))?) {
        // Either may be the one that was not found: both are looked at.
        Err(ENOENT) if leads_elsewhere(a, false)? | leads_elsewhere(b, false)? => {
            error::ipc(with(|c| call(c, a.clone(), b.clone()))?)
        }
        answer => answer,
    }
}

/// Whether `path`, where the VFS finds nothing, leads elsewhere in the
/// program's own tree, which `path` then becomes.
fn leads_elsewhere(path: &mut String, follow: bool) -> Result<bool, isize> {
    if !path::has_namespace() {
        return Ok(false);
    }
    // Most often it is just not there: its directory is, and no link by its
    // name.
    let request =
        |path: &str, follow| error::ipc(with(|c| if follow { c.stat(path.into()) } else { c.stat_link(path.into()) })?);
    if request(path::parent(path), true).is_ok_and(|st| st.is_dir)
        && !(follow && request(path, false).is_ok_and(|st| st.symlink))
    {
        return Ok(false);
    }
    let there = by_hand(path, if follow { Follow::All } else { Follow::Directories })?;
    if there == *path {
        return Ok(false);
    }
    *path = there;
    Ok(true)
}

/// The path for a request that can be made only once, as it takes handles,
/// and so not by [`ask`]: `path`, or for a program with a tree of its own
/// where its links lead.
pub fn for_one_request(path: String, follow: bool) -> Result<String, isize> {
    if !path::has_namespace() {
        return Ok(path);
    }
    by_hand(&path, if follow { Follow::All } else { Follow::Directories })
}

/// What the VFS knows about `path`, or about where a symbolic link there
/// leads.
pub fn stat(path: &str) -> Result<Stat, isize> {
    ask(&mut path.into(), true, |c, path| c.stat(path))
}

/// What the VFS knows about `path`, a symbolic link there not followed.
pub fn stat_link(path: &str) -> Result<Stat, isize> {
    ask(&mut path.into(), false, |c, path| c.stat_link(path))
}

/// What is at `r`: where a symbolic link there leads if `follow`, or if the
/// name is a directory's by its end; `ENOTDIR` if such a name leads to
/// something else.
pub fn stat_resolved(r: &Resolved, follow: bool) -> Result<Stat, isize> {
    let st = if follow || r.dir_only() { stat(&r.path)? } else { stat_link(&r.path)? };
    if r.dir_only() && !st.is_dir {
        return Err(ENOTDIR);
    }
    Ok(st)
}

/// The user and group POSIX programs run as.
pub const UID: u32 = runtime::process::UID;

/// A time of the VFS's (nanoseconds since 1970-01-01 in local time, as Veda
/// shows times; 0: unknown) as POSIX has it, in UTC, local time being
/// `offset` nanoseconds ahead of UTC ([`crate::time::utc_offset_ns`]).
pub fn utc_of_local(ns: u64, offset: i64) -> u64 {
    if ns == 0 { 0 } else { (ns as i128 - offset as i128).clamp(1, u64::MAX as i128) as u64 }
}

/// A time in UTC as the VFS keeps it, in local time (never 0, which tells
/// the VFS "now").
pub fn local_of_utc(ns: u64, offset: i64) -> u64 {
    (ns as i128 + offset as i128).clamp(1, u64::MAX as i128) as u64
}

/// Whether a file's permission bits let the one user do `wanted` (`R_OK`,
/// `W_OK` and `X_OK`, added): as its owner, which that user counts as.
pub fn allows(st: &Stat, wanted: u32) -> bool {
    (st.mode >> 6) & wanted == wanted
}

/// The POSIX view of a file's metadata, its times in UTC (see
/// [`utc_of_local`] for `offset`).
pub fn to_linux(st: &Stat, offset: i64) -> linux::Stat {
    let kind = if st.is_dir {
        mode::IFDIR
    } else if st.symlink {
        mode::IFLNK
    } else if st.socket {
        mode::IFSOCK
    } else if st.char_device {
        mode::IFCHR
    } else {
        mode::IFREG
    };
    // A link has all bits on Linux: those of what it leads to count.
    let bits = if st.symlink { 0o777 } else { st.mode & 0o7777 };
    let time = |ns: u64| linux::Timespec::from_ns(utc_of_local(ns, offset));
    let modified = time(st.modified);
    linux::Stat {
        dev: st.device,
        ino: st.inode,
        nlink: st.links as _,
        mode: kind | bits,
        uid: st.owner,
        gid: st.group,
        rdev: if st.char_device { st.inode } else { 0 },
        size: st.size as i64,
        blksize: 4096,
        blocks: st.size.div_ceil(512) as i64,
        atime: modified,
        mtime: modified,
        // What is known of no other change is that of the contents.
        ctime: if st.changed == 0 { modified } else { time(st.changed) },
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata() {
        let file = Stat {
            size: 1000,
            modified: 1_700_000_000_500_000_000,
            inode: 42,
            device: 1,
            mode: 0o640,
            links: 3,
            owner: 5,
            group: 7,
            changed: 1_700_000_001_000_000_000,
            ..Default::default()
        };
        let s = to_linux(&file, 0);
        assert_eq!(s.mode, 0o100640);
        assert_eq!((s.ino, s.dev, s.nlink, s.size, s.blocks), (42, 1, 3, 1000, 2));
        assert_eq!((s.uid, s.gid), (5, 7));
        assert_eq!(s.mtime, linux::Timespec { sec: 1_700_000_000, nsec: 500_000_000 });
        assert_eq!(s.ctime, linux::Timespec { sec: 1_700_000_001, nsec: 0 });
        assert_eq!(s.atime, s.mtime);
        // Where no other change is known of, the contents'.
        assert_eq!(to_linux(&Stat { changed: 0, ..file }, 0).ctime, s.mtime);

        let mode = |st: Stat| to_linux(&st, 0).mode;
        assert_eq!(mode(Stat { is_dir: true, mode: 0o1777, ..Default::default() }), 0o41777);
        assert_eq!(mode(Stat { char_device: true, mode: 0o666, ..Default::default() }), 0o20666);
        assert_eq!(mode(Stat { socket: true, mode: 0o700, ..Default::default() }), 0o140700);
        // A link has every bit, and nothing passes for a kind of file.
        assert_eq!(mode(Stat { symlink: true, mode: 0o644, ..Default::default() }), 0o120777);
        assert_eq!(mode(Stat { mode: u32::MAX, ..Default::default() }), 0o107777);
    }

    #[test]
    fn the_one_user_goes_by_the_owners_bits() {
        use crate::linux::access::{R_OK, W_OK, X_OK};
        // Whoever the owner is said to be.
        for owner in [0, UID] {
            let st = Stat { mode: 0o647, owner, ..Default::default() };
            assert!(allows(&st, 0) && allows(&st, R_OK | W_OK), "{owner}");
            assert!(!allows(&st, X_OK) && !allows(&st, R_OK | X_OK), "{owner}");
        }
        assert!(!allows(&Stat { mode: 0o077, ..Default::default() }, R_OK));
        assert!(allows(&Stat { mode: 0o500, ..Default::default() }, X_OK));
    }

    #[test]
    fn a_umask_takes_bits_from_new_files() {
        assert_eq!(new_mode(0o666), 0o644);
        assert_eq!(new_mode(0o100777), 0o755);
        assert_eq!(set_umask(0o100077), USUAL_UMASK);
        assert_eq!((new_mode(0o666), new_mode(0o4777)), (0o600, 0o4700));
        assert_eq!(set_umask(USUAL_UMASK), 0o077);
    }

    #[test]
    fn times_are_utc_for_posix_programs() {
        // Two hours ahead of UTC: the VFS's 14:00 is POSIX's 12:00.
        const HOUR: u64 = 3_600_000_000_000;
        let offset = 2 * HOUR as i64;
        let file = Stat { modified: 14 * HOUR, ..Default::default() };
        assert_eq!(to_linux(&file, offset).mtime, linux::Timespec { sec: 12 * 3600, nsec: 0 });
        assert_eq!(local_of_utc(12 * HOUR, offset), 14 * HOUR);
        assert_eq!(utc_of_local(local_of_utc(20 * HOUR, -offset), -offset), 20 * HOUR);
        // Unknown stays unknown, and no time set is "now" (0) to the VFS.
        assert_eq!(utc_of_local(0, offset), 0);
        assert_eq!(local_of_utc(0, -offset), 1);
    }
}
