// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The conversation as the interface is told it: what was said, in words,
//! and what the agent did about it, step by step (`proto::agent`'s
//! [`Line`]s and [`Step`]s). The shell's Agentic Mode shows them as a
//! thread.
//!
//! * **Numbered from the clock.** A [`Feed`] numbers its lines and steps
//!   from where it was started ([`Feed::new`], with the time), each one
//!   greater than the last: an interface that outlives the agent, or the
//!   other way round, can tell what it has from what is new, and puts the
//!   whole in order.
//! * **Told once.** Deepgram reports a turn both as live text and as
//!   history, and gives back what the user typed as the user's turn: a line
//!   the last line already says is not said again ([`Feed::heard`]). What
//!   the computer tells the agent ([`crate::notice`]) is the user's turn to
//!   the language model alone, and never a line.
//! * **Steps come further.** A step is told as it starts, and again under
//!   the same number whenever its state changes ([`Feed::advance`]).
//! * **Kept, a little.** The last [`KEEP`] lines and steps are kept for an
//!   interface that attaches later ([`Feed::items`]): the shell, started
//!   again, shows the conversation as it stands.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use proto::agent::{Line, Speaker, Step, StepState};

use crate::activity::Described;
use crate::deepgram::Role;
use crate::notice;

/// How many lines and steps are kept for an interface that attaches later.
pub const KEEP: usize = 160;
/// The longest line kept (characters): more is cut, with an ellipsis.
const MAX_LINE: usize = 4000;
/// How many typed lines wait to be given back by Deepgram at once.
const MAX_TYPED: usize = 8;

/// A line or a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Line(Line),
    Step(Step),
}

impl Item {
    /// Its number.
    pub fn id(&self) -> u64 {
        match self {
            Item::Line(l) => l.id,
            Item::Step(s) => s.id,
        }
    }
}

/// The conversation as the interface is told it (see the module's
/// documentation).
#[derive(Debug, Clone)]
pub struct Feed {
    next: u64,
    items: VecDeque<Item>,
    /// What the user typed that Deepgram has not given back yet.
    typed: VecDeque<String>,
}

/// `text` as a line: its spaces single, cut to [`MAX_LINE`] characters.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    if out.chars().count() > MAX_LINE {
        out = out.chars().take(MAX_LINE - 1).collect();
        out.push('\u{2026}');
    }
    out
}

impl Feed {
    /// A feed whose first line or step has the number `start`: the time,
    /// so that a later feed's numbers are greater than an earlier one's.
    pub fn new(start: u64) -> Feed {
        Feed { next: start.max(1), items: VecDeque::new(), typed: VecDeque::new() }
    }

    fn number(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    fn keep(&mut self, item: Item) {
        self.items.push_back(item);
        while self.items.len() > KEEP {
            self.items.pop_front();
        }
    }

    /// The last line said, whatever was done since.
    fn last_line(&self) -> Option<&Line> {
        self.items.iter().rev().find_map(|i| match i {
            Item::Line(l) => Some(l),
            Item::Step(_) => None,
        })
    }

    /// The user typed `text`: the line to tell, or none for an empty one.
    /// Deepgram gives it back as the user's turn, which [`Feed::heard`]
    /// then leaves out.
    pub fn typed(&mut self, text: &str) -> Option<Line> {
        let text = tidy(text);
        if text.is_empty() {
            return None;
        }
        if self.typed.len() == MAX_TYPED {
            self.typed.pop_front();
        }
        self.typed.push_back(text.clone());
        let line = Line { id: self.number(), speaker: Speaker::User, text, typed: true };
        self.keep(Item::Line(line.clone()));
        Some(line)
    }

    /// The user said `text`, heard on this computer: the line to tell,
    /// or none for an empty one. It is theirs however it reads: nobody
    /// gives it back, and they may say the same thing twice.
    pub fn spoken(&mut self, text: &str) -> Option<Line> {
        let text = tidy(text);
        if text.is_empty() {
            return None;
        }
        let line = Line { id: self.number(), speaker: Speaker::User, text, typed: false };
        self.keep(Item::Line(line.clone()));
        Some(line)
    }

    /// Deepgram reported that `role` said `text`: the line to tell, or
    /// none for what is no line (nothing, a notice of the computer's) or
    /// was told already (what the user typed, a turn reported twice).
    pub fn heard(&mut self, role: Role, text: &str) -> Option<Line> {
        let text = tidy(text);
        if text.is_empty() {
            return None;
        }
        let speaker = match role {
            Role::User => Speaker::User,
            Role::Assistant => Speaker::Agent,
        };
        if speaker == Speaker::User {
            if text.starts_with(notice::MARKER) {
                return None;
            }
            if let Some(i) = self.typed.iter().position(|t| *t == text) {
                self.typed.remove(i);
                return None;
            }
        }
        if self.last_line().is_some_and(|l| l.speaker == speaker && l.text == text) {
            return None;
        }
        let line = Line { id: self.number(), speaker, text, typed: false };
        self.keep(Item::Line(line.clone()));
        Some(line)
    }

    /// The agent starts doing what `what` describes: the step to tell.
    pub fn begin(&mut self, what: Described) -> Step {
        let step = Step {
            id: self.number(),
            title: what.title,
            detail: what.detail,
            app: what.app,
            state: StepState::Running,
        };
        self.keep(Item::Step(step.clone()));
        step
    }

    /// Step `id` is now `state` (with `detail` in place of its own, if
    /// given: why it failed): the step to tell again, or none if it is not
    /// kept any more, was over already, or is as it was.
    pub fn advance(&mut self, id: u64, state: StepState, detail: Option<&str>) -> Option<Step> {
        let step = self.items.iter_mut().find_map(|i| match i {
            Item::Step(s) if s.id == id => Some(s),
            _ => None,
        })?;
        if step.state.settled() || (step.state == state && detail.is_none()) {
            return None;
        }
        step.state = state;
        if let Some(d) = detail {
            step.detail = d.into();
        }
        Some(step.clone())
    }

    /// Every step being done ends as `state` (the agent was stopped, or
    /// went away): the steps to tell again. Those held for the user wait
    /// on.
    pub fn settle_running(&mut self, state: StepState) -> Vec<Step> {
        let running: Vec<u64> = self
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Step(s) if s.state == StepState::Running => Some(s.id),
                _ => None,
            })
            .collect();
        running.into_iter().filter_map(|id| self.advance(id, state, None)).collect()
    }

    /// The lines and steps kept, oldest first, as they stand.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.items.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn step(title: &str) -> Described {
        Described { title: title.into(), detail: String::new(), app: "editor".into() }
    }

    #[test]
    fn lines_and_steps_are_numbered_in_order() {
        let mut feed = Feed::new(1000);
        let user = feed.heard(Role::User, "  Open my\nnotes ").unwrap();
        let open = feed.begin(step("Open file"));
        let agent = feed.heard(Role::Assistant, "They're open.").unwrap();
        assert_eq!((user.id, open.id, agent.id), (1000, 1001, 1002));
        assert_eq!((user.speaker, user.text.as_str(), user.typed), (Speaker::User, "Open my notes", false));
        assert_eq!((agent.speaker, open.state), (Speaker::Agent, StepState::Running));
        assert_eq!(feed.items().map(Item::id).collect::<Vec<_>>(), [1000, 1001, 1002]);
        // A feed started later counts on from its own start.
        assert!(Feed::new(5000).begin(step("x")).id > agent.id);
    }

    #[test]
    fn a_turn_reported_twice_is_one_line() {
        let mut feed = Feed::new(1);
        assert!(feed.heard(Role::User, "Play some music").is_some());
        // Its history, after the call it led to.
        feed.begin(step("Play"));
        assert_eq!(feed.heard(Role::User, "Play some music"), None);
        assert!(feed.heard(Role::Assistant, "Neon Horizon is playing.").is_some());
        assert_eq!(feed.heard(Role::Assistant, "Neon Horizon is playing."), None);
        // Said again later, it is said again.
        assert!(feed.heard(Role::User, "Play some music").is_some());
        // The same words from the other side are another line.
        assert!(feed.heard(Role::Assistant, "Play some music").is_some());
        assert_eq!(feed.heard(Role::Assistant, "   "), None);
    }

    #[test]
    fn what_was_heard_on_this_computer_is_the_users_line_every_time() {
        let mut feed = Feed::new(1);
        let line = feed.spoken(" What time  is it? ").unwrap();
        assert_eq!((line.text.as_str(), line.typed, line.speaker), ("What time is it?", false, Speaker::User));
        // Said again, it is a line again: nobody gives it back.
        let again = feed.spoken("What time is it?").unwrap();
        assert!(again.id > line.id);
        // Nor is it taken for what was typed.
        feed.typed("Open the editor");
        assert!(feed.spoken("Open the editor").is_some());
        assert_eq!(feed.spoken("  \n "), None);
    }

    #[test]
    fn what_the_user_typed_is_not_heard_again() {
        let mut feed = Feed::new(1);
        let line = feed.typed("what time  is it?").unwrap();
        assert_eq!((line.text.as_str(), line.typed, line.speaker), ("what time is it?", true, Speaker::User));
        assert_eq!(feed.typed("  \n "), None);
        // Deepgram gives it back as the user's turn, once.
        assert_eq!(feed.heard(Role::User, "what time is it?"), None);
        assert!(feed.heard(Role::Assistant, "Half past six.").is_some());
        let spoken = feed.heard(Role::User, "what time is it?").unwrap();
        assert!(!spoken.typed);
        // Only so many wait to be given back.
        for i in 0..20 {
            feed.typed(&i.to_string());
        }
        assert!(feed.heard(Role::User, "0").is_some());
        assert_eq!(feed.heard(Role::User, "19"), None);
    }

    #[test]
    fn the_computers_notices_are_not_lines() {
        let mut feed = Feed::new(1);
        let notice = crate::notice::Notice::TimerDue { label: "tea" }.text();
        assert_eq!(feed.heard(Role::User, &notice), None);
        assert_eq!(feed.items().count(), 0);
        // The agent quoting the marker says a line like any other.
        assert!(feed.heard(Role::Assistant, "[System] is how notices start.").is_some());
    }

    #[test]
    fn a_step_comes_further_until_it_is_over() {
        let mut feed = Feed::new(1);
        let s = feed.begin(step("Save"));
        // Nothing to tell while it is as it was.
        assert_eq!(feed.advance(s.id, StepState::Running, None), None);
        let waiting = feed.advance(s.id, StepState::Waiting, None).unwrap();
        assert_eq!((waiting.id, waiting.state, waiting.title.as_str()), (s.id, StepState::Waiting, "Save"));
        assert_eq!(feed.advance(s.id, StepState::Running, None).map(|s| s.state), Some(StepState::Running));
        let failed = feed.advance(s.id, StepState::Failed, Some("The disk is full")).unwrap();
        assert_eq!((failed.state, failed.detail.as_str()), (StepState::Failed, "The disk is full"));
        // Over, it stays as it ended.
        assert_eq!(feed.advance(s.id, StepState::Done, None), None);
        assert_eq!(feed.advance(99, StepState::Done, None), None);
        assert_eq!(feed.items().last(), Some(&Item::Step(failed)));
    }

    #[test]
    fn stopping_ends_what_runs_and_leaves_what_waits() {
        let mut feed = Feed::new(1);
        let (a, b, c) = (feed.begin(step("A")), feed.begin(step("B")), feed.begin(step("C")));
        feed.advance(b.id, StepState::Waiting, None);
        feed.advance(c.id, StepState::Done, None);
        let ended = feed.settle_running(StepState::Cancelled);
        assert_eq!(ended.iter().map(|s| (s.id, s.state)).collect::<Vec<_>>(), [(a.id, StepState::Cancelled)]);
        assert!(feed.settle_running(StepState::Cancelled).is_empty());
    }

    #[test]
    fn only_so_much_is_kept() {
        let mut feed = Feed::new(1);
        for i in 0..KEEP + 40 {
            feed.heard(if i % 2 == 0 { Role::User } else { Role::Assistant }, &i.to_string());
        }
        assert_eq!(feed.items().count(), KEEP);
        assert_eq!(feed.items().next().map(Item::id), Some(41));
        let long = "word ".repeat(3000);
        let line = feed.heard(Role::User, &long).unwrap();
        assert_eq!(line.text.chars().count(), MAX_LINE);
        assert!(line.text.ends_with('\u{2026}'));
    }
}
