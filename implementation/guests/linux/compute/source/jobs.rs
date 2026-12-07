// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! People's programs on the cards.
//!
//! A program is a Linux process of a Linux user that is not the
//! administrator, started in its home, which Linux sees through the
//! connection to Veda's files that came with it ([`crate::files::home`]).
//! One account's programs run at a time: a home is one account's, and
//! every Linux user could try another's while it is mounted.
//!
//! The models service's engine is no account's
//! (`proto::compute::ENGINE_USER`): it runs as a user of its own, in a
//! place of its own that the service's connection shows it
//! (`proto::compute::ENGINE_HOME`), beside whichever account's home is
//! mounted. Each is the other's to try and not to open: a mount's files
//! are its user's alone ([`crate::files::home`]).
//!
//! # A program's own view
//!
//! A program has a view of the processes of its own (a PID namespace), so
//! that when it ends, however it ends, everything it started ends with it;
//! and a view of the mounted files of its own, with a `/tmp` and a
//! `/dev/shm` that no other program sees and that go when it ends. Two
//! small processes, both this same program, stand around it:
//!
//! - `compute job` ([`supervise`]) is started by the service in the GPU
//!   VM's own view, makes the new views and starts the next in them.
//! - `compute job-first` ([`first`]) is the first process of the new
//!   view. It mounts what is the program's alone, starts the program as
//!   its person, and waits for it. Linux hands the first process of a view
//!   only the signals it has asked for, so a program in that place could
//!   not be interrupted unless it had been written for it: the program is
//!   the second process, and is interrupted as anywhere.
//!
//! A signal for the program is sent to `compute job`, which hands it to
//! `compute job-first`, which hands it to every process of the view (as a
//! terminal's Control-C reaches all of what runs in it). Ending `compute
//! job` ends the view: Linux ends `compute job-first` with it, and with
//! that everything else.
//!
//! How the program ended is written by `compute job-first` into a pipe the
//! service reads ([`REPORT`]): its exit status, or the signal that ended
//! it, which the exit status of a process in between could not say apart.
//!
//! # What it reads and writes
//!
//! What the program writes goes to whoever started it as events on the
//! program's channel, and what they send comes to its input
//! ([`proto::compute::stream`]): three threads carry them, and a fourth
//! waits for the end. A reader that falls behind slows the program, as a
//! full pipe does: nothing is dropped, and nothing piles up beyond what a
//! channel holds. Only what a program that was ended by force had still
//! to say is dropped, where no one reads it.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use abi::signals;
use guest_compute::start;
use ipc::{Bytes, Decode};
use proto::compute::stream::{self, Ended, Signal};
use proto::compute::{ComputeError, ENGINE_HOME, ENGINE_USER, Failure, PROGRAM_ENDED, Program, STREAM_BYTES};
use runtime::object::Channel;

use crate::files::Mounted;

/// The name a program is to see as its own (its first argument), which
/// the processes around it are told in their environment and do not hand
/// on.
const ARGV0: &str = "VEDA_COMPUTE_ARGV0";
/// The descriptor of the pipe `compute job-first` writes how the program
/// ended into: told the same way, and closed to the program.
const REPORT: &str = "VEDA_COMPUTE_REPORT";

/// How long a thread that carries a program's output waits for whoever
/// reads it before it looks whether the program was ended by force.
const LOOK: Duration = Duration::from_millis(250);

/// The programs running, by job; the home an account's are in, which is
/// one account's at a time; and the engine's place.
#[derive(Default)]
pub struct Jobs {
    running: Arc<Mutex<BTreeMap<u64, Arc<Process>>>>,
    home: Option<Home>,
    engine: Option<Home>,
}

/// A home Linux sees: whose it is, and the mount.
struct Home {
    path: String,
    user: u32,
    mounted: Mounted,
}

/// A program's `compute job` process, which stands for the program.
struct Process {
    pid: u32,
    /// The Linux user it runs as.
    user: u32,
    /// The process has ended. Its number stays its own until that is
    /// said here, with this held: a signal sent with it held and the
    /// process not ended reaches this process and no other.
    ended: Mutex<bool>,
    /// The program was ended by force: what it had still to say need not
    /// be waited with.
    forced: AtomicBool,
}

impl Process {
    /// Sends the process a signal, unless it has ended.
    fn signal(&self, signal: i32) {
        if signal == libc::SIGKILL {
            self.forced.store(true, Ordering::Relaxed);
        }
        let ended = self.ended.lock().unwrap_or_else(|e| e.into_inner());
        if !*ended {
            // SAFETY: the call takes two numbers.
            unsafe { libc::kill(self.pid as i32, signal) };
        }
    }

    /// Waits for the process's end without taking its exit status, so
    /// that its number is not given to another process; then says it has
    /// ended.
    fn wait(&self) {
        loop {
            // SAFETY: an all-zero `siginfo_t` is one; the call fills it.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: the call writes to `info`, which lives through it.
            let waited = unsafe { libc::waitid(libc::P_PID, self.pid, &mut info, libc::WEXITED | libc::WNOWAIT) };
            if waited == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                break;
            }
        }
        *self.ended.lock().unwrap_or_else(|e| e.into_inner()) = true;
    }
}

/// Sends an event, waiting while the channel is full; `false` once the
/// other end is gone, or `give_up` says to wait no longer.
fn send<T: ipc::Encode + Clone>(channel: &Channel, ordinal: u32, payload: T, give_up: impl Fn() -> bool) -> bool {
    loop {
        match ipc::send_event(channel, ordinal, payload.clone()) {
            Ok(()) => return true,
            Err(ipc::IpcError::Kernel(abi::Error::ShouldWait)) => {
                let waited =
                    channel.wait(signals::WRITABLE | signals::PEER_CLOSED, runtime::time::deadline_after(LOOK));
                match waited {
                    Ok(_) => {}
                    Err(abi::Error::TimedOut) if !give_up() => {}
                    Err(_) => return false,
                }
            }
            Err(_) => return false,
        }
    }
}

/// The locales the GPU VM's C library has files for: the directories
/// where it looks for them, each a locale by its name. None where there is
/// no such place: C's own is all there is then.
fn locales() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(start::LOCALE_FILES) else { return Vec::new() };
    entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok()).collect()
}

/// This program's own file, to start it again as one of the processes
/// around a person's program: by its path, so that Linux names those
/// processes after it (`compute`) wherever it lists them.
fn this_program() -> std::path::PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "/proc/self/exe".into())
}

/// A pipe: the end that is read and the end that is written, both closed
/// to programs that are started.
fn pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut ends = [0; 2];
    // SAFETY: the call writes two descriptors into `ends`.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the descriptors are new and no one else's.
    Ok(unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) })
}

impl Jobs {
    /// How many programs run.
    pub fn count(&self) -> usize {
        self.running.lock().map_or(0, |r| r.len())
    }

    /// Ends every program, as Linux's `SIGKILL` does, and lets go of
    /// their home.
    pub fn clear(&mut self) {
        if let Ok(running) = self.running.lock() {
            for process in running.values() {
                process.signal(libc::SIGKILL);
            }
        }
        for place in [self.home.take(), self.engine.take()].into_iter().flatten() {
            place.mounted.let_go();
        }
    }

    /// How many programs run that are the engine's (`engine`), or that
    /// are accounts'.
    fn count_of(&self, engine: bool) -> usize {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        running.values().filter(|p| (p.user == ENGINE_USER) == engine).count()
    }

    /// Mounts the engine's place for it, through `files`, in place of
    /// what an earlier engine was shown: the service shows each engine
    /// its own files, through a connection of its own.
    fn enter_engine(&mut self, home: &str, files: Channel) -> Result<(), Failure> {
        if home != ENGINE_HOME {
            return Err(Failure::new(ComputeError::Invalid, "the engine's place is not the engine's"));
        }
        if self.count_of(true) > 0 {
            return Err(Failure::new(ComputeError::Busy, "an engine is running"));
        }
        if let Some(other) = self.engine.take() {
            other.mounted.let_go();
        }
        let mounted = crate::files::home(files, home, ENGINE_USER)?;
        self.engine = Some(Home { path: home.to_string(), user: ENGINE_USER, mounted });
        Ok(())
    }

    /// Makes `home` the home programs are in: mounted for `user` through
    /// `files`, in place of another account's, which is let go of first
    /// (while its programs run, the new one is refused).
    fn enter(&mut self, home: &str, user: u32, files: Channel) -> Result<(), Failure> {
        if user == ENGINE_USER {
            return self.enter_engine(home, files);
        }
        if home == ENGINE_HOME || home.starts_with(&format!("{ENGINE_HOME}/")) {
            return Err(Failure::new(ComputeError::Invalid, "the home is the engine's place"));
        }
        if self.home.as_ref().is_some_and(|mounted| mounted.path == home && mounted.user == user) {
            // The home is mounted already, through the connection its
            // first program came with.
            return Ok(());
        }
        if self.count_of(false) > 0 {
            return Err(Failure::new(ComputeError::Busy, "another account's programs are running"));
        }
        if let Some(other) = self.home.take() {
            other.mounted.let_go();
        }
        let mounted = crate::files::home(files, home, user)?;
        self.home = Some(Home { path: home.to_string(), user, mounted });
        // Who the programs run as, for their C library.
        let (passwd, group) = start::accounts(home, user);
        for (file, text) in [("/etc/passwd", passwd), ("/etc/group", group)] {
            if let Err(e) = std::fs::write(file, text) {
                println!("compute: {file} could not be written ({e}): programs do not find their account by name");
            }
        }
        Ok(())
    }

    /// Starts `program` as `job`, for the Linux user `user`; `events` is
    /// told when it has ended. The home's files are mounted with the first
    /// program of a home, and stay while programs of it follow.
    pub fn run(&mut self, job: u64, user: u32, program: Program, events: &Arc<Channel>) -> Result<(), Failure> {
        let Program { file, arguments, environment, directory, home, files, stream } = program;
        start::check(user, &file, &arguments, &environment, &directory, &home)?;
        let home = home.trim_end_matches('/').to_string();
        self.enter(&home, user, files)?;
        let environment = start::environment(&environment, &home, &locales());
        let path = start::resolve(&file, &directory, &environment, |p| Path::new(p).is_file())
            .ok_or_else(|| Failure::new(ComputeError::Program, format!("{file}: no such program")))?;
        let failed = |e: std::io::Error| Failure::new(ComputeError::Program, format!("{path}: {e}"));
        let (report, told) = pipe().map_err(failed)?;
        // This program again, as `compute job`.
        let mut command = Command::new(this_program());
        command
            .arg0("compute")
            .arg("job")
            .arg(user.to_string())
            .arg(&directory)
            .arg(&path)
            .args(arguments.iter().skip(1));
        command.env_clear().envs(environment.iter().map(|(name, value)| (name, value)));
        command.env(ARGV0, arguments.first().unwrap_or(&file));
        command.env(REPORT, told.as_raw_fd().to_string());
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let kept = told.as_raw_fd();
        // SAFETY: between `fork` and `exec` the closure makes one system
        // call, on numbers.
        unsafe {
            command.pre_exec(move || {
                // The pipe's writing end stays open to `compute job`.
                if libc::fcntl(kept, libc::F_SETFD, 0) == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
            });
        }
        let mut child = command.spawn().map_err(failed)?;
        drop(told);
        let process =
            Arc::new(Process { pid: child.id(), user, ended: Mutex::new(false), forced: AtomicBool::new(false) });
        if let Ok(mut running) = self.running.lock() {
            running.insert(job, process.clone());
        }
        println!("compute: job {job}: {path} as user {user}");
        let stream = Arc::new(stream);
        let outputs: Vec<_> = [
            child.stdout.take().map(|pipe| relay(pipe, stream.clone(), stream::OUTPUT, process.clone())),
            child.stderr.take().map(|pipe| relay(pipe, stream.clone(), stream::ERRORS, process.clone())),
        ]
        .into_iter()
        .flatten()
        .collect();
        if let Some(input) = child.stdin.take() {
            let (stream, process) = (stream.clone(), process.clone());
            std::thread::spawn(move || feed(input, &stream, &process));
        }
        let (running, events) = (self.running.clone(), events.clone());
        std::thread::spawn(move || end(job, child, &process, File::from(report), outputs, &stream, &running, &events));
        Ok(())
    }
}

/// Carries what a program writes to a pipe to whoever started it, until
/// the pipe ends or they are gone.
fn relay(
    mut pipe: impl Read + Send + 'static,
    stream: Arc<Channel>,
    ordinal: u32,
    process: Arc<Process>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buffer = vec![0; STREAM_BYTES];
        while let Ok(n) = pipe.read(&mut buffer) {
            let Some(bytes) = buffer.get(..n).filter(|bytes| !bytes.is_empty()) else { break };
            if !send(&stream, ordinal, Bytes(bytes.to_vec()), || process.forced.load(Ordering::Relaxed)) {
                break;
            }
        }
    })
}

/// Carries what whoever started a program sends to it: bytes for its
/// input, the input's end, and signals. Their end of the channel closing
/// ends the program.
fn feed(input: ChildStdin, stream: &Channel, process: &Process) {
    let mut input = Some(input);
    loop {
        let Ok(mut message) = stream.read_blocking(abi::DEADLINE_INFINITE) else {
            process.signal(libc::SIGKILL);
            return;
        };
        let Ok((header, mut payload)) = ipc::open(&mut message) else { continue };
        match header.ordinal {
            stream::INPUT => {
                if let (Ok(Bytes(bytes)), Some(pipe)) = (Bytes::decode(&mut payload), input.as_mut())
                    && pipe.write_all(&bytes).is_err()
                {
                    // The program closed its input, or is gone.
                    input = None;
                }
            }
            stream::INPUT_END => input = None,
            stream::SIGNAL => match Signal::decode(&mut payload) {
                Ok(Signal::Interrupt) => process.signal(libc::SIGINT),
                Ok(Signal::Terminate) => process.signal(libc::SIGTERM),
                Ok(Signal::Kill) => process.signal(libc::SIGKILL),
                Err(_) => {}
            },
            _ => {}
        }
    }
}

/// Waits for a program's end, then for all it wrote to be carried, and
/// says how it ended: to whoever started it, and to the compute service.
#[allow(clippy::too_many_arguments)]
fn end(
    job: u64,
    mut child: Child,
    process: &Process,
    mut report: File,
    outputs: Vec<std::thread::JoinHandle<()>>,
    stream: &Channel,
    running: &Mutex<BTreeMap<u64, Arc<Process>>>,
    events: &Channel,
) {
    process.wait();
    let status = child.wait();
    for output in outputs {
        let _ = output.join();
    }
    // What `compute job-first` wrote of the program, if it came to that;
    // else how `compute job` itself ended.
    let mut said = [0u8; 8];
    let ended = match (report.read_exact(&mut said), status) {
        (Ok(()), _) => {
            let number = |at: usize| i32::from_le_bytes([said[at], said[at + 1], said[at + 2], said[at + 3]]);
            Ended { status: number(0), signal: number(4), problem: String::new() }
        }
        (Err(_), Ok(status)) => Ended {
            status: status.code().unwrap_or(-1),
            signal: status.signal().unwrap_or(0),
            problem: if status.success() { String::new() } else { "the program was not started".into() },
        },
        (Err(_), Err(e)) => Ended { status: -1, signal: 0, problem: e.to_string() },
    };
    println!("compute: job {job} ended (status {}, signal {})", ended.status, ended.signal);
    send(stream, stream::ENDED, ended, || process.forced.load(Ordering::Relaxed));
    if let Ok(mut running) = running.lock() {
        running.remove(&job);
    }
    send(events, PROGRAM_ENDED, job, || false);
}

/// The process signals are handed on to: for the handler.
static NEXT: AtomicI32 = AtomicI32::new(0);

/// Hands a signal on: to the process [`NEXT`] names, or to every process
/// of this view where it names all (-1).
extern "C" fn hand_on(signal: libc::c_int) {
    let next = NEXT.load(Ordering::Relaxed);
    if next != 0 {
        // SAFETY: `kill` takes two numbers, and may be called from a
        // signal handler.
        unsafe { libc::kill(next, signal) };
    }
}

/// Has the signals that ask a program to stop or to end handed on to
/// `next`.
fn hand_signals_on(next: i32) {
    NEXT.store(next, Ordering::Relaxed);
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
        // SAFETY: the handler makes one system call that a handler may.
        unsafe { libc::signal(signal, hand_on as extern "C" fn(libc::c_int) as libc::sighandler_t) };
    }
}

/// The exit status that says how a process ended, as a shell says it: its
/// own, or 128 and the number of the signal that ended it.
fn as_a_shell_says(status: i32, signal: i32) -> i32 {
    if signal != 0 { 128 + signal } else { status }
}

/// `compute job USER DIRECTORY FILE ARGUMENTS...`: makes a view of the
/// processes and one of the mounted files for the program, starts
/// `compute job-first` in them, hands on the signals to interrupt and to
/// end, and ends as that ended. Should this process be ended itself,
/// Linux ends `compute job-first`, and with it all of the view. Returns
/// the status to end with.
pub fn supervise(arguments: &[String]) -> i32 {
    // SAFETY: the call takes a number; the views are this process's
    // children's from here on, and the files' this process's too.
    if unsafe { libc::unshare(libc::CLONE_NEWPID | libc::CLONE_NEWNS) } != 0 {
        eprintln!("compute: no view of its own for the program: {}", std::io::Error::last_os_error());
        return 127;
    }
    let mut command = Command::new(this_program());
    command.arg0("compute").arg("job-first").args(arguments);
    // SAFETY: between `fork` and `exec` the closure makes one system
    // call, on numbers.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("compute: the program's view could not be entered: {e}");
            return 127;
        }
    };
    hand_signals_on(child.id() as i32);
    match child.wait() {
        Ok(status) => as_a_shell_says(status.code().unwrap_or(1), status.signal().unwrap_or(0)),
        Err(_) => 1,
    }
}

/// Mounts a file system of `kind` at `at`, with `options`.
fn mount(kind: &std::ffi::CStr, at: &std::ffi::CStr, flags: libc::c_ulong, options: &std::ffi::CStr) -> bool {
    // SAFETY: the call reads its strings, which live through it.
    unsafe { libc::mount(kind.as_ptr(), at.as_ptr(), kind.as_ptr(), flags, options.as_ptr().cast()) == 0 }
}

/// What is the program's alone among the mounted files: nothing it
/// mounts or unmounts reaches the rest of the GPU VM, its `/proc` shows
/// its own processes, and its `/tmp` and `/dev/shm` are its own and gone
/// with it, each as large as a quarter of the GPU VM's memory at most.
fn own_files() -> Result<(), String> {
    let failed = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    // SAFETY: the call reads its one string, which is constant.
    let private = unsafe {
        libc::mount(
            std::ptr::null(),
            c"/".as_ptr(),
            std::ptr::null(),
            libc::MS_REC | libc::MS_PRIVATE,
            std::ptr::null(),
        )
    };
    if private != 0 {
        return Err(failed("the program's view of the files"));
    }
    let plain = libc::MS_NOSUID | libc::MS_NODEV;
    if !mount(c"proc", c"/proc", plain | libc::MS_NOEXEC, c"") {
        return Err(failed("/proc"));
    }
    for at in [c"/tmp", c"/dev/shm"] {
        if !mount(c"tmpfs", at, plain, c"mode=1777,size=25%") {
            return Err(failed(&at.to_string_lossy()));
        }
    }
    Ok(())
}

/// `compute job-first USER DIRECTORY FILE ARGUMENTS...`: the first
/// process of a program's view. Mounts what is the program's alone,
/// starts the program as Linux user `USER` (a group of the same number,
/// and no other) in `DIRECTORY`, with no way to the administrator's
/// rights; hands every process of the view the signals to interrupt and
/// to end; takes the exit status of whatever ends in the view, as its
/// first process has to; and when the program has ended, writes how into
/// the pipe it was given and ends the same way, which ends the view.
/// Returns the status to end with.
pub fn first(arguments: &[String]) -> i32 {
    let [user, directory, file, rest @ ..] = arguments else {
        eprintln!("compute: job USER DIRECTORY FILE ARGUMENTS...");
        return 127;
    };
    let Ok(user) = user.parse::<u32>() else { return 127 };
    if user < start::FIRST_USER {
        eprintln!("compute: programs do not run as the system's own users");
        return 127;
    }
    // The pipe is this process's: the program does not have it.
    let report: Option<RawFd> = std::env::var(REPORT).ok().and_then(|fd| fd.parse().ok());
    if let Some(report) = report {
        // SAFETY: the call takes numbers.
        unsafe { libc::fcntl(report, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    let say = |status: i32, signal: i32| {
        if let Some(report) = report {
            let mut said = [0u8; 8];
            said[..4].copy_from_slice(&status.to_le_bytes());
            said[4..].copy_from_slice(&signal.to_le_bytes());
            // SAFETY: the call reads `said`, which lives through it.
            unsafe { libc::write(report, said.as_ptr().cast(), said.len()) };
        }
        as_a_shell_says(status, signal)
    };
    if let Err(why) = own_files() {
        eprintln!("compute: {why}");
        return 127;
    }
    let mut command = Command::new(file);
    command.args(rest).current_dir(directory).env_remove(ARGV0).env_remove(REPORT);
    if let Ok(name) = std::env::var(ARGV0) {
        command.arg0(name);
    }
    // The person's user and group, and no other group; then the
    // directory, which is entered as that user.
    command.uid(user).gid(user);
    // SAFETY: between `fork` and `exec` the closure makes one system
    // call, on numbers.
    unsafe {
        command.pre_exec(|| {
            // No way back to more rights, through any program it starts.
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
    let program = match command.spawn() {
        Ok(child) => child.id() as i32,
        Err(e) => {
            // Linux says of a program whose loader is missing what it
            // says of a missing program.
            let missing = e.kind() == std::io::ErrorKind::NotFound;
            if missing && Path::new(file).is_file() {
                eprintln!("{file}: the program needs a loader or an interpreter that this system does not have");
            } else {
                eprintln!("{file}: {e}");
            }
            // As a shell says it: not found, or not to be run.
            return say(if missing { 127 } else { 126 }, 0);
        }
    };
    hand_signals_on(-1);
    loop {
        let mut status = 0;
        // SAFETY: the call writes to `status`, which lives through it.
        let ended = unsafe { libc::waitpid(-1, &mut status, 0) };
        if ended == program {
            return if libc::WIFSIGNALED(status) {
                say(-1, libc::WTERMSIG(status))
            } else {
                say(libc::WEXITSTATUS(status), 0)
            };
        }
        if ended < 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return say(-1, 0);
        }
    }
}
