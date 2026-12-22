// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Language models that run on this computer: which there are, which fit
//! it, fetching and removing them, and talking with one; and speech on
//! this computer, a voice and a listener (documentation/MODELS.md).
//!
//! The models service (`models`) serves [`models`]. It knows the models
//! Veda offers (its catalogue), what the computer has to run them with
//! ([`Hardware`]: its memory, its processors, a graphics card NVIDIA's
//! driver drives), and from the two which models fit and which fits best
//! ([`Model::fit`]). A model is a large file that never changes: the
//! service fetches it from where it is published, checks it against the
//! size and SHA-256 Veda's catalogue has for it, and keeps it on the model
//! disk, or in memory where the computer has none ([`Store`]).
//!
//! A model runs in a program of its own (the engine), which the service
//! starts when the model is first asked something and stops when nothing
//! has been asked for a while: on the card where the model fits its
//! memory, else on the processors ([`Placement`]). Whoever talks with a
//! model sends a conversation and is sent the answer as it is made
//! ([`models::Client::chat`], [`chat`]).
//!
//! Speech is three small models of the service's choosing, fetched
//! together and kept beside the others ([`Speech`]): a voice, which is
//! given a sentence and makes its sound ([`models::Client::speak`],
//! [`voice`]); a listener, which is sent sound and says the words as they
//! are spoken; and a judge of whether a speaker has finished
//! ([`models::Client::listen`], [`hearing`]). Each runs in a program of
//! its own on the processors, beside the language model's.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use ipc::{enumeration, message, protocol};
use runtime::object::{Channel, Vmo};

/// The most bytes of a request to [`models::Client::chat`]: a conversation
/// and the tools the model may call, as JSON. It travels as memory, being
/// more than a message carries.
pub const MAX_REQUEST: u64 = 4 << 20;
/// The most bytes one [`chat`] event carries; a longer piece of an answer
/// comes as several.
pub const CHAT_BYTES: usize = 32 * 1024;

/// Sound, to the listener and from the voice, is one channel of 16-bit
/// samples, the low byte first: [`HEARING_RATE`] of them a second to the
/// listener, [`VOICE_RATE`] from the voice.
pub const HEARING_RATE: u32 = 16_000;
pub const VOICE_RATE: u32 = 24_000;
/// The most bytes of sound one event carries, either way: a third of a
/// second of the voice, half a second for the listener.
pub const SOUND_BYTES: usize = 16 * 1024;
/// The most bytes of text the voice is given at once: a sentence or two.
/// The voice makes all of a text before any of it sounds, so whoever
/// speaks gives it a sentence at a time.
pub const SPEAK_BYTES: usize = 480;
/// The most names the listener is told to expect, and the most bytes of one.
pub const NAMES: usize = 16;
pub const NAME_BYTES: usize = 64;

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ModelsError {
        /// The caller may not do this.
        Denied = 1,
        /// The service is doing something this cannot be done beside:
        /// the model is being fetched, or is answering.
        Busy = 2,
        /// The catalogue has no such model.
        Unknown = 3,
        /// The model could not be fetched, or what arrived is not what
        /// was published.
        Download = 4,
        /// The model could not be kept or read where models are kept.
        Storage = 5,
        /// Where models are kept has no room for it.
        NoSpace = 6,
        /// The model has not been fetched.
        Absent = 7,
        /// This computer cannot run the model: too little memory.
        TooLarge = 8,
        /// The engine is not part of this system, did not start, or ended.
        Engine = 9,
        /// The request is not one the service can read.
        Invalid = 10,
        /// The engine refused the conversation, or failed while answering.
        Answer = 11,
        /// NVIDIA's licence for what was asked for has not been agreed to.
        Licence = 12,
        /// The voice and the listener have not been fetched.
        NoSpeech = 13,
    }
}

impl fmt::Display for ModelsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ModelsError::Denied => "not allowed",
            ModelsError::Busy => "busy",
            ModelsError::Unknown => "no such model",
            ModelsError::Download => "the model could not be fetched",
            ModelsError::Storage => "the model could not be stored",
            ModelsError::NoSpace => "no room for the model",
            ModelsError::Absent => "the model has not been fetched",
            ModelsError::TooLarge => "this computer has too little memory for the model",
            ModelsError::Engine => "the model could not be started",
            ModelsError::Invalid => "not a valid request",
            ModelsError::Answer => "the model could not answer",
            ModelsError::Licence => "not without the agreement to NVIDIA's licence",
            ModelsError::NoSpeech => "the voice and the listener have not been fetched",
        })
    }
}

message! {
    /// Why a call failed: the kind, and in words, for people.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Failure {
        pub error: ModelsError,
        pub detail: String,
    }
}

impl Failure {
    pub fn new(error: ModelsError, detail: impl Into<String>) -> Failure {
        Failure { error, detail: detail.into() }
    }
}

/// `the model could not be fetched: huggingface.co did not answer`.
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.detail.is_empty() { write!(f, "{}", self.error) } else { write!(f, "{}: {}", self.error, self.detail) }
    }
}

enumeration! {
    /// Where a model runs.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Placement {
        /// On the graphics card, all of it in the card's memory.
        Card = 1,
        /// On the processors, in the computer's memory.
        Processor = 2,
        /// On both: as many of its layers on the card as the card's
        /// memory holds, the rest on the processors.
        Shared = 3,
    }
}

impl fmt::Display for Placement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Placement::Card => "on the graphics card",
            Placement::Processor => "on the processor",
            Placement::Shared => "on the graphics card and the processor",
        })
    }
}

enumeration! {
    /// How well a model suits this computer.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Fit {
        /// The best of those that run well here: the one Veda suggests.
        Best = 1,
        /// It runs well: it fits, and answers at the pace of reading.
        Good = 2,
        /// It runs, slowly: its answers take patience.
        Slow = 3,
        /// It does not fit this computer's memory.
        TooLarge = 4,
    }
}

enumeration! {
    /// Whether a model's file is here.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Kept {
        /// It has not been fetched.
        Absent = 1,
        /// It is being fetched ([`Model::done`] of [`Model::size`]).
        Fetching = 2,
        /// A part of it is here: fetching goes on from there.
        Partial = 3,
        /// It is here, whole and checked.
        Here = 4,
    }
}

message! {
    /// A model of the catalogue, and how it stands on this computer.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Model {
        /// What programs call it: `qwen3.5-4b`.
        pub id: String,
        /// The family it is of: `Qwen3.5`.
        pub family: String,
        /// What people call it: `Qwen3.5 4B`.
        pub name: String,
        /// What it is good for, in a sentence.
        pub summary: String,
        /// Its parameters, in millions.
        pub parameters: u32,
        /// How its weights are stored: `Q4_K_M`.
        pub quantisation: String,
        /// The bytes fetching takes, which is what keeping it takes.
        pub size: u64,
        /// The longest conversation it was made for, in tokens.
        pub context: u32,
        /// Its licence, as an SPDX expression: `Apache-2.0`.
        pub licence: String,
        /// Where it is published, for people to read about it.
        pub source: String,
        /// It can call the agent's tools.
        pub tools: bool,
        /// It thinks before it answers, where asked to.
        pub thinking: bool,
        pub kept: Kept,
        /// Bytes of it that are here.
        pub done: u64,
        pub fit: Fit,
        /// Where it would run ([`Fit::TooLarge`]: where it comes nearest
        /// to fitting).
        pub placement: Placement,
        /// The conversation it would be given room for, in tokens.
        pub window: u32,
        /// The memory it would take there, with that room (bytes).
        pub needs: u64,
        /// Why it stands as it does, in words: `fits the card's 6 GiB`.
        pub why: String,
    }
}

enumeration! {
    /// Where models are kept.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Store {
        /// On the model disk: they are here after a restart.
        Disk = 1,
        /// In memory: the computer has no model disk, and they are gone
        /// when it is switched off.
        Memory = 2,
    }
}

message! {
    /// What the computer has to run models with.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Hardware {
        /// The computer's memory, and how much of it is free (bytes).
        pub memory: u64,
        pub free: u64,
        pub processors: u32,
        /// What the processor says it is.
        pub processor: String,
        /// The widest vector instructions the engine uses here: `AVX2`,
        /// or empty where the processor has none it uses.
        pub vectors: String,
        /// The graphics card NVIDIA's driver drives, as it names it (or
        /// as Veda does before the driver has started it); empty where
        /// there is none.
        pub card: String,
        /// Its memory, and how much of it is free (bytes); 0 where not
        /// known yet.
        pub card_memory: u64,
        pub card_free: u64,
        /// Models can run on the card now: NVIDIA's driver is here, and
        /// so is what the engine needs of NVIDIA's CUDA.
        pub card_ready: bool,
        /// Why not, in words, where there is a card: `NVIDIA's driver has
        /// not been fetched`.
        pub card_note: String,
        pub store: Store,
        /// Where models are kept: its size and what is free of it (bytes).
        pub store_size: u64,
        pub store_free: u64,
    }
}

enumeration! {
    /// The engine, which runs one model at a time.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Engine {
        /// No model is loaded.
        Off = 1,
        /// A model is being loaded ([`Status::loaded`]).
        Loading = 2,
        /// A model is loaded, and answers.
        Ready = 3,
    }
}

message! {
    /// The computer, the engine and what is wrong.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Status {
        pub hardware: Hardware,
        /// The model Veda suggests for this computer ([`Fit::Best`]);
        /// empty where none runs well here.
        pub best: String,
        pub engine: Engine,
        /// The model that is loaded or being loaded; else empty.
        pub loaded: String,
        /// Where it runs.
        pub placement: Placement,
        /// The conversation it has room for, in tokens.
        pub window: u32,
        /// The model being fetched; else empty.
        pub fetching: String,
        /// What is wrong, in words, where something is (the last failure
        /// to fetch or to start a model); else empty.
        pub problem: String,
        /// The engine is part of this system. Where not, nothing runs
        /// here, and nothing is offered.
        pub usable: bool,
        /// NVIDIA's CUDA libraries, which the engine computes on a
        /// graphics card with: whether they are here, the bytes they
        /// take where models are kept, and the bytes fetching them takes
        /// from NVIDIA. [`Cuda::Unneeded`] on a computer with no card
        /// they would serve.
        pub cuda: Cuda,
        pub cuda_size: u64,
        pub cuda_fetch: u64,
        /// The bytes of them that are here ([`Cuda::Fetching`]: of
        /// `cuda_size`, as the fetching goes).
        pub cuda_done: u64,
        /// The CUDA release they are of (`13.2.2`), and where NVIDIA's
        /// licence for them is read.
        pub cuda_release: String,
        pub cuda_licence: String,
    }
}

enumeration! {
    /// NVIDIA's CUDA libraries on this computer.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Cuda {
        /// No card here would use them: they are not offered.
        Unneeded = 1,
        /// They have not been fetched.
        Absent = 2,
        /// They are being fetched.
        Fetching = 3,
        /// They are here.
        Here = 4,
    }
}

/// What [`Status::fetching`] says while NVIDIA's CUDA libraries are being
/// fetched: no model's id.
pub const CUDA: &str = "cuda";

/// What [`Status::fetching`] says while the voice and the listener are
/// being fetched: no model's id.
pub const SPEECH: &str = "speech";

/// The event [`models::Client::fetch`] sends as it goes: a [`Progress`].
/// A caller that falls behind misses some.
pub const PROGRESS: u32 = 1;

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Stage {
        /// Fetching from where the model is published.
        Fetch = 1,
        /// Checking that what arrived is what was published.
        Verify = 2,
    }
}

message! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Progress {
        pub stage: Stage,
        /// Bytes done, of how many.
        pub done: u64,
        pub total: u64,
    }
}

/// What a model that answers sends whoever asked, as events on the
/// channel given to [`models::Client::chat`]
/// (`ipc::send_event`, `ipc::decode_event`). Closing the channel stops
/// the answer.
pub mod chat {
    /// A piece of the answer, as the engine made it: one JSON object of
    /// OpenAI's streamed chat completions (`chat.completion.chunk`), as
    /// text ([`alloc::string::String`], at most [`super::CHAT_BYTES`];
    /// a longer one comes in pieces, each but the last as [`MORE`]).
    pub const PIECE: u32 = 1;
    /// The first bytes of a piece longer than one event carries: the
    /// rest follows.
    pub const MORE: u32 = 2;
    /// The answer is complete. Nothing follows.
    pub const DONE: u32 = 3;
    /// The answer ended before it was complete ([`super::Failure`]).
    /// Nothing follows.
    pub const FAILED: u32 = 4;
}

enumeration! {
    /// What one of the models of speech is for.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Role {
        /// It speaks: a sentence in, its sound out.
        Voice = 1,
        /// It hears: sound in, the words out as they are spoken.
        Ears = 2,
        /// It judges, from the sound of a pause, whether the speaker has
        /// finished or only stopped to think.
        Turn = 3,
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Role::Voice => "the voice",
            Role::Ears => "the listener",
            Role::Turn => "the end of a turn",
        })
    }
}

message! {
    /// One of the models speech is made of: Veda's choice, not a person's.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct SpeechPart {
        pub role: Role,
        /// What people call it: `Kokoro 82M`.
        pub name: String,
        /// The bytes fetching it takes, which is what keeping it takes.
        pub size: u64,
        /// Its licence, as an SPDX expression where it has one
        /// (`Apache-2.0`), else as its maker names it
        /// (`NVIDIA Open Model License`).
        pub licence: String,
        /// Where it is published, for people to read about it and its
        /// licence.
        pub source: String,
    }
}

message! {
    /// Speech on this computer: whether it is here, and what runs of it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Speech {
        /// The engines of speech are part of this system, and this
        /// computer's processors run them. Where not, nothing is offered.
        pub usable: bool,
        /// Whether its models are here: all of them, or not.
        pub kept: Kept,
        /// The bytes they take where models are kept, and how many of
        /// them are here.
        pub size: u64,
        pub done: u64,
        /// The memory speech takes while the computer listens and speaks
        /// (bytes): a language model is judged to fit beside it.
        pub memory: u64,
        /// The voice's engine and the listener's.
        pub voice: Engine,
        pub ears: Engine,
        /// Someone is being listened to now.
        pub listening: bool,
        pub parts: Vec<SpeechPart>,
        /// What is wrong, in words, where something is; else empty.
        pub problem: String,
    }
}

/// What the voice sends whoever asked it to speak, as events on the
/// channel given to [`models::Client::speak`]. Closing the channel stops
/// it.
pub mod voice {
    /// The next of the sentence's sound (`ipc::Bytes`, whole samples, at
    /// most [`super::SOUND_BYTES`]).
    pub const SOUND: u32 = 1;
    /// The sentence is complete. Nothing follows.
    pub const DONE: u32 = 2;
    /// The voice could not say it ([`super::Failure`]). Nothing follows.
    pub const FAILED: u32 = 3;
}

/// What goes over the channel given to [`models::Client::listen`], as
/// events each way. Closing the channel ends the listening, and nothing
/// more is said of it.
pub mod hearing {
    /// From the caller: the next of the sound (`ipc::Bytes`, whole
    /// samples, at most [`super::SOUND_BYTES`]).
    pub const SOUND: u32 = 1;
    /// From the caller: the speaker has paused. The service answers with
    /// [`TURN`].
    pub const PAUSE: u32 = 2;
    /// From the caller: that was all. The service answers with
    /// [`FINAL`].
    pub const END: u32 = 3;
    /// From the service: what has been said so far ([`super::Words`]).
    pub const WORDS: u32 = 4;
    /// From the service: whether the speaker has finished
    /// ([`super::Paused`]).
    pub const TURN: u32 = 5;
    /// From the service: all that was said (`String`). Nothing follows.
    pub const FINAL: u32 = 6;
    /// From the service: it could not go on listening
    /// ([`super::Failure`]). Nothing follows.
    pub const FAILED: u32 = 7;
}

message! {
    /// What a speaker has said so far.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Words {
        pub text: String,
        /// The bytes of `text`, from its start, that will not change,
        /// unless one of the listener's `names` takes their place: what
        /// follows them may still be heard otherwise.
        pub settled: u32,
    }
}

message! {
    /// A speaker who has paused.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Paused {
        /// How likely they have finished, in thousandths: 1000 where no
        /// judge is at hand.
        pub likely: u32,
        /// All they said, if they have: what [`hearing::FINAL`] would be.
        pub said: String,
    }
}

protocol! {
    /// The models service. Anyone may ask for [`models::Client::status`]
    /// and [`models::Client::list`]; only those who may change the system
    /// (an administrator, from Settings or the Terminal) fetch and remove
    /// models, which are every account's; the agent, for whoever is
    /// signed in, talks with them.
    pub mod models = "models" {
        1 => fn status() -> Status;
        /// The catalogue, each model as it stands on this computer: the
        /// one Veda suggests first, then those that run well, largest
        /// first, then the rest.
        2 => fn list() -> Vec<Model>;
        /// Fetches model `id` from where it is published and checks it,
        /// which takes minutes: the answer comes when it is done, other
        /// calls are answered meanwhile, and `progress` is told how it
        /// goes ([`PROGRESS`]). A fetch that was stopped, or that a
        /// restart ended, goes on from what is here.
        3 => fn fetch(id: String, progress: Option<Channel>) -> Result<(), Failure>;
        /// Stops the fetch under way. What has arrived is kept.
        4 => fn stop_fetch() -> Result<(), Failure>;
        /// Removes model `id`'s file, whole or part; the engine is
        /// stopped first if that model is loaded.
        5 => fn remove(id: String) -> Result<(), Failure>;
        /// Asks model `id` to go on with a conversation. The first
        /// `length` bytes of `request` (at most [`MAX_REQUEST`]) are the
        /// body of a request to OpenAI's chat completions (its
        /// `messages`, and the `tools` the model may call), as JSON; the
        /// service sets what is its own to decide (that the answer is
        /// streamed, and which model answers). The model is loaded first
        /// if it is not, in place of whichever is, which takes seconds:
        /// the answer to this call comes once the engine has begun on the
        /// request, or could not, and the model's own answer comes on
        /// `answer` ([`chat`]).
        6 => fn chat(id: String, request: Vmo, length: u64, answer: Channel) -> Result<(), Failure>;
        /// Loads model `id`, in place of whichever is loaded, so that the
        /// first thing asked of it is answered at once.
        7 => fn load(id: String) -> Result<(), Failure>;
        /// Stops the engine: its memory is the computer's again.
        8 => fn unload() -> Result<(), Failure>;
        /// Fetches NVIDIA's CUDA libraries from NVIDIA and keeps them
        /// where models are kept. `agreed` says that the person has read
        /// NVIDIA's licence for them ([`Status::cuda_licence`]) and
        /// agrees to it: that is theirs to say, and nothing is fetched
        /// without it ([`ModelsError::Licence`]). Progress as
        /// [`models::Client::fetch`] sends it; [`models::Client::stop_fetch`]
        /// stops it, and what arrived of a library that is not whole is
        /// dropped.
        9 => fn fetch_cuda(agreed: bool, progress: Option<Channel>) -> Result<(), Failure>;
        /// Removes NVIDIA's CUDA libraries, stopping an engine that
        /// computes with them.
        10 => fn remove_cuda() -> Result<(), Failure>;
        /// Speech on this computer. Anyone may ask.
        11 => fn speech() -> Speech;
        /// Fetches the models of speech that are not here, as
        /// [`models::Client::fetch`] fetches a model: who may, the answer
        /// when it is done, `progress` and [`models::Client::stop_fetch`]
        /// are the same.
        12 => fn fetch_speech(progress: Option<Channel>) -> Result<(), Failure>;
        /// Removes the models of speech, stopping the voice and the
        /// listener first.
        13 => fn remove_speech() -> Result<(), Failure>;
        /// Starts the voice and the listener, so that the first words are
        /// heard and the first sentence spoken at once: the answer comes
        /// when both are ready. Each is stopped again when nothing has
        /// been asked of it for a while, this call included.
        14 => fn load_speech() -> Result<(), Failure>;
        /// Has the voice say `text` (at most [`SPEAK_BYTES`]): its sound
        /// comes on `sound` ([`voice`]). The call is answered at once;
        /// sentences are spoken in the order they were given, a few at
        /// most waiting, and one whose channel is closed by then is
        /// passed over. Who may talk with a model may speak.
        15 => fn speak(text: String, sound: Channel) -> Result<(), Failure>;
        /// Listens to one speaker: sound goes in and words come out over
        /// `sound` ([`hearing`]). The answer comes once the listener
        /// hears, which is after it is started if it was not. One is
        /// listened to at a time ([`ModelsError::Busy`]). Who may talk
        /// with a model may be heard. `names` are what the speaker may well
        /// say and the listener would not think of, as they are written:
        /// words, [`NAMES`] of them and [`NAME_BYTES`] each at most (more
        /// are left aside). What sounds like one of them is written so.
        16 => fn listen(sound: Channel, names: Vec<String>) -> Result<(), Failure>;
    }
}

// The largest piece of an answer fits a message, and so does the largest
// piece of sound.
const _: () = assert!(CHAT_BYTES + 64 + ipc::HEADER_LEN < abi::CHANNEL_MAX_BYTES);
const _: () = assert!(SOUND_BYTES + 64 + ipc::HEADER_LEN < abi::CHANNEL_MAX_BYTES);
const _: () = assert!(SOUND_BYTES.is_multiple_of(2));

/// What a model says next, to whoever reads its [`Answer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// One object of the answer, whole: a `chat.completion.chunk` of
    /// OpenAI's, as JSON.
    Piece(String),
    /// The answer is complete.
    Done,
    /// The answer ended before it was complete.
    Failed(Failure),
    /// Nothing more has come yet.
    Nothing,
}

/// A model's answer to a conversation, as it comes: the caller's end of
/// what [`models::Client::chat`] is given. Dropping it stops the answer.
pub struct Answer {
    channel: Channel,
    /// The first bytes of a piece that came in several events.
    partial: String,
    ended: bool,
}

impl Answer {
    /// Asks model `id` to go on with the conversation `request` (the
    /// body of a request to OpenAI's chat completions, as JSON). It
    /// returns once the engine has begun on it, which is after the model
    /// is loaded: `service`'s time to answer is to allow for that.
    pub fn ask(service: &models::Client, id: &str, request: &[u8]) -> Result<Answer, Failure> {
        let fail = |error, detail: &str| Failure::new(error, detail);
        if request.is_empty() || request.len() as u64 > MAX_REQUEST {
            return Err(fail(ModelsError::Invalid, "the request is empty or too long"));
        }
        let memory = Vmo::create(request.len()).map_err(|_| fail(ModelsError::Invalid, "no memory for the request"))?;
        memory.write(0, request).map_err(|_| fail(ModelsError::Invalid, "no memory for the request"))?;
        let (ours, theirs) = Channel::create().map_err(|_| fail(ModelsError::Invalid, "no channel for the answer"))?;
        match service.chat(id.into(), memory, request.len() as u64, theirs) {
            Ok(Ok(())) => Ok(Answer { channel: ours, partial: String::new(), ended: false }),
            Ok(Err(failure)) => Err(failure),
            Err(ipc::IpcError::Kernel(abi::Error::TimedOut)) => {
                Err(fail(ModelsError::Engine, "the models service did not answer in time"))
            }
            Err(_) => Err(fail(ModelsError::Engine, "the models service is not there")),
        }
    }

    /// The channel the answer comes on, for whoever waits on several
    /// things: readable when [`Answer::poll`] has something to say.
    pub fn channel(&self) -> &Channel {
        &self.channel
    }

    /// What the model says next, without waiting for it.
    pub fn poll(&mut self) -> Said {
        loop {
            if self.ended {
                return Said::Done;
            }
            let message = match self.channel.read() {
                Ok(message) => message,
                Err(abi::Error::ShouldWait) => return Said::Nothing,
                Err(_) => {
                    self.ended = true;
                    return Said::Failed(Failure::new(ModelsError::Engine, "the models service ended"));
                }
            };
            let ordinal = ipc::Header::parse(&message.bytes).map(|header| header.ordinal).unwrap_or(0);
            match ordinal {
                chat::PIECE | chat::MORE => {
                    let Ok((_, text)) = ipc::decode_event::<String>(message) else { continue };
                    self.partial.push_str(&text);
                    if ordinal == chat::PIECE {
                        return Said::Piece(core::mem::take(&mut self.partial));
                    }
                    // A piece is no longer than a request: more is not
                    // the service's.
                    if self.partial.len() as u64 > MAX_REQUEST {
                        self.ended = true;
                        return Said::Failed(Failure::new(ModelsError::Answer, "the answer is too long"));
                    }
                }
                chat::DONE => {
                    self.ended = true;
                    return Said::Done;
                }
                chat::FAILED => {
                    self.ended = true;
                    let failure = ipc::decode_event::<Failure>(message).map(|(_, failure)| failure);
                    return Said::Failed(failure.unwrap_or_else(|_| Failure::new(ModelsError::Answer, "")));
                }
                _ => {}
            }
        }
    }

    /// What the model says next, waiting for it until `deadline`
    /// ([`Said::Nothing`] if that passes first).
    pub fn wait(&mut self, deadline: u64) -> Said {
        loop {
            match self.poll() {
                Said::Nothing => {}
                said => return said,
            }
            let signals = abi::signals::READABLE | abi::signals::PEER_CLOSED;
            if self.channel.wait(signals, deadline).is_err() {
                return Said::Nothing;
            }
        }
    }
}

/// What the voice says next, to whoever reads a [`Spoken`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sound {
    /// The next of the sentence's sound: samples at [`VOICE_RATE`].
    Piece(Vec<u8>),
    /// The sentence is complete.
    Done,
    /// The voice could not say it.
    Failed(Failure),
    /// Nothing more has come yet.
    Nothing,
}

/// A sentence in the voice, as it comes: the caller's end of what
/// [`models::Client::speak`] is given. Dropping it stops the voice
/// saying it.
pub struct Spoken {
    channel: Channel,
    ended: bool,
}

/// What a call to the service came to, where the service's own answer is
/// a result.
fn called(result: Result<Result<(), Failure>, ipc::IpcError>) -> Result<(), Failure> {
    match result {
        Ok(result) => result,
        Err(ipc::IpcError::Kernel(abi::Error::TimedOut)) => {
            Err(Failure::new(ModelsError::Engine, "the models service did not answer in time"))
        }
        Err(_) => Err(Failure::new(ModelsError::Engine, "the models service is not there")),
    }
}

impl Spoken {
    /// Asks the voice to say `text`, after what it was asked before.
    pub fn ask(service: &models::Client, text: &str) -> Result<Spoken, Failure> {
        if text.trim().is_empty() || text.len() > SPEAK_BYTES {
            return Err(Failure::new(ModelsError::Invalid, "nothing to say, or too much at once"));
        }
        let (ours, theirs) =
            Channel::create().map_err(|_| Failure::new(ModelsError::Invalid, "no channel for the sound"))?;
        called(service.speak(text.into(), theirs))?;
        Ok(Spoken { channel: ours, ended: false })
    }

    /// The channel the sound comes on, for whoever waits on several
    /// things: readable when [`Spoken::poll`] has something to say.
    pub fn channel(&self) -> &Channel {
        &self.channel
    }

    /// What the voice says next, without waiting for it.
    pub fn poll(&mut self) -> Sound {
        loop {
            if self.ended {
                return Sound::Done;
            }
            let message = match self.channel.read() {
                Ok(message) => message,
                Err(abi::Error::ShouldWait) => return Sound::Nothing,
                Err(_) => {
                    self.ended = true;
                    return Sound::Failed(Failure::new(ModelsError::Engine, "the models service ended"));
                }
            };
            match ipc::Header::parse(&message.bytes).map(|header| header.ordinal).unwrap_or(0) {
                voice::SOUND => {
                    if let Ok((_, ipc::Bytes(sound))) = ipc::decode_event::<ipc::Bytes>(message) {
                        return Sound::Piece(sound);
                    }
                }
                voice::DONE => {
                    self.ended = true;
                    return Sound::Done;
                }
                voice::FAILED => {
                    self.ended = true;
                    let failure = ipc::decode_event::<Failure>(message).map(|(_, failure)| failure);
                    return Sound::Failed(failure.unwrap_or_else(|_| Failure::new(ModelsError::Answer, "")));
                }
                _ => {}
            }
        }
    }

    /// What the voice says next, waiting for it until `deadline`
    /// ([`Sound::Nothing`] if that passes first).
    pub fn wait(&mut self, deadline: u64) -> Sound {
        loop {
            match self.poll() {
                Sound::Nothing => {}
                sound => return sound,
            }
            let signals = abi::signals::READABLE | abi::signals::PEER_CLOSED;
            if self.channel.wait(signals, deadline).is_err() {
                return Sound::Nothing;
            }
        }
    }
}

/// What the listener says next, to whoever reads a [`Hearing`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// What has been said so far.
    Words(Words),
    /// Whether the speaker has finished, and what they said if they have:
    /// the answer to [`Hearing::pause`].
    Turn(Paused),
    /// All that was said: the answer to [`Hearing::end`], and the last
    /// of this hearing.
    Final(String),
    /// The listener could not go on.
    Failed(Failure),
    /// Nothing more has come yet.
    Nothing,
}

/// One speaker being listened to: the caller's end of what
/// [`models::Client::listen`] is given. Dropping it ends the listening.
pub struct Hearing {
    channel: Channel,
    ended: bool,
}

impl Hearing {
    /// Begins to listen to a speaker who may say one of `names`
    /// ([`models::Client::listen`]). It returns once the listener hears,
    /// which is after it is started if it was not: `service`'s time to
    /// answer is to allow for that.
    pub fn begin(service: &models::Client, names: Vec<String>) -> Result<Hearing, Failure> {
        let (ours, theirs) =
            Channel::create().map_err(|_| Failure::new(ModelsError::Invalid, "no channel for the sound"))?;
        called(service.listen(theirs, names))?;
        Ok(Hearing { channel: ours, ended: false })
    }

    /// The channel the words come on: readable when [`Hearing::poll`]
    /// has something to say.
    pub fn channel(&self) -> &Channel {
        &self.channel
    }

    /// Sends the next of the sound (samples at [`HEARING_RATE`]), in as
    /// many events as its length takes; `false` once the listener does
    /// not take it, being gone or too far behind.
    pub fn sound(&self, samples: &[u8]) -> bool {
        let whole = samples.len() & !1;
        samples[..whole]
            .chunks(SOUND_BYTES)
            .all(|piece| ipc::send_event(&self.channel, hearing::SOUND, ipc::Bytes(piece.to_vec())).is_ok())
    }

    /// Says that the speaker has paused: [`Heard::Turn`] follows.
    pub fn pause(&self) -> bool {
        ipc::send_event(&self.channel, hearing::PAUSE, ()).is_ok()
    }

    /// Says that this was all: [`Heard::Final`] follows.
    pub fn end(&self) -> bool {
        ipc::send_event(&self.channel, hearing::END, ()).is_ok()
    }

    /// What the listener says next, without waiting for it.
    pub fn poll(&mut self) -> Heard {
        loop {
            if self.ended {
                return Heard::Nothing;
            }
            let message = match self.channel.read() {
                Ok(message) => message,
                Err(abi::Error::ShouldWait) => return Heard::Nothing,
                Err(_) => {
                    self.ended = true;
                    return Heard::Failed(Failure::new(ModelsError::Engine, "the models service ended"));
                }
            };
            match ipc::Header::parse(&message.bytes).map(|header| header.ordinal).unwrap_or(0) {
                hearing::WORDS => {
                    if let Ok((_, words)) = ipc::decode_event::<Words>(message) {
                        return Heard::Words(words);
                    }
                }
                hearing::TURN => {
                    if let Ok((_, paused)) = ipc::decode_event::<Paused>(message) {
                        return Heard::Turn(Paused { likely: paused.likely.min(1000), ..paused });
                    }
                }
                hearing::FINAL => {
                    self.ended = true;
                    let text = ipc::decode_event::<String>(message).map(|(_, text)| text);
                    return Heard::Final(text.unwrap_or_default());
                }
                hearing::FAILED => {
                    self.ended = true;
                    let failure = ipc::decode_event::<Failure>(message).map(|(_, failure)| failure);
                    return Heard::Failed(failure.unwrap_or_else(|_| Failure::new(ModelsError::Answer, "")));
                }
                _ => {}
            }
        }
    }

    /// What the listener says next, waiting for it until `deadline`
    /// ([`Heard::Nothing`] if that passes first).
    pub fn wait(&mut self, deadline: u64) -> Heard {
        loop {
            match self.poll() {
                Heard::Nothing if !self.ended => {}
                heard => return heard,
            }
            let signals = abi::signals::READABLE | abi::signals::PEER_CLOSED;
            if self.channel.wait(signals, deadline).is_err() {
                return Heard::Nothing;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;

    use ipc::{Decode, Decoder, Encode, Encoder};

    use super::*;

    fn round_trip<T: Encode + Decode + Clone + PartialEq + fmt::Debug>(value: T) {
        let mut e = Encoder::new();
        value.clone().encode(&mut e);
        let mut d = Decoder::new(&e.bytes, Vec::new());
        assert_eq!(T::decode(&mut d).ok(), Some(value));
        assert!(d.finish().is_ok());
    }

    fn hardware() -> Hardware {
        Hardware {
            memory: 16 << 30,
            free: 11 << 30,
            processors: 8,
            processor: "An Example Processor".into(),
            vectors: "AVX2".into(),
            card: "NVIDIA GeForce RTX 3060".into(),
            card_memory: 6 << 30,
            card_free: 6 << 30,
            card_ready: true,
            card_note: String::new(),
            store: Store::Disk,
            store_size: 64 << 30,
            store_free: 60 << 30,
        }
    }

    #[test]
    fn what_is_said_of_models_travels_whole() {
        round_trip(Model {
            id: "qwen3.5-4b".into(),
            family: "Qwen3.5".into(),
            name: "Qwen3.5 4B".into(),
            summary: "A capable all-rounder.".into(),
            parameters: 4000,
            quantisation: "Q4_K_M".into(),
            size: 3_032_091_584,
            context: 262_144,
            licence: "Apache-2.0".into(),
            source: "https://huggingface.co/ggml-org/Qwen3.5-4B-GGUF".into(),
            tools: true,
            thinking: true,
            kept: Kept::Fetching,
            done: 1 << 20,
            fit: Fit::Best,
            placement: Placement::Card,
            window: 8192,
            needs: 4 << 30,
            why: "fits the card's 6 GiB".into(),
        });
        round_trip(Status {
            hardware: hardware(),
            best: "qwen3.5-4b".into(),
            engine: Engine::Loading,
            loaded: "qwen3.5-4b".into(),
            placement: Placement::Shared,
            window: 8192,
            fetching: String::new(),
            problem: String::new(),
            usable: true,
            cuda: Cuda::Fetching,
            cuda_size: 563_233_760,
            cuda_fetch: 426_279_656,
            cuda_done: 1 << 20,
            cuda_release: "13.2.2".into(),
            cuda_licence: "https://docs.nvidia.com/cuda/eula/".into(),
        });
        round_trip(Speech {
            usable: true,
            kept: Kept::Partial,
            size: 1_010_539_264,
            done: 270_230_752,
            memory: 2 << 30,
            voice: Engine::Ready,
            ears: Engine::Off,
            listening: false,
            parts: alloc::vec![SpeechPart {
                role: Role::Ears,
                name: "A listener".into(),
                size: 729_650_176,
                licence: "NVIDIA Open Model License".into(),
                source: "https://example.org/listener".into(),
            }],
            problem: String::new(),
        });
        round_trip(Words { text: "Switch my wallpaper".into(), settled: 9 });
        round_trip(Paused { likely: 980, said: "Switch my wallpaper.".into() });
        round_trip(Progress { stage: Stage::Verify, done: 1, total: 2 });
        round_trip(Failure::new(ModelsError::Download, "huggingface.co did not answer"));
    }

    #[test]
    fn a_failure_reads_as_a_sentence() {
        assert_eq!(Failure::new(ModelsError::Unknown, "").to_string(), "no such model");
        assert_eq!(
            Failure::new(ModelsError::Download, "the file is not the one published").to_string(),
            "the model could not be fetched: the file is not the one published"
        );
        assert_eq!(Placement::Card.to_string(), "on the graphics card");
        assert_eq!(
            Failure::new(ModelsError::NoSpeech, "").to_string(),
            "the voice and the listener have not been fetched"
        );
        assert_eq!(Role::Ears.to_string(), "the listener");
    }
}
