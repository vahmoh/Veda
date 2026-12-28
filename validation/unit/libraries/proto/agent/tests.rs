// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::agent`.

use alloc::vec;
use alloc::vec::Vec;

use ipc::{Decode, Decoder, Encode, Encoder};

use super::*;

fn roundtrip<T: Encode + Decode>(v: T) -> T {
    let mut e = Encoder::new();
    v.encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let out = T::decode(&mut d).unwrap();
    d.finish().unwrap();
    out
}

#[test]
fn memory_travels_whole() {
    let item = MemoryItem {
        id: 7,
        text: "Likes green tea".into(),
        category: "preference".into(),
        subject: "tea".into(),
        source: "asked".into(),
        said: "remember that I like green tea".into(),
        created: 5,
        updated: 6,
        expires: "2027-01-01".into(),
        pinned: true,
        sensitive: false,
        was: "Likes tea".into(),
    };
    let habit = HabitItem { app: "music".into(), count: 3, hours: vec![0; 24] };
    let overview = MemoryOverview {
        items: vec![item],
        total: 1,
        learn: true,
        recall: false,
        habits: true,
        apps: vec![habit],
        turns: 12,
    };
    assert_eq!(roundtrip(overview.clone()), overview);
    let edit = MemoryEdit {
        id: 0,
        text: "Prefers metric units".into(),
        category: "instruction".into(),
        expires: String::new(),
        pinned: true,
    };
    assert_eq!(roundtrip(edit.clone()), edit);
    assert_eq!(roundtrip(AgentError::Secret), AgentError::Secret);
    assert!(alloc::format!("{}", AgentError::Secret).contains("secret"));
    assert_eq!(roundtrip(AgentError::Full), AgentError::Full);
    assert!(alloc::format!("{}", AgentError::Full).contains("full"));
}

#[test]
fn an_action_says_whether_it_is_for_the_user_to_see() {
    let action = |name: &str, presentation| ActionSpec {
        name: name.into(),
        description: "Shows a picture".into(),
        params: vec![ParamSpec {
            name: "path".into(),
            kind: "string".into(),
            description: "The picture".into(),
            required: true,
            choices: vec![],
        }],
        risk: Risk::Routine,
        presentation,
        previews: presentation == Presentation::Background,
    };
    let info = AppAgentInfo {
        summary: "Photos.".into(),
        actions: vec![action("show_picture", Presentation::Foreground), action("rotate", Presentation::Background)],
        has_state: true,
    };
    assert_eq!(roundtrip(info.clone()), info);
    // What an application built before actions said these things
    // sends ends earlier: its actions run in the background, and none
    // previews.
    let mut e = Encoder::new();
    info.summary.clone().encode(&mut e);
    info.actions.clone().encode(&mut e);
    info.has_state.encode(&mut e);
    let old = AppAgentInfo::decode(&mut Decoder::new(&e.bytes, Vec::new())).unwrap();
    assert!(old.actions.iter().all(|a| a.presentation == Presentation::Background && !a.previews));
    let preview = Preview {
        title: "Publish v0.1.0 to example.org/project".into(),
        shown: "git push origin v0.1.0".into(),
        beyond: true,
        risk: Risk::Sensitive,
        work: vec!["/home/user/Projects/wc".into(), "/home/user/Projects/wc/wc-test".into()],
        refused: "another command still runs".into(),
    };
    assert_eq!(roundtrip(preview.clone()), preview);
    // Values that are neither are refused, as any unknown tag.
    let mut e = Encoder::new();
    3u32.encode(&mut e);
    assert!(Presentation::decode(&mut Decoder::new(&e.bytes, Vec::new())).is_err());
}

#[test]
fn the_conversation_travels_as_lines_and_steps() {
    let line =
        Line { id: 7, speaker: Speaker::User, text: "Play some music".into(), typed: true, more: false, cut: false };
    assert_eq!(roundtrip(AgentEvent::Said { line: line.clone() }), AgentEvent::Said { line });
    let growing = Line { id: 8, speaker: Speaker::Agent, text: "Playing".into(), typed: false, more: true, cut: false };
    assert_eq!(roundtrip(AgentEvent::Said { line: growing.clone() }), AgentEvent::Said { line: growing });
    let cut =
        Line { id: 8, speaker: Speaker::Agent, text: "Playing Neon".into(), typed: false, more: false, cut: true };
    assert_eq!(roundtrip(AgentEvent::Said { line: cut.clone() }), AgentEvent::Said { line: cut });
    for state in [
        StepState::Running,
        StepState::Done,
        StepState::Failed,
        StepState::Waiting,
        StepState::Declined,
        StepState::Cancelled,
    ] {
        let step = Step {
            part: part::MEMORY.into(),
            shown: Shown::Words { text: "I ship on Saturdays".into(), note: "Kept on this computer".into() },
            id: 8,
            title: "Write word_count.rs".into(),
            detail: "~/Documents/word_count.rs".into(),
            app: "editor".into(),
            state,
        };
        assert_eq!(roundtrip(AgentEvent::Step { step: step.clone() }), AgentEvent::Step { step });
        // Only a step that is being done, or held for the user, is not over.
        assert_eq!(state.settled(), !matches!(state, StepState::Running | StepState::Waiting));
    }
    for shown in [Shown::Nothing {}, Shown::Wallpaper { name: "Dunes".into() }] {
        assert_eq!(roundtrip(shown.clone()), shown);
    }
    let timers = alloc::vec![TimerInfo { id: 2, label: "Stretch".into(), due: 1_800_000_000 }];
    assert_eq!(roundtrip(AgentEvent::Timers { timers: timers.clone() }), AgentEvent::Timers { timers });
    assert_eq!(roundtrip(AgentEvent::Called {}), AgentEvent::Called {});
    assert_eq!(roundtrip(crate::shell::Mode::Agentic), crate::shell::Mode::Agentic);
}

ipc::message! {
    /// An action as applications and agents knew it before actions
    /// said where they run.
    #[derive(Debug, Clone, PartialEq)]
    struct OldAction { name: String, description: String, params: Vec<ParamSpec>, risk: Risk }
}

ipc::message! {
    #[derive(Debug, Clone, PartialEq)]
    struct OldInfo { summary: String, actions: Vec<OldAction>, has_state: bool }
}

#[test]
fn applications_and_agents_of_either_age_understand_each_other() {
    let old = OldInfo {
        summary: "Notes.".into(),
        actions: vec![OldAction {
            name: "add_line".into(),
            description: "Adds a line".into(),
            params: vec![],
            risk: Risk::Sensitive,
        }],
        has_state: true,
    };
    // An older application's description: its actions run in the
    // background.
    let mut e = Encoder::new();
    old.clone().encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let info = AppAgentInfo::decode(&mut d).unwrap();
    d.finish().unwrap();
    assert_eq!(info.actions[0].name, "add_line");
    assert_eq!((info.actions[0].risk, info.actions[0].presentation), (Risk::Sensitive, Presentation::Background));
    // A newer one, read by an older agent: as it was, what follows left.
    let mut new = info.clone();
    new.actions[0].presentation = Presentation::Foreground;
    let mut e = Encoder::new();
    new.encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    assert_eq!(OldInfo::decode(&mut d).unwrap(), old);
    assert!(d.remaining() > 0);
}
