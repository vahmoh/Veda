// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The conversation with the agent as Agentic Mode shows it: what the user
//! said or typed, each thing the agent did about it, and what it answered,
//! in the order they happened.
//!
//! The agent service tells the shell lines and steps as they come
//! (`proto::agent`): a [`Thread`] keeps them in order of their numbers, a
//! step told again taking the place of what it was. A line is told while
//! it is being said, again and again under its number as its words come:
//! it grows where it stands, and one that came to nothing (told without
//! words) is taken away. The thread outlives the agent: should the
//! agent's service go away, what it was doing or saying is over
//! ([`Thread::agent_gone`]), and what its successor tells joins the same
//! thread, as its numbers are later ones.
//!
//! The thread is drawn as [`Block`]s: what one speaker said in one go is
//! one paragraph, and the steps between two things said are one list. A
//! line that was cut off ends its paragraph, which says so.

use alloc::string::String;
use alloc::vec::Vec;

use proto::agent::{Line, Speaker, Step, StepState};

/// How many lines and steps the thread keeps: the oldest go first.
pub const KEEP: usize = 400;

/// A line or a step of the thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Line(Line),
    Step(Step),
}

impl Entry {
    /// Its number, which orders the thread.
    pub fn id(&self) -> u64 {
        match self {
            Entry::Line(l) => l.id,
            Entry::Step(s) => s.id,
        }
    }
}

/// A part of the thread as it is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block<'a> {
    /// What one speaker said in one go: its lines, joined. `more` of the
    /// last is to come; `cut`, it was cut off where it ends.
    Said { speaker: Speaker, text: String, typed: bool, more: bool, cut: bool },
    /// What the agent did between two things said.
    Steps(Vec<&'a Step>),
}

/// The conversation as Agentic Mode shows it (see the module's
/// documentation).
#[derive(Debug, Clone, Default)]
pub struct Thread {
    entries: Vec<Entry>,
    /// Counts the changes, for what follows the thread (the view scrolls
    /// to its end as it grows).
    revision: u64,
}

impl Thread {
    /// Takes `entry` at its place: new, or in place of the one with its
    /// number. Whether the thread changed.
    fn put(&mut self, entry: Entry) -> bool {
        match self.entries.binary_search_by_key(&entry.id(), Entry::id) {
            Ok(i) if self.entries[i] == entry => return false,
            Ok(i) => self.entries[i] = entry,
            Err(i) => self.entries.insert(i, entry),
        }
        let excess = self.entries.len().saturating_sub(KEEP);
        self.entries.drain(..excess);
        self.revision += 1;
        true
    }

    /// Something was said, or more of it. Whether the thread changed (a
    /// line it has is told again as the shell attaches to the agent). A
    /// line without words is taken away: nothing came of it.
    pub fn said(&mut self, line: Line) -> bool {
        if !line.text.is_empty() {
            return self.put(Entry::Line(line));
        }
        let Ok(at) = self.entries.binary_search_by_key(&line.id, Entry::id) else { return false };
        if !matches!(self.entries[at], Entry::Line(_)) {
            return false;
        }
        self.entries.remove(at);
        self.revision += 1;
        true
    }

    /// The agent started a step, or one came further. Whether the thread
    /// changed.
    pub fn step(&mut self, step: Step) -> bool {
        self.put(Entry::Step(step))
    }

    /// The agent's service went away: what it was doing, and what it held
    /// for the user's answer, is over, and no more comes of a line that
    /// was being said. Whether the thread changed.
    pub fn agent_gone(&mut self) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            match entry {
                Entry::Step(s) if !s.state.settled() => {
                    s.state = StepState::Cancelled;
                    changed = true;
                }
                Entry::Line(l) if l.more => {
                    l.more = false;
                    changed = true;
                }
                _ => {}
            }
        }
        if changed {
            self.revision += 1;
        }
        changed
    }

    /// Forgets the conversation (another account's desktop takes this
    /// one's place).
    pub fn clear(&mut self) {
        if !self.entries.is_empty() {
            self.entries.clear();
            self.revision += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How often the thread changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The lines and steps, oldest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Whether the agent is doing something: a step runs.
    pub fn working(&self) -> bool {
        self.entries.iter().any(|e| matches!(e, Entry::Step(s) if s.state == StepState::Running))
    }

    /// The steps taken in application `app`, in their order.
    fn steps_in<'a, 'b>(&'a self, app: &'b str) -> impl DoubleEndedIterator<Item = &'a Step> + use<'a, 'b> {
        self.entries.iter().filter_map(move |e| match e {
            Entry::Step(s) if s.app == app && !app.is_empty() => Some(s),
            _ => None,
        })
    }

    /// What the agent is doing in application `app` now: the first of its
    /// steps there that is not over (an application takes them one after
    /// the other).
    pub fn doing_in(&self, app: &str) -> Option<&Step> {
        self.steps_in(app).find(|s| !s.state.settled())
    }

    /// The step the agent took last in application `app`, if it is done
    /// and nothing is left to do there: its work in it is done.
    pub fn done_in(&self, app: &str) -> Option<&Step> {
        let last = self.steps_in(app).next_back()?;
        (last.state == StepState::Done && self.doing_in(app).is_none()).then_some(last)
    }

    /// The application the agent took a step in last, if it has taken one
    /// in any: where it is at work, or was last.
    pub fn last_app(&self) -> Option<&str> {
        self.entries.iter().rev().find_map(|e| match e {
            Entry::Step(s) if !s.app.is_empty() => Some(s.app.as_str()),
            _ => None,
        })
    }

    /// The number after which a conversation that begins now starts: the
    /// last one there is, but for what the user said last that nothing
    /// has followed, which is what the conversation begins with.
    pub fn begins_after(&self) -> u64 {
        let waiting = |e: &&Entry| matches!(e, Entry::Line(l) if l.speaker == Speaker::User);
        let answered = self.entries.len() - self.entries.iter().rev().take_while(waiting).count();
        self.entries[..answered].last().map_or(0, Entry::id)
    }

    /// The thread as it is drawn, oldest first.
    pub fn blocks(&self) -> Vec<Block<'_>> {
        self.blocks_after(0)
    }

    /// What came after number `after`, as it is drawn, oldest first.
    pub fn blocks_after(&self, after: u64) -> Vec<Block<'_>> {
        let mut blocks: Vec<Block> = Vec::new();
        for entry in self.entries.iter().filter(|e| e.id() > after) {
            match (entry, blocks.last_mut()) {
                // What was cut off ends there: the next thing said is
                // another paragraph.
                (Entry::Line(l), Some(Block::Said { speaker, text, more, cut, .. }))
                    if *speaker == l.speaker && !*cut =>
                {
                    text.push(' ');
                    text.push_str(&l.text);
                    (*more, *cut) = (l.more, l.cut);
                }
                (Entry::Line(l), _) => blocks.push(Block::Said {
                    speaker: l.speaker,
                    text: l.text.clone(),
                    typed: l.typed,
                    more: l.more,
                    cut: l.cut,
                }),
                (Entry::Step(s), Some(Block::Steps(steps))) => steps.push(s),
                (Entry::Step(s), _) => blocks.push(Block::Steps(alloc::vec![s])),
            }
        }
        blocks
    }
}

#[cfg(test)]
#[path = "../../../../../../verification/unit/shell/components/desktop/agentic/thread/tests.rs"]
mod tests;
