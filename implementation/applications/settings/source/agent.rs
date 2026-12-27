// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The "Agent" page: the voice agent as an OS setting, and the way to the
//! two pages that belong to it.
//!
//! * **The agent**: on or off, its name, whether it has a voice on this
//!   computer (which is fetched here: [`ModelsPage::voice`]), and whether it
//!   answers to its name.
//! * **Language model** and **Memory**: what it thinks with and what it
//!   remembers, in a line each, and the way to the page of each
//!   ([`crate::models`], [`crate::memory`]).
//! * **Advanced**, folded away until it is wanted: how long a quiet
//!   conversation lasts, the voice's files, the actions the user allowed for
//!   good, which can be asked about again, and the folders the user trusts.
//!   Folded, it says how much has been allowed.
//!
//! The services whose models the agent may think with (Anthropic's,
//! OpenAI's) show on the Language model page and are looked after here
//! ([`AgentPage::services_card`]), as the agent's settings are: the user's
//! key for one is typed there, kept by the agent, and never shown again; the
//! service lists the models the key may use. With a key for a service and
//! nothing else to think with, the agent is set to the service's usual
//! model: whoever gives it a key can talk to it.
//!
//! Requests go to the agent service from a background thread (a service
//! is asked for its models over the network), so the page never freezes.
//!
//! What the user changes is sent once it settles, as the fields changed
//! ([`Edits`]): the agent's settings are read again and only those fields
//! written over them, so that a change made meanwhile elsewhere (the voice
//! agent asking Settings to rename it) stays. Changes not sent yet are sent
//! when the page is left, and before the window closes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use proto::agent::{AgentConfig, AgentError, AgentState, AgentStatus, ModelChoice, Permission, ThinkService, agent};
use runtime::object::Event;
use ui::{Align, ButtonKind, Color, Font, Icon, Rect, Ui};

use crate::Section;
use crate::graphics::{capitalised, wrapped_height};
use crate::models::{Local, ModelsPage};
use crate::rows::{self, End, Row, SIDE, WORDS};

enum Request {
    Load,
    /// Writes these fields over the agent's settings as they are.
    Edit(Edits),
    Revoke(String),
    /// Trusts the folder at this path (as the user wrote it): the agent
    /// builds and runs programs there without asking.
    Trust(String),
    /// No longer trusts the folder at this path.
    Distrust(String),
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
    /// And whether a language model is on this computer.
    ServiceKeySaved(String, Result<(), AgentError>, bool),
    ServiceModels(String, Result<Vec<ModelChoice>, AgentError>),
    ConfigSaved(Result<(), AgentError>),
    /// The folder now trusted, as the agent keeps it.
    Trusted(Result<String, AgentError>),
    Failed(AgentError),
}

/// What the agent says of itself when asked.
struct Loaded {
    config: AgentConfig,
    status: AgentStatus,
    memory: Option<MemoryState>,
    permissions: Vec<Permission>,
    trusted: Vec<String>,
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
        // Refreshes pile up while a slow request (a service's models) runs.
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
        Request::Revoke(k) => {
            if c.revoke(k).is_err() {
                return false;
            }
            true
        }
        Request::Trust(folder) => match c.trust(folder) {
            Ok(r) => {
                push(Reply::Trusted(r));
                true
            }
            Err(_) => return false,
        },
        Request::Distrust(folder) => {
            if c.distrust(folder).is_err() {
                return false;
            }
            true
        }
        Request::SetServiceKey(service, key) => match c.set_service_key(service.clone(), key) {
            Ok(r) => {
                push(Reply::ServiceKeySaved(service, r, crate::models::one_is_here()));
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
        let Ok(trusted) = c.trusted() else { return false };
        let Ok(services) = c.services() else { return false };
        push(Reply::State(Box::new(Loaded {
            config,
            status,
            memory: memory.ok().map(|m| MemoryState { total: m.total, learn: m.learn, recall: m.recall }),
            permissions: permissions.unwrap_or_default(),
            trusted: trusted.unwrap_or_default(),
            services: services.unwrap_or_default(),
        })));
    }
    true
}

/// What the page says of the agent's memory.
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
    /// The key field is shown, whether it was only just opened, and what is
    /// typed in it.
    adding: bool,
    opened: bool,
    key: String,
    reveal: bool,
    /// The outcome of saving the key or listing the models: (good, message).
    message: Option<(bool, String)>,
    /// The models the key may use, once the service has listed them.
    models: Vec<ModelChoice>,
    asked: bool,
    /// Not before this: it could not be reached a moment ago.
    ask_at: u64,
    listed: bool,
    /// All its models are shown, however many.
    all: bool,
    /// The key was just saved here, and whether a language model was on
    /// this computer then: the service has not said yet that it takes it.
    saved: Option<bool>,
}

/// What the user does in a service's part of the page.
enum Act {
    /// Stores this key for it (an empty one: removes the one stored).
    Key(String),
    /// Has the agent think with this model of its.
    Choose(String),
}

/// A service with more models than this shows two at first: the one the
/// agent thinks with, and the service's usual one.
const FEW: usize = 6;
/// The height of a model's row in a service's list, and of the key field's.
const MODEL_H: i32 = 36;
const KEY_H: i32 = 44;
/// The widths of the buttons that add a key or another one, and remove it.
const KEY_W: i32 = 92;
const REMOVE_W: i32 = 86;

impl Service {
    fn new(info: ThinkService) -> Service {
        Service {
            info,
            adding: false,
            opened: false,
            key: String::new(),
            reveal: false,
            message: None,
            models: Vec::new(),
            asked: false,
            ask_at: 0,
            listed: false,
            all: false,
            saved: None,
        }
    }

    /// The models it shows; `used` is the one the agent thinks with, if that
    /// is one of its.
    fn shown(&self, used: Option<&str>) -> Vec<ModelChoice> {
        let every = self.all || self.models.len() <= FEW;
        let first = |m: &&ModelChoice| every || used == Some(m.id.as_str()) || m.id == self.info.model;
        self.models.iter().filter(first).cloned().collect()
    }

    /// How the key for it stands, in words; `used` is the model of its that
    /// the agent is set to, if it is to one.
    fn about(&self, used: Option<&str>) -> String {
        match (self.info.has_key, used) {
            (true, _) if self.info.key_came => format!("A key came with this system ({}).", self.info.key_hint),
            (true, _) => format!("Your key is saved ({}).", self.info.key_hint),
            (false, Some(_)) => String::from("The agent needs your API key to answer."),
            (false, None) => String::from("Needs your API key."),
        }
    }

    /// The row it begins with, with room for its buttons: its name, and
    /// `about` ([`Service::about`]) under that.
    fn row<'a>(&'a self, about: &'a str, used: Option<&str>) -> Row<'a> {
        let side = match (self.adding, self.info.has_key) {
            (true, _) => 0,
            (false, true) => KEY_W + 8 + REMOVE_W,
            (false, false) => KEY_W,
        };
        let attention = !self.info.has_key && used.is_some();
        Row { title: &self.info.name, about, attention, end: End::Control(side), ..Row::default() }
    }

    /// How many rows its models take: with one that unfolds the rest of
    /// many, or one that says they are on their way.
    fn model_rows(&self, used: Option<&str>) -> i32 {
        match (self.info.has_key, self.models.len()) {
            (false, _) => 0,
            (true, 0) => i32::from(!self.listed),
            (true, n) => self.shown(used).len() as i32 + i32::from(n > FEW),
        }
    }

    /// How high it is in a card `w` wide.
    fn height(&self, ui: &Ui, w: i32, used: Option<&str>) -> i32 {
        let small = ui.theme().small_size;
        let message = self.message.as_ref().map_or(0, |(_, m)| wrapped_height(ui, m, small, w - 2 * SIDE) + 12);
        let models = self.model_rows(used);
        self.row(&self.about(used), used).height(ui, w)
            + if self.adding { KEY_H } else { 0 }
            + message
            + if models > 0 { models * MODEL_H + 10 } else { 0 }
    }

    /// Draws it in `r`, as high as [`Service::height`] has it: its name with
    /// how its key stands, the field a key is typed in while one is, and its
    /// models. Returns what the user did.
    fn draw(&mut self, ui: &mut Ui, r: Rect, used: Option<&str>) -> Option<Act> {
        let t = ui.theme().clone();
        let about = self.about(used);
        let row = self.row(&about, used);
        let row_h = row.height(ui, r.w);
        let (place, _) = row.draw(ui, Rect::new(r.x, r.y, r.w, row_h));
        let (x, w) = (r.x + SIDE, r.w - 2 * SIDE);
        let mut y = r.y + row_h;
        let mut act = None;
        let field = format!("service-key-{}", self.info.id);
        if self.adding {
            act = self.key_field(ui, Rect::new(x, y, w, 34), &field);
            y += KEY_H;
            // It may have opened below what the window shows of the page.
            if core::mem::take(&mut self.opened) {
                ui.scroll_by(crate::MODELS_AREA, (y - ui.rect().bottom()).max(0));
                ui.repaint();
            }
        } else {
            // (Nothing is typed in it any more.)
            ui.blur_text_input(&field);
            let label = if self.info.has_key { "Replace" } else { "Add key" };
            if ui.button(Rect { w: KEY_W, ..place }, label) {
                (self.adding, self.opened) = (true, true);
                self.message = None;
                ui.focus_text_input(&field);
                ui.repaint();
            }
            let remove = Rect::new(place.right() - REMOVE_W, place.y, REMOVE_W, place.h);
            if self.info.has_key && ui.button(remove, "Remove") {
                println!("agent settings: removing the {} key", self.info.name);
                self.message = None;
                act = Some(Act::Key(String::new()));
            }
        }
        if let Some((good, message)) = &self.message {
            let h = wrapped_height(ui, message, t.small_size, w);
            let colour = if *good { t.text_dim } else { Color::rgba(255, 140, 120, 255) };
            ui.paragraph(Rect::new(x, y, w, h), message, t.small_size, colour);
            y += h + 12;
        }
        self.draw_models(ui, Rect::new(r.x, y, r.w, r.bottom() - y), used).or(act)
    }

    /// The field a key is typed in, with its buttons, in `r`.
    fn key_field(&mut self, ui: &mut Ui, r: Rect, id_label: &str) -> Option<Act> {
        let field = Rect::new(r.x, r.y, (r.w - 238).min(420), r.h);
        let placeholder = format!("{} API key", self.info.name);
        let resp = ui.password_input(field, id_label, &mut self.key, &placeholder, self.reveal);
        if ui.button(Rect::new(field.right() + 8, r.y, 62, r.h), if self.reveal { "Hide" } else { "Show" }) {
            self.reveal = !self.reveal;
            ui.repaint();
        }
        let save = ui.button_full(Rect::new(field.right() + 78, r.y, 72, r.h), None, "Save", ButtonKind::Primary);
        if ui.button(Rect::new(field.right() + 158, r.y, 80, r.h), "Cancel") {
            self.close_field();
            ui.repaint();
            return None;
        }
        let key = self.key.trim().to_string();
        if !(save || resp.submitted) || key.is_empty() {
            return None;
        }
        self.message = Some((true, "Saving\u{2026}".into()));
        // (The card has room for that line from the next frame.)
        ui.repaint();
        Some(Act::Key(key))
    }

    /// The key field goes, with what was typed in it.
    fn close_field(&mut self) {
        self.adding = false;
        self.reveal = false;
        self.key.clear();
        self.message = None;
    }

    /// The models the service lists for the key, from the top of `r`: a click
    /// has the agent think with one.
    fn draw_models(&mut self, ui: &mut Ui, r: Rect, used: Option<&str>) -> Option<Act> {
        if self.model_rows(used) == 0 {
            return None;
        }
        let t = ui.theme().clone();
        // The mark of the one chosen has the room before the names.
        let row = |i: usize| Rect::new(r.x + 10, r.y + i as i32 * MODEL_H, r.w - 20, MODEL_H - 2);
        let words = |i: usize| row(i).inset(SIDE - 10 + 26, 0, SIDE - 10, 0);
        if self.models.is_empty() {
            let wait = "Loading the models\u{2026}";
            ui.label(words(0), wait, Font::Regular, t.small_size, t.text_dim, Align::Left);
            return None;
        }
        let mut act = None;
        let shown = self.shown(used);
        for (i, m) in shown.iter().enumerate() {
            let resp = ui.interact(ui.id(&format!("model-{}-{}", self.info.id, m.id)), row(i));
            let selected = used == Some(m.id.as_str());
            ui.row_background(row(i), ui::RowState { selected, hovered: resp.hovered, focused: false });
            if selected {
                ui.icon(Rect::new(r.x + SIDE, row(i).y, 18, row(i).h), Icon::Check, 16.0, t.success);
            }
            ui.label(words(i), &m.name, Font::Regular, t.font_size, t.text, Align::Left);
            // What the service calls it, where that is not its name and
            // there is room.
            let name_w = ui.measure(&m.name, Font::Regular, t.font_size) as i32;
            let id_w = ui.measure(&m.id, Font::Regular, t.small_size) as i32;
            if m.id != m.name && name_w + 24 + id_w < words(i).w {
                ui.label(words(i), &m.id, Font::Regular, t.small_size, t.text_faint, Align::Right);
            }
            if resp.clicked && !selected {
                act = Some(Act::Choose(m.id.clone()));
            }
        }
        if self.models.len() > FEW {
            let i = shown.len();
            let resp = ui.interact(ui.id(&format!("models-{}", self.info.id)), row(i));
            ui.row_background(row(i), ui::RowState { selected: false, hovered: resp.hovered, focused: false });
            let (label, arrow) = match self.all {
                true => (String::from("Fewer models"), Icon::ChevronUp),
                false => (format!("All {} models", self.models.len()), Icon::ChevronDown),
            };
            ui.label(words(i), &label, Font::Regular, t.font_size, t.text_dim, Align::Left);
            ui.icon(Rect::new(words(i).right() - 16, row(i).y, 16, row(i).h), arrow, 16.0, t.text_dim);
            if resp.clicked {
                self.all = !self.all;
                ui.repaint();
            }
        }
        act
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

/// Settings changed on the page: the fields, and what they were changed to.
#[derive(Debug, Clone, Default, PartialEq)]
struct Edits {
    enabled: Option<bool>,
    name: Option<String>,
    /// The language model's provider and model, changed together.
    think: Option<(String, String)>,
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
        if (&before.think_provider, &before.think_model) != (&after.think_provider, &after.think_model) {
            self.think = Some((after.think_provider.clone(), after.think_model.clone()));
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
        self.think = l.think.or(self.think.take());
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
        if let Some((provider, model)) = &self.think {
            c.think_provider = provider.clone();
            c.think_model = model.clone();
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
    /// The folders the user trusts, what is being written as the next
    /// one, and why the last one written was not taken.
    trusted: Vec<String>,
    trust_folder: String,
    trust_message: Option<String>,
    /// The language model services the agent may ask itself.
    services: Vec<Service>,
    name: String,
    /// What is under "Advanced" is unfolded.
    advanced: bool,
    /// The page one of the rows leads to, once it was clicked.
    next: Option<Section>,
    error: Option<String>,
    loaded: bool,
    /// The language model the agent said last that it thinks with: its
    /// provider, and what that calls it.
    thinks: Option<(String, String)>,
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

/// What answering to its name means, once there is a voice and before.
const LISTENS: &str = "What is said near the computer is recognised on the computer itself.";
const LISTENS_LATER: &str =
    "Once the voice is here. What is said near the computer is recognised on the computer itself.";

/// How long a setting must stay unchanged before it is saved.
const SETTLE_NS: u64 = 350_000_000;
/// A service that could not be reached is asked again this long after, while
/// the page is shown: the network may still be coming up, or the user joins
/// one.
const ASK_AGAIN_NS: u64 = 5_000_000_000;

fn explain(e: AgentError) -> String {
    match e {
        AgentError::BadKey => "The service did not accept the key.".into(),
        AgentError::Network => "The service could not be reached. Check the Internet connection.".into(),
        AgentError::NoKey => "Add the service's API key first.".into(),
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
            trusted: Vec::new(),
            trust_folder: String::new(),
            trust_message: None,
            services: Vec::new(),
            name: String::new(),
            advanced: false,
            next: None,
            error: None,
            loaded: false,
            thinks: None,
            refresh_at: 0,
            edits: Edits::default(),
            dirty: None,
            sent: Edits::default(),
            saving: 0,
            reset_name: false,
            now: 0,
        }
    }

    /// The page the user went on to from this one (told once).
    pub fn take_next(&mut self) -> Option<Section> {
        self.next.take()
    }

    /// The agent's settings, if they are here and this account's to change.
    pub fn config(&self) -> Option<&AgentConfig> {
        self.config.as_ref()
    }

    /// Shows the agent's settings again (they were changed elsewhere).
    pub fn reload(&mut self) {
        self.reset_name = true;
        self.send(Request::Load);
    }

    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.link.as_ref().map(|l| l.event.raw())
    }

    /// The language models to choose from, as far as the page knows them:
    /// one on this computer, and those each service listed for its key.
    pub fn models(&self) -> Vec<ModelChoice> {
        let mut models = vec![local_choice()];
        models.extend(self.services.iter().filter(|s| s.info.has_key).flat_map(|s| s.models.iter().cloned()));
        models
    }

    fn send(&self, r: Request) {
        if let Some(l) = &self.link {
            l.send(r);
        }
    }

    /// Takes the agent's answers; returns when to look again.
    pub fn poll(&mut self, now: u64) -> u64 {
        // A service that takes the key just saved, and whether a model is on
        // this computer.
        let mut taken = None;
        if let Some(l) = &self.link {
            for r in l.take() {
                match r {
                    Reply::Unavailable => {
                        self.available = false;
                        // Nothing sent reached it.
                        self.saving = 0;
                        self.sent = Edits::default();
                    }
                    Reply::State(loaded) => {
                        let Loaded { config, status, memory, permissions, trusted, services } = *loaded;
                        self.available = true;
                        for info in services {
                            match self.services.iter_mut().find(|s| s.info.id == info.id) {
                                Some(service) => service.info = info,
                                None => self.services.push(Service::new(info)),
                            }
                        }
                        let thinks = (config.think_provider.clone(), config.think_model.clone());
                        if self.thinks.as_ref() != Some(&thinks) {
                            println!("agent settings: the agent thinks with {} of {}", thinks.1, thinks.0);
                            self.thinks = Some(thinks);
                        }
                        // The agent's settings, with what the user changed
                        // and the agent has not confirmed yet over them.
                        let mut config = config;
                        self.sent.apply(&mut config);
                        self.edits.apply(&mut config);
                        // The field shows the agent's name, whoever gave it,
                        // unless the user is writing another there.
                        let untouched = self.config.as_ref().is_none_or(|c| c.name == self.name);
                        if untouched || self.reset_name {
                            self.name = config.name.clone();
                            self.reset_name = false;
                        }
                        self.config = Some(config);
                        self.status = Some(status);
                        self.memory = memory;
                        self.permissions = permissions;
                        self.trusted = trusted;
                        self.loaded = true;
                    }
                    Reply::ServiceKeySaved(id, r, one_is_here) => {
                        let Some(service) = self.services.iter_mut().find(|s| s.info.id == id) else { continue };
                        match r {
                            Ok(()) => {
                                // The service says, by listing its models,
                                // whether it takes the key.
                                service.close_field();
                                service.models.clear();
                                (service.asked, service.ask_at, service.listed) = (false, 0, false);
                                service.saved = Some(one_is_here);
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
                        let saved = service.saved.take();
                        match r {
                            Ok(models) => {
                                println!("agent settings: {} lists {} models", service.info.name, models.len());
                                service.models = models;
                                service.message = None;
                                taken = saved.map(|one_is_here| (id, one_is_here)).or(taken);
                            }
                            Err(e) => {
                                println!("agent settings: {} does not list its models ({e})", service.info.name);
                                if e == AgentError::Network {
                                    (service.asked, service.ask_at) = (false, now + ASK_AGAIN_NS);
                                }
                                service.message = Some((false, service.explain(e)));
                            }
                        }
                    }
                    Reply::Trusted(Ok(folder)) => {
                        println!("agent settings: {folder} is trusted");
                        self.trust_folder.clear();
                        self.trust_message = None;
                    }
                    Reply::Trusted(Err(e)) => {
                        let why = match e {
                            AgentError::NotFound => "There is no such folder.".into(),
                            AgentError::BadConfig => "Only a folder inside your home folder can be trusted.".into(),
                            AgentError::Full => "No more folders can be trusted: remove one first.".into(),
                            e => explain(e),
                        };
                        println!("agent settings: the folder is not trusted: {why}");
                        self.trust_message = Some(why);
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
        if let Some((id, one_is_here)) = taken {
            self.think_with(&id, one_is_here);
        }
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

    /// Sets the agent to service `id`'s usual model, if the key for it may
    /// use that and the agent has nothing else to think with: no model on
    /// this computer (`one_is_here`), or a service's without its key. What
    /// it can think with stays: nobody's words go to a service because its
    /// key was given.
    fn think_with(&mut self, id: &str, one_is_here: bool) {
        let provider = self.config.as_ref().map_or(LOCAL, |c| c.think_provider.as_str());
        let can = match provider {
            LOCAL => one_is_here,
            other => self.services.iter().any(|s| s.info.id == other && s.info.has_key),
        };
        let Some(service) = self.services.iter().find(|s| s.info.id == id) else { return };
        let usual = service.info.model.clone();
        if can || !service.models.iter().any(|m| m.id == usual) {
            return;
        }
        println!("agent settings: the agent is set to {id}, having nothing else to think with");
        self.choose(id, &usual);
    }

    /// Has the agent think with `model` of `provider`.
    pub fn choose(&mut self, provider: &str, model: &str) {
        println!("agent settings: the agent is to think with {model} of {provider}");
        self.change(|c| {
            c.think_provider = provider.into();
            c.think_model = model.into();
        });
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

    /// The page is left, or the window closes: a name typed is the agent's, a
    /// key typed and not saved goes, and the changes not sent yet are sent.
    pub fn leave(&mut self) {
        self.rename();
        for service in &mut self.services {
            service.close_field();
        }
        self.flush();
    }

    /// Gives the agent the name in the field, if it is one: otherwise the
    /// field shows the agent's name again.
    fn rename(&mut self) {
        let Some(c) = &self.config else { return };
        let typed = self.name.trim();
        let named = if typed.is_empty() || typed.chars().count() > 24 { c.name.clone() } else { typed.to_string() };
        if named != c.name {
            let name = named.clone();
            self.change(|c| c.name = name);
        }
        self.name = named;
    }

    /// Sends the changes not sent yet, settled or not.
    fn flush(&mut self) {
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

    /// What the page says of the agent under its title: how to reach it, or
    /// what it is missing.
    fn summary(&self, models: &ModelsPage) -> String {
        if !self.available {
            return "The agent is not running.".into();
        }
        if self.not_ours {
            return "The agent serves the computer's first account alone: its settings are that account's.".into();
        }
        let (Some(s), Some(c)) = (&self.status, &self.config) else { return "Loading\u{2026}".into() };
        let service = self.services.iter().find(|x| x.info.id == c.think_provider);
        match service {
            _ if !c.enabled => format!("{} is switched off.", c.name),
            Some(service) if !s.configured => {
                format!("{} needs your {} API key to answer.", c.name, service.info.name)
            }
            None if !s.configured => format!("{} cannot answer yet.", c.name),
            None if matches!(models.local(c), Local::Nothing | Local::Coming(_)) => {
                format!("{} needs a language model to answer.", c.name)
            }
            _ if !s.detail.is_empty() && matches!(s.state, AgentState::Error) => s.detail.clone(),
            _ if s.written => format!("{} answers what you write in Agentic Mode (Win+A).", c.name),
            _ if c.listen_for_name => {
                format!("Say \u{201c}{}\u{201d}, click the circle on the taskbar or press Win+Space to talk.", c.name)
            }
            _ => String::from("Click the circle on the taskbar or press Win+Space to talk."),
        }
    }

    /// The model of a service's the agent is set to, as people call it, and
    /// the service.
    fn service_model(&self, c: &AgentConfig) -> Option<(String, &Service)> {
        let service = self.services.iter().find(|s| s.info.id == c.think_provider)?;
        let named = service.models.iter().find(|m| m.id == c.think_model);
        Some((named.map_or(&c.think_model, |m| &m.name).clone(), service))
    }

    /// What the agent thinks with, for the row that leads to the Language
    /// model page, and whether something is missing.
    fn model_words(&self, models: &ModelsPage) -> (String, bool) {
        let Some(c) = &self.config else { return ("Models on this computer".into(), false) };
        match self.service_model(c) {
            Some((model, service)) if service.info.has_key => {
                (format!("{model} \u{00b7} {}", service.info.name), false)
            }
            Some((_, service)) => (format!("{} needs your API key", service.info.name), true),
            None if c.think_provider != LOCAL => (c.think_model.clone(), false),
            None => match models.local(c) {
                Local::Unknown => (LOCAL_NAME.into(), false),
                Local::Model(name) => (format!("{name} \u{00b7} on this computer"), false),
                Local::Coming(how) => (format!("Fetching {how}"), false),
                Local::Nothing => ("None yet: choose one for the agent to think with".into(), true),
            },
        }
    }

    /// What the agent thinks with and who is sent the conversation, for the
    /// Language model page.
    pub fn thinks_words(&self, models: &ModelsPage) -> String {
        let here = "nothing you say or write to it leaves the computer";
        let Some(c) = &self.config else {
            return match (self.available, self.not_ours) {
                (false, _) => "The agent is not running: which model it thinks with is not known.".into(),
                (_, true) => "The agent serves the computer's first account, which chooses what it thinks with.".into(),
                _ => "Loading\u{2026}".into(),
            };
        };
        match self.service_model(c) {
            Some((model, service)) => {
                let its = &service.info.name;
                match service.info.has_key {
                    true => format!("{} thinks with {its}'s {model}: {its} is sent the conversation.", c.name),
                    false => format!("{} is set to {its}'s {model}, and needs your {its} API key to answer.", c.name),
                }
            }
            None => match models.local(c) {
                Local::Unknown => format!("{} is set to a model on this computer: {here}.", c.name),
                Local::Model(name) => format!("{} thinks with {name}, on this computer: {here}.", c.name),
                Local::Coming(_) => format!("{} thinks with the model being fetched as soon as it is here.", c.name),
                Local::Nothing => {
                    format!("{} needs one to answer: a model on this computer, or a service's with your key.", c.name)
                }
            },
        }
    }

    /// Draws the page in `r`; `models` knows what is on this computer for the
    /// agent to think and speak with. Returns the height used.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect, models: &mut ModelsPage) -> i32 {
        let t = ui.theme().clone();
        self.now = ui.now();
        let c = self.config.clone();
        let mut y = rows::header(ui, r, "Agent", &self.summary(models), if c.is_some() { 110 } else { 0 });
        // The agent itself, on or off.
        if let Some(c) = &c {
            let mut on = c.enabled;
            let sw = Rect::new(r.right() - 46, r.y + 8, 44, 22);
            let words = Rect::new(sw.x - 60, r.y + 2, 50, 34);
            let state = if on { "On" } else { "Off" };
            ui.label(words, state, Font::Regular, t.font_size, t.text_dim, Align::Right);
            if ui.toggle(sw, "agent-enabled", &mut on) {
                self.change(|c| c.enabled = on);
            }
        }
        if let Some(why) = models.failure() {
            y = rows::problem(ui, r, y, why);
        }
        y = self.talking_card(ui, r, y, c.as_ref(), models) + rows::GAP;
        y = self.pages_card(ui, r, y, models) + rows::GAP;
        y = self.advanced_cards(ui, r, y, c.as_ref(), models);
        y - r.y
    }

    /// The card, from `y`, of how one talks with the agent: its name, its
    /// voice, and whether it answers to its name. (Without its settings,
    /// `c`, the voice alone, which is the computer's.) Returns the y below
    /// it.
    fn talking_card(&mut self, ui: &mut Ui, r: Rect, y: i32, c: Option<&AgentConfig>, models: &mut ModelsPage) -> i32 {
        let voice = models.voice();
        let called = c.map(|c| format!("Answer when someone says \u{201c}{}\u{201d}", c.name)).unwrap_or_default();
        let mut rows = Vec::new();
        if c.is_some() {
            let end = End::Control(220);
            rows.push(Row { icon: Some(Icon::Agent), title: "Name", end, ..Row::default() });
        }
        rows.push(Row {
            icon: Some(Icon::Speaker),
            title: "Voice",
            about: &voice.about,
            detail: &voice.detail,
            progress: voice.progress,
            end: End::Control(voice.side),
            ..Row::default()
        });
        // An agent that cannot have a voice does not listen either.
        if c.is_some() && voice.runs {
            rows.push(Row {
                icon: Some(Icon::Mic),
                title: &called,
                about: if voice.waits { LISTENS_LATER } else { LISTENS },
                end: End::Control(44),
                ..Row::default()
            });
        }
        let card = rows::card(ui, r.x, y, r.w, &rows);
        let mut places = card.places.into_iter();
        if c.is_some()
            && let Some(place) = places.next()
        {
            let resp = ui.text_input(place, "agent-name", &mut self.name, "Veda");
            if resp.submitted || !resp.focused {
                self.rename();
            }
        }
        if let Some(place) = places.next() {
            // What the agent thinks with comes first, where it has nothing to.
            let (_, missing) = self.model_words(models);
            models.voice_control(ui, place, !missing);
        }
        if let Some(c) = c
            && let Some(place) = places.next()
        {
            let mut on = c.listen_for_name;
            if ui.toggle(place, "agent-listen-name", &mut on) {
                self.change(|c| c.listen_for_name = on);
            }
        }
        card.bottom
    }

    /// The card, from `y`, of the pages that belong to this one: what the
    /// agent thinks with, and what it remembers. Returns the y below it.
    fn pages_card(&mut self, ui: &mut Ui, r: Rect, y: i32, models: &ModelsPage) -> i32 {
        let (model, missing) = self.model_words(models);
        let memory = self.memory.map(memory_words).unwrap_or_default();
        let mut rows = vec![Row {
            icon: Some(Icon::Cpu),
            title: "Language model",
            about: &model,
            attention: missing,
            end: End::Page,
            ..Row::default()
        }];
        // (What another account's agent remembers is that account's.)
        if self.config.is_some() {
            let about = memory.as_str();
            rows.push(Row { icon: Some(Icon::Heart), title: "Memory", about, end: End::Page, ..Row::default() });
        }
        let card = rows::card(ui, r.x, y, r.w, &rows);
        match card.clicked {
            Some(0) => self.next = Some(Section::Models),
            Some(_) => self.next = Some(Section::Memory),
            None => {}
        }
        card.bottom
    }

    /// What few people need, from `y`, folded away until it is wanted; what
    /// the user has allowed for good is told even then. Returns the y below
    /// it.
    fn advanced_cards(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        y: i32,
        c: Option<&AgentConfig>,
        models: &mut ModelsPage,
    ) -> i32 {
        let files = models.voice_files();
        if c.is_none() && files.is_none() {
            return y;
        }
        // How long it waits in a conversation is of use by voice alone.
        let lasts = c.filter(|_| models.voice().runs);
        let holds = [
            (lasts.is_some(), "quiet conversations"),
            (files.is_some(), "the voice's files"),
            (c.is_some(), "trusted folders"),
        ];
        let folded = folded_words(self.permissions.len(), self.trusted.len(), &holds);
        let fold = Row {
            icon: Some(Icon::Settings),
            title: "Advanced",
            about: if self.advanced { "" } else { &folded },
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
        let mut rows = Vec::new();
        if lasts.is_some() {
            rows.push(Row {
                icon: Some(Icon::Clock),
                title: "End a quiet conversation after",
                end: End::Control(250),
                ..Row::default()
            });
        }
        if let Some(files) = &files {
            rows.push(Row {
                icon: Some(Icon::Speaker),
                title: "Voice files",
                about: &files.about,
                detail: &files.parts,
                end: End::Control(if files.removable { 96 } else { 0 }),
                ..Row::default()
            });
        }
        if !rows.is_empty() {
            let card = rows::card(ui, r.x, y, r.w, &rows);
            let mut places = card.places.into_iter();
            if let Some(c) = lasts
                && let Some(place) = places.next()
            {
                self.quiet_slider(ui, place, c);
            }
            if files.is_some()
                && let Some(place) = places.next()
            {
                models.voice_removal(ui, place);
            }
            y = card.bottom + rows::GAP;
        }
        if c.is_some() {
            if !self.permissions.is_empty() {
                y = self.permissions_card(ui, r, y);
            }
            y = self.trusted_card(ui, r, y);
        }
        y
    }

    /// How long a quiet conversation lasts, in `place`.
    fn quiet_slider(&mut self, ui: &mut Ui, place: Rect, c: &AgentConfig) {
        let t = ui.theme().clone();
        let mut secs = c.idle_timeout_s as f32;
        let (slider, words) = place.split_left(place.w - 50);
        if ui.slider(slider, "agent-idle", &mut secs, 10.0, 300.0) {
            let s = ((secs / 5.0).round() * 5.0) as u32;
            if s != c.idle_timeout_s {
                self.change(|c| c.idle_timeout_s = s);
            }
        }
        let shown = format!("{} s", c.idle_timeout_s);
        ui.label(words, &shown, Font::Regular, t.small_size, t.text_dim, Align::Right);
    }

    /// The services whose models the agent may think with, from `y`, for the
    /// Language model page: each with its key (typed here, kept by the
    /// agent, shown again by its last characters alone) and, with a key, the
    /// models the service lists for it. Returns the y below them.
    pub fn services_card(&mut self, ui: &mut Ui, r: Rect, y: i32) -> i32 {
        let Some(c) = self.config.clone().filter(|_| !self.services.is_empty()) else { return y };
        let y = rows::heading(
            ui,
            r,
            y,
            "With a service",
            "The service is sent the conversation in words, never as sound. Your key for it is kept on this computer \
             and goes to that service alone.",
        );
        let mut services = core::mem::take(&mut self.services);
        let mut acts = Vec::new();
        let used = |s: &Service| (s.info.id == c.think_provider).then_some(c.think_model.as_str());
        let heights: Vec<i32> = services.iter().map(|s| s.height(ui, r.w, used(s))).collect();
        let card = Rect::new(r.x, y, r.w, heights.iter().sum());
        ui.card(card);
        let mut top = y;
        for (s, h) in services.iter_mut().zip(heights) {
            if top > y {
                ui.separator(r.x + SIDE, top, r.w - 2 * SIDE);
            }
            if let Some(act) = s.draw(ui, Rect::new(r.x, top, r.w, h), used(s)) {
                acts.push((s.info.id.clone(), act));
            }
            // With a key, the service is asked what the key may use.
            if s.info.has_key && !s.asked && ui.now() >= s.ask_at {
                s.asked = true;
                self.send(Request::ServiceModels(s.info.id.clone()));
            }
            top += h;
        }
        self.services = services;
        for (id, act) in acts {
            match act {
                Act::Key(key) => self.send(Request::SetServiceKey(id, key)),
                Act::Choose(model) => self.choose(&id, &model),
            }
        }
        card.bottom() + rows::GAP
    }

    /// The page's message, if there is one (drawn after the scrolled
    /// content); returns whether there is.
    pub fn overlay(&mut self, ui: &mut Ui) -> bool {
        let Some(message) = self.error.clone() else { return false };
        if ui.message_box("Agent", &message, &["OK"]).is_some() {
            self.error = None;
        }
        true
    }

    /// Draws a card from `y` that begins with `head` and has `rest` pixels
    /// under it; returns the card, and the y below its head.
    fn headed_card(ui: &mut Ui, r: Rect, y: i32, head: &Row, rest: i32) -> (Rect, i32) {
        let h = head.height(ui, r.w);
        let card = Rect::new(r.x, y, r.w, h + rest);
        ui.card(card);
        head.draw(ui, Rect::new(r.x, y, r.w, h));
        (card, y + h)
    }

    /// The actions the user allowed for good, from `y`; returns the y below
    /// them.
    fn permissions_card(&mut self, ui: &mut Ui, r: Rect, y: i32) -> i32 {
        let t = ui.theme().clone();
        let head = Row {
            icon: Some(Icon::Check),
            title: "Always allowed",
            about: "Actions the agent may do without asking each time.",
            ..Row::default()
        };
        let (card, mut row) = Self::headed_card(ui, r, y, &head, self.permissions.len() as i32 * 40 + 8);
        let (x, w) = (card.x + WORDS, card.w - WORDS - SIDE);
        let mut revoke = None;
        for p in &self.permissions {
            ui.label(Rect::new(x, row, w - 120, 36), &p.label, Font::Regular, t.font_size, t.text, Align::Left);
            if ui.button(Rect::new(card.right() - SIDE - 100, row + 1, 100, 34), "Ask again") {
                revoke = Some(p.key.clone());
            }
            row += 40;
        }
        if let Some(k) = revoke {
            self.permissions.retain(|p| p.key != k);
            self.send(Request::Revoke(k));
            ui.repaint();
        }
        card.bottom() + rows::GAP
    }

    /// The folders the user trusts, from `y`: there the agent compiles, and
    /// runs the programs that are there, without asking. Only this card
    /// changes them: the agent has no way to. Returns the y below it.
    fn trusted_card(&mut self, ui: &mut Ui, r: Rect, y: i32) -> i32 {
        let t = ui.theme().clone();
        let message = self.trust_message.clone();
        let head = Row {
            icon: Some(Icon::Folder),
            title: "Trusted folders",
            about: "Project folders where the agent builds and runs programs without asking.",
            ..Row::default()
        };
        let warning = "A program built in a trusted folder can do anything a program can. Sending work to another \
                       computer still asks every time.";
        let w = r.w - WORDS - SIDE;
        let warning_h = wrapped_height(ui, warning, t.small_size, w);
        let rest = self.trusted.len() as i32 * 40 + 40 + if message.is_some() { 24 } else { 0 } + warning_h + 18;
        let (card, mut row) = Self::headed_card(ui, r, y, &head, rest);
        let x = card.x + WORDS;
        let mut remove = None;
        for folder in &self.trusted {
            let shown = ui::agent::show_path(folder);
            ui.label(Rect::new(x, row, w - 120, 36), &shown, Font::Regular, t.font_size, t.text, Align::Left);
            if ui.button(Rect::new(card.right() - SIDE - 100, row + 1, 100, 34), "Remove") {
                remove = Some(folder.clone());
            }
            row += 40;
        }
        if let Some(folder) = remove {
            println!("agent settings: no longer trusting {folder}");
            self.trusted.retain(|f| *f != folder);
            self.send(Request::Distrust(folder));
            ui.repaint();
        }
        let field = Rect::new(x, row, (w - 108).min(440), 34);
        let resp = ui.text_input(field, "trusted-folder", &mut self.trust_folder, "~/Projects/my-project");
        let add = ui.button_full(Rect::new(field.right() + 8, row, 100, 34), None, "Trust", ButtonKind::Primary);
        let folder = self.trust_folder.trim().to_string();
        if (add || resp.submitted) && !folder.is_empty() {
            println!("agent settings: trusting {folder}");
            self.trust_message = None;
            self.send(Request::Trust(folder));
        }
        row += 40;
        if let Some(message) = message {
            ui.label(Rect::new(x, row, w, 20), &message, Font::Regular, t.small_size, t.danger, Align::Left);
            row += 24;
        }
        ui.paragraph(Rect::new(x, row + 2, w, warning_h), warning, t.small_size, t.text_dim);
        card.bottom() + rows::GAP
    }
}

/// What the agent remembers and may learn, in a line.
fn memory_words(m: MemoryState) -> String {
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

/// What is under "Advanced", in a line, while it is folded away: how much the
/// user has allowed for good (`allowed` actions, `trusted` folders), which is
/// theirs to notice; or else what of `holds` is there.
fn folded_words(allowed: usize, trusted: usize, holds: &[(bool, &str)]) -> String {
    let count = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let actions = count(allowed, "action always allowed", "actions always allowed");
    let folders = count(trusted, "trusted folder", "trusted folders");
    let granted: Vec<String> = actions.into_iter().chain(folders).collect();
    if !granted.is_empty() {
        return granted.join(", ");
    }
    let there: Vec<&str> = holds.iter().filter(|(there, _)| *there).map(|(_, what)| *what).collect();
    capitalised(&there.join(", "))
}

/// The language-model provider that is this computer, and the model of
/// it that is whichever the models service has ready (`agent::local` in
/// the agent service).
pub const LOCAL: &str = "local";
pub const LOCAL_MODEL: &str = "auto";
/// What a model on this computer is called in the list of models.
pub const LOCAL_NAME: &str = "A model on this computer";

/// A model on this computer, as a choice among the language models.
pub fn local_choice() -> ModelChoice {
    ModelChoice { id: LOCAL_MODEL.into(), name: LOCAL_NAME.into(), provider: LOCAL.into(), detail: String::new() }
}
