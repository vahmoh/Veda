// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The engine: the program a model runs in, and the thread that starts
//! it, hands it conversations and stops it.
//!
//! One model is loaded at a time, and one conversation answered at a
//! time: a model takes gigabytes of memory, and all of the processors or
//! the card while it answers. A conversation for another model than the
//! one loaded has the engine started again with that one. An engine
//! nothing has been asked of for a while is stopped: its memory is the
//! computer's again.
//!
//! **On the processors**, the engine is a program of Veda's
//! (`/system/models/llama-server`; llama.cpp's server, from its port).
//! It is started with nothing but three pipes and the model: the model's
//! memory as a descriptor it can only read (`/dev/fd/N`), which it maps
//! and so shares with the shelf where the shelf keeps the model in
//! memory. The first thing it does is give up the file system, every
//! service and starting programs, for good (Veda's patch); what a model
//! or a conversation makes it do after that, it does with nothing.
//!
//! What the engine says is read as [`models::wire`] has it. Its standard
//! error is its log: the service keeps its last lines, and says them
//! when the engine ends without being asked to.
//!
//! The voice and the listener are programs started the same way, each by
//! a thread of its own (`voice`, `ears`): what starts a program with its
//! model's memory and hears its lines is here for all three ([`memory_of`],
//! [`readable`], [`spawn`], [`until_ready`]).

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::FileExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use abi::signals;
use ipc::IpcError;
use models::catalogue::Entry;
use models::fit::Plan;
use models::patience::{Next, Patience};
use models::wire::{self, Events, Said};
use proto::models::{Engine as EngineState, Failure, ModelsError, Placement, chat};
use runtime::object::{Channel, Event};
use runtime::println;

use crate::shelf::Shelf;
use crate::{Board, Done};

/// How long the engine has to load a model, once it has it.
pub const LOAD_TIME: Duration = Duration::from_secs(600);
/// How long it may say nothing in the middle of a conversation (a long
/// one is read before the first word of the answer comes).
const QUIET_TIME: Duration = Duration::from_secs(600);
/// How long the engine has to end an answer it was told to stop.
pub const STOP_TIME: Duration = Duration::from_secs(15);
/// How long it has to say whether it is ready.
const HEALTH_TIME: Duration = Duration::from_secs(30);
/// How often what waits on the engine looks at who is waiting for it.
pub const LOOK: Duration = Duration::from_millis(200);
/// How long a program has to end once its input has.
const END_TIME: Duration = Duration::from_secs(5);
/// The most lines a program has said that wait to be heard: it says the
/// next once there is room, so that one that talks without end takes no
/// more memory than these do.
const LINES_WAITING: usize = 16;
/// How long a caller may leave an answer's pieces unread before the
/// answer is stopped.
const UNREAD_TIME: Duration = Duration::from_secs(30);
/// The lines of the engine's log that are kept.
const LOG_LINES: usize = 24;
/// The bytes read from the shelf at a time, for a model that is read
/// into memory.
const PIECE: usize = 1 << 20;

/// Something for the engine to do. A `ticket` names the call it answers.
pub enum Job {
    /// Answer a conversation (`body`, as the engine takes it) with model
    /// `entry`, started as `plan` says if it is not the one loaded.
    Chat {
        ticket: u64,
        entry: &'static Entry,
        plan: Plan,
        body: String,
        answer: Channel,
    },
    Load {
        ticket: u64,
        entry: &'static Entry,
        plan: Plan,
    },
    /// Stop the engine.
    Unload {
        ticket: Option<u64>,
    },
}

/// What the service says of the engine.
#[derive(Debug, Clone)]
pub struct State {
    pub engine: EngineState,
    /// The model loaded or being loaded.
    pub loaded: String,
    pub placement: Placement,
    pub window: u32,
    /// What the engine was started with, while a model is loaded.
    pub plan: Option<Plan>,
    /// Why the engine ended, if it did without being asked to.
    pub problem: String,
}

/// The programs the engine can be.
#[derive(Debug, Clone)]
pub struct Programs {
    /// Veda's own, for this computer's processors; `None` where the
    /// system has none they can run.
    pub native: Option<String>,
    /// How long an engine stays that nothing is asked of.
    pub idle: Duration,
    /// The engine runs in the GPU VM whether or not a model is planned
    /// for the card (`models.in-gpu-vm`).
    pub in_gpu_vm: bool,
}

/// The service's handle on the engine.
pub struct Engine {
    jobs: Sender<Job>,
    pub state: Arc<Mutex<State>>,
}

impl Engine {
    pub fn start(shelf: Arc<Mutex<Box<dyn Shelf>>>, board: Arc<Board>, programs: Programs) -> Option<Engine> {
        let (jobs, taken) = mpsc::channel();
        let state = Arc::new(Mutex::new(State {
            engine: EngineState::Off,
            loaded: String::new(),
            placement: Placement::Processor,
            window: 0,
            plan: None,
            problem: String::new(),
        }));
        let theirs = state.clone();
        std::thread::Builder::new()
            .name("models-engine".into())
            .stack_size(1 << 20)
            .spawn(move || Worker { shelf, board, state: theirs, programs, running: None }.work(&taken))
            .ok()?;
        Some(Engine { jobs, state })
    }

    /// Gives the engine something to do; `false` if its thread is gone.
    pub fn give(&self, job: Job) -> bool {
        self.jobs.send(job).is_ok()
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// What was heard from the engine within a while.
pub enum Heard {
    Line(String),
    /// It ended.
    Ended,
    Nothing,
}

/// An engine that runs: a way to say a line to it and to hear its lines.
pub trait Link {
    fn say(&mut self, line: &str) -> bool;
    fn hear(&mut self, within: Duration) -> Heard;
    /// The last lines of its log.
    fn log(&self) -> String;
    /// Ends it.
    fn stop(&mut self);
}

/// The engine as a program of Veda's.
pub struct Native {
    child: Child,
    input: Option<ChildStdin>,
    said: Receiver<Option<String>>,
    log: Arc<Mutex<VecDeque<String>>>,
}

impl Link for Native {
    fn say(&mut self, line: &str) -> bool {
        self.input.as_mut().is_some_and(|input| input.write_all(line.as_bytes()).and_then(|()| input.flush()).is_ok())
    }

    fn hear(&mut self, within: Duration) -> Heard {
        match self.said.recv_timeout(within) {
            Ok(Some(line)) => Heard::Line(line),
            Ok(None) | Err(RecvTimeoutError::Disconnected) => Heard::Ended,
            Err(RecvTimeoutError::Timeout) => Heard::Nothing,
        }
    }

    fn log(&self) -> String {
        let log = self.log.lock().unwrap_or_else(|e| e.into_inner());
        log.iter().cloned().collect::<Vec<_>>().join(" | ")
    }

    /// The end of its input asks it to end, which it does in order; one
    /// that does not within a few seconds is ended.
    fn stop(&mut self) {
        self.input = None;
        let until = Instant::now() + END_TIME;
        while Instant::now() < until {
            if matches!(self.child.try_wait(), Ok(Some(_)) | Err(_)) {
                return;
            }
            // What it still says is for nobody, but it could not end if it
            // waited to say it.
            if matches!(self.hear(LOOK), Heard::Ended) {
                std::thread::sleep(LOOK / 10);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn engine_failure(detail: impl Into<String>) -> Failure {
    Failure::new(ModelsError::Engine, detail)
}

/// A descriptor of memory with all of the file `name` (`size` bytes) in
/// it, read from the shelf.
fn read_into_memory(shelf: &Mutex<Box<dyn Shelf>>, name: &str, size: u64) -> Result<File, Failure> {
    let storage = |what: &str, e: &dyn std::fmt::Display| Failure::new(ModelsError::Storage, format!("{what}: {e}"));
    // SAFETY: the name is a C string, and the call takes nothing else of
    // this program's.
    let fd = unsafe { libc::memfd_create(c"model".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(storage("no memory file", &std::io::Error::last_os_error()));
    }
    // SAFETY: the descriptor is new, and this value's alone.
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(size).map_err(|e| storage("no memory for the model", &e))?;
    let mut piece = vec![0u8; PIECE];
    let mut at = 0u64;
    while at < size {
        let want = usize::try_from(size - at).unwrap_or(PIECE).min(PIECE);
        let n = {
            let mut shelf = shelf.lock().unwrap_or_else(|e| e.into_inner());
            shelf.read(name, at, &mut piece[..want]).map_err(|e| storage("the model", &e))?
        };
        if n == 0 {
            return Err(Failure::new(ModelsError::Storage, "the model's file ends early"));
        }
        file.write_all_at(&piece[..n], at).map_err(|e| storage("no memory for the model", &e))?;
        at += n as u64;
    }
    Ok(file)
}

/// The memory the whole file `name` (`size` bytes) is in: the shelf's own
/// where it keeps the file in memory, else read from the shelf now.
pub fn memory_of(shelf: &Mutex<Box<dyn Shelf>>, name: &str, size: u64) -> Result<File, Failure> {
    let shared = {
        let shelf = shelf.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the shelf's descriptor is open while the shelf is
        // locked; the copy made of it here is this function's own.
        shelf.memory(name).map(|fd| unsafe { libc::dup(fd) }).filter(|&fd| fd >= 0)
    };
    match shared {
        // SAFETY: a new descriptor, this value's alone.
        Some(fd) => Ok(unsafe { File::from_raw_fd(fd) }),
        None => read_into_memory(shelf, name, size),
    }
}

/// A descriptor a program that is started can read `model`'s memory
/// through and nothing more: opened anew, for reading, where the one here
/// can be written; the program names it `/dev/fd/N`. It is this
/// program's until it is dropped, which is once the other has started.
pub fn readable(model: &File) -> Result<File, Failure> {
    let readable = File::open(format!("/dev/fd/{}", model.as_raw_fd()))
        .map_err(|e| engine_failure(format!("the model's memory cannot be handed over: {e}")))?;
    // SAFETY: a descriptor of this program's; it is to be the engine's
    // too, which a descriptor closed when a program starts is not.
    if unsafe { libc::fcntl(readable.as_raw_fd(), libc::F_SETFD, 0) } != 0 {
        return Err(engine_failure("the model's memory cannot be handed over"));
    }
    Ok(readable)
}

/// Starts Veda's engine `program` with `model`'s memory, as `plan` says.
fn start_native(program: &str, id: &str, model: &File, plan: &Plan) -> Result<Native, Failure> {
    let readable = readable(model)?;
    let fd = readable.as_raw_fd();
    let mut command = Command::new(program);
    command
        .args(["--host", "stdio", "--model", &format!("/dev/fd/{fd}"), "--alias", id])
        .args(["--ctx-size", &plan.window.to_string(), "--threads", &plan.threads.to_string()])
        // One conversation at a time, the whole room its own; nothing of
        // an earlier one kept in memory beside the conversation's own
        // cache; none of the server's pages, tools or other doors.
        .args(["--parallel", "1", "--cache-ram", "0", "--gpu-layers", "0", "--no-webui"]);
    spawn(command, program, None)
}

/// Starts `command` (the program `program`) with nothing of this
/// program's but three pipes and the descriptors it was told of, and
/// hears its lines; `heard`, if given, is signalled when it has said one.
/// What was handed over is to be dropped here once this returns.
pub fn spawn(mut command: Command, program: &str, heard: Option<Arc<Event>>) -> Result<Native, Failure> {
    command.env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| engine_failure(format!("{program} did not start: {e}")))?;
    let (input, output, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(output), Some(errors)) = (output, errors) else {
        let _ = child.kill();
        return Err(engine_failure("the engine started without its pipes"));
    };
    let (tell, said) = mpsc::sync_channel(LINES_WAITING);
    let reading =
        std::thread::Builder::new().name("models-engine-output".into()).stack_size(256 << 10).spawn(move || {
            let mut output = BufReader::new(output);
            loop {
                let mut line = Vec::new();
                let read = (&mut output).take(wire::MAX_LINE as u64).read_until(b'\n', &mut line);
                // The end of its output, or a line longer than any of the
                // protocol's: it is heard no more.
                let line = if matches!(read, Ok(n) if n > 0) && line.last() == Some(&b'\n') {
                    Some(String::from_utf8_lossy(&line).into_owned())
                } else {
                    None
                };
                let (ended, gone) = (line.is_none(), tell.send(line).is_err());
                if let Some(heard) = &heard {
                    let _ = heard.signal();
                }
                if ended || gone {
                    return;
                }
            }
        });
    let log = Arc::new(Mutex::new(VecDeque::with_capacity(LOG_LINES)));
    let kept = log.clone();
    let logging = std::thread::Builder::new().name("models-engine-log".into()).stack_size(256 << 10).spawn(move || {
        for line in BufReader::new(errors.take(64 << 20)).lines().map_while(Result::ok) {
            let mut log = kept.lock().unwrap_or_else(|e| e.into_inner());
            if log.len() == LOG_LINES {
                log.pop_front();
            }
            log.push_back(line.chars().take(200).collect());
        }
    });
    if reading.is_err() || logging.is_err() {
        let _ = child.kill();
        return Err(engine_failure("no thread to hear the engine with"));
    }
    Ok(Native { child, input, said, log })
}

/// The engine that runs, and what it was started with.
struct Running {
    id: &'static str,
    plan: Plan,
    link: Box<dyn Link>,
    /// The number of the next request.
    next: u64,
}

struct Worker {
    shelf: Arc<Mutex<Box<dyn Shelf>>>,
    board: Arc<Board>,
    state: Arc<Mutex<State>>,
    programs: Programs,
    running: Option<Running>,
}

/// Asks the program behind `link` whether it is ready until it is: it
/// answers "loading" until its model is loaded. The number of the next
/// request, or why it never was ready, in words.
pub fn until_ready(link: &mut dyn Link) -> Result<u64, String> {
    let until = Instant::now() + LOAD_TIME;
    let mut next = 1u64;
    loop {
        if !link.say(&wire::request(next, wire::HEALTH, None)) {
            return Err(format!("the engine ended while it loaded the model: {}", link.log()));
        }
        let asked = Instant::now();
        let status = loop {
            match link.hear(LOOK) {
                Heard::Line(line) => {
                    if let Said::Whole { id, status, .. } = wire::said(&line)
                        && id == next
                    {
                        break status;
                    }
                }
                Heard::Ended => return Err(format!("the engine ended while it loaded the model: {}", link.log())),
                Heard::Nothing => {}
            }
            if asked.elapsed() >= HEALTH_TIME {
                return Err("the engine does not answer".into());
            }
        };
        next += 1;
        match status {
            200 => return Ok(next),
            _ if Instant::now() < until => std::thread::sleep(LOOK),
            _ => return Err("the engine took too long to load the model".into()),
        }
    }
}

/// Whether whoever holds the other end of `channel` has closed it.
pub fn closed(channel: &Channel) -> bool {
    matches!(channel.wait(signals::PEER_CLOSED, runtime::time::now_ns()), Ok(seen) if seen & signals::PEER_CLOSED != 0)
}

/// Sends an event of an answer; `false` once nobody reads it. A reader
/// that is behind is waited for, for a while.
pub fn deliver<T: ipc::Encode + Clone>(answer: &Channel, ordinal: u32, payload: T) -> bool {
    let until = runtime::time::deadline_after(runtime::time::Duration::from_secs(UNREAD_TIME.as_secs()));
    loop {
        match ipc::send_event(answer, ordinal, payload.clone()) {
            Ok(()) => return true,
            Err(IpcError::Kernel(abi::Error::ShouldWait)) if runtime::time::now_ns() < until => {
                let _ = answer.wait(signals::WRITABLE | signals::PEER_CLOSED, until);
            }
            Err(_) => return false,
        }
    }
}

/// Sends one object of an answer, in as many events as its length takes.
fn deliver_piece(answer: &Channel, payload: &str) -> bool {
    let mut rest = payload;
    while rest.len() > proto::models::CHAT_BYTES {
        let mut cut = proto::models::CHAT_BYTES;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let (head, tail) = rest.split_at(cut);
        if !deliver(answer, chat::MORE, head.to_string()) {
            return false;
        }
        rest = tail;
    }
    deliver(answer, chat::PIECE, rest.to_string())
}

impl Worker {
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn work(mut self, jobs: &Receiver<Job>) {
        loop {
            let job = if self.running.is_some() {
                match jobs.recv_timeout(self.programs.idle) {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => {
                        println!(
                            "nothing was asked of the engine for {} s: it is stopped",
                            self.programs.idle.as_secs()
                        );
                        self.stop("");
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                let Ok(job) = jobs.recv() else { break };
                job
            };
            match job {
                Job::Unload { ticket } => {
                    self.stop("");
                    if let Some(ticket) = ticket {
                        self.board.post(Done::Engine { ticket, result: Ok(()) });
                    }
                }
                Job::Load { ticket, entry, plan } => {
                    let result = self.ensure(entry, &plan);
                    self.board.post(Done::Engine { ticket, result });
                }
                Job::Chat { ticket, entry, plan, body, answer } => match self.ensure(entry, &plan) {
                    Ok(()) => self.chat(ticket, &body, &answer),
                    Err(e) => self.board.post(Done::Engine { ticket, result: Err(e) }),
                },
            }
        }
        self.stop("");
    }

    /// Stops the engine, if it runs; `problem` says why, where it was not
    /// asked for.
    fn stop(&mut self, problem: &str) {
        if let Some(mut running) = self.running.take() {
            running.link.stop();
        }
        self.set(|s| {
            s.engine = EngineState::Off;
            s.loaded.clear();
            s.window = 0;
            s.plan = None;
            s.problem = problem.into();
        });
    }

    /// Has model `entry` loaded as `plan` says, starting the engine if
    /// another is loaded or none.
    fn ensure(&mut self, entry: &'static Entry, plan: &Plan) -> Result<(), Failure> {
        if self.running.as_ref().is_some_and(|r| r.id == entry.id && r.plan == *plan) {
            return Ok(());
        }
        self.stop("");
        self.set(|s| {
            s.engine = EngineState::Loading;
            s.loaded = entry.id.into();
            s.placement = plan.placement;
            s.window = plan.window;
            s.plan = Some(*plan);
        });
        let started = runtime::time::now_ns();
        let result = self.start(entry, plan);
        match &result {
            Ok(()) => {
                let seconds = (runtime::time::now_ns() - started) as f64 / 1e9;
                println!(
                    "{} is loaded ({}, {} tokens of room) in {seconds:.1} s",
                    entry.id, plan.placement, plan.window
                );
                self.set(|s| s.engine = EngineState::Ready);
            }
            Err(e) => {
                println!("{} was not loaded: {e}", entry.id);
                self.stop(&e.to_string());
            }
        }
        result
    }

    /// Starts Veda's own engine, for this computer's processors.
    fn start_here(&mut self, entry: &'static Entry, plan: &Plan) -> Result<Native, Failure> {
        let Some(program) = self.programs.native.clone() else {
            return Err(engine_failure("this system has no engine for this computer's processors"));
        };
        let model = memory_of(&self.shelf, entry.file, entry.size)?;
        start_native(&program, entry.id, &model, plan)
    }

    fn start(&mut self, entry: &'static Entry, plan: &Plan) -> Result<(), Failure> {
        // A model planned for the card runs in the GPU VM, which has the
        // card; any other in Veda's own engine.
        let on_card = plan.placement != Placement::Processor;
        let mut link: Box<dyn Link> = if on_card || self.programs.in_gpu_vm {
            Box::new(crate::gpu::Gpu::start(&self.shelf, entry, plan, on_card)?)
        } else {
            Box::new(self.start_here(entry, plan)?)
        };
        match until_ready(link.as_mut()) {
            Ok(next) => {
                self.running = Some(Running { id: entry.id, plan: *plan, link, next });
                Ok(())
            }
            Err(why) => {
                link.stop();
                Err(engine_failure(why))
            }
        }
    }

    /// Has the engine answer the conversation `body` for the call
    /// `ticket`, whose caller reads the answer from `answer`.
    fn chat(&mut self, ticket: u64, body: &str, answer: &Channel) {
        let Some(running) = &mut self.running else { return };
        let id = running.next;
        running.next += 1;
        // The call is answered once: when the engine begins, or cannot.
        let mut begun = false;
        let mut begin = |board: &Board, result: Result<(), Failure>| {
            if !begun {
                begun = true;
                board.post(Done::Engine { ticket, result });
                return true;
            }
            false
        };
        // Why the engine is heard no more, once it is not.
        let why = if running.link.say(&wire::request(id, wire::CHAT, Some(body))) {
            let mut events = Events::default();
            let mut patience = Patience::new(QUIET_TIME, STOP_TIME, Instant::now());
            loop {
                match patience.next(Instant::now(), !closed(answer)) {
                    Next::Hear => {}
                    Next::Stop => {
                        patience.stop(Instant::now());
                        running.link.say(&wire::cancel(id));
                    }
                    Next::End => break "the engine does not answer".to_string(),
                }
                match running.link.hear(LOOK) {
                    Heard::Nothing => {}
                    Heard::Ended => break format!("the engine ended: {}", running.link.log()),
                    Heard::Line(line) => match wire::said(&line) {
                        Said::Whole { id: of, status, data } if of == id => {
                            // The engine refuses the request: the
                            // caller's matter, and the engine goes on.
                            let error =
                                if (400..500).contains(&status) { ModelsError::Invalid } else { ModelsError::Answer };
                            let failure = Failure::new(error, wire::error_of(&data));
                            if !begin(&self.board, Err(failure.clone())) {
                                deliver(answer, chat::FAILED, failure);
                            }
                            return;
                        }
                        Said::Piece { id: of, text, .. } if of == id => {
                            begin(&self.board, Ok(()));
                            for payload in events.push(&text) {
                                if !patience.is_stopped() && !deliver_piece(answer, &payload) {
                                    patience.stop(Instant::now());
                                    running.link.say(&wire::cancel(id));
                                }
                            }
                            patience.said(Instant::now());
                        }
                        Said::Done { id: of } if of == id => {
                            begin(&self.board, Ok(()));
                            if !patience.is_stopped() {
                                deliver(answer, chat::DONE, ());
                            }
                            return;
                        }
                        _ => {}
                    },
                }
            }
        } else {
            format!("the engine ended: {}", running.link.log())
        };
        // The engine is gone, or as good as: the next conversation starts
        // it again.
        println!("{why}");
        let failure = engine_failure(why.clone());
        if !begin(&self.board, Err(failure.clone())) {
            deliver(answer, chat::FAILED, failure);
        }
        self.stop(&why);
    }
}
