// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Veda's files in the GPU VM: a directory of them, reached through a
//! connection to Veda's file system that was narrowed to it before it was
//! handed over, mounted where Linux is to see it (`guest-files`).
//!
//! Two kinds are mounted. The driver's fetched files ([`store`]), which
//! nothing changes while the GPU VM runs: read-only, the administrator's,
//! and with them the names Linux finds them by, which are links the GPU
//! VM makes (Veda's file system has none). And a person's home
//! ([`home`]), at the path it has in Veda, as theirs and no one else's.

use std::fs::File;
use std::os::unix::fs::symlink;
use std::path::Path;

use guest_compute::links::{self, Dynamic};
use guest_compute::start::{FILES, LIBRARIES};
use guest_files::{Modes, Options};
use proto::compute::{ComputeError, Failure};
use proto::fs::vfs;
use runtime::object::Channel;
use rustix::mount::{UnmountFlags, unmount};

/// Where Linux looks for firmware, and NVIDIA's modules' place in it
/// (`nvidia/RELEASE/NAME.bin`).
const FIRMWARE: &str = "/lib/firmware/nvidia";
/// Where the GPU VM's image has its own libraries: the C library's and
/// the compiler's, which NVIDIA's libraries need and do not bring.
const OWN_LIBRARIES: &str = "/lib64";
/// Where OpenCL programs look for the cards' makers' libraries.
const OPENCL: &str = "/etc/OpenCL/vendors";

fn storage(what: &str, e: impl std::fmt::Display) -> Failure {
    Failure::new(ComputeError::Storage, format!("{what}: {e}"))
}

/// A directory of Veda's files that Linux sees, until it is let go of.
pub struct Mounted {
    at: String,
}

impl Mounted {
    /// Takes the directory out of Linux's sight. What still has a file of
    /// it open keeps that file until it closes it; the connection to
    /// Veda's files ends with the last of them.
    pub fn let_go(self) {
        if let Err(e) = unmount(self.at.as_str(), UnmountFlags::DETACH) {
            println!("compute: {} stays mounted: {e}", self.at);
        }
    }
}

/// Mounts what `connection` reaches at `at`, as `options` say, and serves
/// it from a thread of its own until it is unmounted or the connection
/// ends.
fn mount(connection: Channel, at: &str, options: Options) -> Result<Mounted, Failure> {
    std::fs::create_dir_all(at).map_err(|e| storage(at, e))?;
    let mount = guest_files::mount(vfs::Client::new(connection), Path::new(at), options).map_err(|e| storage(at, e))?;
    let place = at.to_string();
    std::thread::Builder::new()
        .name(format!("files {at}"))
        .spawn(move || {
            if let Err(e) = mount.serve() {
                println!("compute: {place} is no longer served: {e}");
            }
        })
        .map_err(|e| storage(at, e))?;
    Ok(Mounted { at: at.to_string() })
}

/// Mounts the home `path` of Veda's, which `connection` reaches, at the
/// same path, as the Linux user `user`'s, for that user alone: the mount
/// is every Linux user's to reach, and the permission bits are what keeps
/// the others out.
pub fn home(connection: Channel, path: &str, user: u32) -> Result<Mounted, Failure> {
    let mut options = Options::home(path, user, user);
    options.modes = Modes { file: 0o600, program: 0o700, directory: 0o700 };
    mount(connection, path, options)
}

/// Mounts the driver's fetched files of `release`, the directory `path`
/// of Veda's which `connection` reaches, at [`FILES`], and makes what
/// Linux finds them by: the firmware's place, the libraries' names at
/// [`LIBRARIES`], and OpenCL's list of libraries.
pub fn store(connection: Channel, path: &str, release: &str) -> Result<(), Failure> {
    mount(connection, FILES, Options::store(path))?;
    let files = Path::new(FILES);
    let firmware = files.join("firmware");
    if firmware.is_dir() {
        link(&firmware, &Path::new(FIRMWARE).join(release))?;
    }
    let made = libraries(&files.join("lib"))?;
    println!("compute: {made} names for NVIDIA's libraries at {LIBRARIES}");
    let opencl = files.join("nvidia.icd");
    if opencl.is_file() {
        link(&opencl, &Path::new(OPENCL).join("nvidia.icd"))?;
    }
    Ok(())
}

/// Makes `at` a link to `to`, in place of whatever is there.
fn link(to: &Path, at: &Path) -> Result<(), Failure> {
    let name = at.display().to_string();
    if let Some(directory) = at.parent() {
        std::fs::create_dir_all(directory).map_err(|e| storage(&name, e))?;
    }
    let _ = std::fs::remove_file(at);
    symlink(to, at).map_err(|e| storage(&name, e))
}

/// The libraries the GPU VM's own image has, by name ([`OWN_LIBRARIES`]).
fn own_libraries() -> Vec<String> {
    let entries = std::fs::read_dir(OWN_LIBRARIES).into_iter().flatten().flatten();
    entries.filter_map(|entry| entry.file_name().into_string().ok()).collect()
}

/// Makes the names the libraries in `directory` are loaded by, each a
/// link at [`LIBRARIES`] to its file; how many were made. A library that
/// needs one that neither the driver's files nor the GPU VM's image have
/// is said in the log: a program that uses it would not start.
fn libraries(directory: &Path) -> Result<usize, Failure> {
    let place = directory.display().to_string();
    std::fs::create_dir_all(LIBRARIES).map_err(|e| storage(LIBRARIES, e))?;
    let mut found: Vec<(String, Dynamic)> = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(|e| storage(&place, e))?.flatten() {
        let Ok(file) = entry.file_name().into_string() else { continue };
        let Some(dynamic) = File::open(entry.path()).ok().and_then(|library| links::dynamic(&library)) else {
            println!("compute: {place}/{file} is no library");
            continue;
        };
        found.push((file, dynamic));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut made = 0;
    for (file, dynamic) in &found {
        for name in links::names(file, dynamic.soname.as_deref()) {
            link(&directory.join(file), &Path::new(LIBRARIES).join(&name))?;
            made += 1;
        }
    }
    for (file, needed) in links::unresolved(&found, &own_libraries()) {
        println!("compute: {file} needs {needed}, which neither the driver's files nor the GPU VM have");
    }
    Ok(made)
}
