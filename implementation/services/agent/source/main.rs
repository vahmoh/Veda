// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `agent` — the voice agent that lives in Veda.
//!
//! A system service, started at boot and restarted if it fails. It is the
//! presence the user talks to: it listens (or sleeps until called), holds
//! conversations through the Deepgram Voice Agent API, speaks, and acts on
//! the system and its applications on the user's behalf.
//!
//! * **Conversations** ([`conversation`], over a [`session`]): waking (from
//!   the tray, a shortcut, its name, a due reminder) opens a Voice Agent
//!   WebSocket with the agent's character, what it knows and the functions
//!   it may call; the microphone streams to Deepgram and the voice comes
//!   back. When the user starts talking, the voice stops at once. A
//!   conversation ends after a quiet spell (or when the agent says
//!   goodbye), to save cost; the next one starts afresh, with how the last
//!   one ended in the instructions only for reference (asked about it, the
//!   agent knows). After an error the agent shows it for a moment, then
//!   listens for its name again.
//! * **With a model it asks itself** ([`chat`]), one on this computer or
//!   one of Anthropic's or OpenAI's, the agent holds the conversation
//!   itself and asks nothing of Deepgram. It is by voice where the voice
//!   and the listener are on this computer ([`spoken`], with [`ears`] and
//!   [`mouth`]), and in writing otherwise.
//! * **Actions** ([`worker`]): function calls run on the worker thread.
//!   Anything above routine risk waits for the user's approval
//!   ([`approvals`]), which the shell asks for — in the agent's window
//!   when it is open, otherwise in a notification — and the outcome is told
//!   to the agent ([`::agent::notice`]). Timers wake it when
//!   they are due ([`timers`]).
//! * **Who may do what** is decided by the registry's identity of each
//!   connection ([`server`]): any program may register its abilities
//!   ([`registrar`]); only the shell attaches the interface and answers
//!   approvals; only Settings changes the configuration ([`admin`]).
//! * **On the screen** ([`thread`]): the interface is told the conversation
//!   as it goes, what is said and each thing done, which the shell's
//!   Agentic Mode shows; there the user also writes to the agent, stops
//!   it, and chooses whether it answers aloud.
//! * **State** ([`shared`]): settings, the key, memory, permissions and
//!   timers live in the agent's private directory ([`store`]).

mod admin;
mod approvals;
mod chat;
mod conversation;
mod ears;
mod listen;
mod lock;
mod mouth;
mod registrar;
mod remote;
mod scripted;
mod server;
mod session;
mod shared;
mod spoken;
mod store;
mod thread;
mod timers;
mod ui;
mod voice;
mod worker;

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use ::agent::deepgram;
use ::agent::feed::Feed;
use ::agent::gate::EchoGate;
use ::agent::given::Kind;
use ::agent::quiet::Quiet;
use ::agent::think::Service;
use abi::{WaitItem, signals};
use proto::agent::{AgentEvent, AgentState, AgentStatus, agent};
use proto::init::AppInfo;
use proto::shell::Mode;
use runtime::object::Channel;
use runtime::println;
use runtime::sync::Mutex;

use admin::SettingsServer;
use approvals::Approval;
use lock::LockWatch;
use registrar::Registrar;
use server::Conn;
use session::{Connector, Session};
use shared::Shared;
use ui::Ui;
use voice::Voice;
use worker::Worker;

/// How often the interface's live levels are refreshed.
const LIVE_PERIOD_NS: u64 = 33_000_000;

struct Agent {
    shared: Arc<Mutex<Shared>>,
    /// The status as published (for Settings' thread).
    published: Arc<Mutex<AgentStatus>>,
    state: AgentState,
    detail: String,
    muted: bool,
    window_open: bool,
    conns: BTreeMap<u64, Conn>,
    next_key: u64,
    ui: Option<Ui>,
    voice: Option<Voice>,
    worker: Worker,
    registrar: Registrar,
    settings: SettingsServer,
    connector: Option<Connector>,
    /// The conversation in writing with a model on this computer
    /// ([`chat`]).
    chat: chat::Chat,
    /// That conversation by voice, where speech is on this computer
    /// ([`spoken`]), and what the agent knows of that speech.
    talk: Option<spoken::Talk>,
    speech: spoken::Speech,
    /// The turns a test gives ([`scripted`]).
    scripted: Option<scripted::Scripted>,
    session: Option<Session>,
    /// The conversation being opened was started by the user (not by a
    /// notice).
    attended: bool,
    /// Words from outside the system (a file's, an application's) reached
    /// the language model in this conversation, and stay in what it reads:
    /// what it would remember is asked about first, unless it is in the
    /// user's own words (`agent::tools::reads_outside`,
    /// `agent::memory::calls::pin`). Cleared when a conversation starts
    /// afresh.
    outside: bool,
    approvals: Vec<Approval>,
    next_approval: u64,
    /// Results of approved actions go back to the conversation as a notice
    /// (the function call that asked has long been answered): what each
    /// was, and its step of the conversation.
    approved: BTreeMap<String, approvals::Allowed>,
    /// The conversation as the interface is told it (see [`thread`]), and
    /// the steps' numbers of the calls that are not over, by call.
    feed: Feed,
    steps: BTreeMap<String, u64>,
    /// The agent answers aloud; and what of it is held back once the user
    /// stopped it or typed over it.
    voice_on: bool,
    quiet: Quiet,
    /// The mode the shell shows, which the instructions follow; they are
    /// to be given anew once it changed.
    mode: Mode,
    prompt_stale: bool,
    /// The installed applications, as last asked of the launcher: for the
    /// instructions, and for naming the application a step works in.
    installed: Vec<AppInfo>,
    /// Calls the language model is waiting on.
    calls_in_flight: usize,
    mic_buf: Vec<i16>,
    /// What was playing while `mic_buf` was recorded, and `mic_buf` before
    /// echo cancellation (empty if the audio service does not say).
    playing_buf: Vec<i16>,
    recorded_buf: Vec<i16>,
    /// Microphone audio short of a whole packet (and what goes with it).
    mic_pending: Vec<i16>,
    playing_pending: Vec<i16>,
    recorded_pending: Vec<i16>,
    /// Keeps the agent's own voice from the recogniser.
    gate: EchoGate,
    /// Packets the gate held back, the newest last (sent if the user turns
    /// out to be talking).
    preroll: VecDeque<Vec<i16>>,
    /// What to give the agent as the user's turn when the next conversation
    /// starts: what woke it (said with its name, typed), notices.
    on_wake: Vec<(String, Kind)>,
    seen_config: u64,
    seen_apps: u64,
    seen_memory: u64,
    last_live_ns: u64,
    /// The Voice Agent endpoint (a local simulator in tests).
    endpoint: String,
    /// Start a conversation as soon as the agent runs (tests).
    wake_at_start: bool,
    /// Listening for the agent's name while it is asleep.
    listener: Option<listen::Listener>,
    /// Where speech is recognised then (a local simulator in tests).
    listen_endpoint: Option<String>,
    listen_retry_at: u64,
    /// How much recognition listening for the name may still use: the
    /// agent's, as every listener draws on it.
    budget: listen::SharedBudget,
    /// When the error shown is over, and the agent rests again.
    rest_at: Option<u64>,
    /// The screen is locked (see [`lock`]): taken so until the window
    /// system says otherwise.
    locked: bool,
    lock_watch: LockWatch,
    /// A conversation the user asked for while the screen was locked, which
    /// starts once it is unlocked.
    wake_on_unlock: bool,
}

impl Agent {
    fn config(&self) -> ::agent::config::Config {
        self.shared.lock().config.clone()
    }

    fn status(&self) -> AgentStatus {
        let s = self.shared.lock();
        AgentStatus {
            state: self.state,
            name: s.config.name.clone(),
            muted: self.muted,
            configured: s.can_ask().unwrap_or(s.key.is_some()),
            detail: self.detail.clone(),
            pending: self.approvals.len() as u32,
            voice: self.voice_on,
            written: s.config.direct() && !self.spoken(),
            preparing: self.chat.warming(),
        }
    }

    /// Changes the state and tells the interface.
    fn set_state(&mut self, state: AgentState, detail: &str) {
        if self.state == state && self.detail == detail {
            return;
        }
        if self.state != state {
            println!("state: {:?}{}", state, if detail.is_empty() { String::new() } else { format!(" ({detail})") });
        }
        self.state = state;
        self.detail = detail.to_string();
        self.publish();
    }

    fn publish(&mut self) {
        let status = self.status();
        *self.published.lock() = status.clone();
        if let Some(ui) = &self.ui {
            ui.live().state.store(status.state as u32, core::sync::atomic::Ordering::Relaxed);
            if !ui.send(AgentEvent::Status { status }) {
                self.ui = None;
            }
        }
    }

    fn update_live(&mut self, now: u64) {
        if now.saturating_sub(self.last_live_ns) < LIVE_PERIOD_NS {
            return;
        }
        self.last_live_ns = now;
        if let (Some(ui), Some(v)) = (&self.ui, &mut self.voice) {
            v.pump();
            ui.live().set_levels(v.output_level(), v.mic_level());
        }
    }

    fn run(&mut self, listener: Channel) -> ! {
        const LISTENER: u64 = 1;
        const WORKER: u64 = 2;
        const CONNECTOR: u64 = 3;
        const SESSION: u64 = 4;
        const VOICE: u64 = 5;
        // Settings or applications changed (housekeeping looks every pass).
        const CHANGED: u64 = 6;
        // The window system tells the lock.
        const LOCK: u64 = 7;
        const CONN: u64 = 1 << 32;
        self.check_lock(runtime::time::now_ns());
        self.rest();
        if self.wake_at_start {
            self.wake("start-up option", true);
        }
        // Deepgram's messages are waiting beyond what one pass handled.
        let mut backlog = false;
        loop {
            let now = runtime::time::now_ns();
            let mut items: Vec<WaitItem> = Vec::new();
            let mut keys: Vec<u64> = Vec::new();
            let mut add = |h, s, k| {
                items.push(WaitItem { handle: h, signals: s, ..Default::default() });
                keys.push(k);
            };
            add(listener.raw(), signals::READABLE, LISTENER);
            if let Some(e) = &self.shared.lock().changed {
                add(e.raw(), signals::SIGNALED, CHANGED);
            }
            add(self.worker.handle(), signals::SIGNALED, WORKER);
            if let Some(h) = self.lock_watch.handle() {
                add(h, signals::READABLE | signals::PEER_CLOSED, LOCK);
            }
            if let Some(c) = &self.connector {
                add(c.handle(), signals::SIGNALED, CONNECTOR);
            }
            if let Some(s) = &self.session {
                add(s.handle(), signals::READABLE | signals::PEER_CLOSED, SESSION);
            }
            if let Some(v) = &self.voice {
                for (h, s) in v.wait_handles() {
                    add(h, s, VOICE);
                }
            }
            if let Some(l) = &self.listener {
                for (h, s) in l.wait_handles() {
                    add(h, s, VOICE);
                }
            }
            // An answer of a model on this computer: polled below.
            for (h, s) in self.chat.handles() {
                add(h, s, VOICE);
            }
            if let Some(scripted) = &self.scripted {
                let (h, s) = scripted.handle();
                add(h, s, VOICE);
            }
            // What the listener heard and what the voice says, in a
            // conversation by voice: polled below too.
            for (h, s) in self.talk.iter().flat_map(spoken::Talk::handles) {
                add(h, s, VOICE);
            }
            for (&k, c) in &self.conns {
                add(c.channel.raw(), signals::READABLE | signals::PEER_CLOSED, CONN + k);
            }
            let active = self.session.is_some()
                || self.connector.is_some()
                || self.talk.is_some()
                || self.chat.answering()
                || self.chat.warming();
            let mut deadline = self.next_timer_ns(now).min(self.lock_watch.deadline());
            if active {
                deadline = deadline.min(now + if self.ui.is_some() { LIVE_PERIOD_NS } else { 250_000_000 });
            }
            if !self.approvals.is_empty() {
                deadline = deadline.min(now + 1_000_000_000);
            }
            if let Some(at) = self.rest_at {
                deadline = deadline.min(at);
            }
            // A test's turn that waits is looked at again soon.
            if self.scripted.as_ref().is_some_and(scripted::Scripted::waiting) {
                deadline = deadline.min(now + 50_000_000);
            }
            if let Some(at) = self.talk.as_ref().and_then(spoken::Talk::deadline) {
                deadline = deadline.min(at);
            }
            if let Some(at) = self.listener.as_ref().and_then(listen::Listener::deadline) {
                deadline = deadline.min(at);
            }
            // The voice and the listener may be fetched or removed while
            // the agent rests, and a listener that could not hear is
            // begun anew: it looks now and then (`Agent::housekeeping`).
            if self.state == AgentState::Asleep && self.listener.is_none() && self.direct() {
                deadline = deadline.min(self.listen_retry_at.max(now + 1));
            }
            if backlog {
                deadline = now;
            }
            let _ = runtime::object::wait_many(&mut items, deadline);
            let mut closed = Vec::new();
            for (it, &k) in items.iter().zip(&keys) {
                if it.observed == 0 {
                    continue;
                }
                match k {
                    LISTENER => self.accept(&listener),
                    WORKER => {
                        for d in self.worker.take() {
                            self.finished(d);
                        }
                    }
                    CONNECTOR => {
                        if let Some(r) = self.connector.as_ref().and_then(Connector::take) {
                            self.connector = None;
                            match r {
                                Ok(ws) => self.connected(ws),
                                Err(e) => {
                                    println!("cannot reach Deepgram: {}", e);
                                    let msg = match e {
                                        web::WebError::Status { code: 401 | 403, .. } => {
                                            "Deepgram did not accept the API key. Check it in Settings."
                                        }
                                        _ => "Deepgram cannot be reached. Check the network connection.",
                                    };
                                    self.end_conversation(Some(msg));
                                }
                            }
                        }
                    }
                    // Polled below on every pass: TLS may hold decrypted
                    // data the socket no longer signals.
                    SESSION => {}
                    // Cleared before housekeeping looks at what changed.
                    CHANGED => {
                        if let Some(e) = &self.shared.lock().changed {
                            let _ = e.clear();
                        }
                    }
                    VOICE | LOCK => {}
                    k => {
                        let key = k - CONN;
                        if !self.serve(key)
                            || (it.observed & signals::PEER_CLOSED != 0 && it.observed & signals::READABLE == 0)
                        {
                            closed.push(key);
                        }
                    }
                }
            }
            backlog = self.session.is_some() && !self.poll_session();
            self.chat_poll();
            // What a test has the user write, or the computer tell.
            let (unlocked, idle) = (!self.locked, !self.chat.answering() && self.calls_in_flight == 0);
            match self.scripted.as_mut().and_then(|scripted| scripted.take(unlocked, idle)) {
                Some((scripted::Given::Says, line)) => {
                    if let Err(e) = self.type_line(&line) {
                        println!("a test's line was not taken: {e:?}");
                    }
                }
                Some((scripted::Given::Notice, notice)) => {
                    self.on_wake.push((notice, Kind::Notice));
                    self.wake("a test's notice", false);
                }
                None => {}
            }
            if let Some(l) = &mut self.listener
                && let Some(said) = l.poll(runtime::time::now_ns())
            {
                // What woke it is the first thing the user said.
                self.called(said);
            }
            // The listener on this computer could not hear: it may be
            // gone.
            if self.listener.as_ref().is_some_and(listen::Listener::failed) {
                self.speech_changed();
                self.update_listening();
            }
            for k in closed {
                self.disconnect(k);
            }
            // The microphone and the voice are serviced every round.
            self.mic();
            self.talk_poll(runtime::time::now_ns());
            if let Some(v) = &mut self.voice {
                v.pump();
            }
            let now = runtime::time::now_ns();
            self.check_lock(now);
            self.housekeeping(now);
            self.check_timers();
            self.expire_approvals(now);
            self.update_live(now);
        }
    }
}

fn main() {
    std::process::exit(run());
}

/// Runs the program; its exit code.
fn run() -> i32 {
    // Options from the kernel command line (handed down by init):
    // `agent.endpoint=ws://10.0.2.2:5000/` talks to a local simulator. The
    // Deepgram key goes only to Deepgram's own services, over TLS
    // (`deepgram::is_deepgram`); any other endpoint is sent the
    // word "test" in its place.
    let mut endpoint = String::from(deepgram::AGENT_URL);
    let mut wake_at_start = false;
    let mut listen_endpoint = None;
    let mut keep_background = ::agent::background::KEEP_NS;
    let mut local = false;
    let mut think: Option<(String, String)> = None;
    let mut stand_ins: Vec<(Service, String)> = Vec::new();
    let mut test: Option<String> = None;
    for a in runtime::env::args().iter().skip(1) {
        wake_at_start |= a == "agent.wake";
        // A test has the agent think with a model on this computer,
        // whatever its settings say (`chat`).
        local |= a == "agent.local";
        // Or with a model of a service's, by default the one the service
        // is asked for first: `agent.think=anthropic`,
        // `agent.think=openai:gpt-5`.
        if let Some(set) = a.strip_prefix("agent.think=") {
            let (provider, model) = set.split_once(':').unwrap_or((set, ""));
            if let Some(service) = Service::of(provider) {
                let model = if model.is_empty() { service.model() } else { model };
                think = Some((service.id().to_string(), model.to_string()));
            }
        }
        // A test's stand-in for a language model service:
        // `agent.anthropic=http://10.0.2.2:5000`. It is sent the word
        // "test" in place of the user's key, which goes to the service's
        // own address alone (`Shared::sent_key`).
        for service in Service::ALL {
            let option = format!("agent.{}=", service.id());
            if let Some(e) = a.strip_prefix(option.as_str())
                && (e.starts_with("http://") || e.starts_with("https://"))
            {
                println!("asking {} at {}", service.name(), e);
                stand_ins.push((service, e.to_string()));
            }
        }
        // A test's stand-in for Anthropic's service, which also gives the
        // agent turns to take as the user's (`scripted`):
        // `agent.test=10.0.2.2:5000`.
        if let Some(address) = a.strip_prefix("agent.test=") {
            println!("a test gives the agent its turns, from {address}");
            think =
                think.or_else(|| Some((Service::Anthropic.id().to_string(), Service::Anthropic.model().to_string())));
            stand_ins.push((Service::Anthropic, format!("http://{address}")));
            ::agent::said::log_words();
            test = Some(address.to_string());
        }
        // A test follows the conversation by the log, which otherwise has
        // none of its words (`said`).
        if a == "agent.log-words" {
            ::agent::said::log_words();
        }
        // How long the applications in the background are kept once the
        // agent is done with them (tests keep them for less).
        if let Some(s) = a.strip_prefix("agent.keep-background=").and_then(|s| s.parse::<u64>().ok()) {
            println!("keeping applications in the background {s} s once done with them");
            keep_background = s.saturating_mul(1_000_000_000);
        }
        if let Some(e) = a.strip_prefix("agent.listen=")
            && (e.starts_with("ws://") || e.starts_with("wss://"))
        {
            println!("using the speech recognition endpoint {}", e);
            listen_endpoint = Some(String::from(e));
        }
        if let Some(e) = a.strip_prefix("agent.endpoint=")
            && (e.starts_with("ws://") || e.starts_with("wss://"))
        {
            println!("using the Voice Agent endpoint {}", e);
            endpoint = e.into();
        }
    }
    let shared = Arc::new(Mutex::new(Shared::load()));
    if local {
        let mut s = shared.lock();
        s.config.think_provider = ::agent::local::PROVIDER.into();
        s.config.think_model = ::agent::local::AUTO.into();
    }
    {
        let mut s = shared.lock();
        if let Some((provider, model)) = think {
            s.config.think_provider = provider;
            s.config.think_model = model;
        }
        for (service, endpoint) in &stand_ins {
            s.set_endpoint(*service, endpoint);
        }
        let key = match s.config.service() {
            Some(service) if s.service_key(service).is_some() => format!("{} key set", service.name()),
            Some(service) => format!("no {} key yet", service.name()),
            None if s.key.is_some() => String::from("Deepgram key set"),
            None => String::from("no Deepgram key yet"),
        };
        println!(
            "{} is here ({key}; thinks with {}, speaks as {})",
            s.config.name, s.config.think_model, s.config.voice
        );
    }
    let listener = match proto::register(agent::NAME) {
        Ok(l) => l,
        Err(e) => {
            println!("cannot register: {:?}", e);
            return 1;
        }
    };
    let Some(worker) = Worker::start(shared.clone(), keep_background) else {
        println!("cannot start the worker");
        return 1;
    };
    let Some(registrar) = Registrar::start(shared.clone(), worker.links()) else {
        println!("cannot start the registrar");
        return 1;
    };
    let published = Arc::new(Mutex::new(AgentStatus {
        state: AgentState::Off,
        name: String::new(),
        muted: false,
        configured: false,
        detail: String::new(),
        pending: 0,
        voice: true,
        written: false,
        preparing: false,
    }));
    let Some(settings) = SettingsServer::start(shared.clone(), published.clone(), registrar.clone()) else {
        println!("cannot serve Settings");
        return 1;
    };
    let voice = Voice::new();
    if voice.is_none() {
        println!("no audio service; the agent cannot speak or listen");
    }
    let mut agent = Agent {
        shared,
        published,
        state: AgentState::Off,
        detail: String::from("starting"),
        muted: false,
        window_open: false,
        conns: BTreeMap::new(),
        next_key: 0,
        ui: None,
        voice,
        worker,
        registrar,
        settings,
        connector: None,
        session: None,
        chat: chat::Chat::default(),
        talk: None,
        speech: spoken::Speech::default(),
        scripted: test.as_deref().and_then(scripted::Scripted::start),
        attended: false,
        outside: false,
        approvals: Vec::new(),
        next_approval: 1,
        approved: BTreeMap::new(),
        // Numbered from the clock (microseconds): later than any feed
        // before this one.
        feed: Feed::new(runtime::time::unix_time_ns() / 1000),
        steps: BTreeMap::new(),
        voice_on: true,
        quiet: Quiet::default(),
        mode: Mode::Desktop,
        prompt_stale: false,
        installed: Vec::new(),
        calls_in_flight: 0,
        mic_buf: Vec::new(),
        playing_buf: Vec::new(),
        recorded_buf: Vec::new(),
        mic_pending: Vec::new(),
        playing_pending: Vec::new(),
        recorded_pending: Vec::new(),
        gate: EchoGate::new(),
        preroll: VecDeque::new(),
        on_wake: Vec::new(),
        seen_config: 0,
        seen_apps: 0,
        seen_memory: 0,
        last_live_ns: 0,
        endpoint,
        wake_at_start,
        listener: None,
        listen_endpoint,
        listen_retry_at: 0,
        budget: listen::budget(runtime::time::now_ns()),
        rest_at: None,
        locked: true,
        lock_watch: LockWatch::default(),
        wake_on_unlock: false,
    };
    agent.run(listener)
}
