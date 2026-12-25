// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The structures and numbers of the FUSE kernel protocol, as Linux's
//! `include/uapi/linux/fuse.h` lays them out.
//!
//! The layouts are those of protocol 7.45, taken from the header of Linux
//! 7.0 (`/usr/include/linux/fuse.h` of the machine this was written on; the
//! guest's Linux 7.2 was not unpacked then). A kernel that speaks an older
//! minor, down to 7.28, is answered with its own: every structure here has
//! had its layout since then, the newer fields being what older kernels
//! send, and read, as padding.
//!
//! Nothing is read by casting memory. A request is read a field at a time
//! with [`Reader`], which gives nothing past the end of the bytes it has,
//! and a reply is written a field at a time with [`Writer`]. The fields are
//! in the processor's byte order, as the kernel writes them.

use core::time::Duration;

/// The protocol's major version.
pub const MAJOR: u32 = 7;
/// The minor version these structures are of.
pub const MINOR: u32 = 45;
/// The oldest minor version a kernel may speak: the one that brought
/// `max_pages`, which the mount's requests of up to [`MAX_TRANSFER`] bytes
/// depend on.
pub const MINOR_LEAST: u32 = 28;

/// The node id of the mount's root directory.
pub const ROOT: u64 = 1;

/// The most file bytes one READ or WRITE request carries, which the mount
/// tells the kernel (`max_write`, `max_pages`, and the mount option
/// `max_read`): 256 pages, the kernel's own default limit.
pub const MAX_TRANSFER: u32 = 1 << 20;
/// [`MAX_TRANSFER`] in pages.
pub const MAX_PAGES: u16 = (MAX_TRANSFER / 4096) as u16;
/// The buffer a request is read into: the largest WRITE with its headers
/// fits, as the kernel demands of every read of the device.
pub const REQUEST_BUFFER: usize = MAX_TRANSFER as usize + 4096;

/// The requests' numbers (`enum fuse_opcode`).
pub mod opcode {
    pub const LOOKUP: u32 = 1;
    pub const FORGET: u32 = 2;
    pub const GETATTR: u32 = 3;
    pub const SETATTR: u32 = 4;
    pub const READLINK: u32 = 5;
    pub const SYMLINK: u32 = 6;
    pub const MKNOD: u32 = 8;
    pub const MKDIR: u32 = 9;
    pub const UNLINK: u32 = 10;
    pub const RMDIR: u32 = 11;
    pub const RENAME: u32 = 12;
    pub const LINK: u32 = 13;
    pub const OPEN: u32 = 14;
    pub const READ: u32 = 15;
    pub const WRITE: u32 = 16;
    pub const STATFS: u32 = 17;
    pub const RELEASE: u32 = 18;
    pub const FSYNC: u32 = 20;
    pub const FLUSH: u32 = 25;
    pub const INIT: u32 = 26;
    pub const OPENDIR: u32 = 27;
    pub const READDIR: u32 = 28;
    pub const RELEASEDIR: u32 = 29;
    pub const FSYNCDIR: u32 = 30;
    pub const ACCESS: u32 = 34;
    pub const CREATE: u32 = 35;
    pub const INTERRUPT: u32 = 36;
    pub const DESTROY: u32 = 38;
    pub const IOCTL: u32 = 39;
    pub const BATCH_FORGET: u32 = 42;
    pub const READDIRPLUS: u32 = 44;
    pub const RENAME2: u32 = 45;
    pub const SYNCFS: u32 = 50;
}

/// The flags of INIT (`FUSE_ASYNC_READ` and the rest): what the kernel
/// offers, and of that what the mount takes.
pub mod init {
    /// Reads of a file are sent without waiting for one another.
    pub const ASYNC_READ: u64 = 1 << 0;
    /// OPEN takes `O_TRUNC` itself; the kernel sends no SETATTR for it.
    pub const ATOMIC_O_TRUNC: u64 = 1 << 3;
    /// Writes of more than a page: what every kernel this old does anyway.
    pub const BIG_WRITES: u64 = 1 << 5;
    /// The kernel drops a file's cached pages when its size or its
    /// modification time is not what it had.
    pub const AUTO_INVAL_DATA: u64 = 1 << 12;
    /// The kernel may ask for a listing with attributes (READDIRPLUS).
    pub const DO_READDIRPLUS: u64 = 1 << 13;
    /// And decides itself, listing by listing, whether to.
    pub const READDIRPLUS_AUTO: u64 = 1 << 14;
    /// Lookups and listings of one directory are sent side by side.
    pub const PARALLEL_DIROPS: u64 = 1 << 18;
    /// `max_pages` of the reply counts.
    pub const MAX_PAGES: u64 = 1 << 22;
}

/// The flags OPEN and OPENDIR answer with (`FOPEN_*`).
pub mod opened {
    /// The file's cached pages stay through this open.
    pub const KEEP_CACHE: u32 = 1 << 1;
    /// The kernel may cache the directory's listing.
    pub const CACHE_DIR: u32 = 1 << 3;
}

/// What a SETATTR changes (`FATTR_*`).
pub mod set {
    pub const MODE: u32 = 1 << 0;
    pub const UID: u32 = 1 << 1;
    pub const GID: u32 = 1 << 2;
    pub const SIZE: u32 = 1 << 3;
    pub const MTIME: u32 = 1 << 5;
    pub const MTIME_NOW: u32 = 1 << 8;
}

/// The flags of RENAME2, `renameat2`'s.
pub mod rename {
    pub const NOREPLACE: u32 = 1;
}

/// The bits of a file's mode that say what it is (`S_IFMT` and its
/// values), and the directory entry types made of them.
pub mod kind {
    pub const MASK: u32 = 0o170000;
    pub const SOCKET: u32 = 0o140000;
    pub const LINK: u32 = 0o120000;
    pub const REGULAR: u32 = 0o100000;
    pub const DIRECTORY: u32 = 0o040000;
    pub const CHARACTER: u32 = 0o020000;

    /// The `d_type` of a directory entry whose mode is `mode`.
    pub const fn entry(mode: u32) -> u32 {
        (mode & MASK) >> 12
    }
}

/// `open(2)`'s flags that the mount looks at; the same on AMD64 and ARM64.
pub mod open {
    pub const ACCESS_MODE: u32 = 0o3;
    pub const EXCLUSIVE: u32 = 0o200;
    pub const TRUNCATE: u32 = 0o1000;
}

/// `access(2)`'s mask.
pub mod access {
    pub const EXECUTE: u32 = 1;
    pub const WRITE: u32 = 2;
}

/// The notification that tells the kernel a node's cached state is stale
/// (`FUSE_NOTIFY_INVAL_INODE`).
pub const NOTIFY_INVAL_INODE: i32 = 2;

/// Reads the fields of a request, in order, from its bytes: nothing past
/// their end.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    /// A reader at the start of `bytes`.
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { rest: bytes }
    }

    /// The next `len` bytes; `None` if fewer are left.
    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.rest.split_at_checked(len)?;
        self.rest = rest;
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    /// The next field of 16 bits.
    pub fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_ne_bytes)
    }

    /// The next field of 32 bits.
    pub fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_ne_bytes)
    }

    /// The next field of 64 bits.
    pub fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_ne_bytes)
    }

    /// The next name: the bytes before the next NUL, which is passed over.
    /// `None` if no NUL is left.
    pub fn name(&mut self) -> Option<&'a [u8]> {
        let end = self.rest.iter().position(|b| *b == 0)?;
        let name = self.take(end)?;
        self.take(1)?;
        Some(name)
    }

    /// How many bytes are left.
    pub fn remaining(&self) -> usize {
        self.rest.len()
    }
}

/// Writes the fields of a reply, in order.
#[derive(Debug, Default)]
pub struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    /// A reply with room for `capacity` bytes.
    pub fn with_capacity(capacity: usize) -> Writer {
        Writer { bytes: Vec::with_capacity(capacity) }
    }

    pub fn u16(&mut self, v: u16) {
        self.bytes.extend_from_slice(&v.to_ne_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.bytes.extend_from_slice(&v.to_ne_bytes());
    }

    pub fn u64(&mut self, v: u64) {
        self.bytes.extend_from_slice(&v.to_ne_bytes());
    }

    /// `count` bytes of zeros: padding, and fields left unused.
    pub fn zeros(&mut self, count: usize) {
        self.bytes.resize(self.bytes.len() + count, 0);
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// The bytes written so far.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// The reply.
    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// What starts every request (`struct fuse_in_header`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InHeader {
    /// The request's length, this header included.
    pub len: u32,
    pub opcode: u32,
    /// What the reply names the request by.
    pub unique: u64,
    /// The node the request is about.
    pub nodeid: u64,
    pub uid: u32,
    pub gid: u32,
    pub pid: u32,
    /// The length of what follows the request's own body, in units of
    /// eight bytes (security contexts and the like, which the mount does
    /// not ask for).
    pub total_extlen: u16,
}

impl InHeader {
    #[cfg(test)]
    pub const SIZE: usize = 40;

    pub fn read(r: &mut Reader<'_>) -> Option<InHeader> {
        let header = InHeader {
            len: r.u32()?,
            opcode: r.u32()?,
            unique: r.u64()?,
            nodeid: r.u64()?,
            uid: r.u32()?,
            gid: r.u32()?,
            pid: r.u32()?,
            total_extlen: r.u16()?,
        };
        r.u16()?;
        Some(header)
    }
}

/// What starts every reply (`struct fuse_out_header`): `len` bytes in all,
/// answering request `unique` with `error` (0, or an errno negated). A
/// notification has no request (`unique` 0) and its code in `error`.
pub fn out_header(len: usize, error: i32, unique: u64) -> [u8; OUT_HEADER] {
    let mut header = [0; OUT_HEADER];
    let fields = (len as u32).to_ne_bytes().into_iter().chain(error.to_ne_bytes()).chain(unique.to_ne_bytes());
    for (byte, field) in header.iter_mut().zip(fields) {
        *byte = field;
    }
    header
}

/// The size of a reply's header.
pub const OUT_HEADER: usize = 16;

/// A file's attributes (`struct fuse_attr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Attr {
    pub ino: u64,
    pub size: u64,
    pub blocks: u64,
    /// Seconds since 1970 in UTC, and the nanoseconds beyond them.
    pub atime: (u64, u32),
    pub mtime: (u64, u32),
    pub ctime: (u64, u32),
    pub mode: u32,
    pub nlink: u32,
    pub uid: u32,
    pub gid: u32,
    pub rdev: u32,
    pub blksize: u32,
}

impl Attr {
    pub const SIZE: usize = 88;

    pub fn write(&self, w: &mut Writer) {
        w.u64(self.ino);
        w.u64(self.size);
        w.u64(self.blocks);
        w.u64(self.atime.0);
        w.u64(self.mtime.0);
        w.u64(self.ctime.0);
        w.u32(self.atime.1);
        w.u32(self.mtime.1);
        w.u32(self.ctime.1);
        w.u32(self.mode);
        w.u32(self.nlink);
        w.u32(self.uid);
        w.u32(self.gid);
        w.u32(self.rdev);
        w.u32(self.blksize);
        // `flags`: the node is no submount, and has no DAX.
        w.u32(0);
    }
}

/// What LOOKUP, MKDIR, MKNOD, SYMLINK, LINK and CREATE answer with, and
/// each entry of a READDIRPLUS (`struct fuse_entry_out`): a node, and how
/// long the kernel may go by its name and by its attributes. Node 0 is no
/// node: the name is not there, which the kernel may remember for
/// `entry_valid` too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EntryOut {
    pub nodeid: u64,
    pub entry_valid: Duration,
    pub attr_valid: Duration,
    pub attr: Attr,
}

impl EntryOut {
    pub const SIZE: usize = 40 + Attr::SIZE;

    pub fn write(&self, w: &mut Writer) {
        w.u64(self.nodeid);
        // `generation`: node ids are never given twice, so one generation
        // does for all.
        w.u64(0);
        w.u64(self.entry_valid.as_secs());
        w.u64(self.attr_valid.as_secs());
        w.u32(self.entry_valid.subsec_nanos());
        w.u32(self.attr_valid.subsec_nanos());
        self.attr.write(w);
    }
}

/// What GETATTR and SETATTR answer with (`struct fuse_attr_out`).
pub fn attr_out(w: &mut Writer, valid: Duration, attr: &Attr) {
    w.u64(valid.as_secs());
    w.u32(valid.subsec_nanos());
    w.u32(0);
    attr.write(w);
}

/// The size of [`attr_out`]'s reply.
pub const ATTR_OUT: usize = 16 + Attr::SIZE;

/// What OPEN and OPENDIR answer with, and CREATE after its entry (`struct
/// fuse_open_out`): the handle, and the `FOPEN_*` flags ([`opened`]).
pub fn open_out(w: &mut Writer, fh: u64, flags: u32) {
    w.u64(fh);
    w.u32(flags);
    // `backing_id`: no file of the guest's stands behind this one.
    w.u32(0);
}

/// The size of [`open_out`]'s reply.
pub const OPEN_OUT: usize = 16;

/// What WRITE answers with (`struct fuse_write_out`): the bytes written.
pub fn write_out(w: &mut Writer, size: u32) {
    w.u32(size);
    w.u32(0);
}

/// What STATFS answers with (`struct fuse_statfs_out`, a `struct
/// fuse_kstatfs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Statfs {
    pub blocks: u64,
    pub bfree: u64,
    pub bavail: u64,
    pub files: u64,
    pub ffree: u64,
    pub bsize: u32,
    pub namelen: u32,
    pub frsize: u32,
}

impl Statfs {
    pub const SIZE: usize = 80;

    pub fn write(&self, w: &mut Writer) {
        w.u64(self.blocks);
        w.u64(self.bfree);
        w.u64(self.bavail);
        w.u64(self.files);
        w.u64(self.ffree);
        w.u32(self.bsize);
        w.u32(self.namelen);
        w.u32(self.frsize);
        // `padding` and `spare`.
        w.zeros(4 + 6 * 4);
    }
}

/// What INIT is asked with (`struct fuse_init_in`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InitIn {
    pub major: u32,
    pub minor: u32,
    pub max_readahead: u32,
    /// The kernel's offers ([`init`]): `flags`, and above them `flags2`.
    pub flags: u64,
}

impl InitIn {
    /// A kernel older than 7.36 sends the first four fields alone.
    pub fn read(r: &mut Reader<'_>) -> Option<InitIn> {
        let (major, minor, max_readahead, flags) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
        let flags2 = r.u32().unwrap_or(0);
        Some(InitIn { major, minor, max_readahead, flags: flags as u64 | (flags2 as u64) << 32 })
    }
}

/// What INIT answers with (`struct fuse_init_out`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InitOut {
    pub major: u32,
    pub minor: u32,
    pub max_readahead: u32,
    /// What the mount takes of the kernel's offers ([`init`]); none of
    /// `flags2`'s.
    pub flags: u64,
    pub max_write: u32,
    /// The granularity of times, in nanoseconds.
    pub time_gran: u32,
    pub max_pages: u16,
}

impl InitOut {
    pub const SIZE: usize = 64;

    pub fn write(&self, w: &mut Writer) {
        w.u32(self.major);
        w.u32(self.minor);
        w.u32(self.max_readahead);
        w.u32(self.flags as u32);
        // `max_background` and `congestion_threshold`: the kernel's own.
        w.u16(0);
        w.u16(0);
        w.u32(self.max_write);
        w.u32(self.time_gran);
        w.u16(self.max_pages);
        // `map_alignment`.
        w.u16(0);
        w.u32((self.flags >> 32) as u32);
        // `max_stack_depth`, `request_timeout` and what is unused.
        w.zeros(4 + 2 + 11 * 2);
    }
}

/// What SETATTR is asked with (`struct fuse_setattr_in`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SetattrIn {
    /// Which of the fields count ([`set`]).
    pub valid: u32,
    pub size: u64,
    pub mtime: (u64, u32),
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}

impl SetattrIn {
    pub fn read(r: &mut Reader<'_>) -> Option<SetattrIn> {
        let valid = r.u32()?;
        // `padding` and `fh`: the mount goes by the node.
        r.take(4 + 8)?;
        let size = r.u64()?;
        // `lock_owner` and `atime`: the VFS keeps no time of access.
        r.take(8 + 8)?;
        let mtime = r.u64()?;
        // `ctime` and `atimensec`.
        r.take(8 + 4)?;
        let mtimensec = r.u32()?;
        // `ctimensec`.
        r.u32()?;
        let mode = r.u32()?;
        // `unused4`.
        r.u32()?;
        let (uid, gid) = (r.u32()?, r.u32()?);
        // `unused5`.
        r.u32()?;
        Some(SetattrIn { valid, size, mtime: (mtime, mtimensec), mode, uid, gid })
    }
}

/// The size of a directory entry of `name_len` bytes of name in a READDIR
/// reply (`struct fuse_dirent`, padded to eight bytes).
pub const fn dirent_size(name_len: usize) -> usize {
    (24 + name_len).next_multiple_of(8)
}

/// The size of one in a READDIRPLUS reply (`struct fuse_direntplus`).
pub const fn direntplus_size(name_len: usize) -> usize {
    EntryOut::SIZE + dirent_size(name_len)
}

/// A directory entry (`struct fuse_dirent`): `off` is where a listing goes
/// on after it, `kind` its `d_type` ([`kind::entry`]).
pub fn dirent(w: &mut Writer, ino: u64, off: u64, kind: u32, name: &[u8]) {
    w.u64(ino);
    w.u64(off);
    w.u32(name.len() as u32);
    w.u32(kind);
    w.bytes(name);
    w.zeros(dirent_size(name.len()) - 24 - name.len());
}

/// The notification that node `nodeid`'s attributes are no longer what the
/// kernel has (`struct fuse_notify_inval_inode_out` after its header): its
/// cached pages stay (`off` below zero).
pub fn invalidate_attributes(nodeid: u64) -> Vec<u8> {
    let mut w = Writer::with_capacity(OUT_HEADER + 24);
    w.bytes(&out_header(OUT_HEADER + 24, NOTIFY_INVAL_INODE, 0));
    w.u64(nodeid);
    w.u64(-1i64 as u64);
    w.u64(0);
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_gives_nothing_past_the_end() {
        let mut r = Reader::new(&[1, 0, 0, 0, 2, 0]);
        assert_eq!(r.u32(), Some(u32::from_ne_bytes([1, 0, 0, 0])));
        assert_eq!(r.u32(), None);
        assert_eq!(r.remaining(), 2);
        assert_eq!(r.u16(), Some(u16::from_ne_bytes([2, 0])));
        assert_eq!((r.u16(), r.u64(), r.take(1)), (None, None, None));
        assert_eq!(r.take(0), Some(&[][..]));
    }

    #[test]
    fn names_end_at_their_nul() {
        let mut r = Reader::new(b"old\0new\0rest");
        assert_eq!(r.name(), Some(&b"old"[..]));
        assert_eq!(r.name(), Some(&b"new"[..]));
        // No NUL ends what is left.
        assert_eq!(r.name(), None);
        assert_eq!(r.remaining(), 4);
        assert_eq!(Reader::new(b"\0").name(), Some(&b""[..]));
    }

    /// The sizes are those `sizeof` gives for the structures of Linux 7.0's
    /// `fuse.h`.
    #[test]
    fn structures_have_the_sizes_of_the_header() {
        let size = |write: &dyn Fn(&mut Writer)| {
            let mut w = Writer::default();
            write(&mut w);
            w.len()
        };
        assert_eq!(size(&|w| Attr::default().write(w)), 88);
        assert_eq!(Attr::SIZE, 88);
        assert_eq!(size(&|w| EntryOut::default().write(w)), 128);
        assert_eq!(EntryOut::SIZE, 128);
        assert_eq!(size(&|w| attr_out(w, Duration::ZERO, &Attr::default())), ATTR_OUT);
        assert_eq!(ATTR_OUT, 104);
        assert_eq!(size(&|w| open_out(w, 1, 0)), OPEN_OUT);
        assert_eq!(size(&|w| write_out(w, 1)), 8);
        assert_eq!(size(&|w| Statfs::default().write(w)), 80);
        assert_eq!(Statfs::SIZE, 80);
        assert_eq!(size(&|w| InitOut::default().write(w)), 64);
        assert_eq!(InitOut::SIZE, 64);
        assert_eq!(out_header(0, 0, 0).len(), 16);
        assert_eq!(invalidate_attributes(1).len(), 16 + 24);
        // A `fuse_dirent` is 24 bytes before its name, a `fuse_direntplus`
        // 152.
        assert_eq!((dirent_size(0), dirent_size(1), dirent_size(8), dirent_size(9)), (24, 32, 32, 40));
        assert_eq!(direntplus_size(0), 152);
        for name in ["", "a", "12345678", "a longer name.txt"] {
            assert_eq!(size(&|w| dirent(w, 1, 2, 8, name.as_bytes())), dirent_size(name.len()));
        }
    }

    #[test]
    fn fields_are_where_the_header_has_them() {
        let attr = Attr {
            ino: 1,
            size: 2,
            blocks: 3,
            atime: (4, 7),
            mtime: (5, 8),
            ctime: (6, 9),
            mode: 10,
            nlink: 11,
            uid: 12,
            gid: 13,
            rdev: 14,
            blksize: 15,
        };
        let mut w = Writer::default();
        attr.write(&mut w);
        let bytes = w.finish();
        let u32_at = |at: usize| Reader::new(bytes.get(at..).unwrap()).u32().unwrap();
        // `offsetof` of `atimensec`, `mode` and `blksize`.
        assert_eq!((u32_at(48), u32_at(60), u32_at(80)), (7, 10, 15));

        let mut w = Writer::default();
        let entry = EntryOut {
            nodeid: 9,
            entry_valid: Duration::new(3, 4),
            attr_valid: Duration::new(5, 6),
            attr: Attr { ino: 77, ..Attr::default() },
        };
        entry.write(&mut w);
        let bytes = w.finish();
        let mut r = Reader::new(&bytes);
        assert_eq!((r.u64(), r.u64(), r.u64(), r.u64()), (Some(9), Some(0), Some(3), Some(5)));
        assert_eq!((r.u32(), r.u32(), r.u64()), (Some(4), Some(6), Some(77)));

        let mut w = Writer::default();
        let init = InitOut {
            major: 7,
            minor: 45,
            max_readahead: 1,
            flags: 0x5_0000_0003,
            max_write: 2,
            time_gran: 3,
            max_pages: 4,
        };
        init.write(&mut w);
        let bytes = w.finish();
        let u32_at = |at: usize| Reader::new(bytes.get(at..).unwrap()).u32().unwrap();
        let u16_at = |at: usize| Reader::new(bytes.get(at..).unwrap()).u16().unwrap();
        // `offsetof` of `flags`, `max_write`, `time_gran`, `max_pages` and
        // `flags2`.
        assert_eq!((u32_at(12), u32_at(20), u32_at(24), u16_at(28), u32_at(32)), (3, 2, 3, 4, 5));
    }

    #[test]
    fn headers_are_read_and_written() {
        let mut w = Writer::default();
        w.u32(48);
        w.u32(opcode::LOOKUP);
        w.u64(0x1122_3344_5566_7788);
        w.u64(5);
        w.u32(1000);
        w.u32(100);
        w.u32(42);
        w.u16(1);
        w.u16(0);
        let bytes = w.finish();
        assert_eq!(bytes.len(), InHeader::SIZE);
        let header = InHeader::read(&mut Reader::new(&bytes)).unwrap();
        assert_eq!((header.len, header.opcode, header.unique, header.nodeid), (48, 1, 0x1122_3344_5566_7788, 5));
        assert_eq!((header.uid, header.gid, header.pid, header.total_extlen), (1000, 100, 42, 1));
        assert_eq!(InHeader::read(&mut Reader::new(bytes.get(..39).unwrap())), None);

        let out = out_header(24, -2, 7);
        let mut r = Reader::new(&out);
        assert_eq!((r.u32(), r.u32(), r.u64()), (Some(24), Some(-2i32 as u32), Some(7)));
    }

    #[test]
    fn an_old_kernels_init_has_no_second_flags() {
        let mut w = Writer::default();
        for v in [7, 31, 131072, init::ASYNC_READ as u32] {
            w.u32(v);
        }
        let short = w.finish();
        let init = InitIn::read(&mut Reader::new(&short)).unwrap();
        assert_eq!((init.major, init.minor, init.max_readahead, init.flags), (7, 31, 131072, 1));
        let mut long = short.clone();
        long.extend_from_slice(&2u32.to_ne_bytes());
        long.resize(64, 0);
        assert_eq!(InitIn::read(&mut Reader::new(&long)).unwrap().flags, 1 | 2 << 32);
        assert_eq!(InitIn::read(&mut Reader::new(short.get(..12).unwrap())), None);
    }

    #[test]
    fn a_setattr_is_read_from_its_offsets() {
        let mut bytes = vec![0u8; 88];
        let mut put = |at: usize, v: &[u8]| bytes.get_mut(at..at + v.len()).unwrap().copy_from_slice(v);
        put(0, &(set::SIZE | set::MTIME).to_ne_bytes());
        put(16, &4096u64.to_ne_bytes());
        put(40, &1_700_000_000u64.to_ne_bytes());
        // `offsetof` of `mtimensec` (after `atimensec` at 56), `mode` and
        // `uid`.
        put(60, &5u32.to_ne_bytes());
        put(68, &0o600u32.to_ne_bytes());
        put(76, &1000u32.to_ne_bytes());
        put(80, &100u32.to_ne_bytes());
        let s = SetattrIn::read(&mut Reader::new(&bytes)).unwrap();
        assert_eq!((s.valid, s.size, s.mtime), (set::SIZE | set::MTIME, 4096, (1_700_000_000, 5)));
        assert_eq!((s.mode, s.uid, s.gid), (0o600, 1000, 100));
        assert_eq!(SetattrIn::read(&mut Reader::new(bytes.get(..87).unwrap())), None);
    }

    #[test]
    fn entry_types_come_from_modes() {
        assert_eq!(kind::entry(kind::DIRECTORY | 0o755), 4);
        assert_eq!(kind::entry(kind::REGULAR | 0o644), 8);
        assert_eq!(kind::entry(kind::SOCKET), 12);
        assert_eq!(kind::entry(kind::LINK | 0o777), 10);
        assert_eq!(kind::entry(kind::CHARACTER), 2);
    }
}
