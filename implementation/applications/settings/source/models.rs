// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Language model page (documentation/MODELS.md), which the Agent page
//! leads to: what the agent thinks with, and the one place to choose it.
//!
//! * **On this computer**: the models Veda offers. Those that are here and
//!   the one the models service suggests are shown; the others that run on
//!   this computer are folded away, and those that do not fit it are only
//!   named. A model is fetched, a fetch stopped and a model removed from its
//!   row; removing asks first. "Use" has the agent think with the model:
//!   nothing said or written to the agent leaves the computer then.
//! * **Graphics card**: only where there is one that models do not run on
//!   yet, with what is missing.
//! * **With a service**: the services whose models the agent may think with
//!   instead, which the Agent page's part of the program looks after
//!   ([`AgentPage::services_card`]), as it does the agent's settings.
//! * **Advanced**, folded away until it is wanted: what the computer has to
//!   run models with (its memory, its processors, a graphics card NVIDIA's
//!   driver drives, and where models are kept), and what each model is and
//!   needs.
//!
//! The voice and the listener, with which the agent speaks and hears on
//! this computer, are the models service's too: this module follows and
//! fetches them, and the Agent page shows them ([`ModelsPage::voice`]).
//! Which they are is Veda's choice, not a setting.
//!
//! On a computer with a graphics card of NVIDIA's the engine computes on
//! the card with NVIDIA's CUDA libraries. They are NVIDIA's own software
//! under NVIDIA's licence, and no part of Veda: the page fetches them from
//! NVIDIA only once the person at the computer has said that they have
//! read that licence and agree to it, in a dialog that shows where NVIDIA
//! publishes it. Nothing else agrees to it for them.
//!
//! Fetching and removing are an administrator's, as the models service
//! holds it; which model the agent thinks with is each account's own. The
//! page never waits on a service: a thread asks the models service what
//! there is, and each change is made on a thread of its own, which waits
//! for the answer however long it takes ([`Link`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use proto::agent::AgentConfig;
use proto::models::{CUDA, Cuda, Engine, Fit, Hardware, Kept, Model, SPEECH, Speech, Status, Store, models};
use runtime::object::Event;
use ui::{Align, ButtonKind, Color, Font, Icon, Rect, Theme, Ui};

use crate::agent::{AgentPage, LOCAL, LOCAL_MODEL};
use crate::graphics::{
    Choice, Outcome, administrator, bytes, capitalised, dialog_buttons, fraction, open_in_browser, registered,
    sentence, web_address, wrapped_height,
};
use crate::rows::{self, End, Row};

/// How often the service is asked while something is fetched, and
/// otherwise.
const BUSY_REFRESH_NS: u64 = 1_000_000_000;
const REFRESH_NS: u64 = 3_000_000_000;
/// How long the page's questions wait for an answer.
const ASK_NS: u64 = 10_000_000_000;
/// How long "Copied" shows.
const COPIED_NS: u64 = 2_000_000_000;

const NOT_AVAILABLE: &str = "The models service is not available.";
/// The width of the button that removes something, which is its icon alone.
const REMOVE_W: i32 = 34;

/// A change the page has a service make.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Change {
    /// Fetch the model of this id.
    Fetch(String),
    /// Stop what is being fetched; what has arrived is kept.
    Stop,
    /// Remove the model of this id.
    Remove(String),
    /// Fetch NVIDIA's CUDA libraries: the person has agreed to NVIDIA's
    /// licence.
    FetchCuda,
    RemoveCuda,
    /// Fetch the voice and the listener, or remove them.
    FetchSpeech,
    RemoveSpeech,
}

/// What is offered of something that is fetched and kept here: a model, or
/// the voice and the listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    /// It can be fetched (`true`: a part of it is here already).
    Fetch(bool),
    /// It is being fetched: how far, and the way to stop it.
    Progress,
    /// It is here.
    Here,
    /// It does not run on this computer, and is not fetched.
    Unfit,
    /// Where models are kept has no room for it.
    NoRoom,
    /// Something else is being fetched: one at a time.
    Wait,
    /// The account is not an administrator's, and it is not here.
    Administrator,
}

impl Offer {
    /// The width of the button it is, or of the words in place of one.
    fn width(self) -> i32 {
        match self {
            Offer::Here => 0,
            Offer::Progress => 96,
            Offer::Fetch(false) => 104,
            Offer::Fetch(true) => 152,
            Offer::Unfit | Offer::NoRoom | Offer::Wait | Offer::Administrator => 132,
        }
    }

    /// Why it is neither fetched nor here, in place of a button.
    fn why_not(self) -> &'static str {
        match self {
            Offer::Unfit => "Not for this computer",
            Offer::NoRoom => "No room for it where models are kept",
            Offer::Wait => "One thing is fetched at a time",
            Offer::Administrator => "An administrator fetches it",
            Offer::Fetch(_) | Offer::Progress | Offer::Here => "",
        }
    }
}

/// What the agent has on this computer to think with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Local {
    /// The models service has not said what is here.
    Unknown,
    /// The model of this name.
    Model(String),
    /// Nothing yet: one is being fetched, and how far, in words.
    Coming(String),
    Nothing,
}

/// What the Agent page says of the voice and the listener, and how wide
/// what it offers of them is ([`ModelsPage::voice_control`]).
pub struct Voice {
    /// This computer runs them, as far as is known.
    pub runs: bool,
    /// They are known not to be here yet.
    pub waits: bool,
    pub about: String,
    pub detail: String,
    pub progress: Option<f32>,
    pub side: i32,
}

/// What the Agent page says of the files of the voice and the listener,
/// which are here ([`ModelsPage::voice_files`]).
pub struct VoiceFiles {
    /// Where they came from, and what they take where models are kept.
    pub about: String,
    /// What they are, each with its licence.
    pub parts: String,
    /// They were fetched, and can be removed ([`ModelsPage::voice_removal`]):
    /// what came with the system cannot.
    pub removable: bool,
}

/// The model the agent thinks with, of those that are here: `provider`
/// and `set` are the agent's settings, `loaded` the model the engine has,
/// and `all` the models in the order the service lists them. As the agent
/// chooses it (`agent::local::choose`).
fn agents_model<'a>(provider: &str, set: &'a str, loaded: &'a str, all: &'a [Model]) -> Option<&'a str> {
    if provider != LOCAL {
        return None;
    }
    let here = |id: &str| all.iter().any(|m| m.id == id && m.kept == Kept::Here);
    if set != LOCAL_MODEL && !set.is_empty() {
        return here(set).then_some(set);
    }
    if here(loaded) {
        return Some(loaded);
    }
    all.iter().find(|m| m.kept == Kept::Here).map(|m| m.id.as_str())
}

/// `800 million`, `4 billion`, `1.5 billion`: a model's parameters, given
/// in millions.
fn parameters_words(millions: u32) -> String {
    if millions < 1000 {
        return format!("{millions} million");
    }
    let billions = f64::from(millions) / 1000.0;
    if (billions - billions.round()).abs() < 0.05 {
        format!("{billions:.0} billion")
    } else {
        format!("{billions:.1} billion")
    }
}

/// What someone who chooses a model is told of it under what it is good for:
/// what fetching and keeping it takes, its licence, and whether it can only
/// talk.
fn brief(model: &Model) -> String {
    let mut line = format!("{} \u{00b7} {}", bytes(model.size), model.licence);
    if !model.tools {
        line.push_str(" \u{00b7} only talks: it cannot open applications or change settings");
    }
    line
}

/// What a model is, in a line: its parameters, how they are stored, what
/// fetching and keeping it takes, and its licence.
fn facts(model: &Model) -> String {
    let mut line = format!(
        "{} parameters \u{00b7} {} \u{00b7} {} \u{00b7} {}",
        parameters_words(model.parameters),
        model.quantisation,
        bytes(model.size),
        model.licence
    );
    line.push_str(if model.tools { " \u{00b7} agent's tools" } else { " \u{00b7} converses only" });
    line
}

/// How well a model suits this computer, in a word or two, and the colour
/// that says whether that is good news.
fn fit_words(fit: Fit, t: &Theme) -> (&'static str, Color) {
    match fit {
        Fit::Best => ("Suggested", t.accent),
        Fit::Good => ("Runs well", t.success),
        Fit::Slow => ("Slow here", t.warning),
        Fit::TooLarge => ("Too large", t.text_faint),
    }
}

/// Things by their names, as a list in words: `one, another and a third`.
fn listed(names: &[String]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// What is folded away of the models: `run` more that run on this computer,
/// and `large` that do not fit it.
fn others_words(run: usize, large: usize) -> String {
    let runs = match run {
        0 => String::new(),
        1 => String::from("1 more runs on this computer"),
        n => format!("{n} more run on this computer"),
    };
    let too_large = match large {
        0 => String::new(),
        1 => String::from("1 is too large for it"),
        n => format!("{n} are too large for it"),
    };
    match (run, large) {
        (_, 0) => runs,
        (0, 1) => String::from("1 is too large for this computer"),
        (0, n) => format!("{n} are too large for this computer"),
        _ => format!("{runs}, {too_large}"),
    }
}

/// The processor's line: what it says it is, how many there are, and the
/// vector instructions the engine uses.
fn processor_words(h: &Hardware) -> String {
    let mut line = if h.processor.is_empty() { String::from("Processor") } else { h.processor.clone() };
    line.push_str(&format!(
        " \u{00b7} {} {}",
        h.processors,
        if h.processors == 1 { "processor" } else { "processors" }
    ));
    if !h.vectors.is_empty() {
        line.push_str(&format!(" \u{00b7} {}", h.vectors));
    }
    line
}

/// The graphics card's line: which, its memory where known, and whether
/// models run on it, with why not.
fn card_words(h: &Hardware) -> String {
    if h.card.is_empty() {
        return String::from("None of NVIDIA's: models run on the processors.");
    }
    let mut line = capitalised(&h.card);
    if h.card_memory > 0 {
        line.push_str(&format!(" \u{00b7} {} free of {}", bytes(h.card_free), bytes(h.card_memory)));
    }
    if h.card_ready {
        line.push_str(" \u{00b7} models run on it");
    } else if !h.card_note.is_empty() {
        // The note may say where to do something about it, for who reads it
        // in the Terminal: NVIDIA's driver has a page of its own, and its
        // CUDA libraries are offered on this one.
        let why = h.card_note.replace("Settings, or `gpu install`", "see Graphics cards");
        let why = why.replace(" (Settings, or `model cuda`)", "");
        line.push_str(&format!(". Models run on the processors: {}", sentence(&why)));
    }
    line
}

/// Where models are kept, and the room there.
fn store_words(h: &Hardware) -> String {
    let room = format!("{} free of {}", bytes(h.store_free), bytes(h.store_size));
    match h.store {
        Store::Disk => format!("On the model disk \u{00b7} {room}"),
        Store::Memory => format!("In memory, until this computer is switched off \u{00b7} {room}"),
    }
}

/// What NVIDIA's CUDA libraries are, and what they take: here, or to fetch.
fn cuda_words(status: &Status) -> String {
    let whose = "They are NVIDIA's own software, under NVIDIA's licence, and no part of Veda.";
    match status.cuda {
        Cuda::Here => format!(
            "The engine computes on the graphics card with them. {whose} They take {} where models are kept.",
            bytes(status.cuda_size)
        ),
        _ => format!(
            "Models run on the card with NVIDIA's CUDA libraries. {whose} Fetching reads {} from NVIDIA, and {} of \
             it is kept where models are kept.",
            bytes(status.cuda_fetch),
            bytes(status.cuda_size)
        ),
    }
}

/// What the service says in words, as the end of a sentence of the page's.
fn ending(text: &str) -> String {
    let text = text.trim();
    if text.ends_with(['.', '!', '?', '\u{2026}']) { text.into() } else { format!("{text}.") }
}

/// The models speech is made of, as a list in words: each with what it is
/// for and its licence.
fn speech_parts(speech: &Speech) -> String {
    let parts: Vec<String> = speech.parts.iter().map(|p| format!("{} ({}, {})", p.name, p.role, p.licence)).collect();
    listed(&parts)
}

// ---- the services ----------------------------------------------------------

/// What the page asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    /// The computer, the models and the engine as they are; and whether the
    /// account is an administrator's, until the accounts service has said.
    Status,
}

enum Reply {
    /// The models service is not there, or did not answer.
    Unavailable,
    /// What the models service has: with speech, if it said.
    Status(Box<Status>, Vec<Model>, Option<Speech>),
    Administrator(bool),
    /// A change was made, or why it was not.
    Changed(Change, Result<(), String>),
}

/// Talks to the services from threads of its own, so that the page never
/// waits on them: one that asks what there is, and one for each change,
/// which waits for its answer however long it takes.
struct Link {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    /// Where the threads put their answers.
    answers: Sender<Reply>,
    /// A status waits to be asked for: another would only repeat it.
    status_queued: Arc<AtomicBool>,
    /// Signalled when answers are waiting.
    event: Event,
}

impl Link {
    fn start() -> Option<Link> {
        let event = Event::create().ok()?;
        let signal = Event::from_handle(event.0.duplicate(None).ok()?);
        let (requests, todo) = mpsc::channel();
        let (answers, replies) = mpsc::channel();
        let status_queued = Arc::new(AtomicBool::new(false));
        let (queued, theirs) = (status_queued.clone(), answers.clone());
        std::thread::Builder::new()
            .name("models-link".into())
            .spawn(move || worker(todo, theirs, &queued, signal))
            .ok()?;
        Some(Link { requests, replies, answers, status_queued, event })
    }

    fn ask(&self, request: Request) {
        // Statuses pile up while the service is slow to answer.
        if self.status_queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.requests.send(request);
    }

    /// Has `change` made, on a connection and a thread of its own;
    /// `false` if the thread could not be started. The answer comes as
    /// [`Reply::Changed`].
    fn change(&self, change: Change) -> bool {
        let Ok(handle) = self.event.0.duplicate(None) else { return false };
        let (signal, answers) = (Event::from_handle(handle), self.answers.clone());
        std::thread::Builder::new()
            .name("models-change".into())
            .spawn(move || {
                let result = make(&change);
                let _ = answers.send(Reply::Changed(change, result));
                let _ = signal.signal();
            })
            .is_ok()
    }

    fn take(&self) -> Vec<Reply> {
        // Cleared first: what is answered meanwhile signals it again.
        let _ = self.event.clear();
        self.replies.try_iter().collect()
    }
}

/// A connection to the models service, if it is there.
fn connect() -> Option<models::Client> {
    if !registered(models::NAME) {
        return None;
    }
    proto::connect(models::NAME).ok().map(models::Client::new)
}

/// Whether a language model is on this computer, whole.
pub fn one_is_here() -> bool {
    let Some(service) = connect() else { return false };
    service.set_timeout(ASK_NS);
    service.list().is_ok_and(|all| all.iter().any(|model| model.kept == Kept::Here))
}

fn worker(todo: Receiver<Request>, replies: Sender<Reply>, status_queued: &AtomicBool, event: Event) {
    let mut service: Option<models::Client> = None;
    let mut account_asked = false;
    for Request::Status in todo {
        status_queued.store(false, Ordering::Release);
        if !account_asked && let Some(said) = administrator() {
            account_asked = true;
            if let Some(administrator) = said {
                let _ = replies.send(Reply::Administrator(administrator));
            }
        }
        if service.is_none() {
            service = connect();
            if let Some(s) = &service {
                s.set_timeout(ASK_NS);
            }
        }
        let answer = service.as_ref().and_then(|s| {
            let status = s.status().ok()?;
            let all = s.list().ok()?;
            Some(Reply::Status(Box::new(status), all, s.speech().ok()))
        });
        // A connection that did not answer is dropped: the next request
        // makes another.
        if answer.is_none() {
            service = None;
        }
        let _ = replies.send(answer.unwrap_or(Reply::Unavailable));
        let _ = event.signal();
    }
}

/// Makes `change`, waiting for the service's answer as long as it takes
/// (fetching takes minutes).
fn make(change: &Change) -> Result<(), String> {
    let Some(service) = connect() else { return Err(NOT_AVAILABLE.into()) };
    service.set_timeout(0);
    let answer = match change {
        // How the fetching goes is read from the service's status.
        Change::Fetch(id) => service.fetch(id.clone(), None),
        Change::Stop => service.stop_fetch(),
        Change::Remove(id) => service.remove(id.clone()),
        // `true`: the person at the computer has read NVIDIA's licence
        // and agrees to it, which is what `Change::FetchCuda` says.
        Change::FetchCuda => service.fetch_cuda(true, None),
        Change::RemoveCuda => service.remove_cuda(),
        Change::FetchSpeech => service.fetch_speech(None),
        Change::RemoveSpeech => service.remove_speech(),
    };
    match answer {
        Ok(Ok(())) => Ok(()),
        Ok(Err(failure)) => Err(sentence(&failure.to_string())),
        Err(_) => Err(String::from("The models service stopped answering.")),
    }
}

// ---- the page --------------------------------------------------------------

/// What the page asks the person before a change is made.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    /// Whether they have read NVIDIA's licence and agree to it: the CUDA
    /// libraries are fetched only then.
    Cuda,
    RemoveCuda,
    RemoveSpeech,
    /// Whether the model of this id is to be removed (its name, and the
    /// bytes that frees).
    Remove(String, String, u64),
}

/// The Language model page.
pub struct ModelsPage {
    link: Option<Link>,
    /// What the models service said last (`None` until it answers, and
    /// while it is not there: `unavailable`).
    status: Option<Status>,
    models: Vec<Model>,
    /// The voice and the listener, as the service said last.
    speech: Option<Speech>,
    unavailable: bool,
    /// Whether the account is an administrator's (`None` until the
    /// accounts service says).
    administrator: Option<bool>,
    /// The models that are neither here nor suggested are unfolded, and what
    /// is under "Advanced".
    others: bool,
    advanced: bool,
    /// The changes waiting for their service, and why the last one that
    /// failed was not made.
    waiting: Vec<Change>,
    failed: Option<String>,
    /// The question open over the page, and the button of it the keyboard
    /// is on.
    dialog: Option<Ask>,
    choice: Choice,
    /// "Copied" shows on the button that copies the licence's address
    /// until this time.
    copied_until: u64,
    /// When the service is asked again.
    refresh_at: u64,
}

impl ModelsPage {
    pub fn new() -> ModelsPage {
        let link = Link::start();
        if let Some(l) = &link {
            l.ask(Request::Status);
        }
        ModelsPage {
            link,
            status: None,
            models: Vec::new(),
            speech: None,
            unavailable: false,
            administrator: None,
            others: false,
            advanced: false,
            waiting: Vec::new(),
            failed: None,
            dialog: None,
            choice: Choice::Cancel,
            copied_until: 0,
            refresh_at: runtime::time::now_ns() + REFRESH_NS,
        }
    }

    /// Signalled when a service has answered.
    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.link.as_ref().map(|l| l.event.raw())
    }

    /// Something is being fetched: the page follows it.
    fn fetching(&self) -> bool {
        self.status.as_ref().is_some_and(|s| !s.fetching.is_empty())
            || self.waiting.iter().any(|c| matches!(c, Change::Fetch(_) | Change::FetchCuda | Change::FetchSpeech))
    }

    /// Takes the services' answers, and asks again when due; returns when
    /// to look again.
    pub fn poll(&mut self, now: u64) -> u64 {
        if self.link.is_none() {
            return u64::MAX;
        }
        let mut again = false;
        for reply in self.link.as_ref().map(Link::take).unwrap_or_default() {
            match reply {
                Reply::Unavailable => {
                    if !self.unavailable {
                        println!("language models: the models service is not available");
                    }
                    self.status = None;
                    self.models.clear();
                    self.speech = None;
                    self.unavailable = true;
                }
                Reply::Status(status, all, speech) => {
                    self.said(&status, &all);
                    let kept = |speech: &Option<Speech>| speech.as_ref().map(|s| (s.kept, s.system));
                    if kept(&self.speech) != kept(&speech)
                        && let Some((now, system)) = kept(&speech)
                    {
                        let state = match now {
                            Kept::Here if system => "part of this system",
                            Kept::Here => "here",
                            Kept::Fetching => "being fetched",
                            Kept::Partial => "here in part",
                            Kept::Absent => "not here",
                        };
                        println!("language models: the voice and the listener are {state}");
                    }
                    self.status = Some(*status);
                    self.models = all;
                    self.speech = speech;
                    self.unavailable = false;
                }
                Reply::Administrator(administrator) => self.administrator = Some(administrator),
                Reply::Changed(change, result) => {
                    self.waiting.retain(|c| *c != change);
                    // What the services have now is asked at once.
                    again = true;
                    let what = match &change {
                        Change::Fetch(id) => format!("fetching {id}"),
                        Change::Stop => String::from("stopping the fetch"),
                        Change::Remove(id) => format!("removing {id}"),
                        Change::FetchCuda => String::from("fetching NVIDIA's CUDA libraries"),
                        Change::RemoveCuda => String::from("removing NVIDIA's CUDA libraries"),
                        Change::FetchSpeech => String::from("fetching the voice and the listener"),
                        Change::RemoveSpeech => String::from("removing the voice and the listener"),
                    };
                    match result {
                        Ok(()) => println!("language models: {what}: done"),
                        Err(why) => {
                            println!("language models: {what}: {why}");
                            self.failed = Some(why);
                        }
                    }
                }
            }
        }
        // A question about what is no longer there goes.
        let gone = match &self.dialog {
            None => false,
            Some(_) if self.status.is_none() => true,
            Some(Ask::Cuda) => self.status.as_ref().is_some_and(|s| s.cuda != Cuda::Absent),
            Some(Ask::RemoveCuda) => self.status.as_ref().is_some_and(|s| s.cuda != Cuda::Here),
            Some(Ask::RemoveSpeech) => self.speech.as_ref().is_none_or(|s| s.kept != Kept::Here || s.fetched == 0),
            Some(Ask::Remove(id, ..)) => !self.models.iter().any(|m| m.id == *id && m.kept != Kept::Absent),
        };
        if gone {
            self.dialog = None;
        }
        if self.fetching() {
            self.refresh_at = self.refresh_at.min(now + BUSY_REFRESH_NS);
        }
        if again || now >= self.refresh_at {
            if let Some(l) = &self.link {
                l.ask(Request::Status);
            }
            self.refresh_at = now + if self.fetching() { BUSY_REFRESH_NS } else { REFRESH_NS };
        }
        self.refresh_at
    }

    /// Says what changed in what the service has, for the log: the models
    /// that are here, the one suggested, and NVIDIA's libraries.
    fn said(&self, status: &Status, all: &[Model]) {
        let here = |models: &[Model]| -> Vec<String> {
            models.iter().filter(|m| m.kept == Kept::Here).map(|m| m.id.clone()).collect()
        };
        let (before, now) = (here(&self.models), here(all));
        if self.status.is_none() || before != now {
            let list = if now.is_empty() { String::from("none") } else { now.join(", ") };
            let best = if status.best.is_empty() { "none" } else { status.best.as_str() };
            println!("language models: {} offered, here: {list}; suggested: {best}", all.len());
        }
        if self.status.as_ref().map(|s| s.cuda) != Some(status.cuda) {
            let state = match status.cuda {
                Cuda::Unneeded => "not needed here",
                Cuda::Absent => "not here",
                Cuda::Fetching => "being fetched",
                Cuda::Here => "here",
            };
            println!("language models: NVIDIA's CUDA libraries {} are {state}", status.cuda_release);
        }
    }

    /// The page is left: a question it was asking goes unanswered.
    pub fn leave(&mut self) {
        self.dialog = None;
    }

    /// Opens the dialog that asks `ask`, with the keyboard on Cancel.
    fn open(&mut self, ask: Ask) {
        if self.dialog.is_some() {
            return;
        }
        match &ask {
            Ask::Cuda => println!("language models: asking for the agreement to NVIDIA's licence"),
            Ask::RemoveCuda => println!("language models: asking whether to remove NVIDIA's CUDA libraries"),
            Ask::RemoveSpeech => println!("language models: asking whether to remove the voice and the listener"),
            Ask::Remove(id, ..) => println!("language models: asking whether to remove {id}"),
        }
        self.dialog = Some(ask);
        self.choice = Choice::Cancel;
        self.copied_until = 0;
    }

    /// Has `change` made.
    fn begin(&mut self, change: Change) {
        if self.waiting.contains(&change) {
            return;
        }
        self.failed = None;
        match &change {
            Change::Fetch(id) => println!("language models: fetching {id}"),
            Change::Stop => println!("language models: stopping the fetch"),
            Change::Remove(id) => println!("language models: removing {id}"),
            Change::FetchCuda => {
                println!("language models: NVIDIA's licence is agreed to: fetching NVIDIA's CUDA libraries");
            }
            Change::RemoveCuda => println!("language models: removing NVIDIA's CUDA libraries"),
            Change::FetchSpeech => println!("language models: fetching the voice and the listener"),
            Change::RemoveSpeech => println!("language models: removing the voice and the listener"),
        }
        if self.link.as_ref().is_some_and(|l| l.change(change.clone())) {
            self.waiting.push(change);
            // The page follows it from now.
            self.refresh_at = 0;
        } else {
            self.failed = Some(NOT_AVAILABLE.into());
        }
    }

    // ---- what is here, for the Agent page --------------------------------------

    /// What is being fetched, as the models service calls it: what it says,
    /// or what it was just asked for here (empty: nothing).
    fn fetching_id<'a>(&'a self, status: &'a Status) -> &'a str {
        if !status.fetching.is_empty() {
            return &status.fetching;
        }
        let asked = self.waiting.iter().find_map(|change| match change {
            Change::Fetch(id) => Some(id.as_str()),
            Change::FetchCuda => Some(CUDA),
            Change::FetchSpeech => Some(SPEECH),
            _ => None,
        });
        asked.unwrap_or_default()
    }

    /// What is offered of what the models service calls `id`: `kept` says
    /// whether it is here, `left` how many bytes are not, and `runs` whether
    /// it runs on this computer.
    fn offer(&self, status: &Status, id: &str, kept: Kept, left: u64, runs: bool) -> Offer {
        let fetching = self.fetching_id(status);
        match kept {
            Kept::Here => Offer::Here,
            Kept::Fetching => Offer::Progress,
            _ if fetching == id => Offer::Progress,
            _ if !runs => Offer::Unfit,
            // (Not known yet, the account is taken as an administrator's:
            // the service refuses where it is not.)
            _ if !self.administers() => Offer::Administrator,
            _ if left > status.hardware.store_free => Offer::NoRoom,
            _ if !fetching.is_empty() => Offer::Wait,
            Kept::Partial => Offer::Fetch(true),
            Kept::Absent => Offer::Fetch(false),
        }
    }

    /// Whether the account fetches and removes, as far as is known.
    fn administers(&self) -> bool {
        self.administrator != Some(false)
    }

    /// The model of this computer the agent thinks with, its settings being
    /// `config`.
    fn agents(&self, config: &AgentConfig) -> Option<&Model> {
        let loaded = self.status.as_ref().map_or("", |s| s.loaded.as_str());
        let id = agents_model(&config.think_provider, &config.think_model, loaded, &self.models)?;
        self.models.iter().find(|m| m.id == id)
    }

    /// What the agent has on this computer to think with, its settings being
    /// `config`.
    pub fn local(&self, config: &AgentConfig) -> Local {
        let Some(status) = &self.status else { return Local::Unknown };
        if !status.usable {
            return Local::Nothing;
        }
        if let Some(model) = self.agents(config) {
            return Local::Model(model.name.clone());
        }
        let fetching = self.fetching_id(status);
        match self.models.iter().find(|m| m.id == fetching) {
            Some(m) if config.think_model == LOCAL_MODEL || config.think_model == m.id => {
                Local::Coming(format!("{}: {} of {}", m.name, bytes(m.done), bytes(m.size)))
            }
            _ => Local::Nothing,
        }
    }

    /// What is offered of the voice and the listener.
    fn voice_offer(&self) -> Option<Offer> {
        let (status, speech) = (self.status.as_ref()?, self.speech.as_ref()?);
        let left = speech.size.saturating_sub(speech.done);
        Some(self.offer(status, SPEECH, speech.kept, left, speech.usable))
    }

    /// The voice and the listener, for the Agent page.
    pub fn voice(&self) -> Voice {
        let mut voice =
            Voice { runs: true, waits: false, about: String::new(), detail: String::new(), progress: None, side: 0 };
        let (Some(offer), Some(speech)) = (self.voice_offer(), &self.speech) else {
            let known = self.unavailable || self.link.is_none() || self.status.is_some();
            voice.about = if known { NOT_AVAILABLE.into() } else { "Asking the models service\u{2026}".into() };
            return voice;
        };
        voice.runs = speech.usable;
        voice.waits = speech.kept != Kept::Here;
        voice.side = offer.width();
        match offer {
            _ if !speech.usable => {
                voice.side = 0;
                voice.about = match speech.problem.as_str() {
                    "" => "This computer cannot run one: the agent answers what you write, in writing.".into(),
                    why => format!("The agent answers what you write, in writing: {}", ending(why)),
                };
            }
            Offer::Here if !speech.problem.is_empty() => voice.about = sentence(&speech.problem),
            Offer::Here => {
                voice.about =
                    "You can talk with the agent, and it answers aloud. No sound leaves this computer.".into();
            }
            Offer::Progress => {
                voice.about = "On its way to this computer.".into();
                voice.detail = format!("{} of {}", bytes(speech.done), bytes(speech.size));
                voice.progress = Some(fraction(speech.done, speech.size));
                voice.side = if self.administers() { offer.width() } else { 0 };
            }
            _ => {
                voice.about = "Talk with the agent, and have it answer aloud. No sound leaves this computer.".into();
                let left = bytes(speech.size.saturating_sub(speech.done));
                let parts = speech_parts(speech);
                voice.detail = if parts.is_empty() { format!("{left} to fetch.") } else { format!("{left}: {parts}.") };
            }
        }
        voice
    }

    /// Draws in `place`, as wide as [`Voice::side`] says, what is offered of
    /// the voice and the listener; `first` has fetching them stand out.
    pub fn voice_control(&mut self, ui: &mut Ui, place: Rect, first: bool) {
        match self.voice_offer() {
            Some(offer) if place.w > 0 => self.fetch_control(ui, place, offer, Change::FetchSpeech, first),
            _ => {}
        }
    }

    /// The files of the voice and the listener, where they are here.
    pub fn voice_files(&self) -> Option<VoiceFiles> {
        let speech = self.speech.as_ref().filter(|s| s.kept == Kept::Here)?;
        let fetched = bytes(speech.fetched);
        let about = match (speech.system, speech.fetched) {
            (true, 0) => "They came with this system, and are part of it.".into(),
            (true, _) => format!("They came with this system. A copy fetched before takes {fetched}."),
            (false, _) => format!("They take {fetched} where models are kept."),
        };
        Some(VoiceFiles { about, parts: speech_parts(speech), removable: speech.fetched > 0 })
    }

    /// Draws in `place`, if it is any, the button that removes the voice and
    /// the listener that were fetched, which asks first.
    pub fn voice_removal(&mut self, ui: &mut Ui, place: Rect) {
        if place.w == 0 {
            return;
        }
        if !self.administers() {
            return rows::instead(ui, place, "An administrator removes them");
        }
        let removing = self.waiting.contains(&Change::RemoveSpeech);
        let label = if removing { "Removing\u{2026}" } else { "Remove" };
        if ui.button_full(place, None, label, ButtonKind::Secondary) && !removing {
            self.open(Ask::RemoveSpeech);
        }
    }

    /// Why the last change that failed was not made, if one did.
    pub fn failure(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Draws in `place` the button `offer` is (`change` fetches what is
    /// offered, and `first` has that stand out), or why there is none.
    fn fetch_control(&mut self, ui: &mut Ui, place: Rect, offer: Offer, change: Change, first: bool) {
        match offer {
            Offer::Fetch(part) => {
                let label = if part { "Go on fetching" } else { "Fetch" };
                let kind = if first { ButtonKind::Primary } else { ButtonKind::Secondary };
                if ui.button_full(place, Some(Icon::Download), label, kind) {
                    self.begin(change);
                    ui.repaint();
                }
            }
            Offer::Progress if self.administers() => {
                let stopping = self.waiting.contains(&Change::Stop);
                let label = if stopping { "Stopping\u{2026}" } else { "Stop" };
                if ui.button_full(place, None, label, ButtonKind::Secondary) && !stopping {
                    self.begin(Change::Stop);
                }
            }
            Offer::Progress | Offer::Here => {}
            _ => rows::instead(ui, place, offer.why_not()),
        }
    }

    // ---- drawing -------------------------------------------------------------

    /// Draws the page in `r`; `agent` has the agent's settings, and the
    /// services it may ask. Returns the height used.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect, agent: &mut AgentPage) -> i32 {
        let mut y = rows::header(ui, r, "Language model", &agent.thinks_words(self), 0);
        // What went wrong: with what was asked for here, or else what the
        // service says of itself. (Why no model runs, where none does, is
        // said where the models would be.)
        let problem = self.status.as_ref().filter(|s| s.usable && !s.problem.is_empty()).map(|s| sentence(&s.problem));
        if let Some(problem) = self.failed.clone().or(problem) {
            y = rows::problem(ui, r, y, &problem);
        }
        y = rows::heading(ui, r, y, "On this computer", "");
        match self.status.clone() {
            Some(status) => {
                y = self.local_card(ui, r, y, &status, agent) + rows::GAP;
                if status.usable {
                    y = self.graphics_card(ui, r, y, &status);
                }
            }
            None => {
                let known = self.unavailable || self.link.is_none();
                let words = if known { NOT_AVAILABLE } else { "Asking the models service\u{2026}" };
                y = rows::card(ui, r.x, y, r.w, &[Row { title: words, ..Row::default() }]).bottom + rows::GAP;
            }
        }
        y = agent.services_card(ui, r, y + 8);
        if let Some(status) = self.status.clone() {
            y = self.advanced_cards(ui, r, y, &status);
        }
        y + 8 - r.y
    }

    /// The card of the models, from `y`: those that are here and the one
    /// suggested, and folded away the others that run on this computer, with
    /// those that do not. Returns the y below it.
    fn local_card(&mut self, ui: &mut Ui, r: Rect, y: i32, status: &Status, agent: &mut AgentPage) -> i32 {
        let t = ui.theme().clone();
        // Where the engine does not run none is offered: what is here already
        // can be removed.
        let all: Vec<Model> = self.models.iter().filter(|m| status.usable || m.kept != Kept::Absent).cloned().collect();
        let (large, run): (Vec<&Model>, Vec<&Model>) =
            all.iter().partition(|m| m.fit == Fit::TooLarge && m.kept == Kept::Absent);
        let (mut shown, mut others): (Vec<&Model>, Vec<&Model>) =
            run.into_iter().partition(|m| m.kept != Kept::Absent || m.id == status.best);
        if shown.is_empty() {
            core::mem::swap(&mut shown, &mut others);
        }
        let names: Vec<String> = large.iter().map(|m| m.name.clone()).collect();
        let too_large = listed(&names);
        let mut y = y;
        if !status.usable || shown.is_empty() {
            let (title, about) = match (status.usable, large.is_empty()) {
                (false, _) => ("No model runs on this computer", sentence(&status.problem)),
                (true, true) => ("The models service offers no model", String::new()),
                (true, false) => ("The models Veda offers are too large for this computer", too_large.clone()),
            };
            y = rows::card(ui, r.x, y, r.w, &[Row { title, about: &about, ..Row::default() }]).bottom;
            if shown.is_empty() {
                return y;
            }
            y += rows::GAP;
        }
        let first = shown.len();
        let folds = !others.is_empty() || !large.is_empty();
        if self.others {
            shown.append(&mut others);
        }
        let used = agent.config().and_then(|c| self.agents(c)).map(|m| m.id.clone());
        let words: Vec<(String, Offer, i32)> = shown
            .iter()
            .map(|m| {
                let left = m.size.saturating_sub(m.done);
                let offer = self.offer(status, &m.id, m.kept, left, status.usable && m.fit != Fit::TooLarge);
                let words = match offer {
                    Offer::Progress => format!("{} of {}", bytes(m.done), bytes(m.size)),
                    _ => brief(m),
                };
                (words, offer, self.model_side(m, offer, status.usable && agent.config().is_some()))
            })
            .collect();
        let mut rows: Vec<Row> = shown
            .iter()
            .zip(&words)
            .map(|(m, (detail, offer, side))| Row {
                title: &m.name,
                // That a model runs well needs no saying.
                pill: (status.usable && m.fit != Fit::Good).then(|| fit_words(m.fit, &t)),
                about: &m.summary,
                detail,
                progress: (*offer == Offer::Progress).then(|| fraction(m.done, m.size)),
                end: End::Control(*side),
                ..Row::default()
            })
            .collect();
        let folded = others_words(all.len() - large.len() - first, large.len());
        if folds {
            let about = if self.others { "" } else { folded.as_str() };
            rows.insert(first, Row { title: "Other models", about, end: End::Fold(self.others), ..Row::default() });
        }
        if self.others && !large.is_empty() {
            rows.push(Row { title: "Too large for this computer", about: &too_large, ..Row::default() });
        }
        let card = rows::card(ui, r.x, y, r.w, &rows);
        for (i, (m, (_, offer, _))) in shown.iter().zip(&words).enumerate() {
            let place = card.places[if folds && i >= first { i + 1 } else { i }];
            self.model_control(ui, place, m, *offer, used.as_deref(), agent);
        }
        if card.clicked.is_some() {
            self.others = !self.others;
            ui.repaint();
        }
        card.bottom
    }

    /// Whether what is here of `m` can be removed.
    fn removable(&self, m: &Model, offer: Offer) -> bool {
        self.administers() && offer != Offer::Progress && matches!(m.kept, Kept::Here | Kept::Partial)
    }

    /// The width of what [`ModelsPage::model_control`] draws; `ours` says
    /// whether the agent's settings are this account's to change.
    fn model_side(&self, m: &Model, offer: Offer, ours: bool) -> i32 {
        let main = match offer {
            Offer::Here if ours => 76,
            Offer::Progress if !self.administers() => 0,
            _ => offer.width(),
        };
        match self.removable(m, offer) {
            true if main > 0 => main + 8 + REMOVE_W,
            true => REMOVE_W,
            false => main,
        }
    }

    /// Draws in `place` what is offered of model `m`: to fetch it, or to have
    /// the agent think with it (`used` is the id of the model it does), and
    /// to remove it.
    fn model_control(
        &mut self,
        ui: &mut Ui,
        place: Rect,
        m: &Model,
        offer: Offer,
        used: Option<&str>,
        agent: &mut AgentPage,
    ) {
        let t = ui.theme().clone();
        let removable = self.removable(m, offer);
        let main = Rect { w: place.w - if removable { REMOVE_W + 8 } else { 0 }, ..place };
        match offer {
            // (Removing it is all that is offered.)
            _ if main.w <= 0 => {}
            Offer::Here if used == Some(m.id.as_str()) => {
                ui.icon(Rect::new(main.x, main.y, 18, main.h), Icon::Check, 16.0, t.success);
                let words = Rect::new(main.x + 24, main.y, main.w - 24, main.h);
                ui.label(words, "In use", Font::Bold, t.font_size, t.text, Align::Left);
            }
            Offer::Here => {
                if ui.button(main, "Use") {
                    agent.choose(LOCAL, &m.id);
                    ui.repaint();
                }
            }
            _ => self.fetch_control(ui, main, offer, Change::Fetch(m.id.clone()), m.fit == Fit::Best),
        }
        // (Its icon, in the middle of it, ends where the rows' words do.)
        let bin = Rect::new(place.right() - REMOVE_W + 8, place.y, REMOVE_W, place.h);
        if removable && ui.icon_button(bin, Icon::Trash, "Remove") {
            let held = if m.kept == Kept::Here { m.size } else { m.done };
            self.open(Ask::Remove(m.id.clone(), m.name.clone(), held));
        }
    }

    /// The graphics card, from `y`, where there is one that models do not
    /// run on yet: what is missing, and where that is NVIDIA's CUDA
    /// libraries, the button that fetches them (it asks for the agreement to
    /// NVIDIA's licence first). Returns the y below it.
    fn graphics_card(&mut self, ui: &mut Ui, r: Rect, y: i32, status: &Status) -> i32 {
        let h = &status.hardware;
        let missing = matches!(status.cuda, Cuda::Absent | Cuda::Fetching);
        if !missing && (status.cuda == Cuda::Here || h.card.is_empty() || h.card_ready || h.card_note.is_empty()) {
            return y;
        }
        let left = status.cuda_size.saturating_sub(status.cuda_done);
        let kept = if status.cuda == Cuda::Fetching { Kept::Fetching } else { Kept::Absent };
        let offer = self.offer(status, CUDA, kept, left, true);
        let about = if h.card.is_empty() { String::new() } else { card_words(h) };
        let (words, side) = match offer {
            _ if !missing => (String::new(), 0),
            Offer::Progress => {
                let done =
                    format!("NVIDIA's CUDA libraries: {} of {}", bytes(status.cuda_done), bytes(status.cuda_size));
                (done, if self.administers() { offer.width() } else { 0 })
            }
            Offer::Fetch(_) => (cuda_words(status), 204),
            _ => (cuda_words(status), offer.width()),
        };
        let row = Row {
            icon: Some(Icon::Cube),
            title: "Graphics card",
            about: &about,
            detail: &words,
            progress: (missing && offer == Offer::Progress).then(|| fraction(status.cuda_done, status.cuda_size)),
            end: End::Control(side),
            ..Row::default()
        };
        let card = rows::card(ui, r.x, y, r.w, &[row]);
        let place = card.places[0];
        if missing && matches!(offer, Offer::Fetch(_)) {
            if ui.button_full(place, Some(Icon::Download), "Fetch from NVIDIA\u{2026}", ButtonKind::Primary) {
                self.open(Ask::Cuda);
            }
        } else if place.w > 0 {
            self.fetch_control(ui, place, offer, Change::FetchCuda, true);
        }
        card.bottom + rows::GAP
    }

    /// What few people need, from `y`, folded away until it is wanted: what
    /// the computer has to run models with, and what each model is and needs.
    /// Returns the y below it.
    fn advanced_cards(&mut self, ui: &mut Ui, r: Rect, y: i32, status: &Status) -> i32 {
        let t = ui.theme().clone();
        let about = match (self.advanced, status.usable) {
            (true, _) => "",
            (false, true) => "What this computer has to run models with, and what each needs",
            (false, false) => "What this computer has to run models with",
        };
        let fold = Row {
            icon: Some(Icon::Settings),
            title: "Advanced",
            about,
            end: End::Fold(self.advanced),
            ..Row::default()
        };
        let card = rows::card(ui, r.x, y, r.w, &[fold]);
        let mut y = card.bottom + rows::GAP;
        if card.clicked.is_some() {
            self.advanced = !self.advanced;
            ui.repaint();
        }
        if !self.advanced {
            return y;
        }
        y = draw_hardware(ui, r, y, &status.hardware) + rows::GAP;
        if status.cuda == Cuda::Here {
            let title = format!("NVIDIA's CUDA libraries {}", status.cuda_release);
            let side = if self.administers() { 104 } else { 0 };
            let row = Row {
                icon: Some(Icon::Cube),
                title: &title,
                about: &cuda_words(status),
                end: End::Control(side),
                ..Row::default()
            };
            let card = rows::card(ui, r.x, y, r.w, &[row]);
            let removing = self.waiting.contains(&Change::RemoveCuda);
            let label = if removing { "Removing\u{2026}" } else { "Remove" };
            if side > 0 && ui.button_full(card.places[0], None, label, ButtonKind::Secondary) && !removing {
                self.open(Ask::RemoveCuda);
            }
            y = card.bottom + rows::GAP;
        }
        // (How a model fits is told as if the engine ran.)
        let models = if status.usable { self.models.as_slice() } else { &[] };
        let words: Vec<(String, String)> = models
            .iter()
            .map(|m| {
                let mut why = sentence(&m.why);
                if status.loaded == m.id {
                    why.push_str(if status.engine == Engine::Loading { " It is starting." } else { " It is running." });
                }
                (facts(m), why)
            })
            .collect();
        let rows: Vec<Row> = models
            .iter()
            .zip(&words)
            .map(|(m, (facts, why))| Row {
                title: &m.name,
                pill: Some(fit_words(m.fit, &t)),
                about: facts,
                detail: why.trim_start(),
                ..Row::default()
            })
            .collect();
        if !rows.is_empty() {
            y = rows::card(ui, r.x, y, r.w, &rows).bottom + rows::GAP;
        }
        ui.icon(Rect::new(r.x, y, 20, 24), Icon::Info, 16.0, t.text_faint);
        let used = ui.paragraph(
            Rect::new(r.x + 30, y + 3, r.w - 30, 44),
            "A model is fetched from where it is published and checked against what Veda knows of it. It runs in a \
             program of its own, started when it is first asked something and stopped a while after. The Terminal \
             has the same with \u{201c}model\u{201d}.",
            t.font_size - 1.0,
            t.text_dim,
        );
        y + used.max(24) + rows::GAP
    }

    // ---- the dialogs ---------------------------------------------------------

    /// Draws the question open over the page, if one is, and does what the
    /// person answers; `agent` has the agent's settings.
    pub fn overlay(&mut self, ui: &mut Ui, agent: &mut AgentPage) {
        let Some(ask) = self.dialog.clone() else { return };
        let outcome = match &ask {
            Ask::Cuda => self.agreement(ui),
            Ask::RemoveCuda => self.removal(
                ui,
                "Remove NVIDIA's CUDA libraries?",
                "Models then run on the processors, and a model that runs on the graphics card is stopped. The \
                 libraries can be fetched from NVIDIA again.",
            ),
            Ask::RemoveSpeech if self.speech.as_ref().is_some_and(|s| s.system) => self.removal(
                ui,
                "Remove the copy that was fetched?",
                "The agent goes on listening and speaking with the voice and the listener that came with this system.",
            ),
            Ask::RemoveSpeech => self.removal(
                ui,
                "Remove the voice and the listener?",
                "The agent then answers what you write, in writing, and neither listens nor speaks. They can be \
                 fetched again.",
            ),
            Ask::Remove(id, name, size) => {
                let used = agent.config().and_then(|c| self.agents(c)).is_some_and(|m| m.id == *id);
                let words = format!(
                    "{}Its {} are freed where models are kept, and it is stopped if it runs. It can be fetched again.",
                    if used { "The agent thinks with it now. " } else { "" },
                    bytes(*size)
                );
                self.removal(ui, &format!("Remove {name}?"), &words)
            }
        };
        match (outcome, ask) {
            (Outcome::Open, _) => return,
            (Outcome::Cancelled, Ask::Cuda) => println!("language models: NVIDIA's licence was not agreed to"),
            (Outcome::Cancelled, _) => println!("language models: nothing is removed"),
            // The person chose "I agree, fetch them": the one way that
            // fetch begins.
            (Outcome::Confirmed, Ask::Cuda) => self.begin(Change::FetchCuda),
            (Outcome::Confirmed, Ask::RemoveCuda) => self.begin(Change::RemoveCuda),
            (Outcome::Confirmed, Ask::RemoveSpeech) => self.begin(Change::RemoveSpeech),
            (Outcome::Confirmed, Ask::Remove(id, ..)) => {
                // An agent told to think with this one takes whichever is
                // here from now on, not one that is gone.
                if agent.config().is_some_and(|c| c.think_provider == LOCAL && c.think_model == id) {
                    agent.choose(LOCAL, LOCAL_MODEL);
                }
                self.begin(Change::Remove(id));
            }
        }
        self.dialog = None;
        // The dialog goes: the next frame is drawn without it.
        ui.repaint();
    }

    /// The agreement to NVIDIA's licence: whose the libraries are, where
    /// NVIDIA publishes the licence (to read, copy and open), what
    /// agreeing says, and the two buttons.
    fn agreement(&mut self, ui: &mut Ui) -> Outcome {
        let (about, address) = match &self.status {
            Some(s) => (
                format!(
                    "The CUDA libraries are NVIDIA's own software, and no part of Veda. They are fetched from \
                     NVIDIA ({}), under NVIDIA's licence, which is published at:",
                    bytes(s.cuda_fetch)
                ),
                s.cuda_licence.clone(),
            ),
            None => (String::new(), String::new()),
        };
        let choice = &mut self.choice;
        let copied_until = &mut self.copied_until;
        ui.modal(560, 340, |ui, card| {
            let t = ui.theme().clone();
            let now = ui.now();
            let inner = card.inset(24, 20, 24, 20);
            let size = t.font_size - 0.5;
            ui.heading(Rect::new(inner.x, inner.y, inner.w, 26), "Fetch NVIDIA's CUDA libraries?");
            let mut y = inner.y + 36;
            y += ui.paragraph(Rect::new(inner.x, y, inner.w, 54), &about, size, t.text_dim).max(20) + 12;
            let field = Rect::new(inner.x, y, inner.w, wrapped_height(ui, &address, size, inner.w - 24) + 20);
            ui.canvas.fill_rounded_rect(field, t.radius, t.control);
            ui.canvas.stroke_rounded_rect(field, t.radius, 1.0, t.border);
            ui.paragraph(field.inset(12, 10, 12, 10), &address, size, t.text);
            y = field.bottom() + 8;
            let label = if now < *copied_until { "Copied" } else { "Copy address" };
            if ui.button_full(Rect::new(inner.x, y, 150, 32), Some(Icon::Copy), label, ButtonKind::Secondary) {
                ui.set_clipboard(&address);
                *copied_until = now + COPIED_NS;
            }
            if now < *copied_until {
                ui.repaint_at(*copied_until);
            }
            let open = Rect::new(inner.x + 160, y, 170, 32);
            if web_address(&address)
                && ui.button_full(open, Some(Icon::Globe), "Open in Browser", ButtonKind::Secondary)
            {
                open_in_browser(&address);
            }
            y += 32 + 14;
            let agreeing = "By choosing \u{201c}I agree, fetch them\u{201d} you say that you have read NVIDIA's \
                            licence and agree to it.";
            ui.paragraph(Rect::new(inner.x, y, inner.w, 36), agreeing, size, t.text);
            dialog_buttons(ui, choice, card, "I agree, fetch them", ButtonKind::Primary, !address.is_empty())
        })
    }

    /// The question before something is removed: what removing it does.
    fn removal(&mut self, ui: &mut Ui, title: &str, words: &str) -> Outcome {
        let choice = &mut self.choice;
        ui.modal(480, 200, |ui, card| {
            let t = ui.theme().clone();
            let inner = card.inset(24, 20, 24, 20);
            ui.heading(Rect::new(inner.x, inner.y, inner.w, 26), title);
            ui.paragraph(Rect::new(inner.x, inner.y + 36, inner.w, 60), words, t.font_size - 0.5, t.text_dim);
            dialog_buttons(ui, choice, card, "Remove", ButtonKind::Danger, true)
        })
    }
}

/// The computer's card, from `y`: what it has to run models with; returns
/// the y below it.
fn draw_hardware(ui: &mut Ui, r: Rect, y: i32, h: &Hardware) -> i32 {
    let t = ui.theme().clone();
    let rows = [
        (Icon::Cpu, "Processors", processor_words(h)),
        (Icon::Chart, "Memory", format!("{} free of {}", bytes(h.free), bytes(h.memory))),
        (Icon::Cube, "Graphics card", card_words(h)),
        (Icon::Folder, "Models are kept", store_words(h)),
    ];
    let lx = r.x + 22 + 28;
    let vx = lx + 150;
    let vw = r.right() - vx - 22;
    let size = t.font_size - 0.5;
    let heights: Vec<i32> = rows.iter().map(|(_, _, value)| wrapped_height(ui, value, size, vw).max(22) + 10).collect();
    let card = Rect::new(r.x, y, r.w, 14 + heights.iter().sum::<i32>() + 10);
    ui.card(card);
    let mut ry = card.y + 14;
    for ((icon, label, value), row_h) in rows.iter().zip(&heights) {
        ui.icon(Rect::new(r.x + 22, ry, 18, 22), *icon, 15.0, t.text_faint);
        ui.label(Rect::new(lx, ry, 146, 22), label, Font::Regular, size, t.text_dim, Align::Left);
        ui.paragraph(Rect::new(vx, ry + 2, vw, *row_h), value, size, t.text);
        ry += row_h;
    }
    card.bottom()
}
