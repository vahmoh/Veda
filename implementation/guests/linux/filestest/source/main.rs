// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `filestest` — checks a mount of Veda's file system from inside the
//! Linux guest: a `vfs` connection served through FUSE (`guest-files`),
//! used the way every Linux program uses a file system.
//!
//! ```text
//! filestest MOUNT FILE EXPECTED [writable]
//! ```
//!
//! `MOUNT` is the directory the file system is mounted at, `FILE` the path
//! below it of a file known to be there, and `EXPECTED` what that file is
//! known by: its SHA-256 as 64 hexadecimal digits, or its length in bytes.
//!
//! It reads the file whole, in pieces and through a mapping, and lists the
//! directory it is in. Without `writable` it then checks that the mount
//! refuses to be changed. With it, it makes a directory of its own in the
//! mount's root, and there creates, writes, reads back, renames and removes
//! files, directories and links, gives them permission bits and owners (it
//! is to be run as root), and removes its directory again. It says
//! `filestest: PASS` when all went well.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt, chown, symlink};
use std::path::Path;
use std::time::{Duration, SystemTime};

use guest_sys::checks::Checks;
use rustix::mm::{MapFlags, ProtFlags};
use sha2::Digest;

/// What the file known to be there is known by.
enum Expected {
    Sha256([u8; 32]),
    Length(u64),
}

/// `EXPECTED`, as it is written: 64 hexadecimal digits, or a number.
fn expected(text: &str) -> Option<Expected> {
    if text.len() != 64 {
        return text.parse().ok().map(Expected::Length);
    }
    let mut hash = [0u8; 32];
    for (byte, digits) in hash.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(core::str::from_utf8(digits).ok()?, 16).ok()?;
    }
    Some(Expected::Sha256(hash))
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (mount, file, known, writable) = match arguments.as_slice() {
        [mount, file, known] => (mount, file, known, false),
        [mount, file, known, writable] if writable == "writable" => (mount, file, known, true),
        _ => return usage(),
    };
    let Some(known) = expected(known) else { return usage() };
    // New files get the usual bits, whatever started this program.
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    let mount = Path::new(mount);
    let mut c = Checks::new("filestest");
    reading(&mut c, mount, file, &known);
    if writable {
        changing(&mut c, mount);
    } else {
        refusing(&mut c, mount);
    }
    c.finish();
}

fn usage() {
    println!("filestest: FAIL (usage: filestest MOUNT FILE SHA256|LENGTH [writable])");
}

/// What every mount serves: a file known to be there, and its directory.
fn reading(c: &mut Checks, mount: &Path, file: &str, known: &Expected) {
    c.check("the mount point is a directory", fs::metadata(mount).is_ok_and(|m| m.is_dir()));
    let space = rustix::fs::statvfs(mount);
    let sound = |s: &rustix::fs::StatVfs| s.f_blocks > 0 && s.f_bfree <= s.f_blocks && s.f_namemax == 255;
    c.check("the mount says how full it is", space.as_ref().is_ok_and(sound));

    let path = mount.join(file);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => return c.check(&format!("{file} is read ({e})"), false),
    };
    println!("filestest: {file} has {} bytes", bytes.len());
    let as_known = match known {
        Expected::Sha256(hash) => <[u8; 32]>::from(sha2::Sha256::digest(&bytes)) == *hash,
        Expected::Length(length) => bytes.len() as u64 == *length,
    };
    c.check(&format!("{file} is what it is known to be"), as_known);
    let metadata = fs::metadata(&path);
    c.check("its size is that of what was read", metadata.is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64));
    c.check("read in pieces it is the same", pieces(&path, &bytes).unwrap_or(false));
    c.check("mapped it is the same", mapped(&path, &bytes).unwrap_or(false));
    let absent = fs::metadata(mount.join("filestest-no-such-file"));
    c.check("a file that is not there is not found", absent.is_err_and(|e| e.kind() == ErrorKind::NotFound));

    let directory = path.parent().unwrap_or(mount);
    match fs::read_dir(directory) {
        Ok(entries) => {
            let mut names: Vec<_> = entries.filter_map(|entry| entry.ok()).map(|entry| entry.file_name()).collect();
            println!("filestest: its directory lists {} names", names.len());
            c.check("its directory lists it", path.file_name().is_some_and(|name| names.iter().any(|n| n == name)));
            let listed = names.len();
            names.sort();
            names.dedup();
            c.check("and every name once", names.len() == listed);
        }
        Err(e) => c.check(&format!("its directory is listed ({e})"), false),
    }
}

/// Whether the file at `path`, read in pieces of an odd size from its last
/// to its first, is `bytes`, and ends where they do.
fn pieces(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    const PIECE: usize = 70_001;
    let file = File::open(path)?;
    let mut piece = vec![0u8; PIECE];
    for (index, wanted) in bytes.chunks(PIECE).enumerate().rev() {
        let Some(read) = piece.get_mut(..wanted.len()) else { return Ok(false) };
        file.read_exact_at(read, (index * PIECE) as u64)?;
        if read != wanted {
            return Ok(false);
        }
    }
    Ok(file.read_at(&mut piece, bytes.len() as u64)? == 0)
}

/// Whether the file at `path`, mapped as a program's or a library's is, is
/// `bytes`.
fn mapped(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    if bytes.is_empty() {
        return Ok(true);
    }
    let file = File::open(path)?;
    // SAFETY: a new mapping at an address the kernel chooses: no memory the
    // program has is touched.
    let map =
        unsafe { rustix::mm::mmap(core::ptr::null_mut(), bytes.len(), ProtFlags::READ, MapFlags::PRIVATE, &file, 0)? };
    // SAFETY: the mapping is `bytes.len()` bytes long, readable, and stays
    // until it is unmapped below. This program does not change the file.
    let same = unsafe { core::slice::from_raw_parts(map.cast::<u8>(), bytes.len()) } == bytes;
    // SAFETY: the mapping made above, which nothing refers to any more.
    unsafe { rustix::mm::munmap(map, bytes.len())? };
    Ok(same)
}

/// What a mount that is not to be changed refuses.
fn refusing(c: &mut Checks, mount: &Path) {
    let path = mount.join("filestest-not-to-be-made");
    let read_only = |e: io::Error| e.raw_os_error() == Some(rustix::io::Errno::ROFS.raw_os_error());
    c.check("a file cannot be made", File::create(&path).is_err_and(read_only));
    c.check("nor a directory", fs::create_dir(&path).is_err_and(read_only));
}

/// What a mount that may be changed does, in a directory of this program's
/// own.
fn changing(c: &mut Checks, mount: &Path) {
    let dir = mount.join(format!("filestest-{}", std::process::id()));
    if let Err(e) = fs::create_dir(&dir) {
        return c.check(&format!("a directory is made ({e})"), false);
    }
    c.check("a directory is made", fs::metadata(&dir).is_ok_and(|m| m.is_dir()));
    let twice = fs::create_dir(&dir);
    c.check("and not made twice", twice.is_err_and(|e| e.kind() == ErrorKind::AlreadyExists));

    // A file of more than one request of the kernel's carries, and many
    // times what one call of the VFS does.
    let data: Vec<u8> = (0..1_500_013u32).map(|i| (i % 251) as u8).collect();
    let a = dir.join("a.bin");
    c.check("a file is written", fs::write(&a, &data).is_ok());
    c.check("and read back", fs::read(&a).is_ok_and(|read| read == data));
    c.check("its size is what was written", fs::metadata(&a).is_ok_and(|m| m.len() == data.len() as u64));
    let exclusive = OpenOptions::new().write(true).create_new(true).open(&a);
    c.check("it is not created anew", exclusive.is_err_and(|e| e.kind() == ErrorKind::AlreadyExists));

    // Changed in the middle, appended to, cut short.
    let middle = OpenOptions::new().read(true).write(true).open(&a).and_then(|file| {
        file.write_all_at(b"changed", 100_000)?;
        file.sync_all()?;
        let mut read = [0u8; 9];
        file.read_exact_at(&mut read, 99_999)?;
        Ok(read)
    });
    let around = (data.get(99_999).copied(), data.get(100_007).copied());
    let as_written =
        |read: [u8; 9]| read.get(1..8) == Some(b"changed") && (read.first().copied(), read.last().copied()) == around;
    c.check("a write in the middle is read back, and saved", middle.is_ok_and(as_written));
    let appended = OpenOptions::new().append(true).open(&a).and_then(|mut file| file.write_all(b"appended"));
    let longer = |read: Vec<u8>| read.len() == data.len() + 8 && read.ends_with(b"appended");
    c.check("an append lands at the end", appended.is_ok() && fs::read(&a).is_ok_and(longer));
    let cut = OpenOptions::new().write(true).open(&a).and_then(|file| file.set_len(1000));
    let start = data.get(..1000);
    c.check("a file is cut short", cut.is_ok() && fs::read(&a).is_ok_and(|read| Some(read.as_slice()) == start));

    // Renamed, and renamed over another.
    let (b, other) = (dir.join("b.bin"), dir.join("c.bin"));
    let renamed = fs::rename(&a, &b);
    let there = |path: &Path| fs::read(path).is_ok_and(|read| Some(read.as_slice()) == start);
    c.check("a file is renamed", renamed.is_ok() && !a.exists() && there(&b));
    let over = fs::write(&other, b"other").and_then(|()| fs::rename(&b, &other));
    c.check("and renamed over another", over.is_ok() && !b.exists() && there(&other));

    // Removed while open: what has it open goes on with it.
    let open = OpenOptions::new().read(true).write(true).open(&other);
    let removed = fs::remove_file(&other);
    c.check("a file is removed", removed.is_ok() && !other.exists());
    let still = open.and_then(|file| {
        file.write_all_at(b"after", 5000)?;
        let mut read = [0u8; 5];
        file.read_exact_at(&mut read, 5000)?;
        let metadata = file.metadata()?;
        Ok((read, metadata.len(), metadata.nlink()))
    });
    c.check("and written and read by what has it open", still.is_ok_and(|s| s == (*b"after", 5005, 0)));

    // What the VFS keeps of a file besides its bytes.
    let script = dir.join("run.sh");
    let program = fs::write(&script, b"#!/bin/sh\nexit 0\n").and_then(|()| fs::metadata(&script));
    c.check("a script is a program by what it starts with", program.is_ok_and(|m| m.mode() & 0o111 != 0));
    let mode = |path: &Path| fs::symlink_metadata(path).map(|m| m.mode() & 0o7777).ok();
    let given = fs::set_permissions(&script, PermissionsExt::from_mode(0o600));
    c.check("it has the mode it is given", given.is_ok() && mode(&script) == Some(0o600));
    let given = fs::set_permissions(&script, PermissionsExt::from_mode(0o755));
    c.check("and another", given.is_ok() && mode(&script) == Some(0o755));
    let when = SystemTime::UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_789);
    let timed = OpenOptions::new().write(true).open(&script).and_then(|file| {
        file.set_modified(when)?;
        file.metadata()?.modified()
    });
    c.check("a time that is set is the time shown", timed.is_ok_and(|shown| shown == when));
    owners(c, &script);
    linking(c, &dir, &script);

    // Directories: made, moved with what is in them, removed when empty.
    let (sub, moved) = (dir.join("sub"), dir.join("moved"));
    let made = fs::create_dir(&sub).and_then(|()| fs::write(sub.join("inside"), b"inside"));
    c.check("a directory is made with a file in it", made.is_ok());
    let full = fs::remove_dir(&sub);
    c.check("and not removed while the file is there", full.is_err_and(|e| e.kind() == ErrorKind::DirectoryNotEmpty));
    let inside = moved.join("inside");
    let arrived = fs::rename(&sub, &moved).is_ok() && !sub.exists() && fs::read(&inside).is_ok_and(|r| r == b"inside");
    c.check("it moves with its file", arrived);
    let as_directory = fs::remove_dir(&inside);
    c.check("a file is not removed as a directory", as_directory.is_err_and(|e| e.kind() == ErrorKind::NotADirectory));
    let as_file = fs::remove_file(&moved);
    c.check("nor a directory as a file", as_file.is_err_and(|e| e.kind() == ErrorKind::IsADirectory));
    let mut names: Vec<_> = match fs::read_dir(&dir) {
        Ok(entries) => entries.filter_map(|entry| entry.ok()).map(|entry| entry.file_name()).collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    c.check("the directory lists what is in it", names == ["moved", "run.sh"]);

    let cleared = fs::remove_file(&inside)
        .and_then(|()| fs::remove_dir(&moved))
        .and_then(|()| fs::remove_file(&script))
        .and_then(|()| fs::remove_dir(&dir));
    c.check("everything is removed again", cleared.is_ok() && !dir.exists());
}

/// The owner of the file at `path`, given to root, and back.
fn owners(c: &mut Checks, path: &Path) {
    let owners = || fs::metadata(path).map(|m| (m.uid(), m.gid())).ok();
    let before = owners();
    let given = chown(path, Some(0), Some(0));
    c.check("a file is given to root", given.is_ok() && owners() == Some((0, 0)));
    let (user, group) = before.unwrap_or_default();
    let back = chown(path, Some(user), Some(group));
    c.check("and back", back.is_ok() && owners() == before);
}

/// Links of both kinds in the directory `dir`, to the file `file` in it.
/// None is left.
fn linking(c: &mut Checks, dir: &Path, file: &Path) {
    let link = dir.join("link");
    let made = symlink("run.sh", &link);
    c.check("a symbolic link is made", made.is_ok() && fs::read_link(&link).is_ok_and(|t| t == Path::new("run.sh")));
    c.check("it is one", fs::symlink_metadata(&link).is_ok_and(|m| m.is_symlink() && m.len() == 6));
    let listed = fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|e| e.file_name() == "link" && e.file_type().is_ok_and(|t| t.is_symlink()))
    });
    c.check("and listed as one", listed);
    let followed = (fs::read(&link).ok(), fs::metadata(&link).map(|m| m.ino()).ok());
    let directly = (fs::read(file).ok(), fs::metadata(file).map(|m| m.ino()).ok());
    c.check("it leads to the file", followed == directly && followed.1.is_some());
    let absolute = dir.join("absolute");
    let made = symlink(file, &absolute);
    c.check("and so does one with its whole path", made.is_ok() && fs::read(&absolute).ok() == directly.0);
    let nowhere = dir.join("nowhere");
    let made = symlink("nothing", &nowhere);
    let missing = fs::read(&nowhere).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    c.check("one may lead nowhere", made.is_ok() && missing);
    let removed = [&link, &absolute, &nowhere].into_iter().all(|path| fs::remove_file(path).is_ok());
    c.check("they are removed, and the file stays", removed && fs::read(file).ok() == directly.0);

    // Two names are one file to the guest's kernel at once.
    let other = dir.join("other");
    let made = fs::hard_link(file, &other);
    let names = |path: &Path| fs::metadata(path).map(|m| (m.ino(), m.nlink())).ok();
    c.check("a file has another name", made.is_ok() && names(file).is_some_and(|(_, links)| links == 2));
    c.check("which is the same file", names(file) == names(&other));
    let changed = fs::write(&other, b"#!/bin/true\n");
    c.check(
        "what is written by one is read by the other",
        changed.is_ok() && fs::read(file).is_ok_and(|r| r == b"#!/bin/true\n"),
    );
    let removed = fs::remove_file(&other);
    c.check("and stays when one goes", removed.is_ok() && names(file).is_some_and(|(_, links)| links == 1));
}
