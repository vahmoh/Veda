// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `models` — the models service: the language models that run on this
//! computer, and its voice and its listener
//! ([MODELS](../../../../documentation/MODELS.md) describes the design;
//! `models` the library, beside this file, holds what the service
//! decides, tested on the host).
//!
//! * **The catalogue** is Veda's: the models it offers, each pinned to
//!   the file it is published as ([`models::catalogue`]).
//! * **The computer** is looked at when it is asked about: its memory and
//!   what is free of it, its processors and what they can compute with,
//!   and the graphics card NVIDIA's driver drives, which the compute
//!   service knows. From the two the service says which models fit, where
//!   each would run, and which it suggests ([`models::fit`]).
//! * **Models are kept** on the model disk, or in memory on a computer
//!   without one ([`shelf`]). A person who may change the system has one
//!   fetched, from where it is published; it is checked against the size
//!   and SHA-256 the catalogue has before it is ever loaded
//!   ([`fetcher`]).
//! * **A model runs** in the engine, a program of its own that is given
//!   the model and nothing else ([`engine`]). It is started when the
//!   model is first asked something and stopped when nothing has been
//!   asked for a while.
//! * **Speech** is three models of Veda's choosing ([`models::speech`]),
//!   which come with the system, in its image, or are fetched and kept as
//!   the others are where the image was built without them: a voice and a
//!   listener, each in a program of its own beside the engine ([`voice`],
//!   [`ears`]), and a judge of a turn's end in the listener's. A language
//!   model is judged to fit beside them.
//! * **Who may do what.** Anyone may ask what there is; an administrator,
//!   from Settings or the Terminal, fetches and removes models; the
//!   agent, for whoever is signed in, talks with them
//!   ([`models::policy`]).
//! * **Answering in time.** Fetching takes minutes and loading seconds:
//!   threads of their own do both, and the service answers those calls
//!   once they are done, and every other call meanwhile.
//! * **Bounds.** At most [`MAX_CLIENTS`] connections, [`MAX_CLIENTS_EACH`]
//!   of one process; one fetch and one conversation at a time, and at
//!   most [`MAX_WAITING`] conversations waiting their turn; one speaker
//!   listened to at a time, and at most [`MAX_SPEAKING`] sentences
//!   waiting for the voice.

mod ears;
mod engine;
mod fetcher;
mod gpu;
mod shelf;
mod voice;

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use abi::signals;
use ipc::{Decode, Encode, WaitSet};
use models::catalogue::{self, Entry};
use models::fit::{self, Machine, Verdict};
use models::options::Options;
use models::speech::{self, Part};
use models::{cuda, policy, wire};
use proto::init::ClientIdentity;
use proto::models::models as protocol;
use proto::models::{
    CUDA, Cuda, Engine as EngineState, Failure, Fit, Hardware, Kept, MAX_REQUEST, Model, ModelsError, Placement, Role,
    SPEECH, Speech, SpeechPart, Status, Store,
};
use runtime::object::{Channel, Event, Message, Vmo};
use runtime::println;

use crate::ears::Ears;
use crate::engine::{Engine, Job, Programs};
use crate::fetcher::{Fetch, Fetcher, Task};
use crate::shelf::Shelf;
use crate::voice::Voice;

/// Where the system's image has Veda's engines: for processors with
/// AVX2, and for those with SSE4.2 alone.
const ENGINE: &str = "/system/models/llama-server";
const ENGINE_PLAIN: &str = "/system/models/llama-server-plain";
/// And the listener's programs, for the same two.
const LISTENER: &str = "/system/models/transcribe-stdio";
const LISTENER_PLAIN: &str = "/system/models/transcribe-stdio-plain";
/// Why there is no speech where the image has neither, for whoever built
/// it to know what to do about it.
const NO_ENGINES: &str = "this system was built without speech, which `cargo automation iso` puts in an image";

/// Connections served at once, and of one process.
const MAX_CLIENTS: usize = 32;
const MAX_CLIENTS_EACH: usize = 8;
/// Conversations that wait for the engine at once.
const MAX_WAITING: usize = 4;
/// Sentences that wait for the voice at once: more than whoever speaks
/// has ready before the first has sounded.
const MAX_SPEAKING: usize = 8;

/// The methods answered once a thread is done.
const FETCH: u32 = 3;
const CHAT: u32 = 6;
const LOAD: u32 = 7;
const UNLOAD: u32 = 8;
const FETCH_CUDA: u32 = 9;
const FETCH_SPEECH: u32 = 12;
const LOAD_SPEECH: u32 = 14;
const LISTEN: u32 = 16;

/// How long what the compute service said of the card is gone by, in
/// nanoseconds.
const CARD_AGE: u64 = 2_000_000_000;
/// What of a card's memory a model does not get: the driver's own.
const CARD_KEPT: u64 = 256 << 20;

const LISTENER_KEY: u64 = u64::MAX;
const BOARD_KEY: u64 = u64::MAX - 1;

/// What a thread did, for the service to take.
pub enum Done {
    Fetched { ticket: u64, id: String, result: Result<(), Failure> },
    Engine { ticket: u64, result: Result<(), Failure> },
}

/// Where the threads leave what they did: the event is signalled when
/// something is there.
pub struct Board {
    done: Mutex<Vec<Done>>,
    event: Event,
}

impl Board {
    pub fn post(&self, done: Done) {
        self.done.lock().unwrap_or_else(|e| e.into_inner()).push(done);
        let _ = self.event.signal();
    }

    fn take(&self) -> Vec<Done> {
        let _ = self.event.clear();
        core::mem::take(&mut *self.done.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// A call two threads answer together: when both are done, with the
/// first failure where there was one.
pub struct Both {
    ticket: u64,
    board: Arc<Board>,
    /// How many are not done yet, and what came of those that are.
    left: Mutex<(u8, Result<(), Failure>)>,
}

impl Both {
    fn new(ticket: u64, board: Arc<Board>) -> Arc<Both> {
        Arc::new(Both { ticket, board, left: Mutex::new((2, Ok(()))) })
    }

    pub fn finish(&self, result: Result<(), Failure>) {
        let mut left = self.left.lock().unwrap_or_else(|e| e.into_inner());
        if left.1.is_ok() {
            left.1 = result;
        }
        left.0 = left.0.saturating_sub(1);
        if left.0 == 0 {
            self.board.post(Done::Engine { ticket: self.ticket, result: left.1.clone() });
        }
    }
}

struct Client {
    id: u64,
    channel: Channel,
    who: ClientIdentity,
}

/// The call a thread answers: whose, its transaction and method.
struct Waiting {
    client: u64,
    txid: u32,
    ordinal: u32,
}

/// What becomes of a call a thread answers.
enum Admitted {
    /// It is answered now.
    Now(Result<(), Failure>),
    /// A thread was given it.
    Later,
}

/// What the processors can compute with, of what the engines use. (AVX2
/// and SSE4.2 are AMD64's: on other architectures it is `None`.)
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
enum Vectors {
    Avx2,
    Sse42,
    None,
}

fn vectors() -> Vectors {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::is_x86_feature_detected as has;
        if has!("avx2") && has!("fma") && has!("f16c") && has!("bmi2") {
            return Vectors::Avx2;
        }
        if has!("sse4.2") {
            return Vectors::Sse42;
        }
    }
    Vectors::None
}

struct Service {
    options: Options,
    /// The catalogue, with what a test added.
    entries: Vec<&'static Entry>,
    shelf: Arc<Mutex<Box<dyn Shelf>>>,
    board: Arc<Board>,
    fetcher: Option<Fetcher>,
    engine: Option<Engine>,
    vectors: Vectors,
    /// The engine's program for these processors, if the system has it.
    program: Option<String>,
    /// The models of speech, or what a test put in their place.
    parts: Vec<Part>,
    voice: Option<Voice>,
    ears: Option<Ears>,
    /// The listener's program for these processors, if the system has it.
    hearer: Option<String>,
    listener: Option<Channel>,
    clients: Vec<Client>,
    next_client: u64,
    waiting: BTreeMap<u64, Waiting>,
    next_ticket: u64,
    /// The system has an engine for the GPU VM.
    gpu_engine: bool,
    /// What the compute service last said of the card, and when; and the
    /// card's memory, which the driver says while the GPU VM runs and
    /// this service remembers while it does not.
    card: Option<(gpu::Card, u64)>,
    card_memory: u64,
    /// The model being fetched ([`CUDA`] for NVIDIA's libraries,
    /// [`SPEECH`] for the voice and the listener).
    fetching: Option<&'static str>,
    /// Conversations given to the engine and not begun.
    conversations: usize,
    /// The last failure to fetch a model, in words, until one succeeds.
    problem: String,
}

/// Sends the answer to the call `txid` of method `ordinal`.
fn answer<T: Encode>(channel: &Channel, ordinal: u32, txid: u32, result: T) {
    let mut e = ipc::Encoder::with_header(ordinal, txid, ipc::FLAG_RESPONSE);
    result.encode(&mut e);
    let _ = e.send(channel);
}

fn failure(error: ModelsError, detail: impl Into<String>) -> Failure {
    Failure::new(error, detail)
}

/// The text of a NUL-padded name.
fn text(raw: &[u8]) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).trim().to_string()
}

impl Service {
    fn shelf<T>(&self, f: impl FnOnce(&mut dyn Shelf) -> T) -> T {
        let mut shelf = self.shelf.lock().unwrap_or_else(|e| e.into_inner());
        f(shelf.as_mut())
    }

    fn find(&self, id: &str) -> Option<&'static Entry> {
        self.entries.iter().find(|entry| entry.id == id).copied()
    }

    /// What the computer has to run models with, as the protocol and as
    /// [`fit`] have it.
    /// Whether NVIDIA's CUDA libraries are here, whole.
    fn cuda_here(&self) -> bool {
        let files = self.shelf(|s| s.files());
        cuda::here(files.iter().filter(|f| f.whole).map(|f| f.name.as_str()))
    }

    /// The card, as the compute service has it: asked anew when what it
    /// said is older than [`CARD_AGE`].
    fn card(&mut self) -> gpu::Card {
        let now = runtime::time::now_ns();
        if let Some((card, when)) = &self.card
            && now.saturating_sub(*when) < CARD_AGE
        {
            return card.clone();
        }
        let card = gpu::card();
        if card.memory > 0 {
            self.card_memory = card.memory;
        }
        self.card = Some((card.clone(), now));
        card
    }

    fn look(&mut self) -> (Hardware, Machine) {
        let info = runtime::object::system_info().unwrap_or_default();
        let (kind, (store_size, store_free)) = self.shelf(|s| (s.kind(), s.space()));
        let seen = self.card();
        let here = !seen.name.is_empty();
        let ready = here && seen.driven && self.gpu_engine && self.cuda_here();
        let memory = if seen.memory > 0 { seen.memory } else { self.card_memory };
        // What a model would find free: what the driver says, with what
        // the model that is loaded there would give back.
        let ours = self
            .engine
            .as_ref()
            .map(Engine::state)
            .is_some_and(|s| s.engine != EngineState::Off && s.placement != Placement::Processor);
        let free = match (memory, seen.memory > 0 && !ours) {
            (0, _) => 0,
            (_, true) => seen.memory.saturating_sub(seen.used.max(CARD_KEPT)),
            (_, false) => memory.saturating_sub(CARD_KEPT),
        };
        let note = match () {
            () if !here => "",
            () if !seen.driven => seen.note.as_str(),
            () if !self.gpu_engine => "this system has no engine for graphics cards",
            () if !ready => "NVIDIA's CUDA libraries have not been fetched (Settings, or `model cuda`)",
            () if memory == 0 => "its memory is known once it has been started",
            () => "",
        };
        // What speech will take when it is used is not a language
        // model's to count on.
        let machine = Machine {
            memory: info.total_memory,
            free: info.free_memory.saturating_sub(self.set_aside()),
            processors: info.cpu_count.max(1),
            vectors: self.vectors == Vectors::Avx2,
            card: here.then_some(fit::Card { memory, free, ready }),
        };
        let hardware = Hardware {
            memory: info.total_memory,
            free: info.free_memory,
            processors: info.cpu_count.max(1),
            processor: text(&info.cpu_brand),
            vectors: match self.vectors {
                Vectors::Avx2 => "AVX2".into(),
                Vectors::Sse42 => "SSE4.2".into(),
                Vectors::None => String::new(),
            },
            card: seen.name.clone(),
            card_memory: memory,
            card_free: free,
            card_ready: ready,
            card_note: note.into(),
            store: kind,
            store_size,
            store_free,
        };
        (hardware, machine)
    }

    /// Whether every file of speech is here, whole.
    fn speech_here(&self) -> bool {
        let files = self.shelf(|s| s.files());
        speech::files(&self.parts).iter().all(|file| files.iter().any(|f| f.name == file.name && f.whole))
    }

    /// Whether every file of speech came with the system.
    fn speech_came(&self) -> bool {
        let files = self.shelf(|s| s.files());
        speech::files(&self.parts).iter().all(|file| files.iter().any(|f| f.name == file.name && f.system))
    }

    /// The voice's engine and the listener's: off where their threads are
    /// gone.
    fn speech_engines(&self) -> (EngineState, EngineState) {
        let voice = self.voice.as_ref().map_or(EngineState::Off, |voice| voice.state().engine);
        let ears = self.ears.as_ref().map_or(EngineState::Off, |ears| ears.state().engine);
        (voice, ears)
    }

    /// The memory speech will still take when it is used.
    fn set_aside(&self) -> u64 {
        let resident = self.speech_came() || self.shelf(|s| s.kind()) == Store::Memory;
        let (voice, ears) = self.speech_engines();
        let runs = |engine| engine != EngineState::Off;
        speech::set_aside(&self.parts, self.speech_here(), resident, runs(voice), runs(ears))
    }

    /// Whether this system has the programs speech runs in, for this
    /// computer's processors.
    fn speech_usable(&self) -> bool {
        self.program.is_some() && self.hearer.is_some() && self.voice.is_some() && self.ears.is_some()
    }

    fn speech(&mut self) -> Speech {
        let all = speech::files(&self.parts);
        let files = self.shelf(|s| s.files());
        let here = |name: &str| files.iter().find(|f| f.name == name);
        let size = speech::size(&self.parts);
        let fetching = self.fetching == Some(SPEECH);
        let done = match &self.fetcher {
            Some(fetcher) if fetching => fetcher.fetched.load(Ordering::Relaxed).min(size),
            _ => all.iter().filter_map(|file| here(file.name)).map(|f| if f.whole { f.size } else { f.done }).sum(),
        };
        let kept = match () {
            () if fetching => Kept::Fetching,
            () if all.iter().all(|file| here(file.name).is_some_and(|f| f.whole)) => Kept::Here,
            () if all.iter().any(|file| here(file.name).is_some()) => Kept::Partial,
            () => Kept::Absent,
        };
        let (voice, ears) = self.speech_engines();
        let said = |problem: String| (!problem.is_empty()).then_some(problem);
        let problem = match () {
            () if self.vectors == Vectors::None => {
                Some("this computer's processors are too old for speech, which needs SSE4.2".into())
            }
            () if self.program.is_none() || self.hearer.is_none() => Some(NO_ENGINES.into()),
            () => self
                .voice
                .as_ref()
                .and_then(|voice| said(voice.state().problem))
                .or_else(|| self.ears.as_ref().and_then(|ears| said(ears.state().problem))),
        };
        let fetched = files.iter().filter(|f| !f.system && all.iter().any(|file| file.name == f.name));
        Speech {
            usable: self.speech_usable(),
            kept,
            system: self.speech_came(),
            size,
            done,
            fetched: fetched.map(|f| f.done).sum(),
            memory: speech::memory(&self.parts),
            voice,
            ears,
            listening: self.ears.as_ref().is_some_and(|ears| ears.state().listening),
            parts: self
                .parts
                .iter()
                .map(|part| SpeechPart {
                    role: part.role,
                    name: part.name.into(),
                    size: part.files.iter().map(|file| file.size).sum(),
                    licence: part.licence.into(),
                    source: part.source.into(),
                })
                .collect(),
            problem: problem.unwrap_or_default(),
        }
    }

    fn fetch_speech(&mut self, who: &ClientIdentity, progress: Option<Channel>, ticket: u64) -> Admitted {
        let refused = |e| Admitted::Now(Err(e));
        if !policy::manages(who) {
            println!("{} may not fetch the voice and the listener", who.name);
            let why = if who.admin { "" } else { "Only an administrator fetches the voice and the listener." };
            return refused(failure(ModelsError::Denied, why));
        }
        // What this system cannot run is not fetched to find that out.
        if !self.speech_usable() {
            return refused(failure(ModelsError::Engine, NO_ENGINES));
        }
        if let Some(other) = self.fetching {
            return refused(failure(ModelsError::Busy, format!("{other} is being fetched")));
        }
        let (files, (_, room)) = self.shelf(|s| (s.files(), s.space()));
        let wanted: Vec<speech::File> = speech::files(&self.parts)
            .into_iter()
            .filter(|file| !files.iter().any(|f| f.name == file.name && f.whole))
            .collect();
        if wanted.is_empty() {
            return Admitted::Now(Ok(()));
        }
        // Nor what this computer has no memory to run, or no room to
        // keep.
        let info = runtime::object::system_info().unwrap_or_default();
        let (needs, spare) =
            (speech::memory(&self.parts), info.free_memory.saturating_sub(fit::reserve(info.total_memory)));
        if needs > spare {
            let why = format!("needs {} of memory; this computer can spare {}", fit::size(needs), fit::size(spare));
            return refused(failure(ModelsError::TooLarge, why));
        }
        let begun = |file: &speech::File| files.iter().any(|f| f.name == file.name);
        let new: u64 = wanted.iter().filter(|file| !begun(file)).map(|file| file.size).sum();
        if new > room {
            let why = format!("{} are needed, and {} are free", fit::size(new), fit::size(room));
            return refused(failure(ModelsError::NoSpace, why));
        }
        let Some(fetcher) = &self.fetcher else {
            return refused(failure(ModelsError::Storage, "the service's fetcher did not start"));
        };
        let files: Vec<(speech::File, String)> =
            speech::files(&self.parts).into_iter().map(|file| (file, self.options.speech_url(&file))).collect();
        println!("fetching the voice and the listener ({} MiB)", speech::size(&self.parts) >> 20);
        if !fetcher.give(Task::Speech(fetcher::Speech { ticket, files, progress })) {
            return refused(failure(ModelsError::Storage, "the service's fetcher ended"));
        }
        self.fetching = Some(SPEECH);
        self.problem.clear();
        Admitted::Later
    }

    fn remove_speech(&mut self, who: &ClientIdentity) -> Result<(), Failure> {
        if !policy::manages(who) {
            println!("{} may not remove the voice and the listener", who.name);
            let why = if who.admin { "" } else { "Only an administrator removes the voice and the listener." };
            return Err(failure(ModelsError::Denied, why));
        }
        if self.fetching == Some(SPEECH) {
            return Err(failure(ModelsError::Busy, "they are being fetched: stop that first"));
        }
        // What came with the system is in its image, which nothing changes;
        // there may be a copy beside it that was fetched for an earlier one.
        let all = speech::files(&self.parts);
        let fetched = self.shelf(|s| s.files()).iter().any(|f| !f.system && all.iter().any(|file| file.name == f.name));
        if self.speech_came() && !fetched {
            return Err(failure(ModelsError::Invalid, "the voice and the listener are part of this system"));
        }
        // Their programs are stopped, and what they held is the
        // computer's again.
        if let Some(voice) = &self.voice {
            voice.give(voice::Job::Stop);
        }
        if let Some(ears) = &self.ears {
            ears.give(ears::Job::Stop);
        }
        for file in all {
            match self.shelf(|s| s.remove(file.name)) {
                Ok(()) | Err(models::store::StoreError::NotFound) => {}
                Err(e) => return Err(failure(ModelsError::Storage, e.to_string())),
            }
        }
        match self.speech_came() {
            true => println!("the fetched copy of the voice and the listener is removed: this system has its own"),
            false => println!("the voice and the listener are removed"),
        }
        Ok(())
    }

    /// Whether `who` may speak and be heard, and speech is here to do
    /// it with.
    fn speaks(&self, who: &ClientIdentity) -> Result<(), Failure> {
        if !policy::talks(who) {
            println!("{} may not speak or be heard", who.name);
            return Err(failure(ModelsError::Denied, ""));
        }
        if !self.speech_usable() {
            return Err(failure(ModelsError::Engine, NO_ENGINES));
        }
        if !self.speech_here() {
            return Err(failure(ModelsError::NoSpeech, ""));
        }
        Ok(())
    }

    fn load_speech(&mut self, who: &ClientIdentity, ticket: u64) -> Admitted {
        if let Err(e) = self.speaks(who) {
            return Admitted::Now(Err(e));
        }
        let done = Both::new(ticket, self.board.clone());
        let gone = || Err(failure(ModelsError::Engine, "a thread of the service's ended"));
        if !self.voice.as_ref().is_some_and(|voice| voice.give(voice::Job::Load { done: done.clone() })) {
            done.finish(gone());
        }
        if !self.ears.as_ref().is_some_and(|ears| ears.give(ears::Job::Load { done: done.clone() })) {
            done.finish(gone());
        }
        Admitted::Later
    }

    fn speak(&mut self, who: &ClientIdentity, text: &str, sound: Channel) -> Result<(), Failure> {
        self.speaks(who)?;
        let body = speech::speech_body(text).map_err(|why| failure(ModelsError::Invalid, why))?;
        let Some(voice) = &self.voice else { return Err(failure(ModelsError::Engine, "")) };
        if voice.waiting.load(Ordering::Acquire) >= MAX_SPEAKING {
            return Err(failure(ModelsError::Busy, "the voice has sentences waiting"));
        }
        if !voice.give(voice::Job::Speak { body, pace: speech::Pace::of(text), sound }) {
            return Err(failure(ModelsError::Engine, "the service's voice thread ended"));
        }
        Ok(())
    }

    fn listen(&mut self, who: &ClientIdentity, sound: Channel, names: Vec<String>, ticket: u64) -> Admitted {
        let admitted = (|| {
            self.speaks(who)?;
            let Some(ears) = &self.ears else { return Err(failure(ModelsError::Engine, "")) };
            if ears.state().listening {
                return Err(failure(ModelsError::Busy, "someone is being listened to"));
            }
            if !ears.give(ears::Job::Listen { ticket, sound, names }) {
                return Err(failure(ModelsError::Engine, "the service's listening thread ended"));
            }
            Ok(())
        })();
        match admitted {
            Ok(()) => Admitted::Later,
            Err(e) => Admitted::Now(Err(e)),
        }
    }

    /// Every model as it stands on this computer, the suggestion first.
    fn judged(&self, machine: &Machine) -> Vec<(&'static Entry, Verdict)> {
        let files = self.shelf(|s| (s.kind(), s.files()));
        // A model kept in memory is in memory already: the engine reads
        // it where it is.
        let resident = |entry: &Entry| {
            let here = files.1.iter().any(|f| f.name == entry.file && f.whole);
            if files.0 == proto::models::Store::Memory && here { entry.size } else { 0 }
        };
        fit::judge_all(self.entries.iter().copied(), machine, resident)
    }

    fn status(&mut self) -> Status {
        let (hardware, machine) = self.look();
        let best = self.judged(&machine).iter().find(|(_, v)| v.fit == Fit::Best).map(|(e, _)| e.id.to_string());
        let state = self.engine.as_ref().map(Engine::state);
        let problem = match &state {
            Some(state) if !state.problem.is_empty() => state.problem.clone(),
            _ if self.program.is_none() && self.vectors == Vectors::None => {
                "this computer's processors are too old for the engine, which needs SSE4.2".into()
            }
            _ if self.program.is_none() => "the engine is not part of this system".into(),
            _ => self.problem.clone(),
        };
        Status {
            hardware,
            best: best.unwrap_or_default(),
            engine: state.as_ref().map_or(EngineState::Off, |s| s.engine),
            loaded: state.as_ref().map(|s| s.loaded.clone()).unwrap_or_default(),
            placement: state.as_ref().map_or(proto::models::Placement::Processor, |s| s.placement),
            window: state.as_ref().map_or(0, |s| s.window),
            fetching: self.fetching.unwrap_or_default().into(),
            problem,
            usable: self.program.is_some() && self.engine.is_some(),
            cuda: match (self.fetching == Some(CUDA), self.cuda_here(), self.serves_cuda()) {
                (true, _, _) => Cuda::Fetching,
                (false, true, _) => Cuda::Here,
                (false, false, true) => Cuda::Absent,
                (false, false, false) => Cuda::Unneeded,
            },
            cuda_size: cuda::kept(),
            cuda_fetch: cuda::fetched(),
            cuda_done: match (self.fetching == Some(CUDA), &self.fetcher) {
                (true, Some(fetcher)) => fetcher.fetched.load(Ordering::Relaxed).min(cuda::kept()),
                _ if self.cuda_here() => cuda::kept(),
                _ => 0,
            },
            cuda_release: cuda::RELEASE.into(),
            cuda_licence: cuda::LICENCE.into(),
        }
    }

    fn list(&mut self) -> Vec<Model> {
        let (_, machine) = self.look();
        let files = self.shelf(|s| s.files());
        let fetched = self.fetcher.as_ref().map_or(0, |f| f.fetched.load(Ordering::Relaxed));
        self.judged(&machine)
            .into_iter()
            .map(|(entry, verdict)| {
                let file = files.iter().find(|f| f.name == entry.file);
                let (kept, done) = match file {
                    _ if self.fetching == Some(entry.id) => (Kept::Fetching, fetched.max(file.map_or(0, |f| f.done))),
                    Some(file) if file.whole => (Kept::Here, file.size),
                    Some(file) => (Kept::Partial, file.done),
                    None => (Kept::Absent, 0),
                };
                Model {
                    id: entry.id.into(),
                    family: entry.family.into(),
                    name: entry.name.into(),
                    summary: entry.summary.into(),
                    parameters: entry.parameters,
                    quantisation: entry.quantisation.into(),
                    size: entry.size,
                    context: entry.context,
                    licence: entry.licence.into(),
                    source: entry.source.into(),
                    tools: entry.tools,
                    thinking: entry.thinking,
                    kept,
                    done,
                    fit: verdict.fit,
                    placement: verdict.placement,
                    window: verdict.window,
                    needs: verdict.needs,
                    why: verdict.why,
                }
            })
            .collect()
    }

    /// Model `id` of the catalogue, or why not.
    fn entry(&self, id: &str) -> Result<&'static Entry, Failure> {
        if !catalogue::is_id(id) {
            return Err(failure(ModelsError::Unknown, ""));
        }
        self.find(id).ok_or_else(|| failure(ModelsError::Unknown, ""))
    }

    fn fetch(&mut self, who: &ClientIdentity, id: &str, progress: Option<Channel>, ticket: u64) -> Admitted {
        let refused = |e| Admitted::Now(Err(e));
        if !policy::manages(who) {
            println!("{} may not fetch a model", who.name);
            let why = if who.admin { "" } else { "Only an administrator fetches a model." };
            return refused(failure(ModelsError::Denied, why));
        }
        let entry = match self.entry(id) {
            Ok(entry) => entry,
            Err(e) => return refused(e),
        };
        if let Some(other) = self.fetching {
            return refused(failure(ModelsError::Busy, format!("{other} is being fetched")));
        }
        let (files, (_, room)) = self.shelf(|s| (s.files(), s.space()));
        let here = files.iter().find(|f| f.name == entry.file);
        if here.is_some_and(|f| f.whole) {
            return Admitted::Now(Ok(()));
        }
        // A model this computer cannot run is not fetched to find that
        // out, nor one there is no room to keep.
        let (_, machine) = self.look();
        let verdict = fit::judge(entry, &machine, 0);
        if verdict.fit == Fit::TooLarge {
            return refused(failure(ModelsError::TooLarge, verdict.why));
        }
        if here.is_none() && entry.size > room {
            let why = format!("{} are needed, and {} are free", fit::size(entry.size), fit::size(room));
            return refused(failure(ModelsError::NoSpace, why));
        }
        let Some(fetcher) = &self.fetcher else {
            return refused(failure(ModelsError::Storage, "the service's fetcher did not start"));
        };
        let url = self.options.url(entry);
        println!("fetching {} ({} MiB) from {url}", entry.id, entry.size >> 20);
        if !fetcher.give(Task::Model(Fetch { ticket, entry, url, progress })) {
            return refused(failure(ModelsError::Storage, "the service's fetcher ended"));
        }
        self.fetching = Some(entry.id);
        self.problem.clear();
        Admitted::Later
    }

    /// Whether NVIDIA's CUDA libraries would serve this computer: it has
    /// a card NVIDIA's driver drives, and an engine for it.
    fn serves_cuda(&mut self) -> bool {
        self.gpu_engine && (!self.card().name.is_empty() || self.options.in_gpu_vm)
    }

    fn fetch_cuda(&mut self, who: &ClientIdentity, agreed: bool, progress: Option<Channel>, ticket: u64) -> Admitted {
        let refused = |e| Admitted::Now(Err(e));
        if !policy::manages(who) {
            println!("{} may not fetch NVIDIA's CUDA libraries", who.name);
            let why = if who.admin { "" } else { "Only an administrator fetches NVIDIA's CUDA libraries." };
            return refused(failure(ModelsError::Denied, why));
        }
        if !self.serves_cuda() {
            let why = "This computer has no graphics card that they would serve.";
            return refused(failure(ModelsError::Invalid, why));
        }
        // Theirs to say, each time: nothing here says it for them.
        if !agreed {
            return refused(failure(ModelsError::Licence, cuda::LICENCE));
        }
        if let Some(other) = self.fetching {
            return refused(failure(ModelsError::Busy, format!("{other} is being fetched")));
        }
        let (files, (_, room)) = self.shelf(|s| (s.files(), s.space()));
        let whole = |name: &str| files.iter().any(|f| f.name == name && f.whole);
        let needed: u64 = cuda::libraries().filter(|l| !whole(&l.kept())).map(|l| l.size).sum();
        if needed == 0 {
            return Admitted::Now(Ok(()));
        }
        if needed > room {
            let why = format!("{} are needed, and {} are free", fit::size(needed), fit::size(room));
            return refused(failure(ModelsError::NoSpace, why));
        }
        let Some(fetcher) = &self.fetcher else {
            return refused(failure(ModelsError::Storage, "the service's fetcher did not start"));
        };
        println!("{} agreed to NVIDIA's licence for CUDA {}: fetching its libraries", who.name, cuda::RELEASE);
        let source = self.options.source.clone();
        if !fetcher.give(Task::Cuda(fetcher::Cuda { ticket, source, progress })) {
            return refused(failure(ModelsError::Storage, "the service's fetcher ended"));
        }
        self.fetching = Some(CUDA);
        self.problem.clear();
        Admitted::Later
    }

    fn remove_cuda(&mut self, who: &ClientIdentity) -> Result<(), Failure> {
        if !policy::manages(who) {
            println!("{} may not remove NVIDIA's CUDA libraries", who.name);
            let why = if who.admin { "" } else { "Only an administrator removes NVIDIA's CUDA libraries." };
            return Err(failure(ModelsError::Denied, why));
        }
        if self.fetching == Some(CUDA) {
            return Err(failure(ModelsError::Busy, "they are being fetched: stop that first"));
        }
        // An engine that computes with them is stopped first.
        if let Some(engine) = &self.engine
            && engine.state().placement != Placement::Processor
            && engine.state().engine != EngineState::Off
        {
            engine.give(Job::Unload { ticket: None });
        }
        for library in cuda::libraries() {
            match self.shelf(|s| s.remove(&library.kept())) {
                Ok(()) | Err(models::store::StoreError::NotFound) => {}
                Err(e) => return Err(failure(ModelsError::Storage, e.to_string())),
            }
        }
        // What NVIDIA's driver compiled with them goes with them.
        gpu::forget_kept(&self.shelf);
        println!("NVIDIA's CUDA libraries are removed");
        Ok(())
    }

    fn stop_fetch(&mut self, who: &ClientIdentity) -> Result<(), Failure> {
        if !policy::manages(who) {
            return Err(failure(ModelsError::Denied, ""));
        }
        if let (Some(_), Some(fetcher)) = (self.fetching, &self.fetcher) {
            fetcher.stop.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn remove(&mut self, who: &ClientIdentity, id: &str) -> Result<(), Failure> {
        if !policy::manages(who) {
            println!("{} may not remove a model", who.name);
            let why = if who.admin { "" } else { "Only an administrator removes a model." };
            return Err(failure(ModelsError::Denied, why));
        }
        let entry = self.entry(id)?;
        if self.fetching == Some(entry.id) {
            return Err(failure(ModelsError::Busy, "it is being fetched: stop that first"));
        }
        // The engine has the model's memory for itself while it runs: it
        // is stopped, and what it held is the computer's again.
        if let Some(engine) = &self.engine
            && engine.state().loaded == entry.id
        {
            engine.give(Job::Unload { ticket: None });
        }
        match self.shelf(|s| s.remove(entry.file)) {
            Ok(()) => {
                println!("{} is removed", entry.id);
                Ok(())
            }
            Err(models::store::StoreError::NotFound) => Ok(()),
            Err(e) => Err(failure(ModelsError::Storage, e.to_string())),
        }
    }

    /// What the engine is started with for `entry`, if it is here and
    /// this computer runs it.
    fn plan(&mut self, entry: &'static Entry) -> Result<fit::Plan, Failure> {
        if self.program.is_none() || self.engine.is_none() {
            return Err(failure(ModelsError::Engine, "the engine is not part of this system"));
        }
        let files = self.shelf(|s| s.files());
        if !files.iter().any(|f| f.name == entry.file && f.whole) {
            return Err(failure(ModelsError::Absent, ""));
        }
        let (_, machine) = self.look();
        let verdict = self
            .judged(&machine)
            .into_iter()
            .find(|(e, _)| e.id == entry.id)
            .map(|(_, verdict)| verdict)
            .ok_or_else(|| failure(ModelsError::Unknown, ""))?;
        // The model that is loaded stays as it was started: what is free
        // now is free beside it.
        if let Some(engine) = &self.engine {
            let state = engine.state();
            if let (true, EngineState::Ready, Some(plan)) = (state.loaded == entry.id, state.engine, state.plan) {
                return Ok(plan);
            }
        }
        fit::plan(&verdict, machine.processors).ok_or_else(|| failure(ModelsError::TooLarge, verdict.why))
    }

    fn talk(&mut self, who: &ClientIdentity) -> Result<&Engine, Failure> {
        if !policy::talks(who) {
            println!("{} may not talk with a model", who.name);
            return Err(failure(ModelsError::Denied, ""));
        }
        self.engine.as_ref().ok_or_else(|| failure(ModelsError::Engine, "the service's engine thread did not start"))
    }

    fn chat(
        &mut self,
        who: &ClientIdentity,
        id: &str,
        request: &Vmo,
        length: u64,
        reply: Channel,
        ticket: u64,
    ) -> Admitted {
        let admitted = (|| {
            self.talk(who)?;
            let entry = self.entry(id)?;
            if length == 0 || length > MAX_REQUEST {
                return Err(failure(ModelsError::Invalid, "the request is empty or too long"));
            }
            let mut bytes = vec![0u8; length as usize];
            request.read(0, &mut bytes).map_err(|_| failure(ModelsError::Invalid, "the request cannot be read"))?;
            let plan = self.plan(entry)?;
            // An answer is at most a quarter of the conversation's room.
            let most = (plan.window / 4).max(1024);
            let body = wire::chat_body(&bytes, most).map_err(|why| failure(ModelsError::Invalid, why))?;
            if self.conversations >= MAX_WAITING {
                return Err(failure(ModelsError::Busy, "the model is answering others"));
            }
            let engine = self.talk(who)?;
            if !engine.give(Job::Chat { ticket, entry, plan, body, answer: reply }) {
                return Err(failure(ModelsError::Engine, "the service's engine thread ended"));
            }
            Ok(())
        })();
        match admitted {
            Ok(()) => {
                self.conversations += 1;
                Admitted::Later
            }
            Err(e) => Admitted::Now(Err(e)),
        }
    }

    fn load(&mut self, who: &ClientIdentity, id: &str, ticket: u64) -> Admitted {
        let admitted = (|| {
            self.talk(who)?;
            let entry = self.entry(id)?;
            let plan = self.plan(entry)?;
            let engine = self.talk(who)?;
            if !engine.give(Job::Load { ticket, entry, plan }) {
                return Err(failure(ModelsError::Engine, "the service's engine thread ended"));
            }
            Ok(())
        })();
        match admitted {
            Ok(()) => Admitted::Later,
            Err(e) => Admitted::Now(Err(e)),
        }
    }

    fn unload(&mut self, who: &ClientIdentity, ticket: u64) -> Admitted {
        match self.talk(who) {
            Ok(engine) if engine.give(Job::Unload { ticket: Some(ticket) }) => Admitted::Later,
            Ok(_) => Admitted::Now(Ok(())),
            Err(e) => Admitted::Now(Err(e)),
        }
    }

    /// Accepts connections, as many as allowed.
    fn accept(&mut self) {
        let Some(l) = &self.listener else { return };
        for (channel, who) in proto::accept_waiting(l) {
            let own = self.clients.iter().filter(|c| c.who.koid == who.koid).count();
            if self.clients.len() >= MAX_CLIENTS || own >= MAX_CLIENTS_EACH {
                println!("{} has too many connections; one refused", who.name);
                continue;
            }
            self.next_client += 1;
            self.clients.push(Client { id: self.next_client, channel, who });
        }
    }

    /// Answers the requests waiting on connection `id`, and forgets it if
    /// it closed.
    fn serve(&mut self, id: u64) {
        let Some(i) = self.clients.iter().position(|c| c.id == id) else { return };
        let client = self.clients.swap_remove(i);
        let alive = ipc::turn(|| client.channel.read().map(|msg| self.request(&client, msg)));
        if alive {
            self.clients.push(client);
        }
    }

    /// Answers one request.
    fn request(&mut self, client: &Client, mut msg: Message) {
        let Ok(header) = ipc::Header::of_request(&msg.bytes) else { return };
        let later = [FETCH, CHAT, LOAD, UNLOAD, FETCH_CUDA, FETCH_SPEECH, LOAD_SPEECH, LISTEN];
        if !later.contains(&header.ordinal) {
            match protocol::dispatch(&mut Call(self, &client.who), msg) {
                Ok(reply) => {
                    let _ = reply.send(&client.channel);
                }
                Err(e) => println!("bad request: {e}"),
            }
            return;
        }
        let refused = || {
            let _ = ipc::refuse(&client.channel, header, ipc::Refusal::Malformed);
        };
        let Ok((_, mut d)) = ipc::open(&mut msg) else { return refused() };
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        let who = &client.who;
        let admitted = match header.ordinal {
            FETCH => (|| {
                let id = String::decode(&mut d)?;
                let progress = Option::<Channel>::decode(&mut d)?;
                d.finish()?;
                Ok::<_, ipc::DecodeError>((id, progress))
            })()
            .map(|(id, progress)| {
                let admitted = self.fetch(who, &id, progress, ticket);
                if let Admitted::Now(Err(e)) = &admitted {
                    println!("{id} is not fetched: {e}");
                }
                admitted
            }),
            CHAT => (|| {
                let id = String::decode(&mut d)?;
                let request = Vmo::decode(&mut d)?;
                let length = u64::decode(&mut d)?;
                let reply = Channel::decode(&mut d)?;
                d.finish()?;
                Ok::<_, ipc::DecodeError>((id, request, length, reply))
            })()
            .map(|(id, request, length, reply)| self.chat(who, &id, &request, length, reply, ticket)),
            LOAD => String::decode(&mut d).and_then(|id| d.finish().map(|()| id)).map(|id| self.load(who, &id, ticket)),
            FETCH_CUDA => (|| {
                let agreed = bool::decode(&mut d)?;
                let progress = Option::<Channel>::decode(&mut d)?;
                d.finish()?;
                Ok::<_, ipc::DecodeError>((agreed, progress))
            })()
            .map(|(agreed, progress)| self.fetch_cuda(who, agreed, progress, ticket)),
            FETCH_SPEECH => Option::<Channel>::decode(&mut d)
                .and_then(|progress| d.finish().map(|()| progress))
                .map(|progress| self.fetch_speech(who, progress, ticket)),
            LOAD_SPEECH => d.finish().map(|()| self.load_speech(who, ticket)),
            LISTEN => (|| {
                let sound = Channel::decode(&mut d)?;
                let names = Vec::<String>::decode(&mut d)?;
                d.finish()?;
                Ok::<_, ipc::DecodeError>((sound, names))
            })()
            .map(|(sound, names)| self.listen(who, sound, names, ticket)),
            _ => d.finish().map(|()| self.unload(who, ticket)),
        };
        match admitted {
            Err(_) => refused(),
            Ok(Admitted::Now(result)) => answer(&client.channel, header.ordinal, header.txid, result),
            Ok(Admitted::Later) => {
                self.waiting.insert(ticket, Waiting { client: client.id, txid: header.txid, ordinal: header.ordinal });
            }
        }
    }

    /// Takes what the threads did, and answers the calls that asked for
    /// it, if their callers are still connected.
    fn take_done(&mut self) {
        for done in self.board.take() {
            let (ticket, result) = match done {
                Done::Fetched { ticket, id, result } => {
                    if self.fetching == Some(id.as_str()) {
                        self.fetching = None;
                    }
                    match &result {
                        Ok(()) => self.problem.clear(),
                        Err(e) => self.problem = format!("{id} was not fetched: {e}"),
                    }
                    (ticket, result)
                }
                Done::Engine { ticket, result } => (ticket, result),
            };
            let Some(waiting) = self.waiting.remove(&ticket) else { continue };
            if waiting.ordinal == CHAT {
                self.conversations = self.conversations.saturating_sub(1);
            }
            if let Some(client) = self.clients.iter().find(|c| c.id == waiting.client) {
                answer(&client.channel, waiting.ordinal, waiting.txid, result);
            }
        }
    }

    fn serve_forever(&mut self) -> ! {
        let mut ws = WaitSet::new();
        loop {
            ws.clear();
            if let Some(l) = &self.listener {
                ws.add(l.raw(), signals::READABLE | signals::PEER_CLOSED, LISTENER_KEY);
            }
            ws.add(self.board.event.raw(), signals::SIGNALED, BOARD_KEY);
            for c in &self.clients {
                ws.add(c.channel.raw(), signals::READABLE | signals::PEER_CLOSED, c.id);
            }
            let ready = match ws.wait(abi::DEADLINE_INFINITE) {
                Ok(r) => r,
                Err(e) => {
                    println!("wait failed: {e}");
                    continue;
                }
            };
            for (key, _) in ready {
                match key {
                    LISTENER_KEY => self.accept(),
                    BOARD_KEY => self.take_done(),
                    id => self.serve(id),
                }
            }
        }
    }
}

/// A request answered at once, and whose it is.
struct Call<'a>(&'a mut Service, &'a ClientIdentity);

impl protocol::Server for Call<'_> {
    fn status(&mut self) -> Status {
        self.0.status()
    }

    fn list(&mut self) -> Vec<Model> {
        self.0.list()
    }

    /// Answered by a thread (`Service::fetch`), as are `chat`, `load` and
    /// `unload`.
    fn fetch(&mut self, _id: String, _progress: Option<Channel>) -> Result<(), Failure> {
        Err(failure(ModelsError::Storage, ""))
    }

    fn stop_fetch(&mut self) -> Result<(), Failure> {
        self.0.stop_fetch(self.1)
    }

    fn remove(&mut self, id: String) -> Result<(), Failure> {
        self.0.remove(self.1, &id)
    }

    fn chat(&mut self, _id: String, _request: Vmo, _length: u64, _answer: Channel) -> Result<(), Failure> {
        Err(failure(ModelsError::Engine, ""))
    }

    fn load(&mut self, _id: String) -> Result<(), Failure> {
        Err(failure(ModelsError::Engine, ""))
    }

    fn unload(&mut self) -> Result<(), Failure> {
        Err(failure(ModelsError::Engine, ""))
    }

    fn fetch_cuda(&mut self, _agreed: bool, _progress: Option<Channel>) -> Result<(), Failure> {
        Err(failure(ModelsError::Storage, ""))
    }

    fn remove_cuda(&mut self) -> Result<(), Failure> {
        self.0.remove_cuda(self.1)
    }

    fn speech(&mut self) -> Speech {
        self.0.speech()
    }

    /// Answered by a thread (`Service::fetch_speech`), as are
    /// `load_speech` and `listen`.
    fn fetch_speech(&mut self, _progress: Option<Channel>) -> Result<(), Failure> {
        Err(failure(ModelsError::Storage, ""))
    }

    fn remove_speech(&mut self) -> Result<(), Failure> {
        self.0.remove_speech(self.1)
    }

    fn load_speech(&mut self) -> Result<(), Failure> {
        Err(failure(ModelsError::Engine, ""))
    }

    fn speak(&mut self, text: String, sound: Channel) -> Result<(), Failure> {
        self.0.speak(self.1, &text, sound)
    }

    fn listen(&mut self, _sound: Channel, _names: Vec<String>) -> Result<(), Failure> {
        Err(failure(ModelsError::Engine, ""))
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let options = Options::read(arguments.iter().map(String::as_str)).unwrap_or_else(|e| {
        println!("{e}: the options are left aside");
        Options::default()
    });
    if let Some(source) = &options.source {
        println!("models are fetched from {source}, as the kernel command line says");
    }
    // The catalogue's own entries, and what a test added, which lives as
    // long as the service does.
    let mut entries: Vec<&'static Entry> = catalogue::CATALOGUE.iter().collect();
    entries.extend(options.extra.iter().map(models::options::Extra::entry));
    let vectors = vectors();
    let program = match (&options.engine, vectors) {
        (Some(program), _) => Some(program.clone()),
        (None, Vectors::Avx2) => Some(ENGINE.to_string()),
        (None, Vectors::Sse42) => Some(ENGINE_PLAIN.to_string()),
        (None, Vectors::None) => None,
    }
    .filter(|program| std::fs::metadata(program).is_ok_and(|m| m.is_file()));
    // A test's stand-in for the engine is its stand-in for the listener.
    let hearer = match (&options.engine, vectors) {
        (Some(program), _) => Some(program.clone()),
        (None, Vectors::Avx2) => Some(LISTENER.to_string()),
        (None, Vectors::Sse42) => Some(LISTENER_PLAIN.to_string()),
        (None, Vectors::None) => None,
    }
    .filter(|program| std::fs::metadata(program).is_ok_and(|m| m.is_file()));
    let parts = options.parts();
    let shelf = shelf::open(options.in_memory, options.disk.as_deref());
    let shelf = shelf::with_system(shelf, &options.speech_in, &speech::files(&parts));
    let shelf: Arc<Mutex<Box<dyn Shelf>>> = Arc::new(Mutex::new(shelf));
    let board = Event::create().ok().map(|event| Arc::new(Board { done: Mutex::new(Vec::new()), event }));
    let Some(board) = board else {
        println!("cannot make an event: the service does not start");
        return;
    };
    let fetcher = Fetcher::start(shelf.clone(), board.clone());
    let idle = std::time::Duration::from_secs(options.idle_seconds.max(1));
    let programs = Programs { native: program.clone(), idle, in_gpu_vm: options.in_gpu_vm };
    let engine = Engine::start(shelf.clone(), board.clone(), programs);
    let gpu_engine = std::fs::metadata(format!("{}/llama-server", gpu::ENGINE_FILES)).is_ok_and(|m| m.is_file());
    if fetcher.is_none() || engine.is_none() {
        println!("cannot start the service's threads: no model is fetched or run");
    }
    let processors = runtime::object::system_info().unwrap_or_default().cpu_count.max(1);
    let voice = Voice::start(
        shelf.clone(),
        voice::Start {
            program: program.clone(),
            files: speech::of(&parts, Role::Voice).to_vec(),
            threads: speech::voice_threads(processors),
            idle,
        },
    );
    let ears = Ears::start(
        shelf.clone(),
        board.clone(),
        ears::Start {
            program: hearer.clone(),
            model: speech::of(&parts, Role::Ears).first().copied(),
            turn: speech::of(&parts, Role::Turn).first().copied(),
            threads: speech::ears_threads(processors),
            idle,
        },
    );
    if voice.is_none() || ears.is_none() {
        println!("cannot start the threads of speech: nothing is said or heard");
    }
    let listener = proto::register(protocol::NAME).ok();
    if listener.is_none() {
        println!("cannot register the models service");
    }
    let mut service = Service {
        options,
        entries,
        shelf,
        board,
        fetcher,
        engine,
        vectors,
        program,
        parts,
        voice,
        ears,
        hearer,
        listener,
        clients: Vec::new(),
        next_client: 0,
        waiting: BTreeMap::new(),
        next_ticket: 0,
        gpu_engine,
        card: None,
        card_memory: 0,
        fetching: None,
        conversations: 0,
        problem: String::new(),
    };
    // The files that are models of the catalogue's: not NVIDIA's
    // libraries, what the engine keeps, or the models of speech.
    let named: Vec<&str> = service.entries.iter().map(|entry| entry.file).collect();
    let model = |f: &&shelf::Kept| f.whole && named.contains(&f.name.as_str());
    let kept = service.shelf(|s| (s.kind(), s.files().iter().filter(model).count()));
    let wherein = if kept.0 == Store::Disk { "on the model disk" } else { "in memory" };
    match &service.program {
        Some(program) => println!("ready ({} models {wherein}; the engine is {program})", kept.1),
        None => println!("ready ({} models {wherein}; no engine for this computer)", kept.1),
    }
    match (service.speech_usable(), service.speech_here()) {
        (true, true) if service.speech_came() => println!("the voice and the listener came with this system"),
        (true, true) => println!("the voice and the listener are here"),
        (true, false) => println!("the voice and the listener have not been fetched"),
        (false, _) => println!("no engines of speech for this computer"),
    }
    service.serve_forever()
}
