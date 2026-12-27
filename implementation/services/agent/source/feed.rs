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
//! * **Whose line.** What the user wrote ([`Feed::typed`]) or said
//!   ([`Feed::spoken`]) is theirs, and what the agent answers its own
//!   ([`Feed::said`]). What the computer tells the agent
//!   ([`crate::notice`]) is the user's turn to the language model alone,
//!   and never a line.
//! * **Lines grow.** A line is told while it is being said
//!   ([`Feed::growing`]): again under its number as its words come, and
//!   a last time when it is whole, or was cut off ([`Feed::stop`]), or
//!   came to nothing ([`Feed::withdraw`]). Each speaker has one such line
//!   at a time.
//! * **Steps come further.** A step is told as it starts, and again under
//!   the same number whenever its state changes ([`Feed::advance`]).
//! * **Kept, a little.** The last [`KEEP`] lines and steps are kept for an
//!   interface that attaches later ([`Feed::items`]): the shell, started
//!   again, shows the conversation as it stands.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use proto::agent::{Line, Shown, Speaker, Step, StepState};

use crate::activity::Described;

/// The most of what an application calls a step (characters).
const MAX_TITLE: usize = 90;

/// How many lines and steps are kept for an interface that attaches later.
pub const KEEP: usize = 160;
/// The longest line kept (characters): more is cut, with an ellipsis.
const MAX_LINE: usize = 4000;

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
    /// The line being said: the user's, and the agent's.
    open: [Option<u64>; 2],
}

/// Where a speaker's line being said is remembered.
fn place(speaker: Speaker) -> usize {
    match speaker {
        Speaker::User => 0,
        Speaker::Agent => 1,
    }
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
        Feed { next: start.max(1), items: VecDeque::new(), open: [None, None] }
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

    /// A line of `speaker`'s: the line to tell, or none for an empty one.
    fn line(&mut self, speaker: Speaker, text: &str, typed: bool, more: bool, cut: bool) -> Option<Line> {
        let text = tidy(text);
        if text.is_empty() {
            return None;
        }
        let line = Line { id: self.number(), speaker, text, typed, more, cut };
        self.keep(Item::Line(line.clone()));
        Some(line)
    }

    /// The line of `speaker`'s that is being said, if it is still kept.
    fn open_line(&mut self, speaker: Speaker) -> Option<&mut Line> {
        let id = self.open[place(speaker)]?;
        self.items.iter_mut().find_map(|i| match i {
            Item::Line(l) if l.id == id => Some(l),
            _ => None,
        })
    }

    /// `speaker` is saying something, and `text` is what there is of it
    /// so far: the line to tell, or none where nothing changed. The line
    /// is told again under its number until it is whole
    /// ([`Feed::spoken`], [`Feed::said`]), cut off ([`Feed::stop`]) or
    /// taken away ([`Feed::withdraw`]).
    pub fn growing(&mut self, speaker: Speaker, text: &str) -> Option<Line> {
        let text = tidy(text);
        if text.is_empty() {
            return None;
        }
        if let Some(line) = self.open_line(speaker) {
            if line.text == text {
                return None;
            }
            line.text = text;
            return Some(line.clone());
        }
        let line = self.line(speaker, &text, false, true, false)?;
        self.open[place(speaker)] = Some(line.id);
        Some(line)
    }

    /// The line `speaker` was saying is whole, and reads `text`: the line
    /// to tell, under the number it had. Where none was being said,
    /// a line of its own; with no words, the line being said is taken
    /// away.
    fn whole(&mut self, speaker: Speaker, text: &str, cut: bool) -> Option<Line> {
        let Some(id) = self.open[place(speaker)].take() else {
            return self.line(speaker, text, false, false, cut);
        };
        let text = tidy(text);
        let at = self.items.iter().position(|i| matches!(i, Item::Line(l) if l.id == id));
        let Some(at) = at else {
            // It is kept no more: told as it ends all the same.
            return Some(Line { id, speaker, text, typed: false, more: false, cut });
        };
        if text.is_empty() {
            self.items.remove(at);
            return Some(Line { id, speaker, text, typed: false, more: false, cut: false });
        }
        let Some(Item::Line(line)) = self.items.get_mut(at) else { return None };
        line.text = text;
        line.more = false;
        line.cut = cut;
        Some(line.clone())
    }

    /// The user typed `text`: the line to tell, or none for an empty one.
    pub fn typed(&mut self, text: &str) -> Option<Line> {
        self.line(Speaker::User, text, true, false, false)
    }

    /// The user said `text`, heard on this computer: the line to tell,
    /// or none for an empty one. It is theirs however it reads, and they
    /// may say the same thing twice. It is the line that was growing as
    /// they said it, if one was.
    pub fn spoken(&mut self, text: &str) -> Option<Line> {
        self.whole(Speaker::User, text, false)
    }

    /// The agent said `text`: the line to tell, or none for an empty one.
    /// It is the line that was growing as the agent said it, if one was.
    pub fn said(&mut self, text: &str) -> Option<Line> {
        self.whole(Speaker::Agent, text, false)
    }

    /// The agent says `text` of its own accord, whole as it is told, and
    /// beside whatever it is saying of an answer: the line to tell, or
    /// none for an empty one.
    pub fn remark(&mut self, text: &str) -> Option<Line> {
        self.line(Speaker::Agent, text, false, false, false)
    }

    /// The agent was cut off in what it was saying: the line to tell, as
    /// it stands and marked so; none where no line was being said.
    pub fn stop(&mut self) -> Option<Line> {
        let text = self.open_line(Speaker::Agent)?.text.clone();
        self.whole(Speaker::Agent, &text, true)
    }

    /// Nothing came of what `speaker` began to say: the line to tell,
    /// without words, for the interface to take away; none where no line
    /// was being said.
    pub fn withdraw(&mut self, speaker: Speaker) -> Option<Line> {
        self.open[place(speaker)]?;
        self.whole(speaker, "", false)
    }

    /// Whether a line of `speaker`'s is being said.
    pub fn saying(&self, speaker: Speaker) -> bool {
        self.open[place(speaker)].is_some()
    }

    /// The words of the line `speaker` is saying, as far as it was told.
    pub fn shows(&self, speaker: Speaker) -> Option<&str> {
        let id = self.open[place(speaker)]?;
        self.items.iter().find_map(|i| match i {
            Item::Line(l) if l.id == id => Some(l.text.as_str()),
            _ => None,
        })
    }

    /// The agent starts doing what `what` describes: the step to tell.
    pub fn begin(&mut self, what: Described) -> Step {
        let step = Step {
            id: self.number(),
            title: what.title,
            detail: what.detail,
            app: what.app,
            state: StepState::Running,
            part: what.part,
            shown: Shown::Nothing {},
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

    /// Step `id` is called `title` from now on: what its application says
    /// this call does ("Publish v0.1.0 to example.org/project"), in place
    /// of what the action does in general. A step that is over, or not
    /// kept any more, stays as it is.
    pub fn retitle(&mut self, id: u64, title: &str) {
        let step = self.items.iter_mut().find_map(|i| match i {
            Item::Step(s) if s.id == id && !s.state.settled() => Some(s),
            _ => None,
        });
        if let Some(step) = step
            && !title.trim().is_empty()
        {
            step.title = crate::notice::untrusted_line(title, MAX_TITLE);
        }
    }

    /// Step `id` is done, and shows `shown` of what came of it: the step
    /// to tell again, or none as for [`Feed::advance`].
    pub fn done(&mut self, id: u64, shown: Shown) -> Option<Step> {
        self.advance(id, StepState::Done, None)?;
        let step = self.items.iter_mut().find_map(|i| match i {
            Item::Step(s) if s.id == id => Some(s),
            _ => None,
        })?;
        step.shown = shown;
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
#[path = "../../../../verification/unit/services/agent/feed/tests.rs"]
mod tests;
