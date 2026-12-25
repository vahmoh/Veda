// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Veda's file system as a Linux file system in a guest.
//!
//! A Linux guest reaches Veda's files through a connection to the VFS
//! (`proto::fs::vfs`), which only programs written for Veda can use. This
//! crate serves such a connection as a file system that every Linux program
//! can use: [`mount`] mounts it at a directory, and [`Mount::serve`] answers
//! the kernel's requests with calls of the VFS until it is unmounted.
//!
//! It speaks the FUSE kernel protocol on `/dev/fuse` itself, with no C
//! library in between: version 7.45, the structures written out by hand in
//! `wire` from Linux's `fuse.h`. A kernel that speaks an older minor
//! version, down to 7.28, is answered in its own; one older than that is
//! refused ([`Error::Protocol`]).
//!
//! # What is shown of a file
//!
//! What the VFS says of it: what it is, its size, permission bits, owner,
//! group, count of names and times, and a number that identifies it. The
//! table in `attr` has every field. A program changes them as on Linux.
//!
//! - **Owners.** The VFS has one user, whose files are all those that nobody
//!   gave to another. In a guest that user has the number the mount is told
//!   ([`Options::uid`], [`Options::gid`]), which the VFS's stands for, both
//!   ways; any other owner is shown, and kept, as it is. A file that a
//!   program makes is that user's, whoever runs the program: what root makes
//!   in a home stays the user's to work with. To be root's, it is given to
//!   root (`chown`).
//! - **Permissions.** The VFS keeps bits and owners, and stops nobody by
//!   them. The guest's kernel does go by them, as Linux does by any file
//!   system's. No write bits are shown of what cannot be changed: on a
//!   read-only mount, and where the connection may only read.
//! - **Programs.** A file that was given the usual bits (0644), or none, has
//!   those to run it as soon as it is a program, which the VFS reads off its
//!   first bytes: when they are written, the kernel is told to ask for its
//!   mode again.
//!
//! # Symbolic links
//!
//! A symbolic link holds a path, which the guest's kernel follows, in the
//! guest's tree. The mount gives and takes it as it is, whoever made the
//! link: programs that copy links, or compare them, find what was written.
//! So a relative link leads to the same file in Veda and in the guest. An
//! absolute one does too where the mount is at the path its root has in
//! Veda, as homes are mounted: `/home/ada/x` is one file on both sides. One
//! that leads out of the mount leads to what the side that follows it has
//! there (Veda's `/system`, the guest's `/usr`), if anything: never to a
//! file of Veda's that the mount does not show.
//!
//! # What cannot be done
//!
//! It fails with the error a Linux program expects:
//!
//! - Devices, FIFOs and sockets cannot be made (`EPERM`).
//! - No time of access is kept, nor one set for a symbolic link itself:
//!   setting either succeeds, and changes nothing.
//! - `rename` replaces what is at the new name, or with `RENAME_NOREPLACE`
//!   refuses to; `RENAME_EXCHANGE` and `RENAME_WHITEOUT` are `EINVAL`.
//! - Extended attributes, `fallocate`, and `lseek` for holes are `ENOSYS`,
//!   which the kernel remembers. Locks (`fcntl`, `flock`) are kept by the
//!   guest's kernel, among the guest's programs: Veda's programs do not see
//!   them.
//! - A name that is not UTF-8 cannot be made (`EILSEQ`).
//! - `fsync` has the VFS save every change, as it does for Veda's programs.
//!
//! `errno` maps the VFS's errors.
//!
//! # Two kinds of mount
//!
//! [`Options::home`] is for files that Veda's programs change too. The
//! kernel is given a second to go by what it was told of a name or a file,
//! and none to remember that a name is not there; it keeps the pages it
//! read of a file, and drops them when the file's size or time is found
//! changed (`FUSE_AUTO_INVAL_DATA`). What another program changed shows
//! within that second.
//!
//! [`Options::store`] is for files that nothing changes while they are
//! mounted (drivers' libraries and firmware), mounted read-only. The kernel
//! may go by what it was told for an hour, names that are not there and
//! listings included, so a library is looked up once however often it is
//! loaded.
//!
//! # Reading
//!
//! The VFS carries 48 KiB a call. The kernel is told a request may carry
//! 1 MiB (`max_write`, `max_pages`, and the mount option `max_read`), and
//! a request larger than a call is served by several: one trip through the
//! kernel instead of twenty, which is where the time of a small read goes.
//!
//! A store's files are read whole instead. `vfs.read_file` gives a file as
//! memory, which the guest maps and READ replies are taken from. The
//! kernel takes a reply out of pages of the program's own memory, and
//! Veda's memory mapped into a guest's program has none it can hold
//! (Linux maps it as a device's, `VM_PFNMAP`): a reply written straight
//! from the mapping fails with `EFAULT`. So each reply's bytes are copied
//! once into the mount's own buffer and written from there: two copies of
//! what is read, in place of a call of the VFS for every 48 KiB of it. For
//! a file of the system image the mapped memory is the image's own pages,
//! and no memory is taken. For any other file the file system
//! service copies the file into new memory first, so the file is in memory
//! twice while it is mapped; that copy is still faster than the calls it
//! replaces, and happens once per file. A mapping counts against what the
//! guest may map of Veda's memory, so the mount holds at most
//! [`Options::map_budget`] bytes of them, lets go of the least recently
//! read to make room, and lets go of each when its file is closed or has
//! not been read for [`Options::map_idle`]. A file larger than the budget,
//! or one that cannot be had whole, is read a piece at a time like a
//! home's.
//!
//! A home's files are not read whole: a file that changes would be copied
//! again for every read after a change, and all of it for any part.
//!
//! Every open is answered with `FOPEN_KEEP_CACHE`: what the kernel has read
//! it keeps over closing and opening, so a program started twice is read
//! once. No mount uses direct I/O, which would lose the page cache and
//! shared mappings with it.
//!
//! # What is agreed with the kernel
//!
//! Of what the kernel offers in INIT the mount takes:
//!
//! - `FUSE_ASYNC_READ`: reads of a file are sent without waiting for each
//!   other, which costs nothing here.
//! - `FUSE_ATOMIC_O_TRUNC`: `O_TRUNC` comes with OPEN, not as a second
//!   request.
//! - `FUSE_BIG_WRITES`: writes of more than a page. Kernels this recent do
//!   so regardless; the flag is for the oldest.
//! - `FUSE_MAX_PAGES`, with `max_pages` 256: requests of up to 1 MiB.
//! - `FUSE_DO_READDIRPLUS` and `FUSE_READDIRPLUS_AUTO`: a listing of the
//!   VFS's carries every entry's attributes already, so `ls -l` costs no
//!   more calls than `ls`.
//! - `FUSE_PARALLEL_DIROPS`: lookups in one directory do not wait for each
//!   other in the kernel. The mount has no state the kernel's lock would
//!   guard.
//! - `FUSE_AUTO_INVAL_DATA`, on a mount that is not a store.
//!
//! It does not take `FUSE_WRITEBACK_CACHE` (the kernel would keep sizes
//! and times of its own, which other programs' changes contradict),
//! `FUSE_POSIX_LOCKS` and `FUSE_FLOCK_LOCKS` (the VFS's locks are not
//! `fcntl`'s), nor `FUSE_EXPORT_SUPPORT`.
//!
//! The mount is made with `default_permissions`, so the kernel checks the
//! permission bits it is shown, and `allow_other`, so every user of the
//! guest may use it; and with `nosuid` and `nodev`, the VFS having neither.
//!
//! # Limits
//!
//! - One thread serves a mount, a request at a time (`server`). A call of
//!   the VFS that does not return holds up every program that waits for the
//!   mount, for no longer than the call's deadline (`vfs`). INTERRUPT is
//!   answered `ENOSYS`: there is never a request to abandon.
//! - A file removed while open stays readable and writable through what has
//!   it open, as long as the mount holds its descriptor of the VFS's. It
//!   holds 192 at most; with more files open than that on a mount that
//!   reads in pieces, a file whose descriptor was given up and whose last
//!   name is then removed answers `ESTALE`.
//! - `O_APPEND` is the kernel's: writes are put at the end it knows, so two
//!   programs of the guest append in turn, but a program of Veda's that
//!   appends at the same moment may be written over.
//! - A file mapped shared and writable reaches the VFS when the kernel
//!   writes its pages back, not when they are changed.
//! - What a program of Veda's changes shows after the mount's timeouts, not
//!   at once; on a store, not at all while it is mounted.
//! - The VFS's numbers identify a file within one of its file systems. A
//!   mount whose root is the VFS's own `/` shows the same inode number for
//!   two files of different ones.

use std::ffi::CString;
use std::fmt;
use std::io::IoSlice;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::Instant;

use ipc::IpcError;
use proto::fs::FsError;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::mount::{MountFlags, UnmountFlags};

mod attr;
mod dir;
mod errno;
mod lru;
mod nodes;
mod options;
mod request;
mod server;
mod vfs;
mod wire;

pub use options::{Options, Unusable};

use errno::Failure;
use server::{Body, Reply, Server};
use vfs::{Remote, Vfs};

/// Why a mount was not made, or ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The options do not hold together.
    Options(Unusable),
    /// The VFS does not show the mount's root as a directory.
    Root(FsError),
    /// The FUSE device could not be opened, read or written: the guest's
    /// kernel has no FUSE, or `/dev/fuse` is not there.
    Device(Errno),
    /// `mount(2)` failed.
    Mount(Errno),
    /// The guest's kernel speaks a FUSE protocol too old for the mount:
    /// the version it said.
    Protocol { major: u32, minor: u32 },
    /// The VFS is gone.
    Vfs(IpcError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Options(unusable) => write!(f, "{unusable}"),
            Error::Root(e) => write!(f, "the mount's root is no directory of the VFS's ({e:?})"),
            Error::Device(e) => write!(f, "the FUSE device failed: {e}"),
            Error::Mount(e) => write!(f, "mounting failed: {e}"),
            Error::Protocol { major, minor } => {
                write!(f, "the kernel speaks FUSE {major}.{minor}, older than {}.{}", wire::MAJOR, wire::MINOR_LEAST)
            }
            Error::Vfs(e) => write!(f, "the VFS is gone: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// A mounted file system, to be served.
pub struct Mount {
    session: Session<Remote>,
}

/// Mounts what `vfs` shows below [`Options::root`] at the directory `at`.
///
/// The connection is the mount's from here on, and what it may reach and
/// change decides what the guest may. The calling program has to be root
/// in the guest. Nothing is served until [`Mount::serve`] is called: a
/// program that touches the mount before then waits.
pub fn mount(vfs: proto::fs::vfs::Client, at: &Path, options: Options) -> Result<Mount, Error> {
    options.check().map_err(Error::Options)?;
    let read_only = options.read_only;
    let source = format!("veda:{}", options.root);
    let server = Server::new(Remote::new(vfs), options, 0).map_err(|failure| match failure {
        Failure::Fs(e) => Error::Root(e),
        Failure::Ipc(e) => Error::Vfs(e),
        Failure::Map => Error::Root(FsError::Io),
    })?;
    Ok(Mount { session: Session::attach(server, at, &source, read_only)? })
}

impl Mount {
    /// Serves the mount, on the calling thread, until it is unmounted
    /// (`Ok`) or cannot go on. Either way the mount is gone when this
    /// returns: what still has a file of it open is told `ENOTCONN`.
    pub fn serve(mut self) -> Result<(), Error> {
        self.session.serve()
    }
}

/// A mount is made on one thread and may be served on another.
const _: fn() = || {
    fn sendable<T: Send>() {}
    sendable::<Mount>();
};

/// A mount in the kernel, and what serves it.
struct Session<V: Vfs> {
    /// The FUSE device: this mount's connection to the kernel.
    device: OwnedFd,
    at: PathBuf,
    server: Server<V>,
    /// The kernel said the mount is gone.
    unmounted: bool,
}

impl<V: Vfs> Session<V> {
    /// Mounts what `server` serves at the directory `at`, shown to the
    /// guest as mounted from `source`.
    fn attach(server: Server<V>, at: &Path, source: &str, read_only: bool) -> Result<Session<V>, Error> {
        let device =
            rustix::fs::open("/dev/fuse", OFlags::RDWR | OFlags::CLOEXEC, Mode::empty()).map_err(Error::Device)?;
        // The root is a directory (`rootmode`, in octal), the mount root's
        // (`user_id`, `group_id`), for every user (`allow_other`), with the
        // kernel checking the permission bits it is shown
        // (`default_permissions`).
        let data = format!(
            "fd={},rootmode=40000,user_id=0,group_id=0,allow_other,default_permissions,max_read={}",
            device.as_raw_fd(),
            wire::MAX_TRANSFER
        );
        let data = CString::new(data).map_err(|_| Error::Mount(Errno::INVAL))?;
        let mut flags = MountFlags::NOSUID | MountFlags::NODEV;
        if read_only {
            flags |= MountFlags::RDONLY;
        }
        rustix::mount::mount(source, at, "fuse.veda", flags, data.as_c_str()).map_err(Error::Mount)?;
        Ok(Session { device, at: at.to_path_buf(), server, unmounted: false })
    }

    /// Reads requests and writes their replies until the mount is gone
    /// (`Ok`) or cannot go on.
    fn serve(&mut self) -> Result<(), Error> {
        let mut buffer = vec![0u8; wire::REQUEST_BUFFER];
        // Where a reply's bytes that are Veda's memory, mapped, are copied
        // for the kernel to take (see the crate's documentation).
        let mut carried: Vec<u8> = Vec::new();
        let started = Instant::now();
        let now = || u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        loop {
            // While whole files are held, a request is waited for only
            // until the first of them has been idle long enough to go.
            if let Some(due) = self.server.next_expiry() {
                let at = now();
                if due < at {
                    self.server.expire(at);
                    continue;
                }
                let wait = due - at + 1_000_000;
                let timeout =
                    Timespec { tv_sec: (wait / 1_000_000_000) as i64, tv_nsec: (wait % 1_000_000_000) as i64 };
                let mut fds = [PollFd::new(&self.device, PollFlags::IN)];
                match poll(&mut fds, Some(&timeout)) {
                    Ok(0) | Err(Errno::INTR) => continue,
                    Ok(_) => {}
                    Err(e) => return Err(Error::Device(e)),
                }
            }
            let len = match rustix::io::read(&self.device, buffer.as_mut_slice()) {
                Ok(len) => len,
                // A request that was abandoned before it was read.
                Err(Errno::INTR | Errno::AGAIN | Errno::NOENT) => continue,
                Err(Errno::NODEV) => {
                    self.unmounted = true;
                    return Ok(());
                }
                Err(e) => return Err(Error::Device(e)),
            };
            let request = buffer.get(..len).unwrap_or(&[]);
            if let Some(reply) = self.server.handle(request, now()) {
                let Reply { unique, error, body, undo, notify } = reply;
                let sent = match &body {
                    Body::Borrowed(bytes) => {
                        carried.clear();
                        carried.extend_from_slice(bytes);
                        send(&self.device, unique, error, &carried)
                    }
                    Body::Owned(bytes) => send(&self.device, unique, error, bytes),
                };
                drop(body);
                match sent {
                    Ok(()) => {
                        if let Some(node) = notify {
                            // The kernel may not have the node any more.
                            let _ = rustix::io::write(&self.device, &wire::invalidate_attributes(node));
                        }
                    }
                    Err(e) => {
                        self.server.unsent(undo);
                        match e {
                            // The program that asked was interrupted, and
                            // the kernel waits for no reply.
                            Errno::NOENT | Errno::INTR => {}
                            Errno::NODEV => {
                                self.unmounted = true;
                                return Ok(());
                            }
                            // The kernel did not take the reply. It may
                            // still wait for one, or have given the request
                            // up as it refused the reply, and then knows
                            // of none to answer.
                            _ => match send(&self.device, unique, errno::code(Errno::IO), &[]) {
                                Ok(()) | Err(Errno::NOENT | Errno::INTR) => {}
                                Err(Errno::NODEV) => {
                                    self.unmounted = true;
                                    return Ok(());
                                }
                                Err(e) => return Err(Error::Device(e)),
                            },
                        }
                    }
                }
            }
            if let Some((major, minor)) = self.server.refused() {
                return Err(Error::Protocol { major, minor });
            }
            if let Some(e) = self.server.lost() {
                return Err(Error::Vfs(e));
            }
            if self.server.ended() {
                return Ok(());
            }
        }
    }
}

/// Writes a reply to the device: the header and the body in one write, as
/// the kernel takes a reply.
fn send(device: &OwnedFd, unique: u64, error: i32, body: &[u8]) -> Result<(), Errno> {
    let header = wire::out_header(wire::OUT_HEADER + body.len(), error, unique);
    let written = rustix::io::writev(device, &[IoSlice::new(&header), IoSlice::new(body)])?;
    if written == header.len() + body.len() { Ok(()) } else { Err(Errno::IO) }
}

impl<V: Vfs> Drop for Session<V> {
    /// Takes the mount out of the guest's tree. What has files of it open
    /// keeps the kernel's side of it until they are closed, and is told
    /// `ENOTCONN` once the device is closed, which follows.
    fn drop(&mut self) {
        if !self.unmounted {
            let _ = rustix::mount::unmount(&self.at, UnmountFlags::DETACH);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File, OpenOptions};
    use std::io::ErrorKind;
    use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
    use std::process::Command;

    use super::*;
    use crate::server::tests::Fake;

    /// A mount of a VFS in memory at a directory of this machine, served on
    /// a thread of its own.
    struct Served {
        at: PathBuf,
        thread: std::thread::JoinHandle<Result<(), Error>>,
    }

    impl Served {
        fn new(name: &str, fake: Fake, options: Options) -> Served {
            let at = std::env::temp_dir().join(format!("guest-files-{}-{name}", std::process::id()));
            fs::create_dir(&at).unwrap();
            let read_only = options.read_only;
            let server = Server::new(fake, options, 0).unwrap();
            let mut session = Session::attach(server, &at, "veda:test", read_only).unwrap();
            Served { at, thread: std::thread::spawn(move || session.serve()) }
        }

        /// Runs the guest's own test program against the mount, if
        /// `FILESTEST` says where it is.
        fn filestest(&self, arguments: &[&str]) {
            let Some(program) = std::env::var_os("FILESTEST") else { return };
            let output = Command::new(program).arg(&self.at).args(arguments).output().unwrap();
            let said = String::from_utf8_lossy(&output.stdout);
            print!("{said}");
            assert!(said.ends_with("filestest: PASS\n"));
        }

        /// Unmounts, which ends the serving.
        fn unmount(self) {
            rustix::mount::unmount(&self.at, UnmountFlags::empty()).unwrap();
            assert_eq!(self.thread.join().unwrap(), Ok(()));
            fs::remove_dir(&self.at).unwrap();
        }
    }

    /// A VFS with a library, a directory of many files, and little else.
    fn fake() -> (Fake, Vec<u8>) {
        let mut library: Vec<u8> = (0..3_000_017u32).map(|i| (i % 241) as u8).collect();
        library[..4].copy_from_slice(b"\x7fELF");
        let mut fake = Fake::new();
        fake.put("/lib", None);
        fake.put("/lib/libcuda.so", Some(&library));
        fake.put("/lib/notes.txt", Some(b"some notes\n"));
        fake.put("/many", None);
        for i in 0..500 {
            fake.put(&format!("/many/file-{i:03}"), Some(b"x"));
        }
        (fake, library)
    }

    /// The whole of it, against Linux itself: a mount is made and served,
    /// and used through the kernel as programs use it. Mounting takes the
    /// right to: run it as root, or in a user namespace
    /// (`unshare -Urm cargo test ... -- --ignored`). With `FILESTEST` set
    /// to the path of the guest's `filestest`, that is run against the
    /// mounts too.
    #[test]
    #[ignore = "mounts a file system: run it as root, or under `unshare -Urm`"]
    fn linux_itself_is_served() {
        // New files get the usual bits, and so do the test program's.
        rustix::process::umask(Mode::from_raw_mode(0o022));
        // A store: read-only, files read whole, and let go of when idle.
        let (mut vfs, library) = fake();
        vfs.read_only = true;
        let idle = std::time::Duration::from_millis(50);
        let store = Served::new("store", vfs, Options { map_idle: idle, ..Options::store("/") });
        let path = store.at.join("lib/libcuda.so");
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!((metadata.len(), metadata.mode(), metadata.uid(), metadata.nlink()), (3_000_017, 0o100555, 0, 1));
        assert!(fs::read(&path).unwrap() == library);
        let file = File::open(&path).unwrap();
        let mut piece = [0u8; 5000];
        let read = file.read_at(&mut piece, 2_999_000).unwrap();
        assert_eq!(piece[..read], library[2_999_000..]);
        assert_eq!(fs::metadata(store.at.join("lib")).unwrap().mode(), 0o040555);
        let mut names: Vec<_> = fs::read_dir(store.at.join("many")).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!((names.len(), names[0].to_str(), names[499].to_str()), (500, Some("file-000"), Some("file-499")));
        for path in ["nothing", "lib/nothing", "many/file-500"] {
            assert_eq!(fs::metadata(store.at.join(path)).unwrap_err().kind(), ErrorKind::NotFound);
        }
        assert_eq!(File::create(store.at.join("new")).unwrap_err().kind(), ErrorKind::ReadOnlyFilesystem);
        let space = rustix::fs::statvfs(&store.at).unwrap();
        assert_eq!((space.f_blocks, space.f_bsize, space.f_namemax), (262_144, 4096, 255));
        std::thread::sleep(4 * idle);
        assert_eq!(fs::read(store.at.join("lib/notes.txt")).unwrap(), b"some notes\n");
        store.filestest(&["lib/libcuda.so", "3000017"]);
        drop(file);
        store.unmount();

        // A home: files read in pieces, and changed.
        let (vfs, library) = fake();
        let home = Served::new("home", vfs, Options::home("/", 0, 0));
        assert!(fs::read(home.at.join("lib/libcuda.so")).unwrap() == library);
        let path = home.at.join("many/new.bin");
        let data: Vec<u8> = (0..1_200_011u32).map(|i| (i % 239) as u8).collect();
        fs::write(&path, &data).unwrap();
        assert!(fs::read(&path).unwrap() == data);
        assert_eq!(fs::read_dir(home.at.join("many")).unwrap().count(), 501);
        let moved = home.at.join("lib/moved.bin");
        fs::rename(&path, &moved).unwrap();
        let file = OpenOptions::new().read(true).write(true).open(&moved).unwrap();
        fs::remove_file(&moved).unwrap();
        file.write_all_at(b"after", 1_200_011).unwrap();
        let mut end = [0u8; 6];
        file.read_exact_at(&mut end, 1_200_010).unwrap();
        assert_eq!((&end[1..], file.metadata().unwrap().nlink()), (&b"after"[..], 0));
        drop(file);
        // A script is a program once it starts like one, and has the mode
        // it is given.
        let script = home.at.join("run.sh");
        fs::write(&script, b"#!/bin/sh\n").unwrap();
        assert_eq!(fs::metadata(&script).unwrap().mode(), 0o100755);
        fs::set_permissions(&script, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::metadata(&script).unwrap().mode(), 0o100600);
        // Links, which the kernel follows; and two names of one file, which
        // are one file to it at once, not after a while.
        let link = home.at.join("link");
        std::os::unix::fs::symlink("lib/notes.txt", &link).unwrap();
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("lib/notes.txt"));
        assert_eq!(fs::read(&link).unwrap(), b"some notes\n");
        assert_eq!(fs::symlink_metadata(&link).unwrap().mode(), 0o120777);
        let other = home.at.join("lib/other.sh");
        fs::hard_link(&script, &other).unwrap();
        fs::write(&script, b"#!/bin/true\n").unwrap();
        let (one, two) = (fs::metadata(&script).unwrap(), fs::metadata(&other).unwrap());
        assert_eq!((one.ino(), one.nlink(), one.len()), (two.ino(), 2, 12));
        assert_eq!((two.nlink(), two.len()), (2, 12));
        assert_eq!(fs::read(&other).unwrap(), b"#!/bin/true\n");
        for path in [&script, &link, &other] {
            fs::remove_file(path).unwrap();
        }
        assert_eq!(fs::read(home.at.join("lib/notes.txt")).unwrap(), b"some notes\n");
        home.filestest(&["lib/libcuda.so", "3000017", "writable"]);
        home.unmount();
    }
}
