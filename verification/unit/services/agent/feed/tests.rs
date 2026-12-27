// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::feed`.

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
    assert_eq!((first.text.as_str(), first.typed, first.speaker), ("Neon Horizon is playing.", false, Speaker::Agent));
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
