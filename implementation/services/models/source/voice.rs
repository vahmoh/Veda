// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The voice: the program it runs in, and the thread that starts it, has
//! it say sentences and stops it.
//!
//! The voice is a model of the engine's (`models::speech`): the program
//! is the one language models run in (`/system/models/llama-server`),
//! started with the voice's files in place of a language model's, and with
//! nothing else, as that one is ([`crate::engine`]). It runs beside the
//! language model's, on the processors: a sentence is spoken while the
//! next is still being written.
//!
//! Sentences are said in the order they were given, one at a time. The
//! voice makes all of a sentence before any of it sounds: the sound comes
//! whole from the engine and goes to the caller in pieces
//! ([`proto::models::voice`]). A sentence whose caller has closed its
//! channel by the time its turn comes is passed over, and one whose
//! caller closes it meanwhile is stopped: that is how whoever speaks is
//! interrupted. A voice nothing has been asked of for a while is stopped,
//! and its memory is the computer's again.

use std::os::fd::AsRawFd;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use models::speech::{self, File};
use models::wire::{self, Said};
use proto::models::{Engine as EngineState, Failure, ModelsError, SOUND_BYTES, VOICE_RATE, voice};
use runtime::object::Channel;
use runtime::println;

use crate::Both;
use crate::engine::{self, Heard, LOOK, Link, Native, STOP_TIME};
use crate::shelf::Shelf;

/// How long the voice has for one sentence: many times what the longest
/// it is given takes on slow processors.
const SENTENCE_TIME: Duration = Duration::from_secs(90);

/// Something for the voice to do.
pub enum Job {
    /// Say what `body` asks for (`speech::speech_body`): the sound goes
    /// to `sound`.
    Speak { body: String, sound: Channel },
    /// Start the voice, if it does not run.
    Load { done: Arc<Both> },
    /// Stop it.
    Stop,
}

/// What the service says of the voice.
#[derive(Debug, Clone)]
pub struct State {
    pub engine: EngineState,
    /// Why it ended, if it did without being asked to.
    pub problem: String,
}

/// What the voice is started with.
pub struct Start {
    /// The engine's program for this computer's processors.
    pub program: Option<String>,
    /// The voice's files: the model, then what makes its answer sound.
    pub files: Vec<File>,
    pub threads: u32,
    /// How long it stays when nothing is asked of it.
    pub idle: Duration,
}

/// The service's handle on the voice.
pub struct Voice {
    jobs: Sender<Job>,
    state: Arc<Mutex<State>>,
    /// The sentences given and not yet begun.
    pub waiting: Arc<AtomicUsize>,
}

impl Voice {
    pub fn start(shelf: Arc<Mutex<Box<dyn Shelf>>>, start: Start) -> Option<Voice> {
        let (jobs, taken) = mpsc::channel();
        let state = Arc::new(Mutex::new(State { engine: EngineState::Off, problem: String::new() }));
        let waiting = Arc::new(AtomicUsize::new(0));
        let worker = Worker { shelf, state: state.clone(), start, running: None, waiting: waiting.clone() };
        std::thread::Builder::new()
            .name("models-voice".into())
            .stack_size(1 << 20)
            .spawn(move || worker.work(&taken))
            .ok()?;
        Some(Voice { jobs, state, waiting })
    }

    /// Gives the voice something to do; `false` if its thread is gone.
    pub fn give(&self, job: Job) -> bool {
        let speaks = matches!(job, Job::Speak { .. });
        if speaks {
            self.waiting.fetch_add(1, Ordering::AcqRel);
        }
        let given = self.jobs.send(job).is_ok();
        if speaks && !given {
            self.waiting.fetch_sub(1, Ordering::AcqRel);
        }
        given
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The voice's program, running, and the number of its next request.
struct Running {
    link: Native,
    next: u64,
}

struct Worker {
    shelf: Arc<Mutex<Box<dyn Shelf>>>,
    state: Arc<Mutex<State>>,
    start: Start,
    running: Option<Running>,
    waiting: Arc<AtomicUsize>,
}

impl Worker {
    fn set(&self, engine: EngineState, problem: &str) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.engine = engine;
        state.problem = problem.into();
    }

    fn work(mut self, jobs: &Receiver<Job>) {
        loop {
            let job = if self.running.is_some() {
                match jobs.recv_timeout(self.start.idle) {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => {
                        println!("nothing was asked of the voice for {} s: it is stopped", self.start.idle.as_secs());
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
                Job::Speak { body, sound } => {
                    self.waiting.fetch_sub(1, Ordering::AcqRel);
                    // Whoever asked no longer listens: nothing is said.
                    if engine::closed(&sound) {
                        continue;
                    }
                    match self.ensure() {
                        Ok(()) => self.speak(&body, &sound),
                        Err(e) => {
                            engine::deliver(&sound, voice::FAILED, e);
                        }
                    }
                }
            }
        }
        self.stop("");
    }

    /// Stops the voice, if it runs; `problem` says why, where it was not
    /// asked for.
    fn stop(&mut self, problem: &str) {
        if let Some(mut running) = self.running.take() {
            running.link.stop();
        }
        self.set(EngineState::Off, problem);
    }

    /// Has the voice running, starting it if it does not.
    fn ensure(&mut self) -> Result<(), Failure> {
        if self.running.is_some() {
            return Ok(());
        }
        self.set(EngineState::Loading, "");
        let started = runtime::time::now_ns();
        match self.begin() {
            Ok(running) => {
                let seconds = (runtime::time::now_ns() - started) as f64 / 1e9;
                println!("the voice is loaded in {seconds:.1} s");
                self.running = Some(running);
                self.set(EngineState::Ready, "");
                Ok(())
            }
            Err(e) => {
                println!("the voice was not loaded: {e}");
                self.set(EngineState::Off, &e.to_string());
                Err(e)
            }
        }
    }

    fn begin(&mut self) -> Result<Running, Failure> {
        let Some(program) = self.start.program.clone() else {
            return Err(engine::engine_failure("this system has no engine for this computer's processors"));
        };
        let Some(model) = self.start.files.first() else {
            return Err(Failure::new(ModelsError::NoSpeech, ""));
        };
        // Each file's memory, and a descriptor the engine reads it
        // through: both are held until the engine has started.
        let model = engine::memory_of(&self.shelf, model.name, model.size)?;
        let model = engine::readable(&model)?;
        let coder = match self.start.files.get(1) {
            Some(coder) => {
                let memory = engine::memory_of(&self.shelf, coder.name, coder.size)?;
                Some(engine::readable(&memory)?)
            }
            None => None,
        };
        let mut command = Command::new(&program);
        command.args(["--host", "stdio", "--model", &format!("/dev/fd/{}", model.as_raw_fd())]);
        if let Some(coder) = &coder {
            command.args(["--mmproj", &format!("/dev/fd/{}", coder.as_raw_fd())]);
        }
        command
            .args(["--alias", "voice", "--threads", &self.start.threads.to_string()])
            // One sentence at a time; nothing kept of an earlier one;
            // none of the server's pages, tools or other doors.
            .args(["--parallel", "1", "--cache-ram", "0", "--gpu-layers", "0", "--no-webui"]);
        let mut link = engine::spawn(command, &program, None)?;
        match engine::until_ready(&mut link) {
            Ok(next) => Ok(Running { link, next }),
            Err(why) => {
                link.stop();
                Err(engine::engine_failure(why))
            }
        }
    }

    /// Has the voice say what `body` asks for, for the caller who reads
    /// `sound`.
    fn speak(&mut self, body: &str, sound: &Channel) {
        let Some(running) = &mut self.running else { return };
        let id = running.next;
        running.next += 1;
        // Why the engine is heard no more, once it is not.
        let why = if running.link.say(&wire::request(id, speech::SPEECH, Some(body))) {
            // The caller is told once that it is over; `stopped` once
            // nothing more is to be told them.
            let mut stopped = false;
            // A sample that came in two halves, in two pieces.
            let mut half: Option<u8> = None;
            let (mut waited, mut stopping) = (Duration::ZERO, Duration::ZERO);
            loop {
                match running.link.hear(LOOK) {
                    Heard::Nothing => {
                        waited += LOOK;
                        if !stopped && (engine::closed(sound) || waited >= SENTENCE_TIME) {
                            stopped = true;
                            running.link.say(&wire::cancel(id));
                        }
                        // An engine that does not end a sentence it was
                        // told to stop is not one to ask the next of.
                        if stopped {
                            stopping += LOOK;
                        }
                        if stopping >= STOP_TIME {
                            break "the voice does not answer".to_string();
                        }
                    }
                    Heard::Ended => break format!("the voice ended: {}", running.link.log()),
                    Heard::Line(line) => match wire::said(&line) {
                        // No sound, but words: why there is none.
                        Said::Whole { id: of, status, data } if of == id => {
                            let error =
                                if (400..500).contains(&status) { ModelsError::Invalid } else { ModelsError::Answer };
                            if !stopped {
                                engine::deliver(sound, voice::FAILED, Failure::new(error, wire::error_of(&data)));
                            }
                            return;
                        }
                        Said::Sound { id: of, kind, bytes, whole, .. } if of == id => {
                            if !stopped && wire::sample_rate(&kind) != Some(VOICE_RATE) {
                                stopped = true;
                                let failure = Failure::new(ModelsError::Answer, "what the voice made is not its sound");
                                engine::deliver(sound, voice::FAILED, failure);
                                if !whole {
                                    running.link.say(&wire::cancel(id));
                                }
                            }
                            if !stopped && !hand_on(sound, &mut half, &bytes) {
                                stopped = true;
                                if !whole {
                                    running.link.say(&wire::cancel(id));
                                }
                            }
                            if whole {
                                if !stopped {
                                    engine::deliver(sound, voice::DONE, ());
                                }
                                return;
                            }
                        }
                        Said::Done { id: of } if of == id => {
                            if !stopped {
                                engine::deliver(sound, voice::DONE, ());
                            }
                            return;
                        }
                        _ => {}
                    },
                }
            }
        } else {
            format!("the voice ended: {}", running.link.log())
        };
        // The engine is gone, or as good as: the next sentence starts it
        // again.
        println!("{why}");
        engine::deliver(sound, voice::FAILED, engine::engine_failure(why.clone()));
        self.stop(&why);
    }
}

/// Sends `bytes` of the voice's sound on, whole samples in pieces no
/// longer than an event carries; `half` holds a sample's first byte
/// between two calls. `false` once nobody reads it.
fn hand_on(sound: &Channel, half: &mut Option<u8>, bytes: &[u8]) -> bool {
    let mut samples = Vec::with_capacity(bytes.len() + 1);
    samples.extend(half.take());
    samples.extend_from_slice(bytes);
    if samples.len() % 2 == 1 {
        *half = samples.pop();
    }
    samples.chunks(SOUND_BYTES).all(|piece| engine::deliver(sound, voice::SOUND, ipc::Bytes(piece.to_vec())))
}
