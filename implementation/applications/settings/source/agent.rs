// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The "Agent" page: the voice agent as an OS setting.
//!
//! * **Deepgram**: the API key (stored by the agent in its private
//!   directory; this page only ever sees its last characters) and a check
//!   that Deepgram accepts it.
//! * **Voice**: the agent's name, its voice (Deepgram's Aura-2 voices, with
//!   a spoken preview) and speaking rate.
//! * **Intelligence**: the language model it thinks with, and the speech
//!   recognition model. The model is one on this computer, one of a
//!   service's the agent asks itself (Anthropic's, OpenAI's: the user's
//!   key for it is typed here, kept by the agent, and never shown again;
//!   the service lists the models the key may use), or one of Deepgram's
//!   catalogue, marked with Deepgram's price tier.
//! * **Listening**: answering to its name, and how long a quiet
//!   conversation lasts.
//! * **Memory**: whether the agent learns and uses what it remembers, and a
//!   way to the Memory page, where all of it is ([`crate::memory`]).
//! * **Always allowed**: the actions the user allowed for good, which can
//!   be asked about again.
//!
//! Requests go to the agent service from a background thread (checking the
//! key and fetching catalogues wait on the network), so the page never
//! freezes.
//!
//! What the user changes is sent once it settles, as the fields changed
//! ([`Edits`]): the agent's settings are read again and only those fields
//! written over them, so that a change made meanwhile elsewhere (the voice
//! agent asking Settings to rename it) stays. Changes not sent yet are sent
//! when the page is left, and before the window closes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use proto::agent::{AgentConfig, AgentError, AgentStatus, ModelCatalog, ModelChoice, Permission, ThinkService, agent};
use runtime::object::Event;
use ui::{Align, ButtonKind, Color, Font, Icon, Rect, Ui};

enum Request {
    Load,
    /// Writes these fields over the agent's settings as they are.
    Edit(Edits),
    SetKey(String),
    CheckKey,
    Catalog,
    Preview(String),
    Revoke(String),
    /// Stores the key for a language model service (an empty one removes
    /// it).
    SetServiceKey(String, String),
    /// Asks a service for the models the key may use.
    ServiceModels(String),
}

enum Reply {
    /// The agent service is not running.
    Unavailable,
    State(Box<Loaded>),
    ServiceKeySaved(String, Result<(), AgentError>),
    ServiceModels(String, Result<Vec<ModelChoice>, AgentError>),
    ConfigSaved(Result<(), AgentError>),
    KeySaved(Result<(), AgentError>),
    KeyChecked(Result<String, AgentError>),
    Catalog(Result<ModelCatalog, AgentError>),
    Previewed(Result<(), AgentError>),
    Failed(AgentError),
}

/// What the agent says of itself when asked.
struct Loaded {
    config: AgentConfig,
    status: AgentStatus,
    memory: Option<MemoryState>,
    permissions: Vec<Permission>,
    services: Vec<ThinkService>,
}

/// Talks to the agent service from a background thread, which ends with
/// it.
struct Link {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    /// A refresh waits to be done: another would only repeat it.
    refresh_queued: Arc<AtomicBool>,
    event: Event,
}

/// Whether the agent service is registered (a connection to it otherwise
/// waits until it is).
pub fn agent_running() -> bool {
    proto::with_registry(|r| r.list().map(|l| l.iter().any(|n| n == agent::NAME)).unwrap_or(false)).unwrap_or(false)
}

impl Link {
    fn start() -> Option<Link> {
        let event = Event::create().ok()?;
        let signal = Event::from_handle(event.0.duplicate(None).ok()?);
        let (requests, todo) = mpsc::channel();
        let (answers, replies) = mpsc::channel();
        let refresh_queued = Arc::new(AtomicBool::new(false));
        let queued = refresh_queued.clone();
        std::thread::Builder::new()
            .name("agent-link".into())
            .spawn(move || worker(todo, answers, &queued, signal))
            .ok()?;
        Some(Link { requests, replies, refresh_queued, event })
    }

    fn send(&self, r: Request) {
        // Refreshes pile up while a slow request (checking the key) runs.
        if matches!(r, Request::Load) && self.refresh_queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.requests.send(r);
    }

    fn take(&self) -> Vec<Reply> {
        // Cleared first: what is answered meanwhile signals it again.
        let _ = self.event.clear();
        self.replies.try_iter().collect()
    }
}

fn worker(todo: Receiver<Request>, replies: Sender<Reply>, refresh_queued: &AtomicBool, event: Event) {
    let mut client: Option<agent::Client> = None;
    for req in todo {
        if matches!(req, Request::Load) {
            refresh_queued.store(false, Ordering::Release);
        }
        if client.is_none() && agent_running() {
            client = proto::connect(agent::NAME).ok().map(agent::Client::new);
        }
        let answered = client.as_ref().is_some_and(|c| serve(c, req, &replies));
        if !answered {
            client = None;
            let _ = replies.send(Reply::Unavailable);
        }
        let _ = event.signal();
    }
}

/// Performs one request; false if the agent did not answer.
fn serve(c: &agent::Client, req: Request, replies: &Sender<Reply>) -> bool {
    let push = |r: Reply| {
        let _ = replies.send(r);
    };
    let reload = match req {
        Request::Load => true,
        Request::Edit(edits) => {
            // The agent's settings as they are now, with the fields changed
            // here written over them. (The protocol has no way to write
            // only some fields, nor to check that nobody wrote between.)
            let saved = match c.config() {
                Ok(Ok(mut cfg)) => {
                    edits.apply(&mut cfg);
                    match c.set_config(cfg) {
                        Ok(r) => r,
                        Err(_) => return false,
                    }
                }
                Ok(Err(e)) => Err(e),
                Err(_) => return false,
            };
            push(Reply::ConfigSaved(saved));
            true
        }
        Request::SetKey(k) => match c.set_api_key(k) {
            Ok(r) => {
                push(Reply::KeySaved(r));
                true
            }
            Err(_) => return false,
        },
        Request::CheckKey => match c.check_key() {
            Ok(r) => {
                push(Reply::KeyChecked(r));
                false
            }
            Err(_) => return false,
        },
        Request::Catalog => match c.catalog() {
            Ok(r) => {
                push(Reply::Catalog(r));
                false
            }
            Err(_) => return false,
        },
        Request::Preview(v) => match c.preview_voice(v) {
            Ok(r) => {
                push(Reply::Previewed(r));
                false
            }
            Err(_) => return false,
        },
        Request::Revoke(k) => {
            if c.revoke(k).is_err() {
                return false;
            }
            true
        }
        Request::SetServiceKey(service, key) => match c.set_service_key(service.clone(), key) {
            Ok(r) => {
                push(Reply::ServiceKeySaved(service, r));
                true
            }
            Err(_) => return false,
        },
        Request::ServiceModels(service) => match c.service_models(service.clone()) {
            Ok(r) => {
                push(Reply::ServiceModels(service, r));
                false
            }
            Err(_) => return false,
        },
    };
    if reload {
        let config = match c.config() {
            Ok(Ok(x)) => x,
            Ok(Err(e)) => {
                push(Reply::Failed(e));
                return true;
            }
            Err(_) => return false,
        };
        let Ok(status) = c.status() else { return false };
        let Ok(memory) = c.memories(0) else { return false };
        let Ok(permissions) = c.permissions() else { return false };
        let Ok(services) = c.services() else { return false };
        push(Reply::State(Box::new(Loaded {
            config,
            status,
            memory: memory.ok().map(|m| MemoryState { total: m.total, learn: m.learn, recall: m.recall }),
            permissions: permissions.unwrap_or_default(),
            services: services.unwrap_or_default(),
        })));
    }
    true
}

/// What the Memory card says of the agent's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MemoryState {
    total: u32,
    learn: bool,
    recall: bool,
}

/// A language model service on the page: what the agent says of it, and
/// what the user is doing with it here.
struct Service {
    info: ThinkService,
    /// The key being typed.
    key: String,
    reveal: bool,
    /// The key field is shown though a key is stored: it is being replaced.
    editing: bool,
    /// The outcome of saving the key or listing the models: (good, message).
    message: Option<(bool, String)>,
    /// The models the key may use, once the service has listed them.
    models: Vec<ModelChoice>,
    asked: bool,
    listed: bool,
}

impl Service {
    fn new(info: ThinkService) -> Service {
        Service {
            info,
            key: String::new(),
            reveal: false,
            editing: false,
            message: None,
            models: Vec::new(),
            asked: false,
            listed: false,
        }
    }

    /// Whether the key field shows.
    fn field(&self) -> bool {
        !self.info.has_key || self.editing
    }

    /// How many rows its models take: one that says they are on their way
    /// until they are listed.
    fn model_rows(&self) -> i32 {
        match (self.info.has_key, self.models.len()) {
            (false, _) => 0,
            (true, 0) => i32::from(!self.listed),
            (true, n) => n as i32,
        }
    }

    /// How tall it is in the list of models.
    fn height(&self) -> i32 {
        36 + if self.field() { 40 } else { 0 }
            + if self.message.is_some() { 24 } else { 0 }
            + self.model_rows() * 36
            + 8
    }

    /// What went wrong with it, in the user's words.
    fn explain(&self, e: AgentError) -> String {
        let name = &self.info.name;
        match e {
            AgentError::BadKey => format!("{name} did not accept this key."),
            AgentError::Network => format!("{name} could not be reached. Check the Internet connection."),
            AgentError::NoKey => format!("Add your {name} API key first."),
            AgentError::BadConfig => String::from("That does not look like an API key."),
            e => format!("The agent refused: {e}."),
        }
    }
}

/// Which list is unfolded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Voices,
    Models,
}

/// Settings changed on the page: the fields, and what they were changed to.
#[derive(Debug, Clone, Default, PartialEq)]
struct Edits {
    enabled: Option<bool>,
    name: Option<String>,
    listen_model: Option<String>,
    /// The language model's provider and model, changed together.
    think: Option<(String, String)>,
    voice: Option<String>,
    speed: Option<f32>,
    listen_for_name: Option<bool>,
    idle_timeout_s: Option<u32>,
}

impl Edits {
    fn is_empty(&self) -> bool {
        *self == Edits::default()
    }

    /// Notes what changed from `before` to `after` (over what was noted).
    fn note(&mut self, before: &AgentConfig, after: &AgentConfig) {
        if before.enabled != after.enabled {
            self.enabled = Some(after.enabled);
        }
        if before.name != after.name {
            self.name = Some(after.name.clone());
        }
        if before.listen_model != after.listen_model {
            self.listen_model = Some(after.listen_model.clone());
        }
        if (&before.think_provider, &before.think_model) != (&after.think_provider, &after.think_model) {
            self.think = Some((after.think_provider.clone(), after.think_model.clone()));
        }
        if before.voice != after.voice {
            self.voice = Some(after.voice.clone());
        }
        if before.speed != after.speed {
            self.speed = Some(after.speed);
        }
        if before.listen_for_name != after.listen_for_name {
            self.listen_for_name = Some(after.listen_for_name);
        }
        if before.idle_timeout_s != after.idle_timeout_s {
            self.idle_timeout_s = Some(after.idle_timeout_s);
        }
    }

    /// Takes `later`'s changes over these.
    fn then(&mut self, later: &Edits) {
        let l = later.clone();
        self.enabled = l.enabled.or(self.enabled);
        self.name = l.name.or(self.name.take());
        self.listen_model = l.listen_model.or(self.listen_model.take());
        self.think = l.think.or(self.think.take());
        self.voice = l.voice.or(self.voice.take());
        self.speed = l.speed.or(self.speed);
        self.listen_for_name = l.listen_for_name.or(self.listen_for_name);
        self.idle_timeout_s = l.idle_timeout_s.or(self.idle_timeout_s);
    }

    /// Writes the fields changed over `c`.
    fn apply(&self, c: &mut AgentConfig) {
        if let Some(v) = self.enabled {
            c.enabled = v;
        }
        if let Some(v) = &self.name {
            c.name = v.clone();
        }
        if let Some(v) = &self.listen_model {
            c.listen_model = v.clone();
        }
        if let Some((provider, model)) = &self.think {
            c.think_provider = provider.clone();
            c.think_model = model.clone();
        }
        if let Some(v) = &self.voice {
            c.voice = v.clone();
        }
        if let Some(v) = self.speed {
            c.speed = v;
        }
        if let Some(v) = self.listen_for_name {
            c.listen_for_name = v;
        }
        if let Some(v) = self.idle_timeout_s {
            c.idle_timeout_s = v;
        }
    }
}

pub struct AgentPage {
    link: Option<Link>,
    available: bool,
    /// The agent refused its settings: it serves another account (the
    /// first), whose they are.
    not_ours: bool,
    config: Option<AgentConfig>,
    status: Option<AgentStatus>,
    memory: Option<MemoryState>,
    permissions: Vec<Permission>,
    /// The language model services the agent may ask itself.
    services: Vec<Service>,
    catalog: Option<ModelCatalog>,
    catalog_asked: bool,
    catalog_error: Option<String>,
    key: String,
    reveal: bool,
    /// The key field is shown (no key yet, or replacing it).
    editing_key: bool,
    /// The outcome of saving or checking the key: (good, message).
    key_message: Option<(bool, String)>,
    checking: bool,
    name: String,
    open: Option<Open>,
    previewing: Option<String>,
    /// The Memory page is to be shown.
    open_memory: bool,
    error: Option<String>,
    loaded: bool,
    refresh_at: u64,
    /// Changes not sent yet (sliders send once they settle), and when the
    /// last was made.
    edits: Edits,
    dirty: Option<u64>,
    /// Changes sent and not yet confirmed (the agent's copy may be older),
    /// and how many requests carry them.
    sent: Edits,
    saving: u32,
    /// Show the agent's name again (a name it refused).
    reset_name: bool,
    now: u64,
}

/// How long a setting must stay unchanged before it is saved.
const SETTLE_NS: u64 = 350_000_000;

fn explain(e: AgentError) -> String {
    match e {
        AgentError::BadKey => "Deepgram did not accept this key.".into(),
        AgentError::Network => "Deepgram could not be reached. Check the Internet connection.".into(),
        AgentError::NoKey => "Add a Deepgram API key first.".into(),
        AgentError::BadConfig => "That setting is not valid.".into(),
        e => format!("The agent refused: {e}."),
    }
}

impl AgentPage {
    pub fn new() -> AgentPage {
        let link = Link::start();
        if let Some(l) = &link {
            l.send(Request::Load);
        }
        AgentPage {
            link,
            available: true,
            not_ours: false,
            config: None,
            status: None,
            memory: None,
            permissions: Vec::new(),
            services: Vec::new(),
            catalog: None,
            catalog_asked: false,
            catalog_error: None,
            key: String::new(),
            reveal: false,
            editing_key: false,
            key_message: None,
            checking: false,
            name: String::new(),
            open: None,
            previewing: None,
            open_memory: false,
            error: None,
            loaded: false,
            refresh_at: 0,
            edits: Edits::default(),
            dirty: None,
            sent: Edits::default(),
            saving: 0,
            reset_name: false,
            now: 0,
        }
    }

    /// Whether the Memory page is to be shown (asked for once).
    pub fn take_open_memory(&mut self) -> bool {
        core::mem::take(&mut self.open_memory)
    }

    /// Shows the agent's settings again (they were changed elsewhere).
    pub fn reload(&mut self) {
        self.reset_name = true;
        self.send(Request::Load);
    }

    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.link.as_ref().map(|l| l.event.raw())
    }

    /// Deepgram's catalogue, if fetched.
    pub fn catalog(&self) -> Option<&ModelCatalog> {
        self.catalog.as_ref()
    }

    fn send(&self, r: Request) {
        if let Some(l) = &self.link {
            l.send(r);
        }
    }

    /// Takes the agent's answers; returns when to look again.
    pub fn poll(&mut self, now: u64) -> u64 {
        if let Some(l) = &self.link {
            for r in l.take() {
                match r {
                    Reply::Unavailable => {
                        self.available = false;
                        self.checking = false;
                        self.previewing = None;
                        // Nothing sent reached it.
                        self.saving = 0;
                        self.sent = Edits::default();
                    }
                    Reply::State(loaded) => {
                        let Loaded { config, status, memory, permissions, services } = *loaded;
                        self.available = true;
                        for info in services {
                            match self.services.iter_mut().find(|s| s.info.id == info.id) {
                                Some(service) => service.info = info,
                                None => self.services.push(Service::new(info)),
                            }
                        }
                        if !self.loaded || self.reset_name {
                            self.name = config.name.clone();
                            self.reset_name = false;
                        }
                        self.editing_key |= !config.has_key;
                        // The agent's settings, with what the user changed
                        // and the agent has not confirmed yet over them.
                        let mut config = config;
                        self.sent.apply(&mut config);
                        self.edits.apply(&mut config);
                        self.config = Some(config);
                        self.status = Some(status);
                        self.memory = memory;
                        self.permissions = permissions;
                        self.loaded = true;
                    }
                    Reply::ServiceKeySaved(id, r) => {
                        let Some(service) = self.services.iter_mut().find(|s| s.info.id == id) else { continue };
                        match r {
                            Ok(()) => {
                                // The service says, by listing its models,
                                // whether it takes the key.
                                service.key.clear();
                                service.editing = false;
                                service.message = None;
                                service.models.clear();
                                (service.asked, service.listed) = (false, false);
                            }
                            Err(e) => {
                                println!("agent settings: the {} key is not stored ({e})", service.info.name);
                                service.message = Some((false, service.explain(e)));
                            }
                        }
                    }
                    Reply::ServiceModels(id, r) => {
                        let Some(service) = self.services.iter_mut().find(|s| s.info.id == id) else { continue };
                        service.listed = true;
                        match r {
                            Ok(models) => {
                                println!("agent settings: {} lists {} models", service.info.name, models.len());
                                service.models = models;
                                service.message = None;
                            }
                            Err(e) => {
                                println!("agent settings: {} does not list its models ({e})", service.info.name);
                                service.message = Some((false, service.explain(e)));
                            }
                        }
                    }
                    Reply::ConfigSaved(r) => {
                        self.saving = self.saving.saturating_sub(1);
                        if self.saving == 0 {
                            self.sent = Edits::default();
                        }
                        if let Err(e) = r {
                            self.error = Some(explain(e));
                            self.reset_name = true;
                            // What the agent has is shown again.
                            self.send(Request::Load);
                        }
                    }
                    Reply::KeySaved(r) => match r {
                        Ok(()) => {
                            self.key.clear();
                            self.editing_key = false;
                            self.key_message = Some((true, "Key saved. Checking it with Deepgram\u{2026}".into()));
                            self.checking = true;
                            self.send(Request::CheckKey);
                        }
                        Err(AgentError::BadConfig) => {
                            self.key_message = Some((false, "That does not look like a Deepgram API key.".into()))
                        }
                        Err(e) => self.key_message = Some((false, explain(e))),
                    },
                    Reply::KeyChecked(r) => {
                        self.checking = false;
                        self.key_message = Some(match r {
                            Ok(msg) => (true, msg),
                            Err(e) => (false, explain(e)),
                        });
                        if self.catalog.is_none() {
                            self.catalog_asked = false;
                        }
                    }
                    Reply::Catalog(r) => match r {
                        Ok(c) => {
                            self.catalog = Some(c);
                            self.catalog_error = None;
                        }
                        Err(e) => self.catalog_error = Some(explain(e)),
                    },
                    Reply::Previewed(r) => {
                        self.previewing = None;
                        if let Err(e) = r {
                            self.error = Some(explain(e));
                        }
                    }
                    Reply::Failed(AgentError::Denied) => {
                        if !self.not_ours {
                            println!("the agent serves another account: its settings are not shown");
                        }
                        self.available = true;
                        self.not_ours = true;
                    }
                    Reply::Failed(e) => self.error = Some(explain(e)),
                }
            }
        }
        self.now = now;
        if let Some(at) = self.dirty
            && now >= at + SETTLE_NS
        {
            self.flush();
        }
        // The agent's state changes while the page is open.
        if now >= self.refresh_at {
            self.refresh_at = now + 3_000_000_000;
            if self.loaded || !self.available {
                self.send(Request::Load);
            }
        }
        match self.dirty {
            Some(at) => self.refresh_at.min(at + SETTLE_NS),
            None => self.refresh_at,
        }
    }

    /// Changes a setting; it is saved once it has settled.
    fn change(&mut self, f: impl FnOnce(&mut AgentConfig)) {
        if let Some(c) = &mut self.config {
            let before = c.clone();
            f(c);
            self.edits.note(&before, c);
            self.dirty = Some(self.now);
        }
    }

    /// Sends the changes not sent yet, settled or not (the page is left, or
    /// the window closes).
    pub fn flush(&mut self) {
        self.dirty = None;
        if self.edits.is_empty() || self.link.is_none() {
            return;
        }
        let edits = core::mem::take(&mut self.edits);
        // What was sent before and not confirmed, with these over it.
        self.sent.then(&edits);
        self.saving += 1;
        self.send(Request::Edit(edits));
    }

    /// Waits (until `deadline`) for the changes sent to be confirmed: the
    /// window is about to close, and the thread sending them with it.
    pub fn finish(&mut self, deadline: u64) {
        while self.saving > 0 && runtime::time::now_ns() < deadline {
            if let Some(l) = &self.link {
                let _ = l.event.wait(abi::signals::SIGNALED, deadline);
            }
            self.poll(runtime::time::now_ns());
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, r: Rect) -> i32 {
        let t = ui.theme().clone();
        self.now = ui.now();
        ui.label(Rect::new(r.x, r.y, r.w, 36), "Agent", Font::Bold, t.title_size, t.text, Align::Left);
        let summary = if !self.available {
            String::from("The agent is not running.")
        } else if self.not_ours {
            String::from("The agent serves the computer's first account alone: its settings are that account's.")
        } else {
            match (&self.status, &self.config) {
                (Some(_), Some(c)) if !c.enabled => format!("{} is switched off.", c.name),
                (Some(s), Some(c)) if !s.configured => {
                    match self.services.iter().find(|x| x.info.id == c.think_provider) {
                        Some(service) => format!("{} needs your {} API key to answer.", c.name, service.info.name),
                        None => format!("{} needs a Deepgram API key to talk.", c.name),
                    }
                }
                (Some(s), _) if !s.detail.is_empty() && matches!(s.state, proto::agent::AgentState::Error) => {
                    s.detail.clone()
                }
                (Some(s), Some(c)) if s.written => {
                    format!("{} answers what you write in Agentic Mode (Win+A).", c.name)
                }
                (Some(_), Some(c)) if c.listen_for_name => {
                    format!(
                        "Say \u{201c}{}\u{201d}, click the circle on the taskbar or press Win+Space to talk.",
                        c.name
                    )
                }
                (Some(_), _) => String::from("Click the circle on the taskbar or press Win+Space to talk."),
                _ => String::from("Loading\u{2026}"),
            }
        };
        ui.label(Rect::new(r.x, r.y + 38, r.w, 22), &summary, Font::Regular, t.font_size, t.text_dim, Align::Left);
        let mut y = r.y + 78;
        let Some(c) = self.config.clone() else {
            return y - r.y;
        };
        // The agent itself, on or off.
        let mut on = c.enabled;
        let sw = Rect::new(r.right() - 46, r.y + 8, 44, 22);
        ui.label(
            Rect::new(sw.x - 60, r.y + 2, 50, 34),
            if on { "On" } else { "Off" },
            Font::Regular,
            t.font_size,
            t.text_dim,
            Align::Right,
        );
        if ui.toggle(sw, "agent-enabled", &mut on) {
            self.change(|c| c.enabled = on);
        }
        y = self.deepgram_card(ui, r.x, y, r.w);
        y = self.voice_card(ui, r.x, y, r.w);
        y = self.intelligence_card(ui, r.x, y, r.w);
        y = self.listening_card(ui, r.x, y, r.w);
        y = self.memory_card(ui, r.x, y, r.w);
        if !self.permissions.is_empty() {
            y = self.permissions_card(ui, r.x, y, r.w);
        }
        y - r.y
    }

    /// The page's dialogs (drawn after the scrolled content).
    pub fn overlay(&mut self, ui: &mut Ui) {
        if let Some(msg) = self.error.clone()
            && ui.message_box("Agent", &msg, &["OK"]).is_some()
        {
            self.error = None;
        }
    }

    fn card_title(ui: &mut Ui, card: Rect, icon: Icon, title: &str, subtitle: &str) {
        let t = ui.theme().clone();
        ui.icon(Rect::new(card.x + 22, card.y + 14, 28, 44), icon, 22.0, t.accent);
        ui.label(
            Rect::new(card.x + 62, card.y + 14, card.w - 84, 22),
            title,
            Font::Bold,
            t.font_size,
            t.text,
            Align::Left,
        );
        ui.label(
            Rect::new(card.x + 62, card.y + 36, card.w - 84, 20),
            subtitle,
            Font::Regular,
            t.small_size,
            t.text_dim,
            Align::Left,
        );
    }

    fn deepgram_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let c = self.config.clone().unwrap_or_else(default_config);
        let h = 74 + 56 + if self.key_message.is_some() { 26 } else { 0 };
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        Self::card_title(
            ui,
            card,
            Icon::Lock,
            "Deepgram",
            "The agent listens, thinks and speaks through Deepgram, with your API key.",
        );
        let row = card.y + 74;
        let ix = card.x + 62;
        if self.editing_key {
            let field = Rect::new(ix, row, (w - 62 - 22 - 220).min(420), 34);
            let resp = ui.password_input(field, "agent-key", &mut self.key, "Deepgram API key", self.reveal);
            if ui.button(Rect::new(field.right() + 8, row, 60, 34), if self.reveal { "Hide" } else { "Show" }) {
                self.reveal = !self.reveal;
                ui.repaint();
            }
            let save = ui.button_full(Rect::new(field.right() + 76, row, 90, 34), None, "Save", ButtonKind::Primary);
            if (save || resp.submitted) && !self.key.trim().is_empty() {
                let k = self.key.trim().to_string();
                self.send(Request::SetKey(k));
                self.key_message = Some((true, "Saving\u{2026}".into()));
            }
            if c.has_key && ui.button(Rect::new(field.right() + 174, row, 80, 34), "Cancel") {
                self.editing_key = false;
                self.key.clear();
            }
        } else {
            let text = format!("Key saved ({})", c.key_hint);
            ui.label(Rect::new(ix, row, 260, 34), &text, Font::Regular, t.font_size, t.text, Align::Left);
            let bx = card.right() - 22 - 3 * 98;
            if ui.button(Rect::new(bx, row, 90, 34), if self.checking { "Checking\u{2026}" } else { "Check" })
                && !self.checking
            {
                self.checking = true;
                self.key_message = None;
                self.send(Request::CheckKey);
            }
            if ui.button(Rect::new(bx + 98, row, 90, 34), "Replace") {
                self.editing_key = true;
                self.key_message = None;
            }
            if ui.button_full(Rect::new(bx + 196, row, 90, 34), None, "Remove", ButtonKind::Danger) {
                self.send(Request::SetKey(String::new()));
                self.key_message = None;
            }
        }
        if let Some((good, msg)) = &self.key_message {
            let color = if *good { t.text_dim } else { Color::rgba(255, 140, 120, 255) };
            ui.label(Rect::new(ix, row + 40, w - 84, 22), msg, Font::Regular, t.small_size, color, Align::Left);
        }
        y + h + 16
    }

    fn voice_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let c = self.config.clone().unwrap_or_else(default_config);
        let voices: Vec<ModelChoice> = self.catalog.as_ref().map(|k| k.voices.clone()).unwrap_or_default();
        let list_h = if self.open == Some(Open::Voices) { (voices.len().max(1) as i32) * 40 + 8 } else { 0 };
        let h = 74 + 3 * 46 + list_h + 8;
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        Self::card_title(ui, card, Icon::Speaker, "Voice", "What the agent is called, and how it sounds.");
        let ix = card.x + 62;
        let iw = w - 62 - 22;
        let mut row = card.y + 74;
        ui.label(Rect::new(ix, row, 140, 34), "Name", Font::Regular, t.font_size, t.text, Align::Left);
        let field = Rect::new(ix + 150, row, 220, 34);
        let resp = ui.text_input(field, "agent-name", &mut self.name, "Veda");
        let trimmed = self.name.trim().to_string();
        if (resp.submitted || (!resp.focused && trimmed != c.name))
            && !trimmed.is_empty()
            && trimmed.chars().count() <= 24
            && trimmed != c.name
        {
            self.change(|c| c.name = trimmed.clone());
        }
        row += 46;
        ui.label(Rect::new(ix, row, 140, 34), "Voice", Font::Regular, t.font_size, t.text, Align::Left);
        let current = voices.iter().find(|v| v.id == c.voice);
        let label = match current {
            Some(v) => format!("{} \u{2014} {}", v.name, v.detail),
            None => voice_name(&c.voice),
        };
        let font = ui.ctx.font(Font::Regular);
        let label = ui.ctx.text.ellipsize(font, t.font_size, &label, (iw - 150 - 210) as f32);
        ui.label(
            Rect::new(ix + 150, row, iw - 150 - 210, 34),
            &label,
            Font::Regular,
            t.font_size,
            t.text_dim,
            Align::Left,
        );
        let busy = self.previewing.is_some();
        if ui.button(Rect::new(card.right() - 22 - 200, row, 96, 34), if busy { "Playing\u{2026}" } else { "Listen" })
            && !busy
        {
            self.previewing = Some(c.voice.clone());
            self.send(Request::Preview(c.voice.clone()));
        }
        if ui.button(
            Rect::new(card.right() - 22 - 96, row, 96, 34),
            if self.open == Some(Open::Voices) { "Done" } else { "Change" },
        ) {
            self.open = if self.open == Some(Open::Voices) { None } else { Some(Open::Voices) };
            self.want_catalog();
            ui.repaint();
        }
        row += 46;
        if self.open == Some(Open::Voices) {
            if voices.is_empty() {
                let msg = self.catalog_error.clone().unwrap_or_else(|| "Loading the voices\u{2026}".into());
                ui.label(Rect::new(ix, row, iw, 32), &msg, Font::Regular, t.small_size, t.text_dim, Align::Left);
                row += 40;
            }
            for v in &voices {
                let rr = Rect::new(ix, row, iw, 38);
                let resp = ui.interact(ui.id(&format!("voice-{}", v.id)), rr);
                ui.row_background(
                    rr,
                    ui::RowState { selected: v.id == c.voice, hovered: resp.hovered, focused: false },
                );
                ui.label(Rect::new(rr.x + 12, rr.y, 130, 38), &v.name, Font::Bold, t.font_size, t.text, Align::Left);
                let detail = ui.ctx.text.ellipsize(font, t.small_size, &v.detail, (rr.w - 160 - 50) as f32);
                ui.label(
                    Rect::new(rr.x + 150, rr.y, rr.w - 200, 38),
                    &detail,
                    Font::Regular,
                    t.small_size,
                    t.text_dim,
                    Align::Left,
                );
                if ui.icon_button(Rect::new(rr.right() - 40, rr.y + 2, 34, 34), Icon::Play, "Listen")
                    && self.previewing.is_none()
                {
                    self.previewing = Some(v.id.clone());
                    self.send(Request::Preview(v.id.clone()));
                } else if resp.clicked && v.id != c.voice {
                    let id = v.id.clone();
                    self.change(|c| c.voice = id);
                }
                row += 40;
            }
            row += 8;
        }
        ui.label(Rect::new(ix, row, 140, 34), "Speaking rate", Font::Regular, t.font_size, t.text, Align::Left);
        let mut speed = c.speed;
        if ui.slider(Rect::new(ix + 150, row, (iw - 150 - 70).min(320), 34), "agent-speed", &mut speed, 0.7, 1.5) {
            let s = (speed * 20.0).round() / 20.0;
            if (s - c.speed).abs() > 0.001 {
                self.change(|c| c.speed = s);
            }
        }
        ui.label(
            Rect::new(ix + 150 + (iw - 150 - 70).min(320) + 10, row, 60, 34),
            &format!("{:.2}\u{00d7}", c.speed),
            Font::Regular,
            t.small_size,
            t.text_dim,
            Align::Left,
        );
        y + h + 16
    }

    fn intelligence_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let c = self.config.clone().unwrap_or_else(default_config);
        let models: Vec<ModelChoice> = self.catalog.as_ref().map(|k| k.think.clone()).unwrap_or_default();
        let listen: Vec<ModelChoice> = self.catalog.as_ref().map(|k| k.listen.clone()).unwrap_or_else(default_listen);
        // With the models of Deepgram's, one of this computer's (its row,
        // and a line on what it changes) and those of the services the
        // agent asks itself, after a line on them.
        let services_h = 40 + self.services.iter().map(Service::height).sum::<i32>();
        let list_h = if self.open == Some(Open::Models) {
            (models.len().max(1) as i32) * 36 + 44 + 36 + 40 + services_h
        } else {
            0
        };
        let h = 74 + 46 + list_h + 30 + listen.len() as i32 * 38 + 14;
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        Self::card_title(
            ui,
            card,
            Icon::Cpu,
            "Intelligence",
            "The language model the agent thinks with, and how it understands speech.",
        );
        let ix = card.x + 62;
        let iw = w - 62 - 22;
        let mut row = card.y + 74;
        ui.label(Rect::new(ix, row, 140, 34), "Language model", Font::Regular, t.font_size, t.text, Align::Left);
        let current = models.iter().find(|m| m.id == c.think_model && m.provider == c.think_provider);
        let local = c.think_provider == LOCAL;
        let service = self.services.iter().find(|s| s.info.id == c.think_provider);
        let label = match (service, current) {
            _ if local => String::from("A model on this computer \u{00b7} in writing only"),
            (Some(s), _) => {
                let model = s.models.iter().find(|m| m.id == c.think_model).map_or(&c.think_model, |m| &m.name);
                format!("{model} \u{00b7} {} \u{00b7} in writing only", s.info.name)
            }
            (None, Some(m)) if !m.detail.is_empty() => format!("{} \u{00b7} {} tier", m.name, m.detail),
            (None, Some(m)) => m.name.clone(),
            (None, None) => c.think_model.clone(),
        };
        ui.label(
            Rect::new(ix + 150, row, iw - 150 - 110, 34),
            &label,
            Font::Regular,
            t.font_size,
            t.text_dim,
            Align::Left,
        );
        if ui.button(
            Rect::new(card.right() - 22 - 96, row, 96, 34),
            if self.open == Some(Open::Models) { "Done" } else { "Change" },
        ) {
            self.open = if self.open == Some(Open::Models) { None } else { Some(Open::Models) };
            self.want_catalog();
            ui.repaint();
        }
        row += 46;
        if self.open == Some(Open::Models) {
            // A model on this computer, before Deepgram's: which one is
            // chosen on the Language models page.
            {
                let rr = Rect::new(ix, row, iw, 34);
                let resp = ui.interact(ui.id("model-on-this-computer"), rr);
                ui.row_background(rr, ui::RowState { selected: local, hovered: resp.hovered, focused: false });
                let name = "A model on this computer";
                ui.label(
                    Rect::new(rr.x + 12, rr.y, rr.w - 200, 34),
                    name,
                    Font::Regular,
                    t.font_size,
                    t.text,
                    Align::Left,
                );
                let how = "No Deepgram \u{00b7} in writing only";
                ui.label(
                    Rect::new(rr.right() - 240, rr.y, 228, 34),
                    how,
                    Font::Regular,
                    t.small_size,
                    t.text_dim,
                    Align::Right,
                );
                if resp.clicked && !local {
                    println!("agent settings: the agent thinks with a model on this computer");
                    self.change(|c| {
                        c.think_model = LOCAL_MODEL.into();
                        c.think_provider = LOCAL.into();
                    });
                }
                row += 36;
                ui.paragraph(
                    Rect::new(ix, row, iw, 36),
                    "With a model on this computer the agent answers what you write in Agentic Mode, and neither \
                     listens nor speaks: speech is Deepgram's. Models are fetched on the Language models page.",
                    t.small_size,
                    t.text_dim,
                );
                row += 40;
            }
            row = self.services_rows(ui, &c, ix, row, iw);
            ui.paragraph(
                Rect::new(ix, row, iw, 36),
                "Deepgram's: Standard models cost less per minute of conversation; Advanced models are larger.",
                t.small_size,
                t.text_dim,
            );
            row += 36;
            if models.is_empty() {
                let msg = self.catalog_error.clone().unwrap_or_else(|| "Loading the models\u{2026}".into());
                ui.label(Rect::new(ix, row, iw, 32), &msg, Font::Regular, t.small_size, t.text_dim, Align::Left);
                row += 36;
            }
            let mut sorted = models.clone();
            sorted.sort_by_key(|m| (m.detail != "Standard", m.provider.clone(), m.name.clone()));
            for m in &sorted {
                let rr = Rect::new(ix, row, iw, 34);
                let resp = ui.interact(ui.id(&format!("model-{}-{}", m.provider, m.id)), rr);
                let selected = m.id == c.think_model && m.provider == c.think_provider;
                ui.row_background(rr, ui::RowState { selected, hovered: resp.hovered, focused: false });
                ui.label(
                    Rect::new(rr.x + 12, rr.y, rr.w - 200, 34),
                    &m.name,
                    Font::Regular,
                    t.font_size,
                    t.text,
                    Align::Left,
                );
                let tier = if m.detail.is_empty() {
                    provider_name(&m.provider).to_string()
                } else {
                    format!("{} \u{00b7} {}", provider_name(&m.provider), m.detail)
                };
                ui.label(
                    Rect::new(rr.right() - 200, rr.y, 188, 34),
                    &tier,
                    Font::Regular,
                    t.small_size,
                    t.text_dim,
                    Align::Right,
                );
                if resp.clicked && !selected {
                    let (id, p) = (m.id.clone(), m.provider.clone());
                    self.change(|c| {
                        c.think_model = id;
                        c.think_provider = p;
                    });
                }
                row += 36;
            }
            row += 8;
        }
        ui.label(Rect::new(ix, row, iw, 26), "Speech recognition", Font::Regular, t.font_size, t.text, Align::Left);
        row += 30;
        for l in &listen {
            let rr = Rect::new(ix, row, iw, 34);
            let resp = ui.interact(ui.id(&format!("listen-{}", l.id)), rr);
            let selected = l.id == c.listen_model;
            ui.row_background(rr, ui::RowState { selected, hovered: resp.hovered, focused: false });
            ui.label(Rect::new(rr.x + 12, rr.y, 160, 34), &l.name, Font::Regular, t.font_size, t.text, Align::Left);
            ui.label(
                Rect::new(rr.x + 170, rr.y, rr.w - 180, 34),
                &l.detail,
                Font::Regular,
                t.small_size,
                t.text_dim,
                Align::Left,
            );
            if resp.clicked && !selected {
                let id = l.id.clone();
                self.change(|c| c.listen_model = id);
            }
            row += 38;
        }
        y + h + 16
    }

    /// The services the agent asks itself, in the list of models: for
    /// each, its key (typed here, kept by the agent, shown again by its
    /// last characters alone) and, with a key, the models the service
    /// lists for it. Returns the row after them.
    fn services_rows(&mut self, ui: &mut Ui, c: &AgentConfig, ix: i32, row: i32, iw: i32) -> i32 {
        let t = ui.theme().clone();
        let mut row = row;
        ui.paragraph(
            Rect::new(ix, row, iw, 36),
            "A service's model: the agent asks the service itself, with your own key for it. The key is kept on this \
             computer and goes to that service alone. The agent answers what you write in Agentic Mode.",
            t.small_size,
            t.text_dim,
        );
        row += 40;
        let mut services = core::mem::take(&mut self.services);
        let mut requests = Vec::new();
        let mut chosen = None;
        for s in &mut services {
            let (id, name) = (s.info.id.clone(), s.info.name.clone());
            ui.label(Rect::new(ix + 12, row, 200, 34), &name, Font::Bold, t.font_size, t.text, Align::Left);
            let right = ix + iw;
            if s.field() && !s.info.has_key {
                let needs = "Needs your API key";
                ui.label(
                    Rect::new(right - 252, row, 240, 34),
                    needs,
                    Font::Regular,
                    t.small_size,
                    t.text_dim,
                    Align::Right,
                );
            } else if !s.field() {
                let saved = format!("Key saved ({})", s.info.key_hint);
                ui.label(
                    Rect::new(right - 440, row, 240, 34),
                    &saved,
                    Font::Regular,
                    t.small_size,
                    t.text_dim,
                    Align::Right,
                );
                if ui.button(Rect::new(right - 188, row, 90, 34), "Replace") {
                    s.editing = true;
                    s.message = None;
                    ui.repaint();
                }
                if ui.button_full(Rect::new(right - 90, row, 90, 34), None, "Remove", ButtonKind::Danger) {
                    println!("agent settings: removing the {name} key");
                    requests.push(Request::SetServiceKey(id.clone(), String::new()));
                    s.message = None;
                }
            }
            row += 36;
            if s.field() {
                let field = Rect::new(ix + 12, row, (iw - 12 - 250).min(420), 34);
                let placeholder = format!("{name} API key");
                let resp = ui.password_input(field, &format!("service-key-{id}"), &mut s.key, &placeholder, s.reveal);
                if ui.button(Rect::new(field.right() + 8, row, 60, 34), if s.reveal { "Hide" } else { "Show" }) {
                    s.reveal = !s.reveal;
                    ui.repaint();
                }
                let save =
                    ui.button_full(Rect::new(field.right() + 76, row, 80, 34), None, "Save", ButtonKind::Primary);
                if (save || resp.submitted) && !s.key.trim().is_empty() {
                    requests.push(Request::SetServiceKey(id.clone(), s.key.trim().to_string()));
                    s.message = Some((true, "Saving\u{2026}".into()));
                }
                if s.info.has_key && ui.button(Rect::new(field.right() + 164, row, 80, 34), "Cancel") {
                    s.editing = false;
                    s.key.clear();
                    s.message = None;
                    ui.repaint();
                }
                row += 40;
            }
            if let Some((good, message)) = &s.message {
                let color = if *good { t.text_dim } else { Color::rgba(255, 140, 120, 255) };
                ui.label(
                    Rect::new(ix + 12, row, iw - 24, 22),
                    message,
                    Font::Regular,
                    t.small_size,
                    color,
                    Align::Left,
                );
                row += 24;
            }
            // With a key, the service lists what the key may use.
            if s.info.has_key && !s.asked {
                s.asked = true;
                requests.push(Request::ServiceModels(id.clone()));
            }
            if s.info.has_key && s.models.is_empty() && !s.listed {
                let loading = "Loading the models\u{2026}";
                ui.label(
                    Rect::new(ix + 24, row, iw - 36, 34),
                    loading,
                    Font::Regular,
                    t.small_size,
                    t.text_dim,
                    Align::Left,
                );
                row += 36;
            }
            for m in s.models.iter().filter(|_| s.info.has_key) {
                let rr = Rect::new(ix, row, iw, 34);
                let resp = ui.interact(ui.id(&format!("model-{id}-{}", m.id)), rr);
                let selected = c.think_provider == id && c.think_model == m.id;
                ui.row_background(rr, ui::RowState { selected, hovered: resp.hovered, focused: false });
                ui.label(
                    Rect::new(rr.x + 24, rr.y, rr.w - 300, 34),
                    &m.name,
                    Font::Regular,
                    t.font_size,
                    t.text,
                    Align::Left,
                );
                // What the service calls it, where that is not its name.
                if m.id != m.name {
                    ui.label(
                        Rect::new(rr.right() - 270, rr.y, 258, 34),
                        &m.id,
                        Font::Regular,
                        t.small_size,
                        t.text_dim,
                        Align::Right,
                    );
                }
                if resp.clicked && !selected {
                    chosen = Some((id.clone(), m.id.clone()));
                }
                row += 36;
            }
            row += 8;
        }
        self.services = services;
        for request in requests {
            self.send(request);
        }
        if let Some((provider, model)) = chosen {
            println!("agent settings: the agent thinks with {model} of {provider}");
            self.change(|c| {
                c.think_model = model;
                c.think_provider = provider;
            });
        }
        row
    }

    fn listening_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let c = self.config.clone().unwrap_or_else(default_config);
        let h = 74 + 46 + 46 + 40;
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        Self::card_title(ui, card, Icon::Mic, "Listening", "When the agent listens, and for how long.");
        let ix = card.x + 62;
        let iw = w - 62 - 22;
        let mut row = card.y + 74;
        ui.label(
            Rect::new(ix, row, iw - 60, 34),
            &format!("Answer when someone says \u{201c}{}\u{201d}", c.name),
            Font::Regular,
            t.font_size,
            t.text,
            Align::Left,
        );
        let mut on = c.listen_for_name;
        if ui.toggle(Rect::new(card.right() - 66, row + 6, 44, 22), "agent-listen-name", &mut on) {
            self.change(|c| c.listen_for_name = on);
        }
        row += 46;
        ui.label(
            Rect::new(ix, row, 260, 34),
            "End a quiet conversation after",
            Font::Regular,
            t.font_size,
            t.text,
            Align::Left,
        );
        let mut secs = c.idle_timeout_s as f32;
        let sw = (iw - 270 - 70).clamp(120, 300);
        if ui.slider(Rect::new(ix + 270, row, sw, 34), "agent-idle", &mut secs, 10.0, 300.0) {
            let s = ((secs / 5.0).round() * 5.0) as u32;
            if s != c.idle_timeout_s {
                self.change(|c| c.idle_timeout_s = s);
            }
        }
        ui.label(
            Rect::new(ix + 270 + sw + 10, row, 70, 34),
            &format!("{} s", c.idle_timeout_s),
            Font::Regular,
            t.small_size,
            t.text_dim,
            Align::Left,
        );
        row += 46;
        ui.paragraph(
            Rect::new(ix, row, iw, 36),
            "While waiting for its name, speech near the computer is sent to Deepgram to be recognised. Conversations are billed by Deepgram per minute.",
            t.small_size,
            t.text_faint,
        );
        y + h + 16
    }

    /// What the agent's memory is like, and the way to the Memory page.
    fn memory_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let h = 74 + 46;
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        let name = self.config.as_ref().map_or("The agent", |c| c.name.as_str()).to_string();
        Self::card_title(
            ui,
            card,
            Icon::Heart,
            "Memory",
            &format!("What {name} remembers about you, and what it may learn."),
        );
        let ix = card.x + 62;
        let iw = w - 62 - 22;
        let state = match self.memory {
            None => String::new(),
            Some(m) => {
                let known = match m.total {
                    0 => String::from("Nothing remembered yet."),
                    1 => String::from("One memory."),
                    n => format!("{n} memories."),
                };
                match (m.learn, m.recall) {
                    (_, false) => format!("{known} Not used now."),
                    (false, true) => format!("{known} Learning is paused."),
                    (true, true) => format!("{known} Learning from your conversations."),
                }
            }
        };
        ui.label(
            Rect::new(ix + 4, card.y + 72, iw - 150, 34),
            &state,
            Font::Regular,
            t.font_size,
            t.text_dim,
            Align::Left,
        );
        if ui.button_full(
            Rect::new(card.right() - 22 - 140, card.y + 72, 140, 34),
            Some(Icon::ChevronRight),
            "Open Memory",
            ButtonKind::Secondary,
        ) {
            self.open_memory = true;
            ui.repaint();
        }
        y + h + 16
    }

    fn permissions_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let h = 74 + self.permissions.len() as i32 * 40 + 8;
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        Self::card_title(ui, card, Icon::Check, "Always allowed", "Actions the agent may do without asking each time.");
        let ix = card.x + 62;
        let iw = w - 62 - 22;
        let mut row = card.y + 74;
        let mut revoke = None;
        for p in &self.permissions {
            ui.label(Rect::new(ix + 4, row, iw - 120, 36), &p.label, Font::Regular, t.font_size, t.text, Align::Left);
            if ui.button(Rect::new(card.right() - 22 - 100, row + 1, 100, 34), "Ask again") {
                revoke = Some(p.key.clone());
            }
            row += 40;
        }
        if let Some(k) = revoke {
            self.permissions.retain(|p| p.key != k);
            self.send(Request::Revoke(k));
            ui.repaint();
        }
        y + h + 16
    }

    fn want_catalog(&mut self) {
        if !self.catalog_asked && self.catalog.is_none() {
            self.catalog_asked = true;
            self.catalog_error = None;
            self.send(Request::Catalog);
        }
    }
}

fn default_config() -> AgentConfig {
    AgentConfig {
        enabled: true,
        name: "Veda".into(),
        listen_model: "flux-general-en".into(),
        think_provider: "open_ai".into(),
        think_model: "gpt-4.1-mini".into(),
        voice: "aura-2-helena-en".into(),
        speed: 1.0,
        listen_for_name: true,
        idle_timeout_s: 40,
        has_key: false,
        key_hint: String::new(),
    }
}

fn default_listen() -> Vec<ModelChoice> {
    [
        ("flux-general-en", "Flux", "English, knows when you have finished speaking"),
        ("nova-3", "Nova-3", "English, general recognition"),
    ]
    .iter()
    .map(|(id, name, d)| ModelChoice {
        id: (*id).into(),
        name: (*name).into(),
        provider: String::new(),
        detail: (*d).into(),
    })
    .collect()
}

/// The language-model provider that is this computer, and the model of
/// it that is whichever the models service has ready (`agent::local` in
/// the agent service).
const LOCAL: &str = "local";
const LOCAL_MODEL: &str = "auto";

fn provider_name(p: &str) -> &str {
    match p {
        "open_ai" => "OpenAI",
        "anthropic" => "Anthropic",
        "google" => "Google",
        "nvidia" => "NVIDIA",
        other => other,
    }
}

/// "aura-2-helena-en" → "Helena".
fn voice_name(id: &str) -> String {
    let core = id.trim_start_matches("aura-2-").trim_end_matches("-en");
    let mut out = String::new();
    let mut chars = core.chars();
    if let Some(c) = chars.next() {
        out.extend(c.to_uppercase());
        out.push_str(chars.as_str());
    }
    out
}
