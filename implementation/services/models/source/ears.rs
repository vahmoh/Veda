// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The listener: the program it runs in, and the thread that starts it,
//! carries a speaker's sound to it and its words back, and stops it.
//!
//! The listener is a program of Veda's
//! (`/system/models/transcribe-stdio`; transcribe.cpp, from its port,
//! with the program Veda's patch adds). It is started as the engine is
//! ([`crate::engine`]): with three pipes, its two models' memory (the
//! one that hears, and the one that judges whether a speaker has
//! finished) and nothing else, and its first act is to give up the file
//! system, every service and starting programs. It never has the
//! microphone: whoever is heard sends their sound through this service
//! ([`proto::models::hearing`]).
//!
//! One speaker is listened to at a time. Their sound goes to the program
//! as it comes and the program's words come back as it writes them
//! ([`models::speech`] has what the two say to each other); a caller who
//! closes the channel is listened to no more. A listener nothing has been
//! asked of for a while is stopped, and its memory is the computer's
//! again.

use std::os::fd::AsRawFd;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use abi::signals;
use ipc::WaitSet;
use models::speech::{self, File};
use proto::models::{CHAT_BYTES, Engine as EngineState, Failure, ModelsError, Paused, SOUND_BYTES, Words, hearing};
use runtime::object::{Channel, Event, Message};
use runtime::println;

use crate::engine::{self, Heard, LOAD_TIME, LOOK, Link, Native, STOP_TIME};
use crate::shelf::Shelf;
use crate::{Board, Both, Done};

/// How long a caller may send nothing, neither sound nor a word about
/// it, before they are listened to no more.
const SILENT_TIME: Duration = Duration::from_secs(30);

const CALLER_KEY: u64 = 1;
const PROGRAM_KEY: u64 = 2;

/// Something for the listener to do. A `ticket` names the call it
/// answers.
pub enum Job {
    /// Listen to the speaker whose sound comes on `sound`, and who may say
    /// one of `names`.
    Listen { ticket: u64, sound: Channel, names: Vec<String> },
    /// Start the listener, if it does not run.
    Load { done: Arc<Both> },
    /// Stop it.
    Stop,
}

/// What the service says of the listener.
#[derive(Debug, Clone)]
pub struct State {
    pub engine: EngineState,
    /// Someone is being listened to, or is about to be.
    pub listening: bool,
    /// Why it ended, if it did without being asked to.
    pub problem: String,
}

/// What the listener is started with.
pub struct Start {
    /// The listener's program for this computer's processors.
    pub program: Option<String>,
    /// The model that hears, and the one that judges a turn's end.
    pub model: Option<File>,
    pub turn: Option<File>,
    pub threads: u32,
    /// How long it stays when nothing is asked of it.
    pub idle: Duration,
}

/// The service's handle on the listener.
pub struct Ears {
    jobs: Sender<Job>,
    pub state: Arc<Mutex<State>>,
}

impl Ears {
    pub fn start(shelf: Arc<Mutex<Box<dyn Shelf>>>, board: Arc<Board>, start: Start) -> Option<Ears> {
        let (jobs, taken) = mpsc::channel();
        let state = Arc::new(Mutex::new(State { engine: EngineState::Off, listening: false, problem: String::new() }));
        let heard = Arc::new(Event::create().ok()?);
        let worker = Worker { shelf, board, state: state.clone(), start, heard, running: None };
        std::thread::Builder::new()
            .name("models-ears".into())
            .stack_size(1 << 20)
            .spawn(move || worker.work(&taken))
            .ok()?;
        Some(Ears { jobs, state })
    }

    /// Gives the listener something to do; `false` if its thread is
    /// gone. A speaker to listen to is counted from now: no other is
    /// taken until this one is done with.
    pub fn give(&self, job: Job) -> bool {
        let listens = matches!(job, Job::Listen { .. });
        if listens {
            self.state.lock().unwrap_or_else(|e| e.into_inner()).listening = true;
        }
        let given = self.jobs.send(job).is_ok();
        if listens && !given {
            self.state.lock().unwrap_or_else(|e| e.into_inner()).listening = false;
        }
        given
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The listener's program, running, and the number of its next stream.
struct Running {
    link: Native,
    next: u64,
}

struct Worker {
    shelf: Arc<Mutex<Box<dyn Shelf>>>,
    board: Arc<Board>,
    state: Arc<Mutex<State>>,
    start: Start,
    /// Signalled when the program has said a line.
    heard: Arc<Event>,
    running: Option<Running>,
}

/// How a speaker's stream ended.
enum Ended {
    /// In order, or by the caller: the program goes on.
    Over,
    /// The program is gone, or as good as: why.
    Lost(String),
}

impl Worker {
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn work(mut self, jobs: &Receiver<Job>) {
        loop {
            let job = if self.running.is_some() {
                match jobs.recv_timeout(self.start.idle) {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => {
                        println!(
                            "nothing was asked of the listener for {} s: it is stopped",
                            self.start.idle.as_secs()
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
                Job::Stop => self.stop(""),
                Job::Load { done } => done.finish(self.ensure()),
                Job::Listen { ticket, sound, names } => {
                    let began = self.ensure().and_then(|()| self.begin(ticket, &names));
                    match began {
                        Ok(id) => {
                            if let Ended::Lost(why) = self.listen(id, &sound) {
                                println!("{why}");
                                engine::deliver(&sound, hearing::FAILED, engine::engine_failure(why.clone()));
                                self.stop(&why);
                            }
                        }
                        Err(e) => self.board.post(Done::Engine { ticket, result: Err(e) }),
                    }
                    self.set(|s| s.listening = false);
                }
            }
        }
        self.stop("");
    }

    /// Stops the listener, if it runs; `problem` says why, where it was
    /// not asked for.
    fn stop(&mut self, problem: &str) {
        if let Some(mut running) = self.running.take() {
            running.link.stop();
        }
        self.set(|s| {
            s.engine = EngineState::Off;
            s.problem = problem.into();
        });
    }

    /// Has the listener running, starting it if it does not.
    fn ensure(&mut self) -> Result<(), Failure> {
        if self.running.is_some() {
            return Ok(());
        }
        self.set(|s| {
            s.engine = EngineState::Loading;
            s.problem.clear();
        });
        let started = runtime::time::now_ns();
        match self.start_program() {
            Ok(link) => {
                let seconds = (runtime::time::now_ns() - started) as f64 / 1e9;
                println!("the listener is loaded in {seconds:.1} s");
                self.running = Some(Running { link, next: 1 });
                self.set(|s| s.engine = EngineState::Ready);
                Ok(())
            }
            Err(e) => {
                println!("the listener was not loaded: {e}");
                self.set(|s| {
                    s.engine = EngineState::Off;
                    s.problem = e.to_string();
                });
                Err(e)
            }
        }
    }

    fn start_program(&mut self) -> Result<Native, Failure> {
        let Some(program) = self.start.program.clone() else {
            return Err(engine::engine_failure("this system has no listener for this computer's processors"));
        };
        let Some(model) = self.start.model else {
            return Err(Failure::new(ModelsError::NoSpeech, ""));
        };
        // Each model's memory, and a descriptor the program reads it
        // through: both are held until the program has started.
        let model = engine::memory_of(&self.shelf, model.name, model.size)?;
        let model = engine::readable(&model)?;
        let turn = match self.start.turn {
            Some(turn) => {
                let memory = engine::memory_of(&self.shelf, turn.name, turn.size)?;
                Some(engine::readable(&memory)?)
            }
            None => None,
        };
        let mut command = Command::new(&program);
        command.args(["--model", &format!("/dev/fd/{}", model.as_raw_fd())]);
        if let Some(turn) = &turn {
            command.args(["--turn", &format!("/dev/fd/{}", turn.as_raw_fd())]);
        }
        command.args(["--threads", &self.start.threads.to_string(), "--right", &speech::RIGHT.to_string()]);
        let mut link = engine::spawn(command, &program, Some(self.heard.clone()))?;
        // It says that it is ready once its models are loaded.
        let until = Instant::now() + LOAD_TIME;
        let why = loop {
            match link.hear(LOOK) {
                Heard::Line(line) if speech::heard(&line) == speech::Heard::Ready => return Ok(link),
                Heard::Ended => break format!("the listener ended while it loaded its models: {}", link.log()),
                Heard::Line(_) | Heard::Nothing if Instant::now() < until => {}
                Heard::Line(_) | Heard::Nothing => break "the listener took too long to load its models".to_string(),
            }
        };
        link.stop();
        Err(engine::engine_failure(why))
    }

    /// Has the program begin on a speaker, who may say one of `names`, and
    /// answers the call `ticket`: the listener hears. The stream's number.
    fn begin(&mut self, ticket: u64, names: &[String]) -> Result<u64, Failure> {
        let Some(running) = &mut self.running else { return Err(engine::engine_failure("the listener is gone")) };
        let id = running.next;
        running.next += 1;
        if !running.link.say(&speech::listen(id, names)) {
            let why = format!("the listener ended: {}", running.link.log());
            self.stop(&why);
            return Err(engine::engine_failure(why));
        }
        self.board.post(Done::Engine { ticket, result: Ok(()) });
        Ok(id)
    }

    /// Carries the speaker's sound from `caller` to the program as stream
    /// `id`, and the program's words back, until the stream is over.
    fn listen(&mut self, id: u64, caller: &Channel) -> Ended {
        let Some(running) = &mut self.running else { return Ended::Over };
        let link = &mut running.link;
        let lost = |link: &Native| Ended::Lost(format!("the listener ended: {}", link.log()));
        let mut ws = WaitSet::new();
        // When the caller last sent something, and since when the
        // program has been asked for the end.
        let (mut last, mut ending) = (Instant::now(), None::<Instant>);
        loop {
            ws.clear();
            ws.add(caller.raw(), signals::READABLE | signals::PEER_CLOSED, CALLER_KEY);
            ws.add(self.heard.raw(), signals::SIGNALED, PROGRAM_KEY);
            let _ = ws.wait(runtime::time::deadline_after(LOOK));
            // What the program said, so much of it that the caller is heard
            // too; the rest in the next turn.
            let _ = self.heard.clear();
            for said in 0.. {
                if said == ipc::CLIENT_BUDGET {
                    let _ = self.heard.signal();
                    break;
                }
                let line = match link.hear(Duration::ZERO) {
                    Heard::Line(line) => line,
                    Heard::Ended => return lost(link),
                    Heard::Nothing => break,
                };
                match speech::heard(&line) {
                    // A caller who is behind misses words, not the end:
                    // the next words say these again.
                    speech::Heard::Words { id: of, text, settled } if of == id && text.len() <= CHAT_BYTES => {
                        let _ = ipc::send_event(caller, hearing::WORDS, Words { text, settled });
                    }
                    speech::Heard::Turn { id: of, likely, said } if of == id => {
                        engine::deliver(caller, hearing::TURN, Paused { likely, said: carried(&said) });
                    }
                    speech::Heard::Final { id: of, text } if of == id => {
                        engine::deliver(caller, hearing::FINAL, carried(&text));
                        return Ended::Over;
                    }
                    speech::Heard::Failed { id: of, why } if of == id => {
                        engine::deliver(caller, hearing::FAILED, Failure::new(ModelsError::Answer, why));
                        return Ended::Over;
                    }
                    _ => {}
                }
            }
            // What the caller sent, the listener's words between it.
            for _ in 0..ipc::CLIENT_BUDGET {
                let message = match caller.read() {
                    Ok(message) => message,
                    Err(abi::Error::ShouldWait) => break,
                    // They listen no more: nor does the program.
                    Err(_) => {
                        return if link.say(&speech::cancel(id)) { Ended::Over } else { lost(link) };
                    }
                };
                last = Instant::now();
                let line = match said(id, message) {
                    Ok(Some((line, ends))) => {
                        if ends && ending.is_none() {
                            ending = Some(Instant::now());
                        }
                        line
                    }
                    Ok(None) => continue,
                    Err(why) => {
                        engine::deliver(caller, hearing::FAILED, Failure::new(ModelsError::Invalid, why));
                        return if link.say(&speech::cancel(id)) { Ended::Over } else { lost(link) };
                    }
                };
                if !link.say(&line) {
                    return lost(link);
                }
            }
            if ending.is_some_and(|since| since.elapsed() >= STOP_TIME) {
                return Ended::Lost("the listener does not answer".into());
            }
            if ending.is_none() && last.elapsed() >= SILENT_TIME {
                engine::deliver(caller, hearing::FAILED, Failure::new(ModelsError::Invalid, "no sound came"));
                return if link.say(&speech::cancel(id)) { Ended::Over } else { lost(link) };
            }
        }
    }
}

/// What was said, no longer than an event carries.
fn carried(text: &str) -> String {
    text.chars().take(CHAT_BYTES / 4).collect()
}

/// The line the program is told for what a caller sent of stream `id`,
/// and whether it asks for the stream's end; `None` for what is not the
/// protocol's, `Err` in words for sound that is not sound.
fn said(id: u64, message: Message) -> Result<Option<(String, bool)>, &'static str> {
    let ordinal = ipc::Header::parse(&message.bytes).map(|header| header.ordinal).unwrap_or(0);
    Ok(match ordinal {
        hearing::SOUND => {
            let Ok((_, ipc::Bytes(samples))) = ipc::decode_event::<ipc::Bytes>(message) else {
                return Err("the sound cannot be read");
            };
            if samples.len() > SOUND_BYTES || samples.len() % 2 == 1 {
                return Err("the sound is not whole samples, or too much at once");
            }
            Some((speech::sound(id, &samples), false))
        }
        hearing::PAUSE => Some((speech::pause(id), false)),
        hearing::END => Some((speech::end(id), true)),
        _ => None,
    })
}
