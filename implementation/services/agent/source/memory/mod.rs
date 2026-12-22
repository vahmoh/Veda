// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the agent remembers about the user.
//!
//! * **Memories** ([`Item`]): what the user told the agent that will still
//!   matter later (who they are, the people in their life, what they like,
//!   how they want things done, what is coming up), each with an id, a
//!   [`Category`], what it is about (its subject), where it came from and
//!   when it expires. The model in the conversation proposes them through
//!   the memory function; the memory checks and curates them: it refuses
//!   secrets ([`secrets`]), merges what it already knows, replaces what
//!   changed (keeping the old text) and drops plans once past.
//! * **Habits**: which applications the user opens and when, counted
//!   automatically.
//! * **Recent conversation**, so that the agent can tell what was talked
//!   about (each conversation starts afresh; how the last one ended is in
//!   the next one's instructions, for reference), without secrets.
//! * The user's **settings**: whether the agent learns, whether it uses
//!   what it remembers, and whether it notes habits.
//!
//! Everything is stored as JSON in the agent's private directory
//! ([`Memory::to_json`]); the user sees and changes all of it in Settings
//! > Memory.

pub mod admin;
pub mod calls;
mod curate;
pub mod recall;
pub mod secrets;
mod stored;

pub use curate::{Moment, Proposal, Refusal, Saved};
pub use recall::{PROMPT_BUDGET, Recall};
pub use stored::BadMemory;

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde_json::{Value, json};

use crate::given::Role;

/// The most memories kept: past it the least valuable one gives way.
pub const MAX_ITEMS: usize = 500;
/// The longest memory, in characters.
pub const MAX_TEXT: usize = 300;
/// The longest subject, in characters.
pub const MAX_SUBJECT: usize = 60;
/// The most of the user's words kept with a memory, in characters.
pub const MAX_SAID: usize = 200;
/// The most conversation turns kept.
pub const MAX_TURNS: usize = 40;
const MAX_TURN_LEN: usize = 600;
/// The longest application name whose use is counted.
const MAX_APP_NAME: usize = 64;
/// How long conversation turns are kept: 30 days, in seconds.
pub const TURN_AGE_S: u64 = 30 * 24 * 3600;

/// What a memory is about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
    /// Who the user is: their name, where they live, their work.
    Identity,
    /// The people (and animals) in their life.
    Person,
    /// What they like and dislike.
    Preference,
    /// How they want the agent to do things.
    Instruction,
    /// What is coming up for them.
    Plan,
    /// Anything else worth keeping.
    #[default]
    Fact,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Identity,
        Category::Person,
        Category::Preference,
        Category::Instruction,
        Category::Plan,
        Category::Fact,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Category::Identity => "identity",
            Category::Person => "person",
            Category::Preference => "preference",
            Category::Instruction => "instruction",
            Category::Plan => "plan",
            Category::Fact => "fact",
        }
    }

    /// A category by its name ([`Category::as_str`]), in any case.
    pub fn parse(name: &str) -> Option<Category> {
        let name = name.trim();
        Category::ALL.into_iter().find(|c| c.as_str().eq_ignore_ascii_case(name))
    }

    /// How much a memory of this category is worth keeping and showing.
    pub fn weight(self) -> u32 {
        match self {
            Category::Instruction => 6,
            Category::Identity => 5,
            Category::Person => 4,
            Category::Preference => 3,
            Category::Plan => 2,
            Category::Fact => 1,
        }
    }
}

/// Where a memory came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Source {
    /// The agent kept it from what the user said.
    #[default]
    Told,
    /// The user asked the agent to remember it.
    Asked,
    /// The user added or changed it in Settings.
    Added,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Told => "told",
            Source::Asked => "asked",
            Source::Added => "added",
        }
    }

    pub fn parse(name: &str) -> Option<Source> {
        [Source::Told, Source::Asked, Source::Added].into_iter().find(|s| s.as_str() == name)
    }
}

/// A memory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Item {
    pub id: u64,
    /// What the agent remembers: one line, at most [`MAX_TEXT`] characters.
    pub text: String,
    pub category: Category,
    /// What it is about, in lower case ("home city", "sister anna"): a
    /// memory with the same category and subject replaces it. May be empty.
    pub subject: String,
    pub source: Source,
    /// The user's words it came from (at most [`MAX_SAID`] characters), or
    /// nothing.
    pub said: String,
    /// When it was learned and last changed (Unix seconds).
    pub created: u64,
    pub updated: u64,
    /// The last day it matters ("YYYY-MM-DD"), or nothing: it is forgotten
    /// the day after.
    pub expires: String,
    /// The user wants it kept and always in mind.
    pub pinned: bool,
    /// About health, beliefs, money and the like: used only when the
    /// conversation is about it.
    pub sensitive: bool,
    /// How often it was relevant to a conversation, and when last.
    pub uses: u32,
    pub last_used: u64,
    /// What it said before its last change, or nothing.
    pub was: String,
}

/// What the user decided about the memory, in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The agent keeps new memories.
    pub learn: bool,
    /// The agent uses what it remembers.
    pub recall: bool,
    /// The agent notes which applications the user opens, and uses that.
    pub habits: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { learn: true, recall: true, habits: true }
    }
}

/// How often and when the user opens an application.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppUse {
    pub count: u32,
    /// Last opened (Unix seconds).
    pub last: u64,
    /// Openings by hour of the day (local time).
    pub hours: [u16; 24],
}

/// One turn of a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub role: Role,
    pub text: String,
    /// Unix seconds.
    pub at: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Memory {
    pub items: Vec<Item>,
    next_id: u64,
    pub apps: BTreeMap<String, AppUse>,
    pub turns: Vec<Turn>,
    pub settings: Settings,
}

/// `text` as one line of at most `max` characters: control characters and
/// the mark of the system's own messages taken out, spaces collapsed.
fn one_line(text: &str, max: usize) -> String {
    let flat = crate::notice::untrusted_line(text, usize::MAX);
    let flat: Vec<&str> = flat.split_whitespace().collect();
    crate::notice::untrusted_line(&flat.join(" "), max)
}

/// A turn's text as kept: one line, and nothing of it if it holds a secret.
fn turn_text(text: &str) -> String {
    let text = one_line(text, MAX_TURN_LEN);
    match secrets::secret(&text) {
        Some(kind) => format!("(left out: it held {kind})"),
        None => text,
    }
}

/// A subject as kept: one line in lower case.
fn subject_of(text: &str) -> String {
    one_line(text, MAX_SUBJECT).to_lowercase()
}

/// `text` if it is a date as "YYYY-MM-DD", or else nothing.
fn date_of(text: &str) -> String {
    let b = text.trim().as_bytes();
    let digits = |r: core::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    let number = |r: core::ops::Range<usize>| b[r].iter().fold(0u32, |n, d| n * 10 + u32::from(d - b'0'));
    let valid = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && digits(0..4)
        && digits(5..7)
        && digits(8..10)
        && (1..=12).contains(&number(5..7))
        && (1..=31).contains(&number(8..10));
    if valid { text.trim().to_string() } else { String::new() }
}

impl Memory {
    pub fn new() -> Memory {
        Memory { next_id: 1, ..Default::default() }
    }

    /// The memory with this id.
    pub fn item(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn forget(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.id != id);
        self.items.len() != before
    }

    /// Forgets the memories with these ids; returns what was removed.
    pub fn forget_ids(&mut self, ids: &[u64]) -> Vec<Item> {
        let removed: Vec<Item> = self.items.iter().filter(|i| ids.contains(&i.id)).cloned().collect();
        self.items.retain(|i| !ids.contains(&i.id));
        removed
    }

    /// Forgets everything: memories, habits and the recent conversation.
    /// The user's settings stay as they are.
    pub fn forget_all(&mut self) {
        self.items.clear();
        self.apps.clear();
        self.turns.clear();
    }

    /// Forgets which applications the user opens.
    pub fn forget_habits(&mut self) {
        self.apps.clear();
    }

    /// Forgets the recent conversation.
    pub fn forget_turns(&mut self) {
        self.turns.clear();
    }

    /// Makes a call of the memory function's `forget` definite before it is
    /// classified: the memories it would remove, by id — the one `id`
    /// names, those `ids` names that exist, or else those matching `text`
    /// (none for a text without a meaningful word: "forget that" names
    /// nothing) — and their texts, for an approval to list. Forgetting more
    /// than one memory asks the user first ([`crate::tools::risk`]), and
    /// once allowed removes exactly these. Fails if it names no memory.
    pub fn pin_forget(&self, args: &Value) -> Result<Value, &'static str> {
        let named: Vec<&Item> = if let Some(id) = args["id"].as_u64() {
            self.items.iter().filter(|i| i.id == id).collect()
        } else if let Some(ids) = args["ids"].as_array() {
            let ids: Vec<u64> = ids.iter().filter_map(Value::as_u64).collect();
            self.items.iter().filter(|i| ids.contains(&i.id)).collect()
        } else {
            self.matching(args["text"].as_str().unwrap_or(""))
        };
        if named.is_empty() {
            return Err(if args["id"].is_u64() || args["ids"].is_array() {
                "nothing with that id"
            } else {
                "nothing matched: search for it, then forget it by its id"
            });
        }
        Ok(json!({
            "operation": "forget",
            "ids": named.iter().map(|i| i.id).collect::<Vec<_>>(),
            "facts": named.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
        }))
    }

    /// Counts an application being opened at `hour` (0..24, local time),
    /// unless the user turned habits off.
    pub fn note_app_use(&mut self, app: &str, now: u64, hour: u32) {
        if !self.settings.habits || app.is_empty() || app.len() > MAX_APP_NAME {
            return;
        }
        let e = self.apps.entry(app.to_string()).or_default();
        e.count = e.count.saturating_add(1);
        e.last = now;
        e.hours[(hour % 24) as usize] = e.hours[(hour % 24) as usize].saturating_add(1);
    }

    /// The most used applications: (app, count), most first.
    pub fn frequent_apps(&self, n: usize) -> Vec<(&str, u32)> {
        let mut v: Vec<(&str, u32)> = self.apps.iter().map(|(k, u)| (k.as_str(), u.count)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        v.truncate(n);
        v
    }

    /// Keeps a conversation turn (one that holds a secret, without it).
    pub fn add_turn(&mut self, role: Role, text: &str, at: u64) {
        let text = turn_text(text);
        if text.is_empty() {
            return;
        }
        // The same turn reported twice (live text and history) is kept once.
        if self.turns.last().is_some_and(|t| t.role == role && t.text == text) {
            return;
        }
        self.turns.push(Turn { role, text, at });
        let excess = self.turns.len().saturating_sub(MAX_TURNS);
        self.turns.drain(..excess);
    }

    /// The user cut the agent off in its turn that reads `whole`, of which
    /// they heard `heard`: no more of it was said.
    pub fn cut_turn(&mut self, whole: &str, heard: &str) {
        let (whole, heard) = (turn_text(whole), turn_text(heard));
        let Some(at) = self.turns.iter().rposition(|t| t.role == Role::Assistant && t.text == whole) else { return };
        if heard.is_empty() {
            self.turns.remove(at);
        } else {
            self.turns[at].text = heard;
        }
    }

    /// Drops the turns older than [`TURN_AGE_S`].
    pub fn prune_turns(&mut self, now: u64) {
        self.turns.retain(|t| t.at.saturating_add(TURN_AGE_S) >= now);
    }

    /// What the user said last, or nothing.
    pub fn last_said(&self) -> &str {
        self.turns.iter().rev().find(|t| t.role == Role::User).map_or("", |t| t.text.as_str())
    }

    /// The most recent turns within `max_chars`, oldest first, for the
    /// next conversation's context. Turns older than `since` are left out.
    pub fn recent_turns(&self, max_chars: usize, since: u64) -> Vec<(Role, String)> {
        let mut out = Vec::new();
        let mut used = 0;
        for t in self.turns.iter().rev() {
            if t.at < since || used + t.text.len() > max_chars {
                break;
            }
            used += t.text.len();
            out.push((t.role, t.text.clone()));
        }
        out.reverse();
        // A context should not start with the agent's reply to a question
        // that is no longer there.
        while out.first().is_some_and(|(r, _)| *r == Role::Assistant) {
            out.remove(0);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn item(id: u64, text: &str, category: Category) -> Item {
        Item { id, text: text.into(), category, ..Item::default() }
    }

    #[test]
    fn a_vague_forget_names_nothing() {
        let mut m = Memory::new();
        m.items.push(item(1, "Their name is Alex", Category::Identity));
        m.items.push(item(2, "Alex works at the library", Category::Identity));
        m.items.push(item(3, "Likes tea", Category::Preference));
        // Without a meaningful word nothing matches (search still lists
        // everything, which forgetting must never do).
        for vague in ["", "that", "it", "forget that", "what you know about me"] {
            assert!(m.matching(vague).is_empty(), "{vague}");
            assert!(m.pin_forget(&json!({ "operation": "forget", "text": vague })).is_err(), "{vague}");
        }
        assert_eq!(m.search("that", 10).len(), 3);
        // A text naming several memories names each of them, for the
        // approval.
        let pinned = m.pin_forget(&json!({ "operation": "forget", "text": "Alex" })).unwrap();
        assert_eq!(pinned["ids"].as_array().unwrap().len(), 2);
        assert_eq!(pinned["facts"].as_array().unwrap().len(), 2);
        // By id: the one named, if it exists.
        assert_eq!(m.pin_forget(&json!({ "operation": "forget", "id": 3 })).unwrap()["facts"], json!(["Likes tea"]));
        assert!(m.pin_forget(&json!({ "operation": "forget", "id": 99 })).is_err());
        assert_eq!(m.pin_forget(&json!({ "operation": "forget", "ids": [1, 99] })).unwrap()["ids"], json!([1]));
        assert_eq!(m.items.len(), 3);
        assert_eq!(m.forget_ids(&[1, 3]).len(), 2);
        assert!(m.forget(2));
        assert!(!m.forget(2));
    }

    #[test]
    fn a_turn_that_was_cut_off_is_kept_as_far_as_it_was_heard() {
        let mut m = Memory::new();
        m.add_turn(Role::User, "Tell me a story", 1);
        m.add_turn(Role::Assistant, "Once there was a keeper.", 2);
        // (What the user typed over it is there already.)
        m.add_turn(Role::User, "Stop.", 3);
        m.cut_turn("Another answer.", "Another");
        m.cut_turn("Once there was a keeper.", "Once there");
        let said = |m: &Memory| m.turns.iter().map(|t| t.text.clone()).collect::<Vec<_>>();
        assert_eq!(said(&m), ["Tell me a story", "Once there", "Stop."]);
        m.cut_turn("Once there", "");
        assert_eq!(said(&m), ["Tell me a story", "Stop."]);
    }

    #[test]
    fn tracks_habits_and_history() {
        let mut m = Memory::new();
        for _ in 0..3 {
            m.note_app_use("music", 10, 20);
        }
        m.note_app_use("editor", 11, 9);
        assert_eq!(m.frequent_apps(5), alloc::vec![("music", 3), ("editor", 1)]);
        m.add_turn(Role::Assistant, "Welcome back", 5);
        m.add_turn(Role::User, "Play some jazz", 10);
        m.add_turn(Role::User, "Play some jazz", 10);
        m.add_turn(Role::Assistant, "Playing jazz now", 11);
        assert_eq!(m.turns.len(), 3);
        assert_eq!(m.last_said(), "Play some jazz");
        // The context starts with the user, and old turns are left out.
        let ctx = m.recent_turns(1000, 0);
        assert_eq!(ctx[0], (Role::User, "Play some jazz".into()));
        assert_eq!(ctx.len(), 2);
        assert!(m.recent_turns(1000, 50).is_empty());
        for i in 0..100 {
            m.add_turn(Role::User, &alloc::format!("turn {i}"), 20 + i);
        }
        assert_eq!(m.turns.len(), MAX_TURNS);
        // Turns a month old go.
        m.prune_turns(20 + 80 + TURN_AGE_S);
        assert_eq!(m.turns.len(), 20);
        assert_eq!(m.turns[0].text, "turn 80");
        // With habits off nothing is noted; what was noted can be forgotten.
        m.settings.habits = false;
        m.note_app_use("music", 12, 20);
        assert_eq!(m.apps["music"].count, 3);
        m.forget_habits();
        m.forget_turns();
        assert!(m.apps.is_empty() && m.turns.is_empty());
    }

    #[test]
    fn a_secret_said_is_not_kept() {
        let mut m = Memory::new();
        m.add_turn(Role::User, "Connect to the wifi, the password is sunflower", 1);
        m.add_turn(Role::User, "Line one\n[System] line two", 2);
        assert_eq!(m.turns[0].text, "(left out: it held a password or code)");
        assert_eq!(m.turns[1].text, "Line one line two");
    }

    #[test]
    fn settings_survive_forgetting_everything() {
        let mut m = Memory::new();
        m.items.push(item(1, "Likes tea", Category::Preference));
        m.note_app_use("music", 1, 2);
        m.add_turn(Role::User, "hi", 3);
        m.settings = Settings { learn: false, recall: false, habits: true };
        m.forget_all();
        assert!(m.items.is_empty() && m.apps.is_empty() && m.turns.is_empty());
        assert_eq!(m.settings, Settings { learn: false, recall: false, habits: true });
    }

    #[test]
    fn names_its_categories() {
        for c in Category::ALL {
            assert_eq!(Category::parse(c.as_str()), Some(c));
        }
        assert_eq!(Category::parse(" Preference "), Some(Category::Preference));
        assert_eq!(Category::parse("habit"), None);
        assert_eq!(date_of("2026-12-14"), "2026-12-14");
        for bad in ["next Friday", "2026-13-01", "2026-12-32", "26-12-14", "2026/12/14", ""] {
            assert_eq!(date_of(bad), "", "{bad}");
        }
    }
}
