// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The fetcher: fetches a model on a thread of its own, one at a time, so
//! that the service answers its callers meanwhile.
//!
//! A model arrives in order and goes to the shelf as it comes; every so
//! often the shelf is told to make what arrived safe ([`CHECKPOINT`]), so
//! that a fetch which a power cut or a restart ended goes on from there.
//! A fetch that goes on first reads back what is here and hashes it
//! again: the SHA-256 at the end is of the whole file, whenever each part
//! of it arrived, and only a file whose SHA-256 is the one the catalogue
//! pins is marked whole. One that is not is removed: it is not the model.
//!
//! The models of speech are fetched the same way ([`Speech`]), one file
//! after another, and count as one fetch.
//!
//! NVIDIA's CUDA libraries are fetched here too ([`Cuda`]), in another
//! way: each archive of NVIDIA's is unpacked as it arrives
//! (`models::archive`), and of what it holds only the libraries are kept
//! (`models::cuda`), each checked against its own SHA-256. An archive is
//! one compressed stream, which has no middle to go on from: a fetch that
//! was stopped begins the archive again, and keeps the libraries that
//! were whole.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use compute::download::{Body, Download, Origin, Problem};
use models::archive::{Tar, Xz};
use models::catalogue::Entry;
use models::cuda::{self, Archive};
use models::speech;
use models::store::StoreError;
use proto::models::{Failure, ModelsError, PROGRESS, Progress, SPEECH, Stage};
use runtime::object::Channel;
use runtime::println;
use runtime::time::Duration;
use sha2::{Digest, Sha256};
use web::WebError;

use crate::shelf::Shelf;
use crate::{Board, Done};

/// How many bytes arrive between two notes of progress to a caller.
const PROGRESS_STEP: u64 = 1 << 20;
/// How many bytes arrive between two times the shelf makes them safe.
const CHECKPOINT: u64 = 64 << 20;
/// The bytes read from the network, and read back from the shelf, at a
/// time.
const PIECE: usize = 256 * 1024;

/// How long a server has to answer a request, and how long it may send
/// nothing in the middle of a file before it is asked again.
const HEAD_TIME: Duration = Duration::from_secs(30);
const STALL_TIME: Duration = Duration::from_secs(45);

/// A model to fetch, for the call `ticket`.
pub struct Fetch {
    pub ticket: u64,
    pub entry: &'static Entry,
    pub url: String,
    pub progress: Option<Channel>,
}

/// The models of speech to fetch, for the call `ticket`: each file, and
/// where it comes from.
pub struct Speech {
    pub ticket: u64,
    pub files: Vec<(speech::File, String)>,
    pub progress: Option<Channel>,
}

/// NVIDIA's CUDA libraries to fetch, for the call `ticket`.
pub struct Cuda {
    pub ticket: u64,
    /// Where the archives are, in place of NVIDIA's address.
    pub source: Option<String>,
    pub progress: Option<Channel>,
}

/// What the fetcher is given to do.
pub enum Task {
    Model(Fetch),
    Speech(Speech),
    Cuda(Cuda),
}

/// The service's handle on the fetcher.
pub struct Fetcher {
    jobs: Sender<Task>,
    /// Set to stop the fetch under way.
    pub stop: Arc<AtomicBool>,
    /// The bytes of the model being fetched that are here.
    pub fetched: Arc<AtomicU64>,
}

impl Fetcher {
    pub fn start(shelf: Arc<Mutex<Box<dyn Shelf>>>, board: Arc<Board>) -> Option<Fetcher> {
        let (jobs, taken) = mpsc::channel();
        let (stop, fetched) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        let (stopping, counted) = (stop.clone(), fetched.clone());
        std::thread::Builder::new()
            .name("models-fetcher".into())
            .stack_size(1 << 20)
            .spawn(move || work(&taken, &shelf, &board, &stopping, &counted))
            .ok()?;
        Some(Fetcher { jobs, stop, fetched })
    }

    /// Gives the fetcher something to fetch; `false` if its thread is
    /// gone.
    pub fn give(&self, fetch: Task) -> bool {
        self.stop.store(false, Ordering::Release);
        self.fetched.store(0, Ordering::Relaxed);
        self.jobs.send(fetch).is_ok()
    }
}

fn work(jobs: &Receiver<Task>, shelf: &Mutex<Box<dyn Shelf>>, board: &Board, stop: &AtomicBool, fetched: &AtomicU64) {
    for job in jobs {
        let job = match job {
            Task::Model(job) => job,
            Task::Speech(job) => {
                let result = fetch_speech(&job, shelf, stop, fetched);
                let size: u64 = job.files.iter().map(|(file, _)| file.size).sum();
                match &result {
                    Ok(()) => println!("the voice and the listener are fetched ({} MiB)", size >> 20),
                    Err(e) => println!("the voice and the listener were not fetched: {e}"),
                }
                board.post(Done::Fetched { ticket: job.ticket, id: SPEECH.into(), result });
                continue;
            }
            Task::Cuda(job) => {
                let result = fetch_cuda(&job, shelf, stop, fetched);
                match &result {
                    Ok(()) => {
                        println!("NVIDIA's CUDA libraries {} are fetched ({} MiB)", cuda::RELEASE, cuda::kept() >> 20)
                    }
                    Err(e) => println!("NVIDIA's CUDA libraries were not fetched: {e}"),
                }
                board.post(Done::Fetched { ticket: job.ticket, id: proto::models::CUDA.into(), result });
                continue;
            }
        };
        let result = fetch(&job, shelf, stop, fetched);
        match &result {
            Ok(()) => println!("{} is fetched ({} MiB)", job.entry.id, job.entry.size >> 20),
            Err(e) => println!("{} was not fetched: {e}", job.entry.id),
        }
        board.post(Done::Fetched { ticket: job.ticket, id: job.entry.id.into(), result });
    }
}

/// The server a model comes from.
struct Server<'a> {
    url: &'a str,
    stop: &'a AtomicBool,
}

/// A model as the server sends it, from some byte on.
struct Sent(web::http::Stream<web::Conn>);

/// Whether asking again may help (as the compute service judges a
/// download of NVIDIA's, `compute/source/store.rs`).
fn problem(e: WebError) -> Problem {
    let lasting = match &e {
        WebError::Status { code, .. } => (400..500).contains(code) && !matches!(code, 408 | 425 | 429),
        WebError::BadUrl | WebError::TooManyRedirects | WebError::TooLarge | WebError::Tls(_) => true,
        WebError::Protocol(what) => what.contains("does not resume"),
        WebError::Net(_) | WebError::Closed | WebError::Truncated | WebError::TimedOut => false,
    };
    Problem { what: e.to_string(), lasting }
}

impl Origin for Server<'_> {
    type Body = Sent;

    fn open(&mut self, from: u64) -> Result<Sent, Problem> {
        if self.stop.load(Ordering::Acquire) {
            return Err(Problem::lasting("the fetch was stopped"));
        }
        web::http::open(self.url, from, HEAD_TIME, STALL_TIME).map(Sent).map_err(problem)
    }

    /// Two seconds, then twice as long each time, up to a minute; no
    /// longer than until the fetch is stopped.
    fn pause(&mut self, attempt: u32) {
        let until = runtime::time::deadline_after(Duration::from_secs((1u64 << attempt.min(6)).min(60)));
        while runtime::time::now_ns() < until && !self.stop.load(Ordering::Acquire) {
            runtime::time::sleep(Duration::from_millis(200));
        }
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

fn storage(e: StoreError) -> Failure {
    let error = if matches!(e, StoreError::Full { .. }) { ModelsError::NoSpace } else { ModelsError::Storage };
    Failure::new(error, e.to_string())
}

fn with<T>(shelf: &Mutex<Box<dyn Shelf>>, f: impl FnOnce(&mut dyn Shelf) -> T) -> T {
    let mut shelf = shelf.lock().unwrap_or_else(|e| e.into_inner());
    f(shelf.as_mut())
}

/// A file to fetch: what it is called in the log, the name it is kept
/// by, what it must be, and where it comes from.
struct Wanted<'a> {
    what: &'a str,
    name: &'a str,
    size: u64,
    sha256: &'a [u8; 32],
    url: &'a str,
}

/// Who is told how a fetch goes: the service, in `fetched`, and the
/// caller, on `progress`, every so often. One fetch may be of several
/// files: `before` bytes of its `total` are the files before this one.
struct Told<'a> {
    progress: &'a Option<Channel>,
    fetched: &'a AtomicU64,
    before: u64,
    total: u64,
    last: (Stage, u64),
}

impl<'a> Told<'a> {
    fn new(progress: &'a Option<Channel>, fetched: &'a AtomicU64, total: u64) -> Told<'a> {
        Told { progress, fetched, before: 0, total, last: (Stage::Fetch, 0) }
    }

    /// `done` bytes of the file under way, which has `size`, are here
    /// (or checked, as `stage` says).
    fn tell(&mut self, stage: Stage, done: u64, size: u64) {
        let all = self.before + done;
        if stage == Stage::Fetch {
            self.fetched.store(all, Ordering::Relaxed);
        }
        let due = stage != self.last.0 || all >= self.last.1 + PROGRESS_STEP || done == size;
        if let (true, Some(channel)) = (due, self.progress) {
            self.last = (stage, all);
            let _ = ipc::send_event(channel, PROGRESS, Progress { stage, done: all, total: self.total });
        }
    }
}

fn fetch(job: &Fetch, shelf: &Mutex<Box<dyn Shelf>>, stop: &AtomicBool, fetched: &AtomicU64) -> Result<(), Failure> {
    let entry = job.entry;
    let wanted = Wanted { what: entry.id, name: entry.file, size: entry.size, sha256: &entry.sha256, url: &job.url };
    fetch_file(&wanted, shelf, stop, &mut Told::new(&job.progress, fetched, entry.size))
}

/// Fetches the files of speech that are not here, one after another.
fn fetch_speech(
    job: &Speech,
    shelf: &Mutex<Box<dyn Shelf>>,
    stop: &AtomicBool,
    fetched: &AtomicU64,
) -> Result<(), Failure> {
    let total = job.files.iter().map(|(file, _)| file.size).sum();
    let mut told = Told::new(&job.progress, fetched, total);
    for (file, url) in &job.files {
        let whole = with(shelf, |s| s.files()).iter().any(|f| f.name == file.name && f.whole);
        if whole {
            told.tell(Stage::Fetch, file.size, file.size);
        } else {
            println!("fetching {} ({} MiB) from {url}", file.name, file.size >> 20);
            let wanted = Wanted { what: file.name, name: file.name, size: file.size, sha256: &file.sha256, url };
            fetch_file(&wanted, shelf, stop, &mut told)?;
        }
        told.before += file.size;
    }
    Ok(())
}

fn fetch_file(
    wanted: &Wanted,
    shelf: &Mutex<Box<dyn Shelf>>,
    stop: &AtomicBool,
    told: &mut Told,
) -> Result<(), Failure> {
    let (name, size) = (wanted.name, wanted.size);
    let mut tell = |stage: Stage, done: u64| told.tell(stage, done, size);
    let here = with(shelf, |s| s.begin(name, size, wanted.sha256)).map_err(storage)?;
    // What is here already is read back and hashed: the check at the end
    // is of all of it.
    let mut hash = Sha256::new();
    let mut piece = vec![0u8; PIECE];
    let mut at = 0u64;
    while at < here {
        let want = usize::try_from(here - at).unwrap_or(PIECE).min(PIECE);
        let n = with(shelf, |s| s.read(name, at, &mut piece[..want])).map_err(storage)?;
        if n == 0 {
            return Err(Failure::new(ModelsError::Storage, "what was fetched before cannot be read back"));
        }
        hash.update(&piece[..n]);
        at += n as u64;
        tell(Stage::Verify, at);
        if stop.load(Ordering::Acquire) {
            with(shelf, |s| s.pause(name));
            return Err(Failure::new(ModelsError::Download, "the fetch was stopped"));
        }
    }
    if here > 0 {
        println!("{}: going on from {} MiB of {}", wanted.what, here >> 20, size >> 20);
    }
    let mut download = Download::resumed(Server { url: wanted.url, stop }, size, here, hash, |_| {});
    let mut safe = here;
    loop {
        let n = match std::io::Read::read(&mut download, &mut piece) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                // What arrived is kept, for the next time it is asked for.
                let _ = with(shelf, |s| s.checkpoint(name));
                with(shelf, |s| s.pause(name));
                return Err(Failure::new(ModelsError::Download, e.to_string()));
            }
        };
        let kept = with(shelf, |s| s.append(name, &piece[..n]));
        if let Err(e) = kept {
            with(shelf, |s| s.pause(name));
            return Err(storage(e));
        }
        let taken = download.taken();
        tell(Stage::Fetch, taken);
        if taken >= safe + CHECKPOINT || stop.load(Ordering::Acquire) {
            with(shelf, |s| s.checkpoint(name)).map_err(storage)?;
            safe = taken;
        }
        if stop.load(Ordering::Acquire) {
            with(shelf, |s| s.pause(name));
            return Err(Failure::new(ModelsError::Download, "the fetch was stopped"));
        }
    }
    tell(Stage::Verify, size);
    if let Err(why) = download.verified(wanted.sha256) {
        // Not the model that was published: none of it is kept.
        let _ = with(shelf, |s| s.remove(name));
        return Err(Failure::new(ModelsError::Download, format!("what arrived is not the model: {why}")));
    }
    with(shelf, |s| s.finish(name)).map_err(storage)
}

/// An archive as the server sends it, read as any reader is: a fetch
/// that is stopped ends it.
struct Arriving<'a, R> {
    download: R,
    stop: &'a AtomicBool,
}

impl<R: std::io::Read> std::io::Read for Arriving<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.load(Ordering::Acquire) {
            return Err(std::io::Error::other("the fetch was stopped"));
        }
        self.download.read(buf)
    }
}

/// Fetches the libraries of NVIDIA's that are not here yet.
fn fetch_cuda(
    job: &Cuda,
    shelf: &Mutex<Box<dyn Shelf>>,
    stop: &AtomicBool,
    fetched: &AtomicU64,
) -> Result<(), Failure> {
    let total = cuda::kept();
    let whole = |name: &str| with(shelf, |s| s.files()).iter().any(|f| f.name == name && f.whole);
    // What is here already counts as done.
    let mut done: u64 = cuda::libraries().filter(|l| whole(&l.kept())).map(|l| l.size).sum();
    let mut told = 0u64;
    let mut tell = |done: u64| {
        fetched.store(done, Ordering::Relaxed);
        if let (true, Some(channel)) = (done >= told + PROGRESS_STEP || done == total, &job.progress) {
            told = done;
            let _ = ipc::send_event(channel, PROGRESS, Progress { stage: Stage::Fetch, done, total });
        }
    };
    tell(done);
    for archive in &cuda::ARCHIVES {
        if archive.libraries.iter().all(|library| whole(&library.kept())) {
            continue;
        }
        let url = archive.url(job.source.as_deref());
        println!("fetching {} from {url}", archive.file);
        unpack(archive, &url, shelf, stop, &mut |more| {
            done += more;
            tell(done);
        })?;
    }
    Ok(())
}

/// Reads `archive` from `url` as far as its last library, keeping each
/// library that is not here; `arrived` is told of the bytes kept.
fn unpack(
    archive: &Archive,
    url: &str,
    shelf: &Mutex<Box<dyn Shelf>>,
    stop: &AtomicBool,
    arrived: &mut dyn FnMut(u64),
) -> Result<(), Failure> {
    let stopped = || stop.load(Ordering::Acquire);
    let failed = |e: std::io::Error| {
        let what = if stopped() { "the fetch was stopped".to_string() } else { format!("{}: {e}", archive.file) };
        Failure::new(ModelsError::Download, what)
    };
    // The archive is not checked whole: no more of it is read than the
    // libraries take. Each library is, against its own SHA-256.
    let download = Download::new(Server { url, stop }, archive.size, |_| {});
    let mut tar = Tar::new(Xz::new(Arriving { download, stop }));
    let mut piece = vec![0u8; PIECE];
    let mut left = archive.libraries.len();
    while left > 0 {
        let Some(member) = tar.member().map_err(failed)? else { break };
        let Some(library) = archive.library(&member.path).filter(|_| member.file) else { continue };
        left -= 1;
        let name = library.kept();
        if with(shelf, |s| s.files()).iter().any(|f| f.name == name && f.whole) {
            continue;
        }
        if member.size != library.size {
            return Err(Failure::new(
                ModelsError::Download,
                format!("{} is not the size NVIDIA published", library.name),
            ));
        }
        // What an earlier fetch left of it is none of this stream's.
        let _ = with(shelf, |s| s.remove(&name));
        with(shelf, |s| s.begin(&name, library.size, &library.sha256)).map_err(storage)?;
        let mut hash = Sha256::new();
        let kept = loop {
            let n = match tar.read(&mut piece) {
                Ok(0) => break Ok(()),
                Ok(n) => n,
                Err(e) => break Err(failed(e)),
            };
            hash.update(&piece[..n]);
            if let Err(e) = with(shelf, |s| s.append(&name, &piece[..n])) {
                break Err(storage(e));
            }
            arrived(n as u64);
        };
        let same = hash.finalize().as_slice() == library.sha256;
        let result = match kept {
            Ok(()) if same => with(shelf, |s| s.finish(&name)).map_err(storage),
            Ok(()) => {
                Err(Failure::new(ModelsError::Download, format!("{} is not what NVIDIA published", library.name)))
            }
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            let _ = with(shelf, |s| s.remove(&name));
            return Err(e);
        }
        println!("{} is kept ({} MiB)", library.name, library.size >> 20);
    }
    match left {
        0 => Ok(()),
        _ => Err(Failure::new(ModelsError::Download, format!("{} lacks a library it should hold", archive.file))),
    }
}
