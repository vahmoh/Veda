// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! System calls on paths: opening, metadata, directories, names, links.
//!
//! They do what Linux's do, but for this:
//!
//! * Permission bits, owners and groups are kept, not enforced
//!   ([`crate::vfs`]): anyone who can change a file may change them, to any.
//! * A file made with the usual bits (`0644`, most programs' `0666` less a
//!   `umask` of `022`) counts as one that was given none: if it turns out to
//!   be a program, it can be run. One given bits, then or by `chmod`, goes by
//!   them.
//! * The times a program sets are those of a file's last change
//!   (`utimensat`): no time of its last reading is kept, and a symbolic
//!   link's own times cannot be set (which succeeds, and does nothing).
//! * A symbolic link itself cannot be opened (`O_PATH | O_NOFOLLOW`).
//! * The names of `/dev` that stand for a program's own descriptors
//!   ([`open_special`]) are found as they are, not at the end of a link.

use alloc::string::String;
use alloc::sync::Arc;

use proto::fs::{Attributes, Space, Stat, device, open_flags};

use crate::error::{self, SysResult};
use crate::fd::{self, Description, Object};
use crate::file::{Directory, VfsFile};
use crate::linux::errno::*;
use crate::linux::{self, Statfs, Timespec, access, at, o, utime};
use crate::path::{Base, Ends, Follow, Resolved};
use crate::stream::Stream;
use crate::{time, tty, user, vfs};

/// The VFS flags for POSIX open flags.
fn vfs_flags(flags: u32) -> u32 {
    let mut f = match flags & o::ACCMODE {
        o::WRONLY => open_flags::WRITE,
        o::RDWR => open_flags::READ | open_flags::WRITE,
        _ => open_flags::READ,
    };
    if flags & o::CREAT != 0 {
        f |= open_flags::CREATE;
        if flags & o::EXCL != 0 {
            f |= open_flags::EXCLUSIVE;
        }
    }
    if flags & o::TRUNC != 0 && flags & o::ACCMODE != o::RDONLY {
        f |= open_flags::TRUNCATE;
    }
    if flags & o::APPEND != 0 {
        f |= open_flags::APPEND;
    }
    // A file that must not be there yet is at the end of no link: that one
    // is there is what fails then, whatever it is.
    if flags & o::NOFOLLOW != 0 && f & open_flags::EXCLUSIVE == 0 {
        f |= open_flags::NO_FOLLOW;
    }
    f
}

/// `EINVAL` if `flags` has any but those of `known`.
fn only(flags: u32, known: u32) -> Result<(), isize> {
    if flags & !known == 0 { Ok(()) } else { Err(EINVAL) }
}

/// What the program's name `name` means from the directory `dirfd`.
///
/// # Safety
/// `name` must be the program's string.
unsafe fn named(dirfd: i32, name: usize) -> Result<Resolved, isize> {
    // SAFETY: per the caller.
    vfs::resolve_at(dirfd, unsafe { user::cstr(name)? }, Follow::Climbs)
}

/// As [`named`], for an entry about to be made that is no directory:
/// `EEXIST` for a name only a directory can have (`dir/`, `dir/..`), if one
/// is there.
///
/// # Safety
/// As [`named`].
unsafe fn named_anew(dirfd: i32, name: usize) -> Result<Resolved, isize> {
    // SAFETY: per the caller.
    let r = unsafe { named(dirfd, name)? };
    if r.dir_only() {
        vfs::stat_link(&r.path)?;
        return Err(EEXIST);
    }
    Ok(r)
}

/// What a call is about, as its `dirfd` and its name say.
enum Subject {
    /// What is at a path.
    Path(Resolved),
    /// What is open: `dirfd` itself, if the name is empty
    /// (`AT_EMPTY_PATH`), or what a name of `/dev` stands for
    /// ([`open_special`]).
    Open(Arc<Description>),
}

/// What `dirfd` and the program's name `name` say a call with `flags`
/// (`AT_*`) is about.
///
/// # Safety
/// As [`named`].
unsafe fn subject(dirfd: i32, name: usize, flags: u32) -> Result<Subject, isize> {
    // SAFETY: per the caller.
    let mut name = unsafe { user::cstr(name)? };
    if name.is_empty() && flags & at::EMPTY_PATH != 0 {
        if dirfd != at::FDCWD {
            return fd::get(dirfd).map(Subject::Open);
        }
        name = b".";
    }
    let r = vfs::resolve_at(dirfd, name, Follow::Climbs)?;
    match open_special(&r.path, o::RDONLY) {
        Some(desc) => desc.map(Subject::Open),
        None => Ok(Subject::Path(r)),
    }
}

/// Descriptions for the names of `/dev` that differ between processes:
/// the terminal and the program's own descriptors. A descriptor's name
/// gives that descriptor, but for a memory file, which opens as a new
/// description with the access `flags` asks for, as on Linux (so that a
/// program can make a read-only descriptor of one to hand out).
fn open_special(path: &str, flags: u32) -> Option<Result<Arc<Description>, isize>> {
    let fd_alias = match path {
        "/dev/stdin" => 0,
        "/dev/stdout" => 1,
        "/dev/stderr" => 2,
        "/dev/tty" => {
            let tty = tty::socket_koid();
            let found = fd::snapshot().into_iter().find_map(|(_, d, _)| match &d.object {
                Object::Stream(s) if Some(s.koid) == tty => Some(s.socket.duplicate(None)),
                _ => None,
            });
            return Some(match found {
                Some(Ok(s)) => Ok(Description::new(Object::Stream(Stream::new(s)), o::RDWR)),
                Some(Err(e)) => Err(error::kernel(e)),
                None => Err(ENXIO),
            });
        }
        p => p.strip_prefix("/dev/fd/")?.parse::<i32>().ok()?,
    };
    Some(fd::get(fd_alias).and_then(|desc| match &desc.object {
        Object::Memfd(m) => {
            let writable = flags & o::ACCMODE != o::RDONLY;
            let mode = if writable { o::RDWR } else { o::RDONLY };
            Ok(Description::new(Object::Memfd(m.reopened(writable)?), mode | (flags & o::NONBLOCK)))
        }
        _ => Ok(desc),
    }))
}

/// Opens `r` with POSIX `flags`, a file it makes there getting the bits of
/// `mode` that the `umask` leaves; the description to install.
pub fn open_resolved(mut r: Resolved, flags: u32, mode: u32) -> Result<Arc<Description>, isize> {
    if let Some(special) = open_special(&r.path, flags) {
        return special;
    }
    if flags & o::TMPFILE == o::TMPFILE {
        return Err(EOPNOTSUPP);
    }
    let accmode = flags & o::ACCMODE;
    let create = flags & o::CREAT != 0;
    if create && flags & o::DIRECTORY != 0 {
        return Err(EINVAL);
    }
    if create && r.dir_only() {
        return Err(EISDIR);
    }
    if flags & o::DIRECTORY == 0 && !r.dir_only() {
        match open_file(&mut r.path, vfs_flags(flags), vfs::new_mode(mode)) {
            Ok(file) => return Ok(Description::new(Object::File(file), flags)),
            // A directory can be opened for reading (to list it, to stat
            // it, as a base for *at calls).
            Err(EISDIR) if accmode == o::RDONLY && !create => {}
            Err(e) => return Err(e),
        }
    }
    let follow = flags & o::NOFOLLOW == 0 || r.dir_only();
    let st = vfs::ask(&mut r.path, follow, |c, path| if follow { c.stat(path) } else { c.stat_link(path) })?;
    if !st.is_dir {
        return Err(ENOTDIR);
    }
    if accmode != o::RDONLY {
        return Err(EISDIR);
    }
    Ok(Description::new(Object::Dir(Directory::new(r.path)), flags))
}

/// Opens the file at `path` with the VFS's `flags`; one it makes there gets
/// the bits `mode`. The VFS gives a new file the usual bits, those most
/// programs ask for, whose files take one request.
fn open_file(path: &mut String, flags: u32, mode: u32) -> Result<VfsFile, isize> {
    let mut open = |flags: u32| {
        let follow = flags & (open_flags::NO_FOLLOW | open_flags::EXCLUSIVE) == 0;
        let (channel, st) = vfs::ask(path, follow, |c, path| c.open_file(path, flags))?;
        Ok((VfsFile::opened(channel, path.clone(), &st), st))
    };
    if flags & open_flags::CREATE == 0 || mode == Stat::usual_mode(false, false, false) {
        return open(flags).map(|(file, _)| file);
    }
    // Whether a file is new, and to have the bits, the VFS says only of one
    // that must be.
    let (file, st) = match open((flags | open_flags::EXCLUSIVE) & !open_flags::NO_FOLLOW) {
        Err(EEXIST) if flags & open_flags::EXCLUSIVE == 0 => match open(flags & !open_flags::CREATE) {
            // A symbolic link that leads to a file to be made; or what was
            // there has just gone.
            Err(ENOENT) => open(flags)?,
            there => return there.map(|(file, _)| file),
        },
        made => made?,
    };
    // As [`give_bits`], through the file itself. A device is never made: the
    // VFS opens it, whatever is asked.
    if st.mode != mode && !st.char_device {
        let _ = file.set_attributes(bits(mode));
    }
    Ok(file)
}

pub unsafe fn openat(dirfd: i32, name: usize, flags: u32, mode: u32) -> SysResult {
    // SAFETY: the program passed a string.
    let r = unsafe { named(dirfd, name)? };
    let desc = open_resolved(r, flags, mode)?;
    fd::insert(desc, flags & o::CLOEXEC != 0, 0).map(|n| n as usize)
}

/// What is known of a file: what `stat` says, and when it was made, which
/// `statx` alone does (nanoseconds in UTC; 0: not known).
struct Status {
    stat: linux::Stat,
    made: u64,
}

impl Status {
    fn of(st: &Stat) -> Status {
        let offset = time::utc_offset_ns();
        Status { stat: vfs::to_linux(st, offset), made: vfs::utc_of_local(st.created, offset) }
    }
}

/// What `fstat` says about a description.
fn status(desc: &Description) -> Result<Status, isize> {
    let pseudo = |mode: u32, ino: u64| linux::Stat {
        dev: 0,
        ino,
        nlink: 1,
        mode,
        uid: vfs::UID,
        gid: vfs::UID,
        blksize: 4096,
        ..Default::default()
    };
    let stat = match &desc.object {
        Object::File(f) => return Ok(Status::of(&f.stat()?)),
        Object::Dir(d) => return Ok(Status::of(&vfs::stat(&d.path)?)),
        Object::Memfd(m) => m.stat(),
        Object::Stream(s) if s.is_tty() => pseudo(linux::mode::IFCHR | 0o620, s.koid),
        Object::Stream(s) => pseudo(linux::mode::IFIFO | 0o600, s.koid),
        Object::Inet(s) => pseudo(linux::mode::IFSOCK | 0o777, s.id()),
        Object::Unix(s) => pseudo(linux::mode::IFSOCK | 0o777, s.id()),
        // Linux's anonymous inodes have no type.
        Object::EventFd(_) | Object::TimerFd(_) | Object::Epoll(_) | Object::Pidfd(_) => pseudo(0o600, 0),
        Object::Null | Object::Log(_) => pseudo(linux::mode::IFCHR | 0o666, 0),
    };
    Ok(Status { stat, made: 0 })
}

/// What `newfstatat` and `statx` say of what `dirfd`, the program's name
/// `name` and `flags` name.
///
/// # Safety
/// As [`named`].
unsafe fn status_at(dirfd: i32, name: usize, flags: u32) -> Result<Status, isize> {
    // How the caller wants caches treated (`AT_STATX_*`) changes nothing
    // here, where nothing is cached.
    only(flags, at::EMPTY_PATH | at::SYMLINK_NOFOLLOW | at::NO_AUTOMOUNT | at::STATX_SYNC_TYPE)?;
    // SAFETY: per the caller.
    match unsafe { subject(dirfd, name, flags)? } {
        Subject::Open(desc) => status(&desc),
        Subject::Path(r) => Ok(Status::of(&vfs::stat_resolved(&r, flags & at::SYMLINK_NOFOLLOW == 0)?)),
    }
}

/// `newfstatat` (and `stat`, `lstat`).
pub unsafe fn fstatat(dirfd: i32, name: usize, buf: usize, flags: u32) -> SysResult {
    // SAFETY: the program passed a string.
    let st = unsafe { status_at(dirfd, name, flags)?.stat };
    // SAFETY: the program passed a `struct stat`.
    unsafe { user::write(buf, st)? };
    Ok(0)
}

/// `statx(dirfd, name, flags, mask, buf)`: what `fstatat` says, in
/// `struct statx`, and when the file was made, if that is known. It has all
/// of that, whatever `mask` asks for (as Linux may give more than asked).
pub unsafe fn statx(dirfd: i32, name: usize, flags: u32, mask: u32, buf: usize) -> SysResult {
    use linux_raw_sys::general::{STATX__RESERVED, STATX_BASIC_STATS, STATX_BTIME, statx, statx_timestamp};
    if mask & STATX__RESERVED != 0 {
        return Err(EINVAL);
    }
    // SAFETY: the program passed a string.
    let Status { stat: st, made } = unsafe { status_at(dirfd, name, flags)? };
    let time = |t: Timespec| statx_timestamp { tv_sec: t.sec, tv_nsec: t.nsec as u32, __reserved: 0 };
    // `stat` has it as wide as the architecture does.
    #[allow(clippy::unnecessary_cast)]
    let nlink = st.nlink as u32;
    // SAFETY: `struct statx` is plain integers, for which zero is valid.
    let mut sx: statx = unsafe { core::mem::zeroed() };
    sx.stx_mask = STATX_BASIC_STATS;
    if made != 0 {
        sx.stx_mask |= STATX_BTIME;
        sx.stx_btime = time(Timespec::from_ns(made));
    }
    sx.stx_blksize = st.blksize as u32;
    sx.stx_nlink = nlink;
    sx.stx_uid = st.uid;
    sx.stx_gid = st.gid;
    sx.stx_mode = st.mode as u16;
    sx.stx_ino = st.ino;
    sx.stx_size = st.size as u64;
    sx.stx_blocks = st.blocks as u64;
    sx.stx_atime = time(st.atime);
    sx.stx_ctime = time(st.ctime);
    sx.stx_mtime = time(st.mtime);
    (sx.stx_rdev_major, sx.stx_rdev_minor) = linux::dev_parts(st.rdev);
    (sx.stx_dev_major, sx.stx_dev_minor) = linux::dev_parts(st.dev);
    // SAFETY: the program passed a `struct statx`.
    unsafe { user::write(buf, sx)? };
    Ok(0)
}

pub unsafe fn fstat(fd: i32, buf: usize) -> SysResult {
    let st = status(&*fd::get(fd)?)?.stat;
    // SAFETY: the program passed a `struct stat`.
    unsafe { user::write(buf, st)? };
    Ok(0)
}

/// `faccessat2` (and `access`, `faccessat`): whether the one user may, by
/// the file's permission bits ([`vfs::allows`]), and whether its file system
/// can be written at all.
pub unsafe fn faccessat(dirfd: i32, name: usize, mode: u32, flags: u32) -> SysResult {
    only(mode, access::R_OK | access::W_OK | access::X_OK)?;
    only(flags, at::EACCESS | at::SYMLINK_NOFOLLOW | at::EMPTY_PATH)?;
    // SAFETY: the program passed a string.
    let st = match unsafe { subject(dirfd, name, flags)? } {
        Subject::Path(r) => vfs::stat_resolved(&r, flags & at::SYMLINK_NOFOLLOW == 0)?,
        Subject::Open(desc) => match &desc.object {
            Object::File(f) => f.stat()?,
            Object::Dir(d) => vfs::stat(&d.path)?,
            // A pipe, a socket or the like is the program's own.
            _ => return Ok(0),
        },
    };
    if mode & access::W_OK != 0 && st.read_only {
        return Err(EROFS);
    }
    // A link itself, looked at and not followed, has every bit.
    if st.symlink || vfs::allows(&st, mode) { Ok(0) } else { Err(EACCES) }
}

/// `mkdirat`: as for a file ([`open_file`]), a directory with the usual
/// bits, those most programs ask for, takes one request.
pub unsafe fn mkdirat(dirfd: i32, name: usize, mode: u32) -> SysResult {
    // SAFETY: the program passed a string.
    let mut r = unsafe { named(dirfd, name)? };
    if !r.is_entry() {
        vfs::stat_resolved(&r, true)?;
        return Err(EEXIST);
    }
    vfs::ask(&mut r.path, false, |c, path| c.mkdir(path))?;
    let mode = vfs::new_mode(mode) & 0o1777;
    if mode != Stat::usual_mode(true, false, false) {
        give_bits(&r.path, mode);
    }
    Ok(0)
}

pub unsafe fn unlinkat(dirfd: i32, name: usize, flags: u32) -> SysResult {
    only(flags, at::REMOVEDIR)?;
    let directory = flags & at::REMOVEDIR != 0;
    // SAFETY: the program passed a string.
    let mut r = unsafe { named(dirfd, name)? };
    if !r.is_entry() {
        vfs::stat_resolved(&r, true)?;
        return Err(match r.ends {
            _ if !directory => EISDIR,
            Ends::Dot => EINVAL,
            Ends::DotDot => ENOTEMPTY,
            _ => EBUSY,
        });
    }
    // A link goes itself, whatever it leads to.
    let st = vfs::ask(&mut r.path, false, |c, path| c.stat_link(path))?;
    if st.is_dir && !directory {
        return Err(EISDIR);
    }
    if !st.is_dir && (directory || r.dir_only()) {
        return Err(ENOTDIR);
    }
    vfs::ask(&mut r.path, false, |c, path| c.remove(path))?;
    Ok(0)
}

pub unsafe fn renameat(olddir: i32, old: usize, newdir: i32, new: usize, flags: u32) -> SysResult {
    const NOREPLACE: u32 = linux_raw_sys::general::RENAME_NOREPLACE;
    only(flags, NOREPLACE)?;
    let replace = flags & NOREPLACE == 0;
    // SAFETY: the program passed strings.
    let (mut from, mut to) = unsafe { (named(olddir, old)?, named(newdir, new)?) };
    if !from.is_entry() || (replace && !to.is_entry()) {
        return Err(EBUSY);
    }
    if !to.is_entry() {
        return Err(EEXIST);
    }
    // Only a directory is moved by, or to, a name with a slash after it.
    if (from.dir_only() || to.dir_only()) && !vfs::stat_link(&from.path)?.is_dir {
        return Err(ENOTDIR);
    }
    vfs::ask_of_two(
        &mut from.path,
        &mut to.path,
        |c, from, to| {
            if replace { c.replace(from, to) } else { c.rename(from, to) }
        },
    )?;
    Ok(0)
}

/// `linkat(olddir, old, newdir, new, flags)`: another name for a file, or
/// for a symbolic link itself unless `AT_SYMLINK_FOLLOW` asks for what it
/// leads to. `EPERM` for a directory, as on Linux.
pub unsafe fn linkat(olddir: i32, old: usize, newdir: i32, new: usize, flags: u32) -> SysResult {
    only(flags, at::SYMLINK_FOLLOW | at::EMPTY_PATH)?;
    // The VFS links what is at the path: a link is followed to it here.
    let follow = if flags & at::SYMLINK_FOLLOW != 0 { Follow::All } else { Follow::Climbs };
    // SAFETY: the program passed strings.
    let (mut from, mut to) = unsafe { (vfs::resolve_at(olddir, user::cstr(old)?, follow)?, named_anew(newdir, new)?) };
    if from.dir_only() {
        vfs::stat_resolved(&from, true)?;
        return Err(EPERM);
    }
    match vfs::ask_of_two(&mut from.path, &mut to.path, |c, from, to| c.link(from, to)) {
        Err(EISDIR) => Err(EPERM),
        made => made.map(|()| 0),
    }
}

/// `symlinkat(target, dirfd, name)`: a symbolic link that holds `target`,
/// as it is.
pub unsafe fn symlinkat(target: usize, dirfd: i32, name: usize) -> SysResult {
    // SAFETY: the program passed a string.
    let target = unsafe { user::cstr(target)? };
    if target.is_empty() {
        return Err(ENOENT);
    }
    let target = core::str::from_utf8(target).map_err(|_| EILSEQ)?;
    // SAFETY: the program passed a string.
    let mut r = unsafe { named_anew(dirfd, name)? };
    vfs::ask(&mut r.path, false, |c, path| c.symlink(target.into(), path)).map(|()| 0)
}

/// `readlinkat`: what the symbolic link `name` holds, as much of it as
/// `size` bytes take. `EINVAL` for anything else that is there.
pub unsafe fn readlinkat(dirfd: i32, name: usize, buf: usize, size: usize) -> SysResult {
    // Linux takes the size as an `int`.
    if size as i32 <= 0 {
        return Err(EINVAL);
    }
    // SAFETY: the program passed a string.
    let mut r = unsafe { named(dirfd, name)? };
    if open_special(&r.path, o::RDONLY).is_some() {
        return Err(EINVAL);
    }
    if r.dir_only() {
        vfs::stat_resolved(&r, true)?;
        return Err(EINVAL);
    }
    let target = vfs::ask(&mut r.path, false, |c, path| c.read_link(path))?;
    let n = target.len().min(size as i32 as usize);
    // SAFETY: the program passed `size` bytes.
    unsafe { user::slice_mut(buf, n)? }.copy_from_slice(&target.as_bytes()[..n]);
    Ok(n)
}

pub unsafe fn getcwd(buf: usize, size: usize) -> SysResult {
    let cwd = crate::path::program_path(&vfs::real_cwd());
    if size <= cwd.len() {
        return Err(ERANGE);
    }
    // SAFETY: the program passed `size` bytes.
    let out = unsafe { user::slice_mut(buf, size)? };
    out[..cwd.len()].copy_from_slice(cwd.as_bytes());
    out[cwd.len()] = 0;
    Ok(cwd.len() + 1)
}

pub unsafe fn chdir(name: usize) -> SysResult {
    // SAFETY: the program passed a string.
    let name = unsafe { user::cstr(name)? };
    vfs::set_cwd(vfs::real_directory(vfs::context().base(), name)?);
    Ok(0)
}

pub fn fchdir(fd: i32) -> SysResult {
    let desc = fd::get(fd)?;
    let Object::Dir(d) = &desc.object else { return Err(ENOTDIR) };
    vfs::set_cwd(vfs::real_directory(Base { path: &d.path, real: false }, b".")?);
    Ok(0)
}

pub unsafe fn truncate(name: usize, len: i64) -> SysResult {
    let len = u64::try_from(len).map_err(|_| EINVAL)?;
    // SAFETY: the program passed a string.
    let mut r = unsafe { named(at::FDCWD, name)? };
    if r.dir_only() {
        vfs::stat_resolved(&r, true)?;
        return Err(EISDIR);
    }
    open_file(&mut r.path, open_flags::WRITE, 0)?.truncate(len)?;
    Ok(0)
}

/// What the times a program gives `utimensat` (`times`: none for now) say
/// of the time of a file's last change, as the VFS takes it (0: now);
/// nothing if they leave it as it is. Of the time of its last reading, which
/// is not kept, only that it is one is checked.
fn new_modified(times: Option<[Timespec; 2]>, offset: i64) -> Result<Option<u64>, isize> {
    let Some(times) = times else { return Ok(Some(0)) };
    if times.iter().any(|t| !matches!(t.nsec, 0..1_000_000_000 | utime::NOW | utime::OMIT)) {
        return Err(EINVAL);
    }
    Ok(match times[1].nsec {
        utime::OMIT => None,
        utime::NOW => Some(0),
        // The VFS has no time before 1970: the first it has stands for it.
        _ => Some(vfs::local_of_utc(times[1].to_ns().unwrap_or(0), offset)),
    })
}

/// `utimensat` (and `futimens`, which gives no name).
pub unsafe fn utimensat(dirfd: i32, name: usize, times: usize, flags: u32) -> SysResult {
    only(flags, at::SYMLINK_NOFOLLOW | at::EMPTY_PATH)?;
    // SAFETY: the program passed two timespecs, or none.
    let times: Option<[Timespec; 2]> = if times == 0 { None } else { Some(unsafe { user::read(times)? }) };
    if times.is_some_and(|t| t.iter().all(|t| t.nsec == utime::OMIT)) {
        // Linux looks at nothing then, not even whether the file is there.
        return Ok(0);
    }
    let modified = new_modified(times, time::utc_offset_ns())?;
    let subject = if name == 0 && dirfd != at::FDCWD {
        only(flags, 0)?;
        Subject::Open(fd::get(dirfd)?)
    } else {
        // SAFETY: the program passed a string.
        unsafe { subject(dirfd, name, flags)? }
    };
    match subject {
        Subject::Open(desc) => match (&desc.object, modified) {
            (Object::File(f), Some(m)) => f.set_modified(m)?,
            (Object::Dir(d), Some(m)) => vfs::ask(&mut d.path.clone(), true, |c, path| c.set_modified(path, m))?,
            _ => {}
        },
        Subject::Path(mut r) => {
            let follow = flags & at::SYMLINK_NOFOLLOW == 0;
            // What the request itself would not say: whether the file is
            // there, whether it is the directory it is named as, and
            // whether it is a link, whose own times are not the VFS's to
            // set.
            if (modified.is_none() || !follow || r.dir_only()) && vfs::stat_resolved(&r, follow)?.symlink {
                return Ok(0);
            }
            if let Some(m) = modified {
                vfs::ask(&mut r.path, true, |c, path| c.set_modified(path, m))?;
            }
        }
    }
    Ok(0)
}

/// Changes the permission bits, the owner or the group of what is at
/// `path`: of a symbolic link itself unless `follow`.
fn set_attributes(path: &mut String, follow: bool, changes: Attributes) -> Result<(), isize> {
    vfs::ask(path, follow, |c, path| c.set_attributes(path, follow, changes))
}

/// Gives what a call has just made at `path` the permission bits `mode`. It
/// is made, whatever becomes of them: what cannot be given its bits keeps
/// the usual ones.
pub fn give_bits(path: &str, mode: u32) {
    let _ = set_attributes(&mut path.into(), false, bits(mode));
}

/// Changes the permission bits, the owner or the group of `subject`, as
/// [`set_attributes`]. What is not the VFS's (a pipe, a socket) keeps none:
/// the change succeeds, and is forgotten.
fn change(subject: Subject, follow: bool, changes: Attributes) -> SysResult {
    match subject {
        Subject::Open(desc) => match &desc.object {
            Object::File(f) => f.set_attributes(changes)?,
            Object::Dir(d) => set_attributes(&mut d.path.clone(), true, changes)?,
            _ => {}
        },
        Subject::Path(mut r) => {
            let directory = r.dir_only();
            if directory {
                vfs::stat_resolved(&r, true)?;
            }
            set_attributes(&mut r.path, follow || directory, changes)?;
        }
    }
    Ok(0)
}

/// `fchmodat2` (and `chmod`, `fchmodat`). A symbolic link has no bits of
/// its own to change (`EOPNOTSUPP`), as on Linux.
pub unsafe fn fchmodat(dirfd: i32, name: usize, mode: u32, flags: u32) -> SysResult {
    only(flags, at::SYMLINK_NOFOLLOW | at::EMPTY_PATH)?;
    // SAFETY: the program passed a string.
    let subject = unsafe { subject(dirfd, name, flags)? };
    if flags & at::SYMLINK_NOFOLLOW != 0
        && let Subject::Path(r) = &subject
        && vfs::stat_resolved(r, false)?.symlink
    {
        return Err(EOPNOTSUPP);
    }
    change(subject, true, bits(mode))
}

/// `fchmod`.
pub fn fchmod(fd: i32, mode: u32) -> SysResult {
    change(Subject::Open(fd::get(fd)?), true, bits(mode))
}

/// The change to permission bits `mode`.
fn bits(mode: u32) -> Attributes {
    Attributes { mode: Some(mode & 0o7777), ..Attributes::default() }
}

/// `fchownat` (and `chown`, `lchown`).
pub unsafe fn fchownat(dirfd: i32, name: usize, uid: u32, gid: u32, flags: u32) -> SysResult {
    only(flags, at::SYMLINK_NOFOLLOW | at::EMPTY_PATH)?;
    // SAFETY: the program passed a string.
    let subject = unsafe { subject(dirfd, name, flags)? };
    change(subject, flags & at::SYMLINK_NOFOLLOW == 0, ownership(uid, gid))
}

/// `fchown`.
pub fn fchown(fd: i32, uid: u32, gid: u32) -> SysResult {
    change(Subject::Open(fd::get(fd)?), true, ownership(uid, gid))
}

/// The change to owner `uid` and group `gid`, each left as it is for -1.
fn ownership(uid: u32, gid: u32) -> Attributes {
    let id = |id: u32| (id != u32::MAX).then_some(id);
    Attributes { owner: id(uid), group: id(gid), ..Attributes::default() }
}

/// What `statfs` reports for the file system holding a file whose
/// metadata is `st`, `space` how full it is.
fn statfs_for(st: &Stat, space: Space) -> Statfs {
    const BLOCK: u64 = 4096;
    let blocks = space.total / BLOCK;
    let free = space.total.saturating_sub(space.used) / BLOCK;
    Statfs {
        kind: 0x0102_1994, // TMPFS_MAGIC: a memory file system
        bsize: BLOCK as i64,
        blocks,
        bfree: free,
        bavail: free,
        files: 1 << 20,
        ffree: 1 << 20,
        fsid: [st.device as i32, 0],
        namelen: 255,
        frsize: BLOCK as i64,
        flags: if st.read_only { 1 } else { 0 },
        spare: [0; 4],
    }
}

/// How full the file system holding `path` is.
fn space(path: &str) -> Result<Space, isize> {
    vfs::ask(&mut path.into(), true, |c, path| c.space(path))
}

/// What `statfs` reports for the file system holding `path`.
fn statfs_of(path: &str) -> Result<Statfs, isize> {
    Ok(statfs_for(&vfs::stat(path)?, space(path)?))
}

/// A path on the file system `device` names (`Stat::device`).
fn device_root(device: u64) -> &'static str {
    match device {
        device::SYSTEM => "/system",
        device::DEV => "/dev",
        device::SHM => "/dev/shm",
        device::HOME => "/home",
        _ => "/",
    }
}

pub unsafe fn statfs(name: usize, buf: usize) -> SysResult {
    // SAFETY: the program passed a string.
    let r = unsafe { named(at::FDCWD, name)? };
    let s = statfs_for(&vfs::stat_resolved(&r, true)?, space(&r.path)?);
    // SAFETY: the program passed a `struct statfs`.
    unsafe { user::write(buf, s)? };
    Ok(0)
}

/// `fstatfs`: the file system of what `fd` is. A file's is where it was
/// opened (if it is still there) or the one its metadata names; a pipe's
/// or the terminal's a pipe file system's, a network socket's a socket file
/// system's, a memory file's Linux's for them (tmpfs, as memory), and an
/// eventfd's or epoll instance's that of anonymous inodes, with no space.
pub unsafe fn fstatfs(fd: i32, buf: usize) -> SysResult {
    const PIPEFS_MAGIC: i64 = 0x5049_5045;
    const SOCKFS_MAGIC: i64 = 0x534f_434b;
    const ANON_INODE_FS_MAGIC: i64 = 0x0904_1934;
    const TMPFS_MAGIC: i64 = 0x0102_1994;
    let desc = fd::get(fd)?;
    let s = match &desc.object {
        Object::Dir(d) => statfs_of(&d.path)?,
        Object::File(f) => {
            let st = f.stat()?;
            let room = match f.path().map(space) {
                Some(Ok(room)) => room,
                _ => space(device_root(st.device))?,
            };
            statfs_for(&st, room)
        }
        Object::Stream(_) => {
            Statfs { kind: PIPEFS_MAGIC, bsize: 4096, namelen: 255, frsize: 4096, ..Default::default() }
        }
        Object::Inet(_) | Object::Unix(_) => {
            Statfs { kind: SOCKFS_MAGIC, bsize: 4096, namelen: 255, frsize: 4096, ..Default::default() }
        }
        Object::EventFd(_) | Object::TimerFd(_) | Object::Epoll(_) | Object::Pidfd(_) => {
            Statfs { kind: ANON_INODE_FS_MAGIC, bsize: 4096, namelen: 255, frsize: 4096, ..Default::default() }
        }
        Object::Memfd(_) => Statfs { kind: TMPFS_MAGIC, bsize: 4096, namelen: 255, frsize: 4096, ..Default::default() },
        Object::Null | Object::Log(_) => statfs_of("/dev")?,
    };
    // SAFETY: the program passed a `struct statfs`.
    unsafe { user::write(buf, s)? };
    Ok(0)
}

pub unsafe fn getdents64(fd: i32, buf: usize, len: usize) -> SysResult {
    let desc = fd::get(fd)?;
    let Object::Dir(d) = &desc.object else { return Err(ENOTDIR) };
    // SAFETY: the program passed `len` bytes.
    d.getdents64(unsafe { user::slice_mut(buf, len)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_flags_for_the_vfs() {
        assert_eq!(vfs_flags(o::RDONLY), open_flags::READ);
        assert_eq!(vfs_flags(o::RDONLY | o::TRUNC), open_flags::READ);
        assert_eq!(
            vfs_flags(o::WRONLY | o::CREAT | o::TRUNC),
            open_flags::WRITE | open_flags::CREATE | open_flags::TRUNCATE
        );
        assert_eq!(
            vfs_flags(o::RDWR | o::CREAT | o::EXCL),
            open_flags::READ | open_flags::WRITE | open_flags::CREATE | open_flags::EXCLUSIVE
        );
        assert_eq!(vfs_flags(o::WRONLY | o::APPEND), open_flags::WRITE | open_flags::APPEND);
        assert_eq!(vfs_flags(o::RDONLY | o::APPEND), open_flags::READ | open_flags::APPEND);
        // EXCL without CREAT means nothing.
        assert_eq!(vfs_flags(o::RDONLY | o::EXCL), open_flags::READ);
        // A link met is refused, but a file to be made anew follows none.
        assert_eq!(vfs_flags(o::RDONLY | o::NOFOLLOW), open_flags::READ | open_flags::NO_FOLLOW);
        assert_eq!(
            vfs_flags(o::WRONLY | o::CREAT | o::NOFOLLOW),
            open_flags::WRITE | open_flags::CREATE | open_flags::NO_FOLLOW
        );
        assert_eq!(
            vfs_flags(o::WRONLY | o::CREAT | o::EXCL | o::NOFOLLOW),
            open_flags::WRITE | open_flags::CREATE | open_flags::EXCLUSIVE
        );
    }

    #[test]
    fn times_to_set() {
        const HOUR: i64 = 3_600_000_000_000;
        let t = |sec: i64, nsec: i64| Timespec { sec, nsec };
        // No times are now; the second is the last change's, in local time
        // here.
        assert_eq!(new_modified(None, HOUR), Ok(Some(0)));
        assert_eq!(new_modified(Some([t(5, 6), t(7, 8)]), HOUR), Ok(Some(HOUR as u64 + 7_000_000_008)));
        assert_eq!(new_modified(Some([t(5, 6), t(7, utime::NOW)]), HOUR), Ok(Some(0)));
        assert_eq!(new_modified(Some([t(5, 6), t(7, utime::OMIT)]), HOUR), Ok(None));
        // Before 1970 is the first time there is, which is not now.
        assert_eq!(new_modified(Some([t(0, 0), t(-9, 0)]), 0), Ok(Some(1)));
        // Neither may be no time, whether it is kept or not.
        for bad in [-1, 1_000_000_000, utime::NOW + 1] {
            assert_eq!(new_modified(Some([t(1, bad), t(1, 0)]), 0), Err(EINVAL), "{bad}");
            assert_eq!(new_modified(Some([t(1, 0), t(1, bad)]), 0), Err(EINVAL), "{bad}");
        }
    }

    #[test]
    fn changes_to_owners_and_bits() {
        assert_eq!(ownership(0, 5), Attributes { owner: Some(0), group: Some(5), mode: None });
        assert_eq!(ownership(u32::MAX, 5), Attributes { group: Some(5), ..Attributes::default() });
        assert_eq!(ownership(u32::MAX, u32::MAX), Attributes::default());
        // Only the bits of a mode: `chmod` is often given all `stat` says.
        assert_eq!(bits(0o104755), Attributes { mode: Some(0o4755), ..Attributes::default() });
    }
}
