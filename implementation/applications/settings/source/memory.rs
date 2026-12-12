// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! The "Memory" page: what the agent remembers about the user, and what it
//! may learn.
//!
//! * **What the agent may do**: learn from conversations, use what it
//!   remembers, and note which applications the user opens, each a switch.
//!   Learning paused, it keeps nothing new; memories not used, it acts as
//!   if it knew nothing about the user, and forgets nothing either.
//! * **Memories**: every memory, by kind (about the user, people,
//!   preferences, instructions, plans, other facts), narrowed as a search
//!   is typed. Each says where it came from (what the user said, asked to
//!   be remembered, or wrote here), when, until when, whether it is
//!   brought up only when a conversation comes to it, and what it said
//!   before it last changed. Any can be changed, pinned (always in the
//!   agent's mind) or forgotten, and the user can add memories, or forget
//!   everything at once.
//! * **App habits** and **Recent conversation**: the applications the
//!   user opens most, and when; and the turns kept so a conversation can
//!   carry on. Either can be forgotten.
//!
//! The agent never keeps a password, a code or a card number: one written
//! here is refused as well. Requests go to the agent service from a
//! background thread, so the page never freezes; the memories come in
//! pages of one message each (`proto::agent::agent::Client::memories`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use proto::agent::{AgentError, MemoryEdit, MemoryItem, MemoryOverview, agent};
use proto::input::keys;
use runtime::object::Event;
use ui::{Align, ButtonKind, Font, Icon, Rect, Ui};

/// The kinds of memory, as the agent names them and as the page does: in
/// the list (a heading), and in the dialog (a choice).
const KINDS: [(&str, &str, &str); 6] = [
    ("identity", "About you", "About you"),
    ("person", "People", "A person"),
    ("preference", "Preferences", "A preference"),
    ("instruction", "Instructions", "An instruction"),
    ("plan", "Plans", "A plan"),
    ("fact", "Other facts", "A fact"),
];
/// The longest memory, in bytes (as the agent keeps them).
const MAX_TEXT: usize = 300;
/// The most pages of memories one load asks for (each holds dozens).
const MAX_PAGES: usize = 64;
/// The applications listed.
const HABITS_SHOWN: usize = 8;
const ROW_H: i32 = 54;
/// What a memory's earlier words add to its row.
const WAS_H: i32 = 18;

enum Request {
    Load,
    /// The dialog's edit, whose outcome it shows.
    Edit(MemoryEdit),
    /// Pinning or unpinning from the list.
    Pin(MemoryEdit),
    Forget(u64),
    ForgetAll,
    Switches {
        learn: bool,
        recall: bool,
        habits: bool,
    },
    ForgetHabits,
    ForgetConversation,
}

enum Reply {
    /// The agent service is not running.
    Unavailable,
    /// What the agent remembers, read again: after a change made here
    /// (`changed`), or just read.
    State {
        name: String,
        overview: MemoryOverview,
        changed: bool,
    },
    Edited(Result<u64, AgentError>),
    Failed(AgentError),
}

/// Talks to the agent service from a background thread, which ends with
/// it.
struct Link {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    /// A reading waits to be done: another would only repeat it.
    load_queued: Arc<AtomicBool>,
    event: Event,
}

impl Link {
    fn start() -> Option<Link> {
        let event = Event::create().ok()?;
        let signal = Event::from_handle(event.0.duplicate(None).ok()?);
        let (requests, todo) = mpsc::channel();
        let (answers, replies) = mpsc::channel();
        let load_queued = Arc::new(AtomicBool::new(false));
        let queued = load_queued.clone();
        std::thread::Builder::new()
            .name("memory-link".into())
            .spawn(move || worker(todo, answers, &queued, signal))
            .ok()?;
        Some(Link { requests, replies, load_queued, event })
    }

    fn send(&self, r: Request) {
        if matches!(r, Request::Load) && self.load_queued.swap(true, Ordering::AcqRel) {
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

fn worker(todo: Receiver<Request>, replies: Sender<Reply>, load_queued: &AtomicBool, event: Event) {
    let mut client: Option<agent::Client> = None;
    for req in todo {
        if matches!(req, Request::Load) {
            load_queued.store(false, Ordering::Release);
        }
        if client.is_none() && crate::agent::agent_running() {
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

/// Performs one request, then reads the memory again; false if the agent
/// did not answer.
fn serve(c: &agent::Client, req: Request, replies: &Sender<Reply>) -> bool {
    let push = |r: Reply| {
        let _ = replies.send(r);
    };
    let changed = !matches!(req, Request::Load);
    let done = match req {
        Request::Load => Ok(Ok(())),
        Request::Edit(edit) => match c.edit_memory(edit) {
            Ok(r) => {
                push(Reply::Edited(r));
                Ok(Ok(()))
            }
            Err(e) => Err(e),
        },
        Request::Pin(edit) => c.edit_memory(edit).map(|r| r.map(|_| ())),
        // Gone already is as good as forgotten.
        Request::Forget(id) => {
            c.forget(id).map(|r| r.or_else(|e| if e == AgentError::NotFound { Ok(()) } else { Err(e) }))
        }
        Request::ForgetAll => c.forget_all(),
        Request::Switches { learn, recall, habits } => c.set_memory_settings(learn, recall, habits),
        Request::ForgetHabits => c.forget_habits(),
        Request::ForgetConversation => c.forget_conversation(),
    };
    match done {
        Ok(Ok(())) => {}
        Ok(Err(e)) => push(Reply::Failed(e)),
        Err(_) => return false,
    }
    match load(c) {
        Some(Ok((name, overview))) => push(Reply::State { name, overview, changed }),
        Some(Err(e)) => push(Reply::Failed(e)),
        None => return false,
    }
    true
}

/// The agent's name and everything it remembers, page by page; None if
/// the agent did not answer.
fn load(c: &agent::Client) -> Option<Result<(String, MemoryOverview), AgentError>> {
    let name = match c.config() {
        Ok(Ok(config)) => config.name,
        Ok(Err(e)) => return Some(Err(e)),
        Err(_) => return None,
    };
    let mut all = match c.memories(0) {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return Some(Err(e)),
        Err(_) => return None,
    };
    for _ in 0..MAX_PAGES {
        let Some(last) = all.items.last().map(|i| i.id) else { break };
        if all.items.len() >= all.total as usize {
            break;
        }
        match c.memories(last) {
            Ok(Ok(next)) if !next.items.is_empty() => all.items.extend(next.items),
            Ok(Ok(_)) => break,
            Ok(Err(e)) => return Some(Err(e)),
            Err(_) => return None,
        }
    }
    Some(Ok((name, all)))
}

/// What to confirm before it is done.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Everything,
    Habits,
    Conversation,
}

/// The dialog that adds a memory (`id` 0) or changes one.
struct Dialog {
    id: u64,
    text: String,
    kind: usize,
    until: String,
    pinned: bool,
    /// Why the agent refused it, or what is wrong with it.
    error: Option<String>,
    /// Sent, and not answered yet.
    sending: bool,
    /// The text field is to take the keyboard.
    focus: bool,
}

pub struct MemoryPage {
    link: Option<Link>,
    available: bool,
    /// The agent serves another account (the first), whose memory it is.
    not_ours: bool,
    loaded: bool,
    name: String,
    memory: MemoryOverview,
    search: String,
    dialog: Option<Dialog>,
    confirm: Option<Confirm>,
    error: Option<String>,
    refresh_at: u64,
    /// Changes sent and not yet answered: until they are, what the agent
    /// says is older than what the page shows.
    changing: u32,
}

/// "3 Dec", or "3 Dec 2025" in another year than `this_year`.
fn day(year: i32, month: u8, d: u8, this_year: i32) -> String {
    let m = &runtime::time::month_name(month)[..3];
    if year == this_year { format!("{d} {m}") } else { format!("{d} {m} {year}") }
}

/// A date of Unix seconds as [`day`] says it.
fn day_of(secs: u64, this_year: i32) -> String {
    let t = runtime::time::DateTime::from_unix(secs);
    day(t.year, t.month, t.day, this_year)
}

/// "2026-12-20" as [`day`] says it, or as it is if it is not a date.
fn day_of_text(date: &str, this_year: i32) -> String {
    let mut parts = date.splitn(3, '-').map(|p| p.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten(), parts.next().flatten()) {
        (Some(y), Some(m @ 1..=12), Some(d @ 1..=31)) => day(y as i32, m as u8, d as u8, this_year),
        _ => date.to_string(),
    }
}

/// Whether `date` reads as a date ("2026-12-20").
fn is_date(date: &str) -> bool {
    let b = date.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        && (1..=12).contains(&date[5..7].parse::<u32>().unwrap_or(0))
        && (1..=31).contains(&date[8..].parse::<u32>().unwrap_or(0))
}

/// Where a memory came from, and when, as its row says it.
fn provenance(m: &MemoryItem, this_year: i32) -> String {
    let mut s = match (m.source.as_str(), m.said.is_empty()) {
        ("asked", true) => String::from("You asked to have it remembered"),
        ("asked", false) => format!("You asked: \u{201c}{}\u{201d}", m.said),
        ("added", _) => String::from("You wrote it here"),
        (_, true) => String::from("From a conversation"),
        (_, false) => format!("You said: \u{201c}{}\u{201d}", m.said),
    };
    s.push_str(" \u{b7} ");
    s.push_str(&day_of(m.updated.max(m.created), this_year));
    if !m.expires.is_empty() {
        s.push_str(&format!(" \u{b7} until {}", day_of_text(&m.expires, this_year)));
    }
    if m.sensitive {
        s.push_str(" \u{b7} only when it comes up");
    }
    s
}

/// An application's id as a name ("text-editor" → "Text editor").
fn app_name(id: &str) -> String {
    let mut out = String::new();
    for (i, c) in id.chars().enumerate() {
        let c = if c == '-' || c == '_' { ' ' } else { c };
        if i == 0 { out.extend(c.to_uppercase()) } else { out.push(c) }
    }
    out
}

/// What an edit refused says.
fn explain(e: AgentError) -> String {
    match e {
        AgentError::Secret => {
            "That holds a secret (a password, a code, a card number\u{2026}), which is never remembered.".into()
        }
        AgentError::BadConfig => "Write what to remember, and an end date that has not passed.".into(),
        AgentError::NotFound => "That memory is gone: it was forgotten meanwhile.".into(),
        AgentError::Full => "The memory is full of pinned memories: unpin or forget one first.".into(),
        e => format!("The agent refused: {e}."),
    }
}

impl MemoryPage {
    pub fn new() -> MemoryPage {
        let link = Link::start();
        if let Some(l) = &link {
            l.send(Request::Load);
        }
        MemoryPage {
            link,
            available: true,
            not_ours: false,
            loaded: false,
            name: String::from("The agent"),
            memory: MemoryOverview::default(),
            search: String::new(),
            dialog: None,
            confirm: None,
            error: None,
            refresh_at: 0,
            changing: 0,
        }
    }

    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.link.as_ref().map(|l| l.event.raw())
    }

    fn send(&self, r: Request) {
        if let Some(l) = &self.link {
            l.send(r);
        }
    }

    /// Sends a change: what the page shows is its own until it is answered.
    fn change(&mut self, r: Request) {
        if self.link.is_some() {
            self.changing += 1;
            self.send(r);
        }
    }

    /// The page is left: a dialog or question open on it goes.
    pub fn leave(&mut self) {
        self.dialog = None;
        self.confirm = None;
    }

    /// Takes the agent's answers; returns when to look again.
    pub fn poll(&mut self, now: u64) -> u64 {
        if let Some(l) = &self.link {
            for r in l.take() {
                match r {
                    Reply::Unavailable => {
                        self.available = false;
                        self.changing = 0;
                        if let Some(d) = &mut self.dialog {
                            d.sending = false;
                            d.error = Some("The agent is not running.".into());
                        }
                    }
                    Reply::State { name, overview, changed } => {
                        if changed {
                            self.changing = self.changing.saturating_sub(1);
                        } else if self.changing > 0 {
                            // Read before a change made here was answered.
                            continue;
                        }
                        self.available = true;
                        self.not_ours = false;
                        self.name = name;
                        self.memory = overview;
                        self.loaded = true;
                    }
                    Reply::Edited(r) => match r {
                        Ok(_) => self.dialog = None,
                        Err(e) => {
                            if let Some(d) = &mut self.dialog {
                                d.sending = false;
                                d.error = Some(explain(e));
                            }
                        }
                    },
                    Reply::Failed(AgentError::Denied) => {
                        self.available = true;
                        self.not_ours = true;
                    }
                    Reply::Failed(e) => self.error = Some(explain(e)),
                }
            }
        }
        // What the agent learns in a conversation shows while the page is
        // open.
        if now >= self.refresh_at {
            self.refresh_at = now + 3_000_000_000;
            if self.loaded || !self.available {
                self.send(Request::Load);
            }
        }
        self.refresh_at
    }

    /// Changes the switches: shown at once, sent to the agent.
    fn switch(&mut self, learn: bool, recall: bool, habits: bool) {
        self.memory.learn = learn;
        self.memory.recall = recall;
        self.memory.habits = habits;
        self.change(Request::Switches { learn, recall, habits });
    }

    pub fn draw(&mut self, ui: &mut Ui, r: Rect) -> i32 {
        let t = ui.theme().clone();
        let this_year = runtime::time::DateTime::now().year;
        ui.label(Rect::new(r.x, r.y, r.w, 36), "Memory", Font::Bold, t.title_size, t.text, Align::Left);
        let n = self.memory.total;
        let summary = if !self.available {
            String::from("The agent is not running.")
        } else if self.not_ours {
            String::from("The agent serves the computer's first account alone: what it remembers is that account's.")
        } else if !self.loaded {
            String::from("Loading\u{2026}")
        } else {
            let known = match n {
                0 => format!("{} remembers nothing about you yet.", self.name),
                1 => format!("{} remembers one thing about you.", self.name),
                n => format!("{} remembers {n} things about you.", self.name),
            };
            match (self.memory.learn, self.memory.recall) {
                (_, false) => format!("{known} It is not using them now."),
                (false, true) => format!("{known} Learning is paused."),
                (true, true) => format!("{known} Only you and {} see them.", self.name),
            }
        };
        ui.label(Rect::new(r.x, r.y + 38, r.w, 22), &summary, Font::Regular, t.font_size, t.text_dim, Align::Left);
        let mut y = r.y + 78;
        if !self.loaded || self.not_ours || !self.available {
            return y - r.y;
        }
        y = self.controls_card(ui, r.x, y, r.w);
        y = self.memories_card(ui, r.x, y, r.w, this_year);
        y = self.habits_card(ui, r.x, y, r.w);
        y = self.conversation_card(ui, r.x, y, r.w);
        y - r.y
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

    /// A row (`r`) with a title, what it means, and a switch; true if
    /// switched.
    fn switch_row(ui: &mut Ui, r: Rect, title: &str, about: &str, id: &str, value: &mut bool) -> bool {
        let t = ui.theme().clone();
        ui.label(Rect::new(r.x + 4, r.y, r.w - 70, 24), title, Font::Regular, t.font_size, t.text, Align::Left);
        let font = ui.ctx.font(Font::Regular);
        let about = ui.ctx.text.ellipsize(font, t.small_size, about, (r.w - 74) as f32);
        ui.label(
            Rect::new(r.x + 4, r.y + 24, r.w - 70, 20),
            &about,
            Font::Regular,
            t.small_size,
            t.text_dim,
            Align::Left,
        );
        ui.toggle(Rect::new(r.right() - 46, r.y + 8, 44, 22), id, value)
    }

    fn controls_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let h = 74 + 3 * 56;
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        let name = self.name.clone();
        Self::card_title(
            ui,
            card,
            Icon::Agent,
            &format!("What {name} may do"),
            "These hold in every conversation, by voice or in writing.",
        );
        let (ix, iw) = (card.x + 62, w - 62 - 22);
        let (mut learn, mut recall, mut habits) = (self.memory.learn, self.memory.recall, self.memory.habits);
        let mut changed = Self::switch_row(
            ui,
            Rect::new(ix, card.y + 70, iw, 52),
            "Learn about you",
            "Keep what you say that matters later: what you like, the people in your life, your plans.",
            "memory-learn",
            &mut learn,
        );
        changed |= Self::switch_row(
            ui,
            Rect::new(ix, card.y + 126, iw, 52),
            "Use what it remembers",
            "Off: it acts as if it knew nothing about you, and keeps every memory.",
            "memory-recall",
            &mut recall,
        );
        changed |= Self::switch_row(
            ui,
            Rect::new(ix, card.y + 182, iw, 52),
            "Note which applications you open",
            "Counts and times only, to suggest them.",
            "memory-habits",
            &mut habits,
        );
        if changed {
            self.switch(learn, recall, habits);
            ui.repaint();
        }
        y + h + 16
    }

    /// The memories the search leaves, by kind (as `KINDS` has them).
    fn shown(&self) -> Vec<(usize, Vec<MemoryItem>)> {
        let q = self.search.trim().to_lowercase();
        let found = |m: &&MemoryItem| {
            q.is_empty()
                || m.text.to_lowercase().contains(&q)
                || m.subject.to_lowercase().contains(&q)
                || m.said.to_lowercase().contains(&q)
        };
        let mut groups = Vec::new();
        for (k, (kind, ..)) in KINDS.iter().enumerate() {
            // A kind the page does not know is shown with the facts.
            let items: Vec<MemoryItem> = self
                .memory
                .items
                .iter()
                .filter(|m| {
                    m.category == *kind || (k == KINDS.len() - 1 && !KINDS.iter().any(|(c, ..)| *c == m.category))
                })
                .filter(found)
                .cloned()
                .collect();
            if !items.is_empty() {
                groups.push((k, items));
            }
        }
        groups
    }

    fn memories_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32, this_year: i32) -> i32 {
        let t = ui.theme().clone();
        let groups = self.shown();
        let rows: i32 = groups
            .iter()
            .map(|(_, items)| 30 + items.iter().map(|m| ROW_H + if m.was.is_empty() { 0 } else { WAS_H }).sum::<i32>())
            .sum();
        let empty = groups.is_empty();
        let all = !self.memory.items.is_empty();
        let h = 74 + 48 + if empty { 40 } else { rows } + if all { 56 } else { 8 };
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        Self::card_title(
            ui,
            card,
            Icon::Heart,
            "Memories",
            "Pinned ones are always in mind. Passwords, codes and card numbers are never kept.",
        );
        let (ix, iw) = (card.x + 62, w - 62 - 22);
        let mut row = card.y + 70;
        // Search, and add.
        ui.text_input(Rect::new(ix, row, iw - 130, 36), "memory-search", &mut self.search, "Search memories");
        if ui.button_full(Rect::new(ix + iw - 120, row, 120, 36), Some(Icon::Plus), "Add", ButtonKind::Secondary) {
            self.dialog = Some(Dialog {
                id: 0,
                text: String::new(),
                kind: 2,
                until: String::new(),
                pinned: false,
                error: None,
                sending: false,
                focus: true,
            });
            ui.repaint();
        }
        row += 48;
        if empty {
            let text = if all {
                format!("No memory has \u{201c}{}\u{201d} in it.", self.search.trim())
            } else {
                format!("Nothing yet. Tell {} about yourself, or add something here.", self.name)
            };
            ui.label(Rect::new(ix + 4, row, iw, 30), &text, Font::Regular, t.font_size, t.text_dim, Align::Left);
        }
        let font = ui.ctx.font(Font::Regular);
        let mut forget = None;
        let mut pin = None;
        let mut change = None;
        for (k, items) in &groups {
            ui.label(
                Rect::new(ix + 4, row + 6, iw, 20),
                &format!("{} \u{b7} {}", KINDS[*k].1, items.len()),
                Font::Bold,
                t.small_size,
                t.text_dim,
                Align::Left,
            );
            row += 30;
            for m in items {
                let buttons = 3 * 38;
                let tx = ix + if m.pinned { 26 } else { 4 };
                if m.pinned {
                    ui.icon(Rect::new(ix, row + 2, 22, 24), Icon::Star, 14.0, t.accent);
                }
                let text = ui.ctx.text.ellipsize(font, t.font_size, &m.text, (ix + iw - buttons - 8 - tx) as f32);
                ui.label(Rect::new(tx, row + 2, iw, 24), &text, Font::Regular, t.font_size, t.text, Align::Left);
                let meta =
                    ui.ctx.text.ellipsize(font, t.small_size, &provenance(m, this_year), (iw - buttons - 8) as f32);
                ui.label(
                    Rect::new(ix + 4, row + 26, iw, 18),
                    &meta,
                    Font::Regular,
                    t.small_size,
                    t.text_dim,
                    Align::Left,
                );
                if !m.was.is_empty() {
                    let was = ui.ctx.text.ellipsize(
                        font,
                        t.small_size,
                        &format!("Before: \u{201c}{}\u{201d}", m.was),
                        (iw - buttons - 8) as f32,
                    );
                    ui.label(
                        Rect::new(ix + 4, row + 44, iw, 18),
                        &was,
                        Font::Regular,
                        t.small_size,
                        t.text_faint,
                        Align::Left,
                    );
                }
                let bx = ix + iw - buttons;
                let (pin_tip, pin_icon) =
                    if m.pinned { ("Unpin", Icon::Star) } else { ("Pin: always in mind", Icon::Star) };
                if ui.icon_button(Rect::new(bx, row + 6, 34, 34), pin_icon, pin_tip) {
                    pin = Some(m.clone());
                }
                if ui.icon_button(Rect::new(bx + 38, row + 6, 34, 34), Icon::Edit, "Change") {
                    change = Some(m.clone());
                }
                if ui.icon_button(Rect::new(bx + 76, row + 6, 34, 34), Icon::Close, "Forget this") {
                    forget = Some(m.id);
                }
                row += ROW_H + if m.was.is_empty() { 0 } else { WAS_H };
            }
        }
        if let Some(id) = forget {
            self.change(Request::Forget(id));
            self.memory.items.retain(|m| m.id != id);
            self.memory.total = self.memory.total.saturating_sub(1);
            ui.repaint();
        }
        if let Some(m) = pin {
            let edit = MemoryEdit {
                id: m.id,
                text: m.text.clone(),
                category: m.category.clone(),
                expires: m.expires.clone(),
                pinned: !m.pinned,
            };
            if let Some(shown) = self.memory.items.iter_mut().find(|i| i.id == m.id) {
                shown.pinned = !m.pinned;
            }
            self.change(Request::Pin(edit));
            ui.repaint();
        }
        if let Some(m) = change {
            self.dialog = Some(Dialog {
                id: m.id,
                text: m.text.clone(),
                kind: KINDS.iter().position(|(c, ..)| *c == m.category).unwrap_or(KINDS.len() - 1),
                until: m.expires.clone(),
                pinned: m.pinned,
                error: None,
                sending: false,
                focus: true,
            });
            ui.repaint();
        }
        if all
            && ui.button_full(Rect::new(ix, card.bottom() - 50, 190, 34), None, "Forget everything", ButtonKind::Danger)
        {
            self.confirm = Some(Confirm::Everything);
            ui.repaint();
        }
        y + h + 16
    }

    fn habits_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let apps: Vec<_> = self.memory.apps.iter().take(HABITS_SHOWN).cloned().collect();
        let h = 74 + if apps.is_empty() { 40 } else { apps.len() as i32 * 34 + 56 };
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        let subtitle = if self.memory.habits {
            "The applications you open most, and when."
        } else {
            "Not noted now; what was noted stays until you forget it."
        };
        Self::card_title(ui, card, Icon::Chart, "App habits", subtitle);
        let (ix, iw) = (card.x + 62, w - 62 - 22);
        let mut row = card.y + 70;
        if apps.is_empty() {
            ui.label(
                Rect::new(ix + 4, row, iw, 30),
                "None noted yet.",
                Font::Regular,
                t.font_size,
                t.text_dim,
                Align::Left,
            );
            return y + h + 16;
        }
        for a in &apps {
            ui.label(
                Rect::new(ix + 4, row, iw / 2, 30),
                &app_name(&a.app),
                Font::Regular,
                t.font_size,
                t.text,
                Align::Left,
            );
            let peak = a
                .hours
                .iter()
                .enumerate()
                .filter(|(_, n)| **n > 0)
                .max_by_key(|(h, n)| (**n, core::cmp::Reverse(*h)))
                .map(|(h, _)| h);
            let times = if a.count == 1 { String::from("once") } else { format!("{} times", a.count) };
            let when = match peak {
                Some(h) if a.count > 1 => format!("{times}, mostly around {h:02}:00"),
                _ => times,
            };
            ui.label(
                Rect::new(ix + iw / 2, row, iw / 2, 30),
                &when,
                Font::Regular,
                t.font_size,
                t.text_dim,
                Align::Right,
            );
            row += 34;
        }
        if ui.button(Rect::new(ix, card.bottom() - 50, 160, 34), "Forget habits") {
            self.confirm = Some(Confirm::Habits);
            ui.repaint();
        }
        y + h + 16
    }

    fn conversation_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let turns = self.memory.turns;
        let h = 74 + 40 + if turns > 0 { 48 } else { 0 };
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        Self::card_title(
            ui,
            card,
            Icon::Clock,
            "Recent conversation",
            "What was said lately, so a conversation can carry on: the last turns, for up to 30 days.",
        );
        let (ix, iw) = (card.x + 62, w - 62 - 22);
        let text = match turns {
            0 => String::from("Nothing kept."),
            1 => String::from("One turn kept."),
            n => format!("{n} turns kept."),
        };
        ui.label(Rect::new(ix + 4, card.y + 70, iw, 30), &text, Font::Regular, t.font_size, t.text_dim, Align::Left);
        if turns > 0 && ui.button(Rect::new(ix, card.bottom() - 50, 160, 34), "Forget it") {
            self.confirm = Some(Confirm::Conversation);
            ui.repaint();
        }
        y + h + 16
    }

    /// The page's dialogs (drawn after the scrolled content).
    pub fn overlay(&mut self, ui: &mut Ui) {
        if let Some(msg) = self.error.clone() {
            if ui.message_box("Memory", &msg, &["OK"]).is_some() {
                self.error = None;
            }
            return;
        }
        if let Some(c) = self.confirm {
            let name = self.name.clone();
            let (title, text, yes) = match c {
                Confirm::Everything => (
                    "Forget everything?",
                    format!(
                        "{name} will forget everything it has learned about you, the applications you open and your \
                         recent conversations. This cannot be undone."
                    ),
                    "Forget everything",
                ),
                Confirm::Habits => (
                    "Forget your app habits?",
                    format!("{name} will forget which applications you open, and when."),
                    "Forget habits",
                ),
                Confirm::Conversation => (
                    "Forget the recent conversation?",
                    format!("{name} will not remember what was said lately: the next conversation starts afresh."),
                    "Forget it",
                ),
            };
            match ui.destructive_box(title, &text, &[yes, "Cancel"]) {
                Some(0) => {
                    self.confirm = None;
                    self.change(match c {
                        Confirm::Everything => Request::ForgetAll,
                        Confirm::Habits => Request::ForgetHabits,
                        Confirm::Conversation => Request::ForgetConversation,
                    });
                    match c {
                        Confirm::Everything => {
                            self.memory.items.clear();
                            self.memory.total = 0;
                            self.memory.apps.clear();
                            self.memory.turns = 0;
                        }
                        Confirm::Habits => self.memory.apps.clear(),
                        Confirm::Conversation => self.memory.turns = 0,
                    }
                    ui.repaint();
                }
                Some(_) => self.confirm = None,
                None => {}
            }
            return;
        }
        if let Some(mut d) = self.dialog.take()
            && self.edit_dialog(ui, &mut d)
        {
            self.dialog = Some(d);
        }
    }

    /// The dialog that adds or changes a memory; false once it is done
    /// with (cancelled; or sent, and then it stays until the agent
    /// answers).
    fn edit_dialog(&mut self, ui: &mut Ui, d: &mut Dialog) -> bool {
        let name = self.name.clone();
        ui.modal(540, 404, |ui, card| {
            let t = ui.theme().clone();
            let inner = card.inset(24, 20, 24, 20);
            ui.heading(
                Rect::new(inner.x, inner.y, inner.w, 26),
                if d.id == 0 { "Add a memory" } else { "Change a memory" },
            );
            if core::mem::take(&mut d.focus) {
                ui.focus_text_input("memory-text");
            }
            let mut y = inner.y + 40;
            ui.label(
                Rect::new(inner.x, y, inner.w, 20),
                &format!("What {name} should know about you, in a short sentence."),
                Font::Regular,
                t.small_size,
                t.text_dim,
                Align::Left,
            );
            y += 24;
            let text =
                ui.text_input(Rect::new(inner.x, y, inner.w, 36), "memory-text", &mut d.text, "Prefers tea to coffee");
            if text.changed {
                d.error = None;
            }
            y += 48;
            // Its kind: two rows of three.
            let cw = (inner.w - 16) / 3;
            for (i, (_, _, label)) in KINDS.iter().enumerate() {
                let r = Rect::new(inner.x + (i as i32 % 3) * (cw + 8), y + (i as i32 / 3) * 40, cw, 34);
                let kind = if d.kind == i { ButtonKind::Primary } else { ButtonKind::Secondary };
                if ui.button_full(r, None, label, kind) {
                    d.kind = i;
                }
            }
            y += 88;
            ui.label(Rect::new(inner.x, y, 110, 36), "Until", Font::Regular, t.font_size, t.text_dim, Align::Left);
            let until = ui.text_input(
                Rect::new(inner.x + 110, y, 200, 36),
                "memory-until",
                &mut d.until,
                "Always (YYYY-MM-DD)",
            );
            if until.changed {
                d.error = None;
            }
            y += 46;
            ui.checkbox(Rect::new(inner.x + 110, y, inner.w - 110, 30), "Pinned: always in mind", &mut d.pinned);
            y += 38;
            if text.focused && ui.input.key(keys::TAB) {
                ui.focus_text_input("memory-until");
            } else if until.focused && ui.input.key(keys::TAB) {
                ui.focus_text_input("memory-text");
            }
            let words = d.text.trim();
            let problem = if words.len() > MAX_TEXT {
                Some(format!("That is too long: at most {MAX_TEXT} letters."))
            } else if !d.until.trim().is_empty() && !is_date(d.until.trim()) {
                Some(String::from("Write the end date as year, month and day: 2026-12-31."))
            } else {
                None
            };
            if let Some(text) = d.error.clone().or(problem.clone()) {
                ui.paragraph(Rect::new(inner.x, y, inner.w, 40), &text, t.font_size - 1.0, t.warning);
            }
            let by = card.bottom() - 58;
            if ui.button(Rect::new(inner.right() - 120 - 10 - 100, by, 100, 36), "Cancel") || ui.input.key(keys::ESC) {
                return false;
            }
            let ready = !d.sending && problem.is_none() && !words.is_empty();
            let label = if d.sending { "Saving\u{2026}" } else { "Save" };
            let kind = if ready { ButtonKind::Primary } else { ButtonKind::Secondary };
            let clicked = ui.button_full(Rect::new(inner.right() - 120, by, 120, 36), None, label, kind);
            if (clicked || text.submitted || until.submitted) && ready {
                d.error = None;
                d.sending = true;
                self.change(Request::Edit(MemoryEdit {
                    id: d.id,
                    text: words.to_string(),
                    category: KINDS[d.kind].0.into(),
                    expires: d.until.trim().to_string(),
                    pinned: d.pinned,
                }));
            }
            true
        })
    }
}
