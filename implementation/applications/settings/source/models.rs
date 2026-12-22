// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Language models page (documentation/MODELS.md): the language models
//! that run on this computer, and which of them the agent thinks with.
//!
//! The page shows what the computer has to run models with (its memory,
//! its processors, a graphics card NVIDIA's driver drives, and where models
//! are kept), and the models Veda offers, each with how well it suits this
//! computer: the one the models service suggests is marked, and one that
//! does not fit is not offered. A model is fetched, a fetch stopped and a
//! model removed with the buttons of its card; removing asks first. "Use"
//! has the agent think with the model: nothing said or written to the
//! agent leaves the computer then (a service's model is chosen again on
//! the Agent page).
//!
//! The voice and the listener, with which the agent speaks and hears on
//! this computer, have a card of their own: what they are, under which
//! licences, and fetching and removing them. Which they are is Veda's
//! choice, not a setting.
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

use proto::agent::agent;
use proto::models::{Cuda, Engine, Fit, Hardware, Kept, Model, SPEECH, Speech, Status, Store, models};
use runtime::object::Event;
use ui::{Align, ButtonKind, Color, Font, Icon, Rect, Ui};

use crate::graphics::{
    Choice, Outcome, administrator, badge_of, bytes, capitalised, dialog_buttons, fraction, open_in_browser,
    registered, sentence, web_address, wrapped_height,
};

/// How often the service is asked while something is fetched, and
/// otherwise.
const BUSY_REFRESH_NS: u64 = 1_000_000_000;
const REFRESH_NS: u64 = 3_000_000_000;
/// How long the page's questions wait for an answer.
const ASK_NS: u64 = 10_000_000_000;
/// How long "Copied" shows.
const COPIED_NS: u64 = 2_000_000_000;

const NOT_AVAILABLE: &str = "The models service is not available.";
const ADMINISTRATOR: &str = "An administrator of this computer fetches models and removes them.";
/// The agent's language-model provider that is this computer
/// (`agent::local` in the agent service).
const LOCAL: &str = "local";
/// The model of it that is whichever the models service has ready.
const AUTO: &str = "auto";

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
    /// Have the agent think with the model of this id.
    Use(String),
}

/// What the page offers of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    /// It can be fetched (`true`: a part of it is here already).
    Fetch(bool),
    /// It is being fetched: how far, and the way to stop it.
    Progress,
    /// It is here: the agent can be given it, and it can be removed.
    Use,
    /// It is here, and the agent thinks with it.
    InUse,
    /// It does not fit this computer, and is not fetched.
    TooLarge,
    /// Where models are kept has no room for it.
    NoRoom,
    /// Something else is being fetched: one at a time.
    Wait,
    /// The account is not an administrator's, and the model is not here.
    Administrator,
}

/// What the page offers of `model`: `fetching` is the id of what is being
/// fetched (empty: nothing), `room` the bytes free where models are kept,
/// `uses` whether the agent thinks with it, and `administrator` whether
/// the account is an administrator's (`None`: not known yet, and taken as
/// one, the service refusing where it is not).
fn offer(model: &Model, fetching: &str, room: u64, uses: bool, administrator: Option<bool>) -> Offer {
    match model.kept {
        Kept::Here if uses => Offer::InUse,
        Kept::Here => Offer::Use,
        Kept::Fetching => Offer::Progress,
        _ if fetching == model.id => Offer::Progress,
        _ if model.fit == Fit::TooLarge => Offer::TooLarge,
        _ if administrator == Some(false) => Offer::Administrator,
        _ if model.size.saturating_sub(model.done) > room => Offer::NoRoom,
        _ if !fetching.is_empty() => Offer::Wait,
        Kept::Partial => Offer::Fetch(true),
        Kept::Absent => Offer::Fetch(false),
    }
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
    if set != AUTO && !set.is_empty() {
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

/// How well a model suits this computer, in a word or two, and whether
/// that is good news, plain or bad (1, 0, -1).
fn fit_words(fit: Fit) -> (&'static str, i8) {
    match fit {
        Fit::Best => ("Suggested for this computer", 1),
        Fit::Good => ("Runs well", 1),
        Fit::Slow => ("Slow here", 0),
        Fit::TooLarge => ("Too large", -1),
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
        line.push_str(&format!(". Models run on the processors: {}", sentence(&h.card_note)));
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

/// What the agent thinks with, said for the page: `provider` is its
/// setting (`None`: the agent is not running), `name` the model of this
/// computer it thinks with, if it does and one is here.
fn agent_words(provider: Option<&str>, name: Option<&str>) -> String {
    match (provider, name) {
        (None, _) => String::from("The agent is not running: which model it thinks with is not known."),
        (Some(LOCAL), Some(name)) => format!(
            "The agent thinks with {name}, on this computer: nothing you say or write to it leaves the computer."
        ),
        (Some(LOCAL), None) => String::from(
            "The agent is set to think with a model on this computer, and none is here yet. Fetch one below.",
        ),
        (Some(_), _) => String::from(
            "The agent thinks with a model of a service's, which is sent the conversation. Choose \u{201c}Use\u{201d} \
             on a model that is here to have it think on this computer instead: nothing you say or write to it \
             leaves the computer then.",
        ),
    }
}

/// What NVIDIA's CUDA libraries are, for their card.
fn cuda_words(status: &Status) -> String {
    let whose = "They are NVIDIA's own software, under NVIDIA's licence, and no part of Veda.";
    match status.cuda {
        Cuda::Here => format!(
            "The engine computes on the graphics card with them. {whose} They take {} where models are kept.",
            bytes(status.cuda_size)
        ),
        _ => format!(
            "The engine computes on the graphics card with them: without them models run on the processors. {whose} \
             Fetching reads {} from NVIDIA, and {} of it is kept where models are kept.",
            bytes(status.cuda_fetch),
            bytes(status.cuda_size)
        ),
    }
}

/// The models speech is made of, as a list in words: each with what it is
/// for and its licence.
fn speech_parts(speech: &Speech) -> String {
    let parts: Vec<String> = speech.parts.iter().map(|p| format!("{} ({}, {})", p.name, p.role, p.licence)).collect();
    match parts.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the voice and the listener are, for their card.
fn speech_words(speech: &Speech) -> String {
    if !speech.usable {
        return String::from("This computer cannot run them: the agent answers what you write, in writing.");
    }
    let parts = speech_parts(speech);
    let made = if parts.is_empty() { String::new() } else { format!(" They are {parts}.") };
    match speech.kept {
        Kept::Here => format!(
            "The agent listens and speaks with them, on this computer: no sound leaves it.{made} They take {} where \
             models are kept.",
            bytes(speech.size)
        ),
        _ => format!(
            "With them the agent hears its name and what you say, and answers aloud, on this computer: no sound \
             leaves it. Without them it answers what you write, in writing.{made} Fetching reads {}, kept where \
             models are kept.",
            bytes(speech.size.saturating_sub(speech.done))
        ),
    }
}

// ---- the services ----------------------------------------------------------

/// What the page asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    /// The computer, the models and the engine as they are; whether the
    /// account is an administrator's, until the accounts service has
    /// said; and what the agent thinks with.
    Status,
}

enum Reply {
    /// The models service is not there, or did not answer.
    Unavailable,
    /// What the models service has: with speech, if it said.
    Status(Box<Status>, Vec<Model>, Option<Speech>),
    Administrator(bool),
    /// The agent's language-model provider and model (`None`: the agent
    /// is not running).
    Agent(Option<(String, String)>),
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

/// A connection to the agent, if it runs.
fn connect_agent() -> Option<agent::Client> {
    if !registered(agent::NAME) {
        return None;
    }
    let service = agent::Client::new(proto::connect(agent::NAME).ok()?);
    service.set_timeout(ASK_NS);
    Some(service)
}

/// What the agent thinks with: its provider and model.
fn agents_setting() -> Option<(String, String)> {
    let config = connect_agent()?.config().ok()?.ok()?;
    Some((config.think_provider, config.think_model))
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
        let _ = replies.send(Reply::Agent(agents_setting()));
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

/// Has the agent think with the model `id` of this computer.
fn use_for_agent(id: &str) -> Result<(), String> {
    let gone = || String::from("The agent is not running.");
    let service = connect_agent().ok_or_else(gone)?;
    let mut config = service.config().map_err(|_| gone())?.map_err(|e| sentence(&e.to_string()))?;
    config.think_provider = LOCAL.into();
    config.think_model = id.into();
    service.set_config(config).map_err(|_| gone())?.map_err(|e| sentence(&e.to_string()))
}

/// Makes `change`, waiting for the service's answer as long as it takes
/// (fetching takes minutes).
fn make(change: &Change) -> Result<(), String> {
    if let Change::Use(id) = change {
        return use_for_agent(id);
    }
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
        Change::Use(_) => return Ok(()),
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

/// The Language models page.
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
    /// The agent's language-model provider and model (`None`: it is not
    /// running, or has not said).
    agent: Option<(String, String)>,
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
            agent: None,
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
                    let kept = |speech: &Option<Speech>| speech.as_ref().map(|s| s.kept);
                    if kept(&self.speech) != kept(&speech)
                        && let Some(now) = kept(&speech)
                    {
                        let state = match now {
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
                Reply::Agent(setting) => {
                    if self.agent != setting
                        && let Some((provider, model)) = &setting
                    {
                        println!("language models: the agent thinks with {provider}/{model}");
                    }
                    self.agent = setting;
                }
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
                        Change::Use(id) => format!("having the agent think with {id}"),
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
            Some(Ask::RemoveSpeech) => self.speech.as_ref().is_none_or(|s| s.kept != Kept::Here),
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
            Change::Use(id) => println!("language models: the agent is to think with {id}"),
        }
        if self.link.as_ref().is_some_and(|l| l.change(change.clone())) {
            self.waiting.push(change);
            // The page follows it from now.
            self.refresh_at = 0;
        } else {
            self.failed = Some(NOT_AVAILABLE.into());
        }
    }

    // ---- drawing -------------------------------------------------------------

    /// Draws the page in `r`; returns the height used.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect) -> i32 {
        let t = ui.theme().clone();
        let mut y = crate::Settings::page_header(
            ui,
            r,
            "Language models",
            "Models that run on this computer, for the agent to think with.",
        );
        let Some(status) = self.status.clone() else {
            if self.unavailable || self.link.is_none() {
                ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
                let line = Rect::new(r.x + 30, y, r.w - 30, 24);
                ui.label(line, NOT_AVAILABLE, Font::Regular, t.font_size, t.text_dim, Align::Left);
            } else {
                let wait = "Asking the models service\u{2026}";
                ui.label(Rect::new(r.x, y, r.w, 24), wait, Font::Regular, t.font_size, t.text_dim, Align::Left);
            }
            return y + 40 - r.y;
        };
        let all = self.models.clone();
        y = draw_hardware(ui, r, y, &status.hardware) + 12;
        // What the agent thinks with.
        let provider = self.agent.as_ref().map(|(provider, _)| provider.as_str());
        let set = self.agent.as_ref().map_or("", |(_, model)| model.as_str());
        let uses = agents_model(provider.unwrap_or(""), set, &status.loaded, &all).map(str::to_string);
        let name = uses.as_ref().and_then(|id| all.iter().find(|m| m.id == *id)).map(|m| m.name.as_str());
        y = draw_note(ui, r, y, Icon::Agent, &agent_words(provider, name)) + 14;
        if status.cuda != Cuda::Unneeded {
            y = self.draw_cuda(ui, r, y, &status) + 14;
        }
        if let Some(speech) = self.speech.clone() {
            y = self.draw_speech(ui, r, y, &speech, &status) + 14;
        }
        // What went wrong.
        let mut problems = Vec::new();
        if !status.usable {
            problems.push(String::from("No model runs here."));
        }
        if !status.problem.is_empty() {
            problems.push(sentence(&status.problem));
        }
        problems.extend(self.failed.iter().cloned());
        for problem in &problems {
            ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
            let used = ui.paragraph(Rect::new(r.x + 30, y + 3, r.w - 30, 48), problem, t.font_size - 0.5, t.text);
            y += used.max(24) + 12;
        }
        crate::Settings::section_heading(ui, r.x, y + 4, r.w, "Models");
        y += 40;
        if all.is_empty() {
            let none = "The models service offers no model.";
            ui.label(Rect::new(r.x, y, r.w, 24), none, Font::Regular, t.font_size, t.text_dim, Align::Left);
            y += 34;
        }
        for model in &all {
            let uses = uses.as_deref() == Some(model.id.as_str());
            y = self.draw_model(ui, r, y, model, &status, uses) + 10;
        }
        y += 8;
        ui.icon(Rect::new(r.x, y, 20, 24), Icon::Info, 16.0, t.text_faint);
        let used = ui.paragraph(
            Rect::new(r.x + 30, y + 3, r.w - 30, 44),
            "A model is fetched from where it is published and checked against what Veda knows of it. It runs in a \
             program of its own, started when it is first asked something and stopped a while after. The Terminal \
             has the same with \u{201c}model\u{201d}.",
            t.font_size - 1.0,
            t.text_dim,
        );
        y + used.max(24) + 24 - r.y
    }

    /// A model's card, from `y`: what it is, how it suits this computer,
    /// and what the page offers of it; returns the y below the card.
    fn draw_model(&mut self, ui: &mut Ui, r: Rect, y: i32, m: &Model, status: &Status, uses: bool) -> i32 {
        let t = ui.theme().clone();
        let offer = offer(m, &status.fetching, status.hardware.store_free, uses, self.administrator);
        let size = t.font_size - 1.0;
        let side = 132;
        let tx = r.x + 22;
        let tw = r.w - 44 - side - 18;
        let summary_h = wrapped_height(ui, &m.summary, size, tw);
        // Its facts take a second line where the window is narrow: none
        // of them is cut short.
        let facts = facts(m);
        let facts_h = wrapped_height(ui, &facts, t.small_size, tw).max(20);
        let why = sentence(&m.why);
        let why_h = if why.is_empty() { 0 } else { wrapped_height(ui, &why, t.small_size, tw - 24).max(20) + 6 };
        let progress_h = if offer == Offer::Progress { 34 } else { 0 };
        let height = 16 + 28 + summary_h + 8 + facts_h + 6 + why_h + progress_h + 12;
        let card = Rect::new(r.x, y, r.w, height.max(112));
        ui.card(card);
        // Its name, and how it stands here.
        let name_size = t.font_size + 1.0;
        let name_w = ui.measure(&m.name, Font::Bold, name_size) as i32;
        ui.label(Rect::new(tx, card.y + 16, name_w + 4, 24), &m.name, Font::Bold, name_size, t.text, Align::Left);
        let mut bx = tx + name_w + 12;
        let (fit, news) = fit_words(m.fit);
        let colour = match news {
            1 if m.fit == Fit::Best => t.accent,
            1 => t.success,
            0 => t.warning,
            _ => t.text_faint,
        };
        bx += pill(ui, bx, card.y + 18, fit, colour) + 6;
        if status.loaded == m.id {
            let state = if status.engine == Engine::Loading { "Starting\u{2026}" } else { "Running" };
            pill(ui, bx, card.y + 18, state, t.accent2);
        }
        let mut ty = card.y + 16 + 28;
        ui.paragraph(Rect::new(tx, ty, tw, summary_h), &m.summary, size, t.text);
        ty += summary_h + 8;
        ui.paragraph(Rect::new(tx, ty + 1, tw, facts_h), &facts, t.small_size, t.text_dim);
        ty += facts_h + 6;
        if !why.is_empty() {
            let (icon, colour) =
                if m.fit == Fit::TooLarge { (Icon::Warning, t.warning) } else { (Icon::Cpu, t.text_faint) };
            ui.icon(Rect::new(tx, ty, 16, 20), icon, 14.0, colour);
            ui.paragraph(Rect::new(tx + 24, ty + 2, tw - 24, why_h), &why, t.small_size, t.text_dim);
            ty += why_h;
        }
        if offer == Offer::Progress {
            ui.progress(Rect::new(tx, ty + 8, tw.min(380), 6), fraction(m.done, m.size));
            let line = format!("{} of {}", bytes(m.done), bytes(m.size));
            ui.label(Rect::new(tx, ty + 16, tw, 18), &line, Font::Regular, t.small_size, t.text_dim, Align::Left);
        }
        // What the page offers of it.
        let bx = card.right() - 22 - side;
        let by = card.y + 16;
        let button = Rect::new(bx, by, side, 34);
        let second = Rect::new(bx, by + 42, side, 34);
        let waits = |change: &Change| self.waiting.contains(change);
        match offer {
            Offer::Fetch(part) => {
                let label = if part { "Go on fetching" } else { "Fetch" };
                let kind = if m.fit == Fit::Best { ButtonKind::Primary } else { ButtonKind::Secondary };
                if ui.button_full(button, Some(Icon::Download), label, kind) {
                    self.begin(Change::Fetch(m.id.clone()));
                }
                // What an earlier fetch left can be let go of.
                if part
                    && self.administrator != Some(false)
                    && ui.button_full(second, Some(Icon::Trash), "Remove", ButtonKind::Secondary)
                {
                    self.open(Ask::Remove(m.id.clone(), m.name.clone(), m.done));
                }
            }
            Offer::Progress => {
                let stopping = waits(&Change::Stop);
                let label = if stopping { "Stopping\u{2026}" } else { "Stop" };
                if self.administrator != Some(false)
                    && ui.button_full(button, Some(Icon::Stop), label, ButtonKind::Secondary)
                    && !stopping
                {
                    self.begin(Change::Stop);
                }
            }
            Offer::Use | Offer::InUse => {
                if offer == Offer::InUse {
                    ui.icon(Rect::new(bx, by, 20, 34), Icon::Check, 16.0, t.success);
                    let words = Rect::new(bx + 26, by, side - 26, 34);
                    ui.label(words, "The agent's", Font::Bold, t.font_size, t.text, Align::Left);
                } else if ui.button_full(button, Some(Icon::Agent), "Use", ButtonKind::Primary) {
                    self.begin(Change::Use(m.id.clone()));
                }
                if self.administrator != Some(false)
                    && ui.button_full(second, Some(Icon::Trash), "Remove", ButtonKind::Secondary)
                {
                    self.open(Ask::Remove(m.id.clone(), m.name.clone(), m.size));
                }
            }
            Offer::TooLarge => {
                ui.paragraph(Rect::new(bx, by + 4, side, 40), "Not for this computer", t.small_size, t.text_faint);
            }
            Offer::NoRoom => {
                let words = "No room for it where models are kept";
                ui.paragraph(Rect::new(bx, by + 4, side, 54), words, t.small_size, t.text_faint);
            }
            Offer::Wait => {
                ui.paragraph(Rect::new(bx, by + 4, side, 40), "One is fetched at a time", t.small_size, t.text_faint);
            }
            Offer::Administrator => {
                ui.paragraph(
                    Rect::new(bx, by + 4, side, 54),
                    "An administrator fetches it",
                    t.small_size,
                    t.text_faint,
                );
            }
        }
        card.bottom()
    }

    /// The card of NVIDIA's CUDA libraries, from `y`: whether they are
    /// here, whose they are, and under them how the fetching goes, the
    /// button their state offers, or who may change it; returns the y
    /// below the card.
    fn draw_cuda(&mut self, ui: &mut Ui, r: Rect, y: i32, status: &Status) -> i32 {
        let t = ui.theme().clone();
        let title = match status.cuda {
            Cuda::Here => format!("NVIDIA's CUDA libraries {} are here", status.cuda_release),
            Cuda::Fetching => format!("Fetching NVIDIA's CUDA libraries {}\u{2026}", status.cuda_release),
            _ => format!("NVIDIA's CUDA libraries {} are not here", status.cuda_release),
        };
        let words = cuda_words(status);
        let tx = r.x + 22 + 48 + 18;
        let tw = r.right() - tx - 22;
        let size = t.font_size - 1.0;
        let words_h = wrapped_height(ui, &words, size, tw);
        let mine = self.administrator != Some(false);
        let note_h = wrapped_height(ui, ADMINISTRATOR, size, tw - 28);
        let below = if mine { 36 } else { note_h.max(24) };
        let card = Rect::new(r.x, y, r.w, (46 + words_h + 14 + below + 20).max(96));
        ui.card(card);
        badge_of(ui, Rect::new(card.x + 22, card.y + 24, 48, 48), Icon::Cube, status.cuda == Cuda::Here);
        ui.label(Rect::new(tx, card.y + 18, tw, 24), &title, Font::Bold, t.font_size + 1.0, t.text, Align::Left);
        ui.paragraph(Rect::new(tx, card.y + 46, tw, words_h), &words, size, t.text_dim);
        let by = card.y + 46 + words_h + 14;
        match status.cuda {
            Cuda::Fetching => {
                ui.progress(
                    Rect::new(tx, by + 4, (tw - 150).min(360), 6),
                    fraction(status.cuda_done, status.cuda_size),
                );
                let line = format!("{} of {}", bytes(status.cuda_done), bytes(status.cuda_size));
                ui.label(
                    Rect::new(tx, by + 14, tw - 150, 20),
                    &line,
                    Font::Regular,
                    t.small_size,
                    t.text_dim,
                    Align::Left,
                );
                let stopping = self.waiting.contains(&Change::Stop);
                let label = if stopping { "Stopping\u{2026}" } else { "Stop" };
                let button = Rect::new(card.right() - 22 - 120, by, 120, 34);
                if mine && ui.button_full(button, Some(Icon::Stop), label, ButtonKind::Secondary) && !stopping {
                    self.begin(Change::Stop);
                }
            }
            _ if !mine => {
                ui.icon(Rect::new(tx, by, 20, 24), Icon::Info, 16.0, t.text_faint);
                ui.paragraph(Rect::new(tx + 28, by + 3, tw - 28, note_h), ADMINISTRATOR, size, t.text_dim);
            }
            Cuda::Here => {
                let removing = self.waiting.contains(&Change::RemoveCuda);
                let label = if removing { "Removing\u{2026}" } else { "Remove" };
                if ui.button_full(Rect::new(tx, by, 130, 36), Some(Icon::Trash), label, ButtonKind::Secondary)
                    && !removing
                {
                    self.open(Ask::RemoveCuda);
                }
            }
            _ => {
                // Starting: the service has not said yet that it fetches.
                if self.waiting.contains(&Change::FetchCuda) {
                    ui.button_full(Rect::new(tx, by, 210, 36), None, "Fetching\u{2026}", ButtonKind::Secondary);
                } else if !status.fetching.is_empty() {
                    let wait = "A model is being fetched: one thing is fetched at a time.";
                    ui.label(Rect::new(tx, by, tw, 24), wait, Font::Regular, size, t.text_faint, Align::Left);
                } else {
                    let button = Rect::new(tx, by, 210, 36);
                    if ui.button_full(button, Some(Icon::Download), "Fetch from NVIDIA\u{2026}", ButtonKind::Primary) {
                        self.open(Ask::Cuda);
                    }
                }
            }
        }
        card.bottom()
    }

    /// The card of the voice and the listener, from `y`: whether they are
    /// here, what they are, and what the page offers of them; returns the
    /// y below the card.
    fn draw_speech(&mut self, ui: &mut Ui, r: Rect, y: i32, speech: &Speech, status: &Status) -> i32 {
        let t = ui.theme().clone();
        let fetching = speech.kept == Kept::Fetching || status.fetching == SPEECH;
        let title = match speech.kept {
            Kept::Here => "The voice and the listener are here",
            _ if fetching => "Fetching the voice and the listener\u{2026}",
            _ => "The voice and the listener are not here",
        };
        let words = speech_words(speech);
        let tx = r.x + 22 + 48 + 18;
        let tw = r.right() - tx - 22;
        let size = t.font_size - 1.0;
        let words_h = wrapped_height(ui, &words, size, tw);
        let mine = self.administrator != Some(false);
        let note_h = wrapped_height(ui, ADMINISTRATOR, size, tw - 28);
        let below = match (speech.usable, mine) {
            (false, _) => 0,
            (true, true) => 36,
            (true, false) => note_h.max(24),
        };
        let card = Rect::new(r.x, y, r.w, (46 + words_h + 14 + below + 20).max(96));
        ui.card(card);
        badge_of(ui, Rect::new(card.x + 22, card.y + 24, 48, 48), Icon::Speaker, speech.kept == Kept::Here);
        ui.label(Rect::new(tx, card.y + 18, tw, 24), title, Font::Bold, t.font_size + 1.0, t.text, Align::Left);
        ui.paragraph(Rect::new(tx, card.y + 46, tw, words_h), &words, size, t.text_dim);
        let by = card.y + 46 + words_h + 14;
        if !speech.usable {
            return card.bottom();
        }
        if fetching {
            ui.progress(Rect::new(tx, by + 4, (tw - 150).min(360), 6), fraction(speech.done, speech.size));
            let line = format!("{} of {}", bytes(speech.done), bytes(speech.size));
            ui.label(Rect::new(tx, by + 14, tw - 150, 20), &line, Font::Regular, t.small_size, t.text_dim, Align::Left);
            let stopping = self.waiting.contains(&Change::Stop);
            let label = if stopping { "Stopping\u{2026}" } else { "Stop" };
            let button = Rect::new(card.right() - 22 - 120, by, 120, 34);
            if mine && ui.button_full(button, Some(Icon::Stop), label, ButtonKind::Secondary) && !stopping {
                self.begin(Change::Stop);
            }
        } else if !mine {
            ui.icon(Rect::new(tx, by, 20, 24), Icon::Info, 16.0, t.text_faint);
            ui.paragraph(Rect::new(tx + 28, by + 3, tw - 28, note_h), ADMINISTRATOR, size, t.text_dim);
        } else if speech.kept == Kept::Here {
            let removing = self.waiting.contains(&Change::RemoveSpeech);
            let label = if removing { "Removing\u{2026}" } else { "Remove" };
            if ui.button_full(Rect::new(tx, by, 130, 36), Some(Icon::Trash), label, ButtonKind::Secondary) && !removing
            {
                self.open(Ask::RemoveSpeech);
            }
        } else if self.waiting.contains(&Change::FetchSpeech) {
            // Starting: the service has not said yet that it fetches.
            ui.button_full(Rect::new(tx, by, 130, 36), None, "Fetching\u{2026}", ButtonKind::Secondary);
        } else if speech.size.saturating_sub(speech.done) > status.hardware.store_free {
            let none = "There is no room for them where models are kept.";
            ui.label(Rect::new(tx, by, tw, 24), none, Font::Regular, size, t.text_faint, Align::Left);
        } else if !status.fetching.is_empty() {
            let wait = "Something else is being fetched: one thing is fetched at a time.";
            ui.label(Rect::new(tx, by, tw, 24), wait, Font::Regular, size, t.text_faint, Align::Left);
        } else if ui.button_full(Rect::new(tx, by, 130, 36), Some(Icon::Download), "Fetch", ButtonKind::Primary) {
            self.begin(Change::FetchSpeech);
        }
        card.bottom()
    }

    // ---- the dialogs ---------------------------------------------------------

    /// Draws the question open over the page, if one is, and does what the
    /// person answers.
    pub fn overlay(&mut self, ui: &mut Ui) {
        let Some(ask) = self.dialog.clone() else { return };
        let outcome = match &ask {
            Ask::Cuda => self.agreement(ui),
            Ask::RemoveCuda => self.removal(
                ui,
                "Remove NVIDIA's CUDA libraries?",
                "Models then run on the processors, and a model that runs on the graphics card is stopped. The \
                 libraries can be fetched from NVIDIA again.",
            ),
            Ask::RemoveSpeech => self.removal(
                ui,
                "Remove the voice and the listener?",
                "The agent then answers what you write, in writing, and neither listens nor speaks. They can be \
                 fetched again.",
            ),
            Ask::Remove(_, name, size) => {
                let words = format!(
                    "Its {} are freed where models are kept, and it is stopped if it runs. It can be fetched again.",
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
            (Outcome::Confirmed, Ask::Remove(id, ..)) => self.begin(Change::Remove(id)),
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

/// A word or two on a rounded ground of `colour`, at (`x`, `y`); returns
/// its width.
fn pill(ui: &mut Ui, x: i32, y: i32, text: &str, colour: Color) -> i32 {
    let t = ui.theme().clone();
    let w = ui.measure(text, Font::Bold, t.small_size - 0.5) as i32 + 18;
    let r = Rect::new(x, y, w, 20);
    ui.canvas.fill_rounded_rect(r, 10.0, colour.fade(0.2));
    ui.label(r, text, Font::Bold, t.small_size - 0.5, colour, Align::Center);
    w
}

/// A line of words beside `icon`, from `y`; returns the y below it.
fn draw_note(ui: &mut Ui, r: Rect, y: i32, icon: Icon, words: &str) -> i32 {
    let t = ui.theme().clone();
    let size = t.font_size - 0.5;
    let h = wrapped_height(ui, words, size, r.w - 30).max(24);
    ui.icon(Rect::new(r.x, y, 20, 24), icon, 16.0, t.accent);
    ui.paragraph(Rect::new(r.x + 30, y + 3, r.w - 30, h), words, size, t.text);
    y + h + 4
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
