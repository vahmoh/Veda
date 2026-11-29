// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The conversation with the agent as Agentic Mode shows it: what the user
//! said or typed, each thing the agent did about it, and what it answered,
//! in the order they happened.
//!
//! The agent service tells the shell lines and steps as they come
//! (`proto::agent`): a [`Thread`] keeps them in order of their numbers, a
//! step told again taking the place of what it was. It outlives the agent:
//! should the agent's service go away, what it was doing is over
//! ([`Thread::agent_gone`]), and what its successor tells joins the same
//! thread, as its numbers are later ones.
//!
//! The thread is drawn as [`Block`]s: what one speaker said in one go is
//! one paragraph, and the steps between two things said are one list.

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
    /// What one speaker said in one go: its lines, joined.
    Said { speaker: Speaker, text: String, typed: bool },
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

    /// Something was said. Whether the thread changed (a line it has is
    /// told again as the shell attaches to the agent).
    pub fn said(&mut self, line: Line) -> bool {
        self.put(Entry::Line(line))
    }

    /// The agent started a step, or one came further. Whether the thread
    /// changed.
    pub fn step(&mut self, step: Step) -> bool {
        self.put(Entry::Step(step))
    }

    /// The agent's service went away: what it was doing, and what it held
    /// for the user's answer, is over. Whether the thread changed.
    pub fn agent_gone(&mut self) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            if let Entry::Step(s) = entry
                && !s.state.settled()
            {
                s.state = StepState::Cancelled;
                changed = true;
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

    /// The step the agent took last in application `app`, if it is not
    /// over: what it is doing there now.
    pub fn doing_in(&self, app: &str) -> Option<&Step> {
        self.entries
            .iter()
            .rev()
            .find_map(|e| match e {
                Entry::Step(s) if s.app == app && !app.is_empty() => Some(s),
                _ => None,
            })
            .filter(|s| !s.state.settled())
    }

    /// The application the agent took a step in last, if it has taken one
    /// in any: where it is at work, or was last.
    pub fn last_app(&self) -> Option<&str> {
        self.entries.iter().rev().find_map(|e| match e {
            Entry::Step(s) if !s.app.is_empty() => Some(s.app.as_str()),
            _ => None,
        })
    }

    /// The thread as it is drawn, oldest first.
    pub fn blocks(&self) -> Vec<Block<'_>> {
        let mut blocks: Vec<Block> = Vec::new();
        for entry in &self.entries {
            match (entry, blocks.last_mut()) {
                (Entry::Line(l), Some(Block::Said { speaker, text, .. })) if *speaker == l.speaker => {
                    text.push(' ');
                    text.push_str(&l.text);
                }
                (Entry::Line(l), _) => {
                    blocks.push(Block::Said { speaker: l.speaker, text: l.text.clone(), typed: l.typed })
                }
                (Entry::Step(s), Some(Block::Steps(steps))) => steps.push(s),
                (Entry::Step(s), _) => blocks.push(Block::Steps(alloc::vec![s])),
            }
        }
        blocks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn line(id: u64, speaker: Speaker, text: &str) -> Line {
        Line { id, speaker, text: text.into(), typed: false }
    }

    fn step(id: u64, title: &str, app: &str, state: StepState) -> Step {
        Step { id, title: title.into(), detail: String::new(), app: app.into(), state }
    }

    #[test]
    fn the_thread_is_in_the_order_things_happened() {
        let mut t = Thread::default();
        assert!(t.is_empty());
        // Told out of order (the shell attached late): ordered by number.
        assert!(t.said(line(30, Speaker::Agent, "It's open.")));
        assert!(t.said(line(10, Speaker::User, "Open my notes.")));
        assert!(t.step(step(20, "Open file", "editor", StepState::Running)));
        assert_eq!(t.entries().iter().map(Entry::id).collect::<Vec<_>>(), [10, 20, 30]);
        // Told again as it stands: nothing changed.
        let before = t.revision();
        assert!(!t.said(line(10, Speaker::User, "Open my notes.")));
        assert_eq!(t.revision(), before);
        // A step that came further takes its own place.
        assert!(t.working());
        assert!(t.step(step(20, "Open file", "editor", StepState::Done)));
        assert_eq!(t.entries().len(), 3);
        assert!(!t.working() && t.revision() > before);
    }

    #[test]
    fn what_was_said_in_one_go_is_one_paragraph() {
        let mut t = Thread::default();
        t.said(Line { id: 1, speaker: Speaker::User, text: "Count the words in my notes.".into(), typed: true });
        t.step(step(2, "Read notes.txt", "", StepState::Done));
        t.step(step(3, "New document", "editor", StepState::Running));
        t.said(line(4, Speaker::Agent, "There are 412."));
        t.said(line(5, Speaker::Agent, "I've put the tally in a new document."));
        t.said(line(6, Speaker::User, "Thanks."));
        let blocks = t.blocks();
        assert_eq!(blocks.len(), 4);
        assert_eq!(
            blocks[0],
            Block::Said { speaker: Speaker::User, text: "Count the words in my notes.".into(), typed: true }
        );
        let Block::Steps(steps) = &blocks[1] else { panic!("{:?}", blocks[1]) };
        assert_eq!(steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Read notes.txt", "New document"]);
        assert_eq!(
            blocks[2],
            Block::Said {
                speaker: Speaker::Agent,
                text: "There are 412. I've put the tally in a new document.".into(),
                typed: false
            }
        );
    }

    #[test]
    fn what_the_agent_is_doing_in_an_application() {
        let mut t = Thread::default();
        t.step(step(1, "New document", "editor", StepState::Done));
        t.step(step(2, "Write", "editor", StepState::Running));
        t.step(step(3, "Check the volume", "", StepState::Running));
        assert_eq!(t.doing_in("editor").map(|s| s.title.as_str()), Some("Write"));
        assert_eq!(t.doing_in("photos"), None);
        // The system's own steps are no application's.
        assert_eq!(t.doing_in(""), None);
        assert_eq!(t.last_app(), Some("editor"));
        assert_eq!(Thread::default().last_app(), None);
        t.step(step(2, "Write", "editor", StepState::Done));
        assert_eq!(t.doing_in("editor"), None);
    }

    #[test]
    fn an_agent_that_goes_away_leaves_nothing_running() {
        let mut t = Thread::default();
        t.step(step(1, "Save", "editor", StepState::Done));
        t.step(step(2, "Write", "editor", StepState::Running));
        t.step(step(3, "Empty the Trash", "", StepState::Waiting));
        assert!(t.agent_gone());
        let states: Vec<StepState> = t
            .entries()
            .iter()
            .filter_map(|e| match e {
                Entry::Step(s) => Some(s.state),
                Entry::Line(_) => None,
            })
            .collect();
        assert_eq!(states, [StepState::Done, StepState::Cancelled, StepState::Cancelled]);
        assert!(!t.agent_gone());
        // Its successor's lines are later ones, and join the thread.
        t.said(line(900, Speaker::Agent, "I'm back."));
        assert_eq!(t.entries().last().map(Entry::id), Some(900));
    }

    #[test]
    fn only_so_much_is_kept() {
        let mut t = Thread::default();
        for id in 0..(KEEP as u64 + 25) {
            t.said(line(id, Speaker::User, &id.to_string()));
        }
        assert_eq!(t.entries().len(), KEEP);
        assert_eq!(t.entries().first().map(Entry::id), Some(25));
        t.clear();
        assert!(t.is_empty());
    }
}
