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
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn line(id: u64, speaker: Speaker, text: &str) -> Line {
        Line { id, speaker, text: text.into(), typed: false, more: false, cut: false }
    }

    fn step(id: u64, title: &str, app: &str, state: StepState) -> Step {
        let (part, shown) = (String::new(), proto::agent::Shown::Nothing {});
        Step { part, shown, id, title: title.into(), detail: String::new(), app: app.into(), state }
    }

    #[test]
    fn a_conversation_begins_with_what_the_user_said_last() {
        let mut t = Thread::default();
        assert_eq!(t.begins_after(), 0);
        t.said(line(1, Speaker::User, "Play some music"));
        // What woke the agent is the conversation's first line.
        assert_eq!(t.begins_after(), 0);
        t.step(step(2, "Play", "music", StepState::Done));
        t.said(line(3, Speaker::Agent, "Playing."));
        assert_eq!(t.begins_after(), 3);
        assert!(t.blocks_after(3).is_empty());
        // The next one begins after all of that.
        t.said(line(4, Speaker::User, "And louder"));
        assert_eq!(t.begins_after(), 3);
        t.said(line(5, Speaker::Agent, "Louder."));
        let later = t.blocks_after(3);
        assert_eq!(later.len(), 2);
        assert!(matches!(&later[0], Block::Said { speaker: Speaker::User, text, .. } if text == "And louder"));
        assert_eq!(t.blocks().len(), 5);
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
        t.said(Line { typed: true, ..line(1, Speaker::User, "Count the words in my notes.") });
        t.step(step(2, "Read notes.txt", "", StepState::Done));
        t.step(step(3, "New document", "editor", StepState::Running));
        t.said(line(4, Speaker::Agent, "There are 412."));
        t.said(line(5, Speaker::Agent, "I've put the tally in a new document."));
        t.said(line(6, Speaker::User, "Thanks."));
        let blocks = t.blocks();
        assert_eq!(blocks.len(), 4);
        assert_eq!(
            blocks[0],
            Block::Said {
                speaker: Speaker::User,
                text: "Count the words in my notes.".into(),
                typed: true,
                more: false,
                cut: false
            }
        );
        let Block::Steps(steps) = &blocks[1] else { panic!("{:?}", blocks[1]) };
        assert_eq!(steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Read notes.txt", "New document"]);
        assert_eq!(
            blocks[2],
            Block::Said {
                speaker: Speaker::Agent,
                text: "There are 412. I've put the tally in a new document.".into(),
                typed: false,
                more: false,
                cut: false
            }
        );
    }

    #[test]
    fn a_line_grows_where_it_stands_and_one_cut_off_ends_its_paragraph() {
        let said = |t: &Thread| -> Vec<(String, bool, bool)> {
            t.blocks()
                .into_iter()
                .filter_map(|b| match b {
                    Block::Said { text, more, cut, .. } => Some((text, more, cut)),
                    Block::Steps(_) => None,
                })
                .collect()
        };
        let mut t = Thread::default();
        // Told as it is said: the same line, longer each time.
        assert!(t.said(Line { more: true, ..line(1, Speaker::User, "Switch my") }));
        assert!(t.said(Line { more: true, ..line(1, Speaker::User, "Switch my wallpaper") }));
        assert_eq!(said(&t), [("Switch my wallpaper".to_string(), true, false)]);
        assert!(t.said(line(1, Speaker::User, "Switch my wallpaper to the dunes.")));
        assert_eq!(t.entries().len(), 1);
        // The agent's answer grows too, and is cut off: its paragraph ends
        // there, and what it says next is another.
        assert!(t.said(Line { more: true, ..line(2, Speaker::Agent, "Done. The dunes") }));
        assert!(t.said(Line { cut: true, ..line(2, Speaker::Agent, "Done. The dunes look") }));
        assert!(t.said(line(3, Speaker::Agent, "Yes?")));
        assert_eq!(
            said(&t),
            [
                ("Switch my wallpaper to the dunes.".to_string(), false, false),
                ("Done. The dunes look".to_string(), false, true),
                ("Yes?".to_string(), false, false)
            ]
        );
        // A line that came to nothing is taken away; one the thread does
        // not have changes nothing, and a step is not a line.
        assert!(t.said(Line { more: true, ..line(4, Speaker::User, "Uh") }));
        let before = t.revision();
        assert!(t.said(line(4, Speaker::User, "")));
        assert!(t.revision() > before && t.entries().len() == 3);
        assert!(!t.said(line(4, Speaker::User, "")));
        t.step(step(5, "Open file", "editor", StepState::Done));
        assert!(!t.said(line(5, Speaker::User, "")));
        assert_eq!(t.entries().len(), 4);
        // An agent that goes away says no more of what it was saying.
        assert!(t.said(Line { more: true, ..line(6, Speaker::Agent, "One moment") }));
        assert!(t.agent_gone());
        assert_eq!(said(&t).last(), Some(&("One moment".to_string(), false, false)));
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
        assert_eq!(t.done_in("editor"), None);
        t.step(step(2, "Write", "editor", StepState::Done));
        assert_eq!(t.doing_in("editor"), None);
        // Its work there is done once the last step is, and none waits.
        assert_eq!(t.done_in("editor").map(|s| s.title.as_str()), Some("Write"));
        assert_eq!(t.done_in("photos"), None);
        // Two steps asked together: the first is what it is doing.
        t.step(step(4, "Save", "editor", StepState::Running));
        t.step(step(5, "Close", "editor", StepState::Running));
        assert_eq!(t.doing_in("editor").map(|s| s.title.as_str()), Some("Save"));
        assert_eq!(t.done_in("editor"), None);
        t.step(step(4, "Save", "editor", StepState::Done));
        assert_eq!(t.doing_in("editor").map(|s| s.title.as_str()), Some("Close"));
        // Work that failed is not done.
        t.step(step(5, "Close", "editor", StepState::Failed));
        assert_eq!((t.doing_in("editor"), t.done_in("editor")), (None, None));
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
