// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The store: what was fetched from NVIDIA, where the service alone
//! writes (`/tmp/.private/compute`).
//!
//! ```text
//! /tmp/.private/compute/driver/620.73.04/
//!     firmware/gsp_ga10x.bin ...      the cards' firmware
//!     lib/libcuda.so.620.73.04 ...    what programs compute through
//!     bin/nvidia-smi ...
//!     LICENSE  nvidia.icd             NVIDIA's licence, as it came
//!     agreement                       who agreed to it, and when
//!     record                          what all this is, written last
//! ```
//!
//! **In memory.** The store is some 670 MiB of files that never change and
//! can be had again, and the home disk keeps `/home` whole, written anew
//! at every save: there they would be written with every change to
//! anything, and read back at every start. So the store is not in `/home`
//! but in the service's private directory of `/tmp`, which is in memory
//! and private in the same way (`filesystem::access`). It lasts until the
//! computer is restarted: after that the driver is fetched again, on the
//! person's word as the first time. `compute::sizing::fetch` says whether
//! a computer has the memory for it, before anything is fetched.
//!
//! **Fetching.** The installer is never kept: it is read as it arrives
//! ([`compute::download`]), unpacked as it is read (`nvidia::installer`),
//! and the files that are kept ([`compute::keep`]) are written beside the
//! store, in `620.73.04.new`. Only when the whole installer has arrived
//! and its size and SHA-256 are the published ones do they become the
//! store, in one rename; until then nothing reads them, and a fetch that
//! fails leaves nothing behind. What a hostile server could send is
//! bounded before that check too: no more bytes than the installer's
//! size come in, and no more than [`MOST`] are written.
//!
//! **At the service's start** the record says what the store holds, and
//! each file is checked to be there with its size ([`load`]); a store of
//! another release, or half of one, is removed. (After a restart of the
//! computer there is none; after a restart of the service alone, the
//! store is still there.)

use std::fmt::Display;
use std::fs::{self, File};
use std::io::{Read, Write};

use compute::download::{Body, Download, Origin, Problem};
use compute::keep;
use compute::options::Source;
use compute::record::{self, Record};
use nvidia::chip::Firmware;
use nvidia::installer::{self, Installer};
use proto::compute::{ComputeError, Failure, Stage};
use runtime::println;
use runtime::time::Duration;
use web::WebError;

/// Where the releases' stores are: in memory, and the service's alone.
const DRIVERS: &str = "/tmp/.private/compute/driver";

/// The most bytes kept of an installer: several times what is kept of
/// NVIDIA's, and what a file that is not NVIDIA's can fill before its
/// SHA-256 gives it away.
const MOST: u64 = 2 << 30;

/// How long NVIDIA's server has to answer a request, and how long it may
/// send nothing in the middle of the file before it is asked again.
const HEAD_TIME: Duration = Duration::from_secs(30);
const STALL_TIME: Duration = Duration::from_secs(45);

/// The store of `release`: the path the GPU VM is shown.
pub fn directory(release: &str) -> String {
    format!("{DRIVERS}/{release}")
}

fn failure(error: ComputeError, what: &str, e: impl Display) -> Failure {
    Failure::new(error, format!("{what}: {e}"))
}

/// What the store of `source`'s release holds, if it is whole: the record
/// is of that release and that installer, and every file it lists is
/// there with its size. Whatever else is beside it (another release's
/// store, a fetch cut short) is removed.
pub fn load(source: &Source) -> Option<Record> {
    for entry in fs::read_dir(DRIVERS).into_iter().flatten().flatten() {
        if entry.file_name().to_str() != Some(source.version) {
            println!("removing {}, which is not the driver's store", entry.path().display());
            let _ = fs::remove_dir_all(entry.path()).or_else(|_| fs::remove_file(entry.path()));
        }
    }
    let directory = directory(source.version);
    let record = Record::parse(&fs::read_to_string(format!("{directory}/{}", keep::RECORD)).ok()?)?;
    let whole = record.release == source.version
        && record.installer == record::hex(&source.sha256)
        && record.files.iter().all(|(place, size)| {
            fs::metadata(format!("{directory}/{place}")).is_ok_and(|m| m.is_file() && m.len() == *size)
        });
    if !whole {
        println!("the driver's store is not whole: it is removed");
        let _ = fs::remove_dir_all(&directory);
    }
    whole.then_some(record)
}

/// Removes the store of `release`.
pub fn remove(release: &str) -> Result<(), Failure> {
    match fs::remove_dir_all(directory(release)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failure(ComputeError::Storage, "the store", e)),
        _ => Ok(()),
    }
}

/// The server the installer comes from.
struct Server<'a>(&'a str);

/// The installer as the server sends it, from some byte on.
struct Sent(web::http::Stream<web::Conn>);

/// Whether asking again may help.
fn problem(e: WebError) -> Problem {
    let lasting = match &e {
        // The server has no such file, or will not send it: not a matter
        // of time, but for the statuses that say "later".
        WebError::Status { code, .. } => (400..500).contains(code) && !matches!(code, 408 | 425 | 429),
        WebError::BadUrl | WebError::TooManyRedirects | WebError::TooLarge => true,
        // A certificate that does not check out will not next time.
        WebError::Tls(_) => true,
        WebError::Protocol(what) => what.contains("does not resume"),
        WebError::Net(_) | WebError::Closed | WebError::Truncated | WebError::TimedOut => false,
    };
    Problem { what: e.to_string(), lasting }
}

impl Origin for Server<'_> {
    type Body = Sent;

    fn open(&mut self, from: u64) -> Result<Sent, Problem> {
        web::http::open(self.0, from, HEAD_TIME, STALL_TIME).map(Sent).map_err(problem)
    }

    /// Two seconds, then twice as long each time, up to a minute.
    fn pause(&mut self, attempt: u32) {
        runtime::time::sleep(Duration::from_secs((1u64 << attempt.min(6)).min(60)));
    }
}

impl Body for Sent {
    fn length(&self) -> Option<u64> {
        self.0.length()
    }

    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Problem> {
        self.0.read(buf).map_err(problem)
    }
}

/// Writes all of `from` to the new file `path`; the bytes written.
fn keep_file(from: &mut impl Read, path: &str, room: u64) -> std::io::Result<u64> {
    let mut file = File::create(path)?;
    // One request to the file system for each piece.
    let mut piece = vec![0u8; 32 * 1024];
    let mut written = 0u64;
    loop {
        let n = from.read(&mut piece)?;
        if n == 0 {
            return Ok(written);
        }
        written += n as u64;
        if written > room {
            return Err(std::io::Error::other("more than an installer of NVIDIA's holds"));
        }
        file.write_all(piece.get(..n).unwrap_or_default())?;
    }
}

/// Fetches `source` and keeps of it what cards of `families` and their
/// programs need, as the store of its release: the record of what is
/// kept. `who` agreed to NVIDIA's licence; `told` hears how it goes. What
/// was there before stays until the new store is whole and verified, and
/// stays if it is not.
pub fn install(
    source: &Source,
    families: &[Firmware],
    who: &str,
    told: &mut dyn FnMut(Stage, u64, u64),
) -> Result<Record, Failure> {
    let directory = directory(source.version);
    let incoming = format!("{directory}.new");
    let fetched = fetch(source, families, &incoming, told);
    let record = match fetched {
        Ok(record) => record,
        Err(e) => {
            let _ = fs::remove_dir_all(&incoming);
            return Err(e);
        }
    };
    // The service's own notes, then the record, which makes it a store.
    let storage = |what: &str, e: std::io::Error| failure(ComputeError::Storage, what, e);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let agreement = format!("{who} agreed to NVIDIA's licence for release {} at {now}\n", source.version);
    told(Stage::Unpack, 0, 1);
    let committed = fs::write(format!("{incoming}/{}", keep::AGREEMENT), agreement)
        .and_then(|()| fs::write(format!("{incoming}/{}", keep::RECORD), record.to_string()))
        .and_then(|()| match fs::remove_dir_all(&directory) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        })
        .and_then(|()| fs::rename(&incoming, &directory));
    if let Err(e) = committed {
        let _ = fs::remove_dir_all(&incoming);
        return Err(storage("the store", e));
    }
    told(Stage::Unpack, 1, 1);
    Ok(record)
}

/// Reads the installer as it arrives and writes what is kept of it in
/// `incoming`; the record of that, once the whole installer has arrived
/// and is the one published.
fn fetch(
    source: &Source,
    families: &[Firmware],
    incoming: &str,
    told: &mut dyn FnMut(Stage, u64, u64),
) -> Result<Record, Failure> {
    let storage = |what: &str, e: std::io::Error| failure(ComputeError::Storage, what, e);
    let _ = fs::remove_dir_all(incoming);
    for kind in [keep::FIRMWARE, keep::LIBRARY, keep::PROGRAM] {
        fs::create_dir_all(format!("{incoming}/{kind}")).map_err(|e| storage("the store", e))?;
    }
    let size = source.size;
    let mut download = Download::new(Server(&source.url), size, |done| told(Stage::Fetch, done, size));
    let mut kept: Vec<(String, u64)> = Vec::new();
    // A file that could not be written, which is the store's failure and
    // not the installer's.
    let mut unwritten: Option<Failure> = None;
    let unpacked = Installer::open(&mut download).and_then(|installer| {
        let version = &installer.header().version;
        if version != source.version {
            return Err(installer::Error::stopped(format!("it is release {version}, not {}", source.version)));
        }
        installer.unpack(|mut entry| {
            let Some(place) = keep::place(entry.path(), families) else { return Ok(()) };
            if kept.iter().any(|(k, _)| *k == place) {
                return Err(installer::Error::stopped(format!("it has {place} twice")));
            }
            let room = MOST.saturating_sub(kept.iter().map(|(_, size)| size).sum());
            match keep_file(&mut entry, &format!("{incoming}/{place}"), room) {
                Ok(written) if written == entry.size() => {
                    kept.push((place, written));
                    Ok(())
                }
                Ok(_) => Err(installer::Error::Truncated),
                Err(e) => {
                    // An error of the installer's reader comes back as it
                    // was; any other is the file system's.
                    let e = installer::Error::from(e);
                    if let installer::Error::Stopped(why) = &e {
                        unwritten = Some(Failure::new(ComputeError::Storage, format!("{place}: {why}")));
                    }
                    Err(e)
                }
            }
        })
    });
    let not_nvidias = |why: &dyn Display| {
        Failure::new(ComputeError::Download, format!("what arrived is not the file NVIDIA published: {why}"))
    };
    let summary = match unpacked {
        Ok(summary) => summary,
        Err(e) => {
            return Err(match (unwritten, download.problem()) {
                (Some(failure), _) => failure,
                (None, Some(problem)) => Failure::new(ComputeError::Download, problem),
                (None, None) => not_nvidias(&e),
            });
        }
    };
    // The archive ends before the file does: the rest is read, and all
    // of it checked.
    if let Err(why) = download.verified(&source.sha256) {
        return Err(not_nvidias(&why));
    }
    told(Stage::Verify, size, size);
    if summary.hard_links != 0 {
        println!("the installer has {} files under second names, which are not kept", summary.hard_links);
    }
    if let Some(what) = keep::missing(kept.iter().map(|(place, _)| place.as_str()), families) {
        return Err(Failure::new(ComputeError::Download, format!("the installer lacks {what}")));
    }
    kept.sort();
    Ok(Record { release: source.version.into(), installer: record::hex(&source.sha256), files: kept })
}
