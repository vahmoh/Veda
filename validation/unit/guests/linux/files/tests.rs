// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files`.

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
