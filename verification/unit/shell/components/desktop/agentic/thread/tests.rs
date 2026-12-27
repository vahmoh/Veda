// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `shell::agentic::thread`.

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
