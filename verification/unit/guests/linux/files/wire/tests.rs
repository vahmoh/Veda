// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files::wire`.

use super::*;

impl InHeader {
    /// The bytes it takes.
    pub const SIZE: usize = 40;
}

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
