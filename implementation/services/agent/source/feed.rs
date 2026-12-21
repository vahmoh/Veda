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
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn step(title: &str) -> Described {
        Described { title: title.into(), detail: String::new(), app: "editor".into(), part: String::new() }
    }

    #[test]
    fn lines_and_steps_are_numbered_in_order() {
        let mut feed = Feed::new(1000);
        let user = feed.spoken("  Open my\nnotes ").unwrap();
        let open = feed.begin(step("Open file"));
        let agent = feed.said("They're open.").unwrap();
        assert_eq!((user.id, open.id, agent.id), (1000, 1001, 1002));
        assert_eq!((user.speaker, user.text.as_str(), user.typed), (Speaker::User, "Open my notes", false));
        assert_eq!((agent.speaker, open.state), (Speaker::Agent, StepState::Running));
        assert_eq!(feed.items().map(Item::id).collect::<Vec<_>>(), [1000, 1001, 1002]);
        // A feed started later counts on from its own start.
        assert!(Feed::new(5000).begin(step("x")).id > agent.id);
    }

    #[test]
    fn what_the_agent_says_is_its_line_every_time() {
        let mut feed = Feed::new(1);
        let first = feed.said(" Neon Horizon  is playing. ").unwrap();
        assert_eq!(
            (first.text.as_str(), first.typed, first.speaker),
            ("Neon Horizon is playing.", false, Speaker::Agent)
        );
        // Said again, it is a line again.
        assert!(feed.said("Neon Horizon is playing.").is_some_and(|again| again.id > first.id));
        // What starts as the computer's notices do is a line like any
        // other, when the agent says it.
        assert!(feed.said("[System] is how notices start.").is_some());
        assert_eq!(feed.said("   "), None);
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
    fn a_line_grows_under_its_number_until_it_is_whole() {
        let mut feed = Feed::new(1);
        let first = feed.growing(Speaker::User, "Play").unwrap();
        assert_eq!((first.id, first.text.as_str(), first.more, first.cut), (1, "Play", true, false));
        // The same words again are not told again; nor are none.
        assert_eq!(feed.growing(Speaker::User, " Play "), None);
        assert_eq!(feed.growing(Speaker::User, "  "), None);
        let more = feed.growing(Speaker::User, "Play Neon").unwrap();
        assert_eq!((more.id, more.text.as_str(), more.more), (1, "Play Neon", true));
        // The agent's line grows beside it, under a number of its own.
        let agents = feed.growing(Speaker::Agent, "Playing").unwrap();
        assert_eq!((agents.id, agents.speaker, agents.more), (2, Speaker::Agent, true));
        assert!(feed.saying(Speaker::User) && feed.saying(Speaker::Agent));
        // Whole, it is the same line, and the next is another.
        let whole = feed.spoken("Play Neon Horizon.").unwrap();
        assert_eq!((whole.id, whole.text.as_str(), whole.more, whole.typed), (1, "Play Neon Horizon.", false, false));
        assert!(!feed.saying(Speaker::User));
        let said = feed.said("Playing Neon Horizon.").unwrap();
        assert_eq!((said.id, said.more, said.cut), (2, false, false));
        assert_eq!(feed.said("Anything else?").unwrap().id, 3);
        // What is kept is each line as it stands.
        let kept: Vec<(u64, String, bool)> = feed
            .items()
            .filter_map(|i| match i {
                Item::Line(l) => Some((l.id, l.text.clone(), l.more)),
                Item::Step(_) => None,
            })
            .collect();
        assert_eq!(
            kept,
            [
                (1, "Play Neon Horizon.".to_string(), false),
                (2, "Playing Neon Horizon.".to_string(), false),
                (3, "Anything else?".to_string(), false)
            ]
        );
    }

    #[test]
    fn a_line_cut_off_says_so_and_one_that_came_to_nothing_is_taken_away() {
        let mut feed = Feed::new(1);
        feed.growing(Speaker::Agent, "Done. The dunes look");
        let cut = feed.stop().unwrap();
        assert_eq!((cut.id, cut.text.as_str(), cut.more, cut.cut), (1, "Done. The dunes look", false, true));
        // Nothing was being said: nothing is cut off, and the next line
        // is whole.
        assert_eq!(feed.stop(), None);
        assert!(!feed.saying(Speaker::Agent));
        assert!(feed.said("Playing").is_some_and(|l| l.id == 2 && !l.cut));
        // What began and came to nothing is told without words, and kept
        // no more.
        let began = feed.growing(Speaker::User, "Uh").unwrap();
        let gone = feed.withdraw(Speaker::User).unwrap();
        assert_eq!((gone.id, gone.text.as_str(), gone.more), (began.id, "", false));
        assert!(feed.items().all(|i| i.id() != began.id));
        assert_eq!(feed.withdraw(Speaker::User), None);
        // Whole with no words, it is taken away as well.
        let began = feed.growing(Speaker::Agent, "One").unwrap();
        assert_eq!(feed.said(" ").map(|l| (l.id, l.text, l.cut)), Some((began.id, String::new(), false)));
        // What the agent says of its own accord is a line of its own,
        // beside the answer it is saying.
        let answer = feed.growing(Speaker::Agent, "Here").unwrap();
        let remark = feed.remark("I stopped there.").unwrap();
        assert!(remark.id > answer.id && !remark.more && feed.saying(Speaker::Agent));
        assert_eq!(feed.said("Here it is.").map(|l| l.id), Some(answer.id));
        // A typed line is never the line being said.
        feed.growing(Speaker::User, "Open");
        let typed = feed.typed("Stop").unwrap();
        assert!(typed.typed && !typed.more && feed.saying(Speaker::User));
        assert!(feed.spoken("Open the editor").is_some_and(|l| l.id < typed.id));
    }

    #[test]
    fn what_the_user_typed_is_their_line_marked_as_typed() {
        let mut feed = Feed::new(1);
        let line = feed.typed("what time  is it?").unwrap();
        assert_eq!((line.text.as_str(), line.typed, line.speaker), ("what time is it?", true, Speaker::User));
        assert_eq!(feed.typed("  \n "), None);
        // Typed again, it is a line again.
        assert!(feed.typed("what time is it?").is_some_and(|again| again.id > line.id));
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
        feed.retitle(s.id, "Something else");
        assert_eq!(feed.items().last(), Some(&Item::Step(failed)));
        // A step that is not over is called what its application says the
        // call does, on one bounded line.
        let run = feed.begin(step("Run command"));
        feed.retitle(run.id, "Publish v0.1.0\nto example.org/project");
        feed.retitle(run.id, " ");
        let waiting = feed.advance(run.id, StepState::Waiting, None).unwrap();
        assert_eq!(waiting.title, "Publish v0.1.0 to example.org/project");
        feed.retitle(run.id, &"x".repeat(500));
        let titled = feed.advance(run.id, StepState::Running, None).unwrap();
        assert_eq!(titled.title.chars().count(), MAX_TITLE);
    }

    #[test]
    fn a_step_that_is_done_shows_what_came_of_it() {
        let mut feed = Feed::new(1);
        let s = feed.begin(Described { part: "memory".into(), ..step("Remember") });
        assert_eq!((s.part.as_str(), &s.shown), ("memory", &Shown::Nothing {}));
        let words = Shown::Words { text: "I ship on Saturdays".into(), note: "Kept on this computer".into() };
        let done = feed.done(s.id, words.clone()).unwrap();
        assert_eq!((done.state, &done.shown), (StepState::Done, &words));
        assert_eq!(feed.items().last(), Some(&Item::Step(done)));
        // Over, it stays as it ended; one that failed shows nothing.
        assert_eq!(feed.done(s.id, Shown::Nothing {}), None);
        let f = feed.begin(step("Save"));
        feed.advance(f.id, StepState::Failed, Some("The disk is full"));
        assert_eq!(feed.done(f.id, words), None);
        assert!(matches!(feed.items().last(), Some(Item::Step(s)) if s.shown == Shown::Nothing {}));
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
            if i % 2 == 0 {
                feed.spoken(&i.to_string())
            } else {
                feed.said(&i.to_string())
            };
        }
        assert_eq!(feed.items().count(), KEEP);
        assert_eq!(feed.items().next().map(Item::id), Some(41));
        let long = "word ".repeat(3000);
        let line = feed.spoken(&long).unwrap();
        assert_eq!(line.text.chars().count(), MAX_LINE);
        assert!(line.text.ends_with('\u{2026}'));
    }
}
