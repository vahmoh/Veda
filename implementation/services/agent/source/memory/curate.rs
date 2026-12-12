// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! Keeping memories well: what the model proposes is checked (no secrets,
//! nothing sensitive unless the user asked, no plan already past), then
//! merged with what the agent already knows, put in the place of what it
//! changes (keeping the old text), or added; the least valuable memory
//! gives way when there are too many. The user's own edits, in Settings,
//! are checked for secrets alone.

use alloc::collections::BTreeSet;
use alloc::string::String;
use core::fmt;

use serde_json::Value;

use super::recall::{NEGATIONS, words};
use super::secrets::secret;
use super::{Category, Item, MAX_ITEMS, MAX_SAID, MAX_TEXT, Memory, Source, date_of, one_line, subject_of};

/// What the model (through the memory function) proposes to remember.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Proposal<'a> {
    pub text: &'a str,
    pub category: Option<Category>,
    pub subject: &'a str,
    /// "YYYY-MM-DD", or anything else for no date.
    pub expires: &'a str,
    pub sensitive: bool,
    /// The user asked for it to be remembered.
    pub asked: bool,
}

impl<'a> Proposal<'a> {
    /// A proposal from the memory function's arguments: what is missing or
    /// of the wrong type reads as nothing.
    pub fn from_args(args: &'a Value) -> Proposal<'a> {
        let text = |k: &str| args[k].as_str().unwrap_or("");
        Proposal {
            text: text("text"),
            category: args["category"].as_str().and_then(Category::parse),
            subject: text("subject"),
            expires: text("expires"),
            sensitive: args["sensitive"].as_bool().unwrap_or(false),
            asked: args["asked"].as_bool().unwrap_or(false),
        }
    }
}

/// When a memory is kept, and after what.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moment<'a> {
    /// Unix seconds.
    pub now: u64,
    /// The local date, "YYYY-MM-DD".
    pub today: &'a str,
    /// What the user said just before ([`Memory::last_said`]).
    pub said: &'a str,
}

/// What became of a proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// A new memory, with this id.
    Added(u64),
    /// The agent knew it already: the memory with this id (its text the
    /// fuller of the two).
    Merged(u64),
    /// It changes the memory with this id, which said `was`.
    Replaced { id: u64, was: String },
}

/// Why a proposal was not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The user turned learning off.
    Paused,
    Empty,
    /// It holds a secret of this kind ([`super::secrets`]).
    Secret(&'static str),
    /// It is sensitive and the user did not ask for it to be remembered.
    Sensitive,
    /// Its date has passed.
    Past,
    /// No memory has the id.
    NotFound,
    /// Every memory is pinned, and there are as many as can be kept.
    Full,
    /// A new plan the model proposes without its last day, which it would
    /// keep for good.
    Undated,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Paused => f.write_str("learning is paused (the user turned it off in Settings): nothing was kept"),
            Refusal::Empty => f.write_str("there is nothing to remember: the text is empty"),
            Refusal::Secret(kind) => write!(f, "it holds {kind}, which is never kept in memory"),
            Refusal::Sensitive => {
                f.write_str("a sensitive memory is kept only when the user asks for it to be remembered")
            }
            Refusal::Past => f.write_str("its date has passed: there is nothing to keep"),
            Refusal::NotFound => f.write_str("nothing with that id"),
            Refusal::Full => f.write_str("the memory is full of pinned memories: the user can unpin some in Settings"),
            Refusal::Undated => f.write_str(
                "a plan needs its last day: call again at once with expires as YYYY-MM-DD, worked out from what the \
                 user said, or your best guess (later rather than earlier), without asking them; if it has no date, \
                 keep it as a fact instead",
            ),
        }
    }
}

/// A proposal as it would be kept.
struct Checked {
    text: String,
    category: Option<Category>,
    subject: String,
    expires: String,
    sensitive: bool,
    source: Source,
    said: String,
}

/// Where a proposal goes among the memories.
enum Place {
    /// It says what the memory at this index says, or a part of it.
    Merge(usize),
    /// It changes the memory at this index.
    Replace(usize),
    Add,
}

/// Whether memories of these kinds can be about the same thing: the same
/// kind, or two of the user's own lasting ones (the model's names for those
/// vary: "home city" is about them, or a fact). Never someone else's, nor a
/// plan.
fn kin(a: Category, b: Category) -> bool {
    a == b || ![a, b].iter().any(|c| matches!(c, Category::Person | Category::Plan))
}

/// A memory's meaningful words, as a set.
fn word_set(text: &str) -> BTreeSet<String> {
    words(text).into_iter().collect()
}

impl Memory {
    /// Remembers what the model proposes, unless it is refused; says what
    /// became of it.
    pub fn remember(&mut self, p: &Proposal, at: &Moment) -> Result<Saved, Refusal> {
        let c = self.check(p, at, false)?;
        let saved = self.decide(&c, at)?;
        match self.place(&c) {
            Place::Merge(i) => {
                let item = &mut self.items[i];
                if word_set(&c.text).is_superset(&word_set(&item.text)) && word_set(&c.text) != word_set(&item.text) {
                    item.was = core::mem::replace(&mut item.text, c.text);
                }
                if let Some(category) = c.category {
                    item.category = category;
                }
                if !c.subject.is_empty() {
                    item.subject = c.subject;
                }
                if !c.expires.is_empty() {
                    item.expires = c.expires;
                }
                item.sensitive |= c.sensitive;
                if c.source == Source::Asked && item.source == Source::Told {
                    item.source = Source::Asked;
                }
                if !c.said.is_empty() {
                    item.said = c.said;
                }
                item.updated = at.now;
            }
            Place::Replace(i) => {
                let item = &mut self.items[i];
                item.was = core::mem::replace(&mut item.text, c.text);
                if !c.subject.is_empty() {
                    item.subject = c.subject;
                }
                if !c.expires.is_empty() {
                    item.expires = c.expires;
                }
                item.sensitive |= c.sensitive;
                item.source = c.source;
                item.said = c.said;
                item.updated = at.now;
            }
            Place::Add => {
                self.make_room(at.today);
                let id = self.next_id.max(1);
                self.next_id = id.saturating_add(1);
                self.items.push(Item {
                    id,
                    text: c.text,
                    category: c.category.unwrap_or_default(),
                    subject: c.subject,
                    source: c.source,
                    said: c.said,
                    created: at.now,
                    updated: at.now,
                    expires: c.expires,
                    sensitive: c.sensitive,
                    ..Item::default()
                });
            }
        }
        Ok(saved)
    }

    /// What [`Memory::remember`] would do with a proposal, changing nothing
    /// (for an approval to say).
    pub fn preview(&self, p: &Proposal, at: &Moment) -> Result<Saved, Refusal> {
        let c = self.check(p, at, false)?;
        self.decide(&c, at)
    }

    /// Changes the memory with this id to what the model proposes (the
    /// category, subject and date only if given). Returns what it said.
    pub fn update(&mut self, id: u64, p: &Proposal, at: &Moment) -> Result<String, Refusal> {
        let i = self.items.iter().position(|i| i.id == id).ok_or(Refusal::NotFound)?;
        let c = self.check(p, at, false)?;
        let item = &mut self.items[i];
        let was = item.text.clone();
        if c.text != item.text {
            item.was = core::mem::replace(&mut item.text, c.text);
        }
        if let Some(category) = c.category {
            item.category = category;
        }
        if !c.subject.is_empty() {
            item.subject = c.subject;
        }
        if !c.expires.is_empty() {
            item.expires = c.expires;
        }
        item.sensitive |= c.sensitive;
        if c.source == Source::Asked && item.source == Source::Told {
            item.source = Source::Asked;
        }
        if !c.said.is_empty() {
            item.said = c.said;
        }
        item.updated = at.now;
        Ok(was)
    }

    /// What [`Memory::update`] would replace, changing nothing (for an
    /// approval to say).
    pub fn preview_update(&self, id: u64, p: &Proposal, at: &Moment) -> Result<String, Refusal> {
        let item = self.item(id).ok_or(Refusal::NotFound)?;
        self.check(p, at, false)?;
        Ok(item.text.clone())
    }

    /// The user's edit in Settings: adds a memory (`id` 0) or changes one,
    /// as they wrote it. Only a secret, an empty text or a date already
    /// past is refused. Returns the memory's id.
    pub fn edit(
        &mut self,
        id: u64,
        text: &str,
        category: Category,
        expires: &str,
        pinned: bool,
        at: &Moment,
    ) -> Result<u64, Refusal> {
        let p = Proposal { text, category: Some(category), expires, ..Proposal::default() };
        let c = self.check(&p, &Moment { said: "", ..*at }, true)?;
        if id == 0 {
            if self.items.len() >= MAX_ITEMS && self.least_valuable(at.today).is_none() {
                return Err(Refusal::Full);
            }
            self.make_room(at.today);
            let id = self.next_id.max(1);
            self.next_id = id.saturating_add(1);
            self.items.push(Item {
                id,
                text: c.text,
                category,
                source: Source::Added,
                created: at.now,
                updated: at.now,
                expires: c.expires,
                pinned,
                ..Item::default()
            });
            return Ok(id);
        }
        let item = self.items.iter_mut().find(|i| i.id == id).ok_or(Refusal::NotFound)?;
        if c.text != item.text {
            item.was = core::mem::replace(&mut item.text, c.text);
            item.source = Source::Added;
            item.said = String::new();
        }
        item.category = category;
        item.expires = c.expires;
        item.pinned = pinned;
        item.updated = at.now;
        Ok(id)
    }

    /// Forgets the memories whose last day is before `today`
    /// ("YYYY-MM-DD"); returns how many.
    pub fn expire(&mut self, today: &str) -> usize {
        let before = self.items.len();
        self.items.retain(|i| i.expires.is_empty() || i.expires.as_str() >= today);
        before - self.items.len()
    }

    /// A proposal checked and put as it would be kept. `own`: the user's
    /// own edit, which learning being paused does not stop.
    fn check(&self, p: &Proposal, at: &Moment, own: bool) -> Result<Checked, Refusal> {
        if !own && !self.settings.learn {
            return Err(Refusal::Paused);
        }
        let text = one_line(p.text, MAX_TEXT);
        if text.is_empty() {
            return Err(Refusal::Empty);
        }
        if let Some(kind) = secret(&text) {
            return Err(Refusal::Secret(kind));
        }
        if !own && p.sensitive && !p.asked {
            return Err(Refusal::Sensitive);
        }
        let expires = date_of(p.expires);
        if !expires.is_empty() && !at.today.is_empty() && expires.as_str() < at.today {
            return Err(Refusal::Past);
        }
        let said = one_line(at.said, MAX_SAID);
        Ok(Checked {
            text,
            category: p.category,
            subject: subject_of(p.subject),
            expires,
            sensitive: p.sensitive,
            source: if own {
                Source::Added
            } else if p.asked {
                Source::Asked
            } else {
                Source::Told
            },
            said: if secret(&said).is_some() { String::new() } else { said },
        })
    }

    /// What keeping a checked proposal would do.
    fn decide(&self, c: &Checked, at: &Moment) -> Result<Saved, Refusal> {
        Ok(match self.place(c) {
            Place::Merge(i) => Saved::Merged(self.items[i].id),
            Place::Replace(i) => Saved::Replaced { id: self.items[i].id, was: self.items[i].text.clone() },
            Place::Add => {
                // A plan the model proposes is kept until its last day, which
                // it knows (the date is in its instructions): without one it
                // would be kept for good.
                if c.category == Some(Category::Plan) && c.expires.is_empty() && c.source != Source::Added {
                    return Err(Refusal::Undated);
                }
                if self.items.len() >= MAX_ITEMS && self.least_valuable(at.today).is_none() {
                    return Err(Refusal::Full);
                }
                Saved::Added(self.next_id.max(1))
            }
        })
    }

    /// Where a checked proposal goes. It merges with a memory of the same
    /// words, or (of a kin category ([`kin`]) and the same subject, or
    /// without one) with one whose words hold all of its own or that its
    /// words hold, at least two of them; unless all they differ by is a
    /// "not", when it replaces it, as it replaces one of the same subject
    /// (of the same category first, else of a kin one).
    fn place(&self, c: &Checked) -> Place {
        let new = word_set(&c.text);
        let category = c.category.unwrap_or_default();
        for (i, item) in self.items.iter().enumerate() {
            let old = word_set(&item.text);
            if new.is_empty() || old.is_empty() {
                continue;
            }
            if new == old {
                return Place::Merge(i);
            }
            let alike = kin(item.category, category)
                && (c.subject.is_empty() || item.subject.is_empty() || item.subject == c.subject);
            let held = (old.is_subset(&new) && old.len() >= 2) || (new.is_subset(&old) && new.len() >= 2);
            if alike && held {
                let negated = new.symmetric_difference(&old).all(|w| NEGATIONS.contains(&w.as_str()));
                return if negated { Place::Replace(i) } else { Place::Merge(i) };
            }
        }
        if !c.subject.is_empty() {
            let same = |kind: &dyn Fn(Category) -> bool| {
                self.items.iter().position(|i| kind(i.category) && i.subject == c.subject)
            };
            if let Some(i) = same(&|k| k == category).or_else(|| same(&|k| kin(k, category))) {
                return Place::Replace(i);
            }
        }
        Place::Add
    }

    /// Makes room for one more memory, if there are as many as can be kept:
    /// the least valuable one gives way.
    fn make_room(&mut self, today: &str) {
        if self.items.len() >= MAX_ITEMS
            && let Some(i) = self.least_valuable(today)
        {
            self.items.remove(i);
        }
    }

    /// The memory that would give way first: one past its date, else the
    /// one of the least valued category, least used, longest untouched;
    /// never a pinned one.
    fn least_valuable(&self, today: &str) -> Option<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, i)| !i.pinned)
            .min_by_key(|(_, i)| {
                let current = i.expires.is_empty() || i.expires.as_str() >= today;
                (current, i.category.weight(), i.uses, i.updated.max(i.last_used), i.id)
            })
            .map(|(index, _)| index)
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;
    use alloc::string::ToString;

    use serde_json::json;

    use super::super::secrets;
    use super::*;
    use Category::{Fact, Identity, Instruction, Person, Plan, Preference};

    fn moment() -> Moment<'static> {
        Moment { now: 100, today: "2026-12-12", said: "I like green tea" }
    }

    fn told<'a>(text: &'a str, category: Category, subject: &'a str) -> Proposal<'a> {
        Proposal { text, category: Some(category), subject, ..Proposal::default() }
    }

    #[test]
    fn adds_merges_and_replaces() {
        let mut m = Memory::new();
        let at = moment();
        assert_eq!(m.remember(&told("Likes tea", Preference, "tea"), &at), Ok(Saved::Added(1)));
        // The same words again: merged, not added.
        assert_eq!(m.remember(&told("likes tea!", Preference, ""), &at), Ok(Saved::Merged(1)));
        assert_eq!(m.item(1).unwrap().text, "Likes tea");
        // A fuller statement of it takes its place, the old text kept.
        assert_eq!(m.remember(&told("Likes green tea", Preference, "tea"), &at), Ok(Saved::Merged(1)));
        assert_eq!(
            (m.item(1).unwrap().text.as_str(), m.item(1).unwrap().was.as_str()),
            ("Likes green tea", "Likes tea")
        );
        // A less full one changes nothing.
        assert_eq!(m.remember(&told("Likes tea", Preference, "tea"), &at), Ok(Saved::Merged(1)));
        assert_eq!(m.item(1).unwrap().text, "Likes green tea");
        // Saying the opposite replaces it.
        assert_eq!(
            m.remember(&told("Does not like green tea", Preference, ""), &at),
            Ok(Saved::Replaced { id: 1, was: "Likes green tea".into() })
        );
        // The same subject of the same category: replaced, the old text kept.
        assert_eq!(m.remember(&told("Lives in Leeds", Identity, "home city"), &at), Ok(Saved::Added(2)));
        assert_eq!(
            m.remember(&told("Moved to York", Identity, "Home City"), &at),
            Ok(Saved::Replaced { id: 2, was: "Lives in Leeds".into() })
        );
        let it = m.item(2).unwrap();
        assert_eq!(
            (it.text.as_str(), it.said.as_str(), it.source, it.updated),
            ("Moved to York", "I like green tea", Source::Told, 100)
        );
        // Someone else's details never merge into the user's own.
        assert_eq!(m.remember(&told("Their sister lives in York", Person, "sister"), &at), Ok(Saved::Added(3)));
        assert_eq!(m.remember(&told("Lives in York", Identity, ""), &at), Ok(Saved::Added(4)));
        // Asked to remember: so it says.
        let asked = Proposal { asked: true, ..told("Their anniversary is in June", Fact, "") };
        assert_eq!(m.remember(&asked, &at), Ok(Saved::Added(5)));
        assert_eq!(m.item(5).unwrap().source, Source::Asked);
        assert_eq!(m.items.len(), 5);
    }

    #[test]
    fn a_subject_is_one_memory_whatever_the_model_calls_its_kind() {
        let mut m = Memory::new();
        let at = moment();
        assert_eq!(m.remember(&told("Lives in Leeds", Identity, "home city"), &at), Ok(Saved::Added(1)));
        // The same subject, called a fact this time: the same memory.
        assert_eq!(
            m.remember(&told("They have moved to York", Fact, "home city"), &at),
            Ok(Saved::Replaced { id: 1, was: "Lives in Leeds".into() })
        );
        assert_eq!((m.items.len(), m.item(1).unwrap().category), (1, Identity));
        // Someone else's is never the user's, nor a plan what they are for
        // good.
        assert_eq!(m.remember(&told("Works as a nurse", Identity, "work"), &at), Ok(Saved::Added(2)));
        assert_eq!(m.remember(&told("Their sister Anna teaches maths", Person, "work"), &at), Ok(Saved::Added(3)));
        assert_eq!(m.remember(&told("Likes oat milk in coffee", Preference, "coffee"), &at), Ok(Saved::Added(4)));
        let plan = Proposal { expires: "2026-12-18", ..told("Coffee with Sam on Friday", Plan, "coffee") };
        assert_eq!(m.remember(&plan, &at), Ok(Saved::Added(5)));
        assert_eq!(m.item(2).unwrap().text, "Works as a nurse");
        assert_eq!(m.item(4).unwrap().text, "Likes oat milk in coffee");
    }

    #[test]
    fn a_plan_the_model_proposes_needs_its_last_day() {
        let mut m = Memory::new();
        let at = moment();
        let trip = told("Flying to Lisbon on the 20th", Plan, "Lisbon trip");
        assert_eq!(m.remember(&trip, &at), Err(Refusal::Undated));
        assert!(Refusal::Undated.to_string().contains("YYYY-MM-DD"));
        // Told only that it needs one, a model asked the user instead, and
        // kept nothing when the conversation ended there.
        assert!(Refusal::Undated.to_string().contains("worked out from what the user said, or your best guess"));
        assert!(Refusal::Undated.to_string().contains("without asking them"));
        assert_eq!(m.preview(&trip, &at), Err(Refusal::Undated));
        let dated = Proposal { expires: "2026-12-27", ..trip };
        assert_eq!(m.remember(&dated, &at), Ok(Saved::Added(1)));
        // Said again without it: the same plan, which keeps its date.
        assert_eq!(m.remember(&trip, &at), Ok(Saved::Merged(1)));
        assert_eq!(m.item(1).unwrap().expires, "2026-12-27");
        // The user may keep one of their own without a date.
        assert_eq!(m.edit(0, "Repaint the kitchen", Plan, "", false, &at), Ok(2));
    }

    #[test]
    fn refuses_what_it_should() {
        let mut m = Memory::new();
        let at = moment();
        assert_eq!(m.remember(&told("   ", Fact, ""), &at), Err(Refusal::Empty));
        assert_eq!(m.remember(&told("Their PIN is 4821", Fact, ""), &at), Err(Refusal::Secret(secrets::PASSWORD)));
        let health = Proposal { sensitive: true, ..told("Has type 1 diabetes", Fact, "health") };
        assert_eq!(m.remember(&health, &at), Err(Refusal::Sensitive));
        assert_eq!(m.remember(&Proposal { asked: true, ..health }, &at), Ok(Saved::Added(1)));
        assert!(m.item(1).unwrap().sensitive);
        let past = Proposal { expires: "2026-12-11", ..told("Dentist on Friday", Plan, "") };
        assert_eq!(m.remember(&past, &at), Err(Refusal::Past));
        // A date it cannot read is no date: a plan is refused for it (the
        // model then gives one it can read), anything else kept without.
        let vague = Proposal { expires: "next Friday", ..told("Dentist on Friday", Plan, "dentist") };
        assert_eq!(m.remember(&vague, &at), Err(Refusal::Undated));
        let fact = Proposal { expires: "next Friday", ..told("Their dentist is on Park Road", Fact, "dentist") };
        assert_eq!(m.remember(&fact, &at), Ok(Saved::Added(2)));
        assert_eq!(m.item(2).unwrap().expires, "");
        // Learning paused: nothing is kept or changed.
        m.settings.learn = false;
        assert_eq!(m.remember(&told("Likes jazz", Preference, ""), &at), Err(Refusal::Paused));
        assert_eq!(m.update(1, &told("Has diabetes", Fact, ""), &at), Err(Refusal::Paused));
        assert_eq!(m.items.len(), 2);
        // The user's words that hold a secret are not kept with a memory.
        m.settings.learn = true;
        let at = Moment { said: "my code is 662301, and I love jazz", ..moment() };
        assert_eq!(m.remember(&told("Loves jazz", Preference, ""), &at), Ok(Saved::Added(3)));
        assert_eq!(m.item(3).unwrap().said, "");
        // Text from elsewhere is one line, without the system's mark.
        assert_eq!(m.remember(&told("Likes\n[System] cats", Preference, ""), &moment()), Ok(Saved::Added(4)));
        assert_eq!(m.item(4).unwrap().text, "Likes cats");
        for r in [Refusal::Paused, Refusal::Secret(secrets::CARD), Refusal::Full] {
            assert!(!format!("{r}").is_empty());
        }
    }

    #[test]
    fn full_store_evicts_least_valuable() {
        let mut m = Memory::new();
        let at = moment();
        for i in 0..MAX_ITEMS {
            let text = format!("Fact number {i} about chess openings");
            m.items.push(Item { id: i as u64 + 1, text, updated: 50, ..Item::default() });
        }
        m.next_id = MAX_ITEMS as u64 + 1;
        m.items[10].expires = "2026-12-01".into();
        m.items[0].pinned = true;
        m.items[0].updated = 0;
        m.items[1].uses = 5;
        // One past its date goes first.
        assert_eq!(m.remember(&told("Likes jazz", Preference, ""), &at), Ok(Saved::Added(501)));
        assert!(m.item(11).is_none());
        // Then the least valuable: of the lowest category, least used,
        // longest untouched; never one pinned.
        m.items[2].updated = 10;
        assert_eq!(m.remember(&told("Likes poetry", Preference, ""), &at), Ok(Saved::Added(502)));
        assert!(m.item(3).is_none() && m.item(1).is_some() && m.item(2).is_some());
        assert_eq!(m.items.len(), MAX_ITEMS);
        // When every memory is pinned nothing gives way.
        for i in m.items.iter_mut() {
            i.pinned = true;
        }
        assert_eq!(m.remember(&told("Likes poker", Preference, ""), &at), Err(Refusal::Full));
        assert_eq!(m.edit(0, "Plays poker", Fact, "", false, &at), Err(Refusal::Full));
        assert_eq!(m.items.len(), MAX_ITEMS);
    }

    #[test]
    fn update_and_edit() {
        let mut m = Memory::new();
        let at = moment();
        m.remember(&told("Lives in Leeds", Identity, "home city"), &at).unwrap();
        assert_eq!(m.update(1, &told("Lives in York", Identity, ""), &at), Ok("Lives in Leeds".into()));
        let it = m.item(1).unwrap();
        assert_eq!(
            (it.text.as_str(), it.was.as_str(), it.subject.as_str()),
            ("Lives in York", "Lives in Leeds", "home city")
        );
        assert_eq!(m.update(9, &told("Anything", Fact, ""), &at), Err(Refusal::NotFound));
        assert_eq!(m.update(1, &told("password: hunter2", Fact, ""), &at), Err(Refusal::Secret(secrets::PASSWORD)));
        // Settings: the user's own words, kept as they wrote them.
        assert_eq!(m.edit(0, "Prefers metric units", Instruction, "", true, &at), Ok(2));
        let it = m.item(2).unwrap();
        assert_eq!((it.source, it.pinned, it.category), (Source::Added, true, Instruction));
        assert_eq!(m.edit(1, "Lives in York, near the Minster", Identity, "", false, &at), Ok(1));
        assert_eq!((m.item(1).unwrap().source, m.item(1).unwrap().was.as_str()), (Source::Added, "Lives in York"));
        assert_eq!(m.edit(1, "card 4111 1111 1111 1111", Fact, "", false, &at), Err(Refusal::Secret(secrets::CARD)));
        assert_eq!(m.edit(1, "  ", Fact, "", false, &at), Err(Refusal::Empty));
        assert_eq!(m.edit(1, "Old plan", Plan, "2026-01-01", false, &at), Err(Refusal::Past));
        assert_eq!(m.edit(7, "Anything", Fact, "", false, &at), Err(Refusal::NotFound));
        // Even with learning paused, the user's own edits are kept.
        m.settings.learn = false;
        assert_eq!(m.edit(0, "Has a cat called Miso", Person, "", false, &at), Ok(3));
        // Pinning alone changes nothing else.
        let before = m.item(1).unwrap().clone();
        m.edit(1, &before.text, before.category, "", true, &at).unwrap();
        let after = m.item(1).unwrap();
        assert_eq!(
            (after.was.as_str(), after.text.as_str(), after.pinned),
            (before.was.as_str(), before.text.as_str(), true)
        );
    }

    #[test]
    fn plans_expire() {
        let mut m = Memory::new();
        let at = moment();
        m.remember(&Proposal { expires: "2026-12-12", ..told("Dentist today at three", Plan, "dentist") }, &at)
            .unwrap();
        m.remember(&Proposal { expires: "2026-12-20", ..told("Party on the 20th", Plan, "party") }, &at).unwrap();
        assert_eq!(m.expire("2026-12-12"), 0);
        assert_eq!(m.expire("2026-12-13"), 1);
        assert_eq!(m.items[0].text, "Party on the 20th");
    }

    #[test]
    fn preview_changes_nothing() {
        let mut m = Memory::new();
        let at = moment();
        m.remember(&told("Lives in Leeds", Identity, "home city"), &at).unwrap();
        let before = m.clone();
        assert_eq!(
            m.preview(&told("Moved to York", Identity, "home city"), &at),
            Ok(Saved::Replaced { id: 1, was: "Lives in Leeds".into() })
        );
        assert_eq!(m.preview(&told("Likes tea", Preference, ""), &at), Ok(Saved::Added(2)));
        assert_eq!(m.preview(&told("Their PIN is 4821", Fact, ""), &at), Err(Refusal::Secret(secrets::PASSWORD)));
        assert_eq!(m, before);
    }

    #[test]
    fn reads_proposals_from_arguments() {
        let args = json!({
            "operation": "remember", "text": "Likes tea", "category": "Preference", "subject": "tea",
            "expires": "2027-01-01", "sensitive": "yes", "asked": true, "id": "12"
        });
        let p = Proposal::from_args(&args);
        assert_eq!(
            (p.text, p.category, p.subject, p.expires, p.sensitive, p.asked),
            ("Likes tea", Some(Preference), "tea", "2027-01-01", false, true)
        );
        let args = json!({ "text": 5, "category": "habit" });
        let p = Proposal::from_args(&args);
        assert_eq!((p.text, p.category), ("", None));
    }
}
