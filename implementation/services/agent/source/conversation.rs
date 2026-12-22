// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Conversations: resting and listening for the agent's name, waking, the
//! microphone through the echo gate, notices, and ending.
//!
//! The agent asks its language model itself and keeps the conversation
//! with it ([`crate::chat`]); where speech is on this computer the
//! conversation is by voice ([`crate::spoken`]), and in writing
//! otherwise.
//!
//! * After an error the agent shows it for a moment ([`ERROR_SHOWN_NS`]),
//!   then rests. It listens for its name all the while: a model that failed
//!   once does not leave it deaf.
//! * While it listens for its name, the voice and the listener stay loaded
//!   ([`Agent::speech_ready`]): called, it is there at once.
//! * A conversation that a notice started (a due reminder) is not attended
//!   until the user speaks or writes: until then, nothing that would wake
//!   the agent again runs (`agent::tools::allowed_unattended`).
//! * While the user talks in a conversation they asked for, and while the
//!   agent's voice answers, the window system hears that the user is there
//!   ([`Agent::user_active`]), so that the screen does not lock in the
//!   middle of a conversation held hands-free. Nothing the agent hears
//!   while it only listens for its name counts, nor does a conversation a
//!   notice started (`agent::presence` says why).

use agent::gate::EchoGate;
use agent::given::{Kind, Role};
use agent::notice::Notice;
use agent::prompt::{self, Instructions, PromptContext};
use proto::agent::AgentState;
use proto::shell::Mode;
use runtime::println;

use crate::worker;
use crate::{Agent, listen};

/// How the last conversation ended, shown to the next one for reference
/// (not as turns to continue) ...
const RECAP_CHARS: usize = 800;
/// ... or, in Agentic Mode, the thread on the user's screen, which the
/// next conversation carries on: more of it.
const THREAD_CHARS: usize = 2400;
/// ... if it was within the last few hours.
const RECAP_AGE_S: u64 = 6 * 3600;
/// How long an error is shown before the agent rests and listens again.
pub const ERROR_SHOWN_NS: u64 = 10_000_000_000;

impl Agent {
    /// The resting state: asleep, or off without a key.
    pub(crate) fn rest(&mut self) {
        self.rest_at = None;
        self.speech_check(runtime::time::now_ns());
        let (configured, enabled) = {
            let s = self.shared.lock();
            (s.can_ask(), s.config.enabled)
        };
        // In a conversation by voice the agent's turn is over, not the
        // conversation: it listens (`crate::spoken`).
        if self.talk.is_some() {
            if enabled && configured {
                self.talk_state();
            } else {
                self.end_conversation(None);
            }
            return;
        }
        let service = self.config().service();
        if !enabled {
            self.set_state(AgentState::Off, "The agent is switched off in Settings.");
        } else if let Some(service) = service.filter(|_| !configured) {
            self.set_state(
                AgentState::Off,
                &format!("Add your {} API key in Settings to talk with me.", service.name()),
            );
        } else {
            self.set_state(AgentState::Asleep, "");
        }
        self.update_listening();
    }

    /// Opens the microphone for whoever listens, unless it is open. What
    /// the gate knew of the room is not so any more once it was closed.
    pub(crate) fn open_mic(&mut self) -> bool {
        let Some(v) = &mut self.voice else { return false };
        if !v.mic_open() {
            self.gate = EchoGate::default();
        }
        v.open_mic()
    }

    /// Listens for the agent's name while it is asleep (when the user
    /// wants that, the microphone is on, and the listener is on this
    /// computer: `crate::spoken`), and stops otherwise: the microphone is
    /// closed when nobody listens.
    pub(crate) fn update_listening(&mut self) {
        let (name, wanted) = {
            let s = self.shared.lock();
            (s.config.name.clone(), s.config.enabled && s.config.listen_for_name)
        };
        let listen = wanted
            && self.spoken()
            && !self.muted
            && !self.locked
            && matches!(self.state, AgentState::Asleep | AgentState::Error)
            && self.talk.is_none()
            // A listener that could not hear is begun anew, if the voice
            // and the listener are still here (`Agent::housekeeping`).
            && !self.listener.as_ref().is_some_and(listen::Listener::failed);
        if !listen {
            self.listener = None;
            if self.talk.is_none()
                && let Some(v) = &mut self.voice
            {
                v.close_mic();
            }
            return;
        }
        if self.listener.is_none() && self.open_mic() {
            self.listener = Some(listen::Listener::new(&name, self.budget.clone()));
        }
        self.speech_ready(runtime::time::now_ns());
    }

    /// Starts a conversation, or goes on with the one there is;
    /// `attended` if the user asked for it (a click, its name), not a
    /// notice. None starts while the screen is locked: it waits for it to
    /// be unlocked (see [`crate::lock`]).
    pub(crate) fn wake(&mut self, reason: &str, attended: bool) {
        if self.locked {
            println!("not waking ({reason}): the screen is locked");
            self.wake_on_unlock |= attended;
            return;
        }
        if !self.shared.lock().config.enabled {
            self.rest();
            return;
        }
        // With speech on this computer, a conversation by voice
        // (`crate::spoken`).
        self.speech_check(runtime::time::now_ns());
        if self.spoken() && self.shared.lock().can_ask() {
            self.talk_wake(reason, attended);
            return;
        }
        // Without it the model answers what woke the agent, in writing:
        // no conversation by voice begins (`crate::chat`).
        let given = core::mem::take(&mut self.on_wake);
        if given.is_empty() {
            println!("no conversation by voice ({reason}): the agent answers in writing");
        }
        for (text, kind) in given {
            self.chat_turn(&text, kind);
        }
    }

    /// The prompt for a conversation that begins with `line`, which the
    /// user has written and the agent has kept already: as it was before
    /// that line, which the conversation itself brings.
    pub(crate) fn prompt_before(&self, line: Option<&str>) -> Instructions {
        let installed = &self.installed;
        let agentic = self.mode == Mode::Agentic;
        let unix = runtime::time::unix_time_ns() / 1_000_000_000;
        let since = unix.saturating_sub(RECAP_AGE_S);
        let spoken = self.spoken();
        let (memory, recap, apps, name, first, paused, unused) = {
            let mut s = self.shared.lock();
            let mut turns = s.memory.recent_turns(if agentic { THREAD_CHARS } else { RECAP_CHARS }, since);
            let begun =
                line.is_some_and(|line| turns.last().is_some_and(|(role, text)| *role == Role::User && text == line));
            if begun {
                turns.pop();
            }
            let recap: String = turns
                .iter()
                .map(|(role, text)| format!("{}: {}\n", if *role == Role::User { "User" } else { "You" }, text))
                .collect();
            // What the instructions hold of the memory: the profile, and
            // more as it fits. What bears on each line of the user's
            // comes with it (`crate::chat`).
            s.memory.expire(&worker::today());
            let recall = s.memory.recall(&format!("{recap}{}", line.unwrap_or("")), true);
            s.memory.note_used(&recall.relevant, unix);
            (
                s.memory.prompt_section(&recall),
                recap,
                prompt::catalog(installed, &s.apps, &s.listed),
                s.config.name.clone(),
                s.memory.items.is_empty() && s.memory.turns.len() <= usize::from(begun),
                !s.memory.settings.learn,
                !s.memory.settings.recall,
            )
        };
        prompt::system_prompt(&PromptContext {
            agent_name: &name,
            memory: &memory,
            last_conversation: &recap,
            apps: &apps,
            first_meeting: first,
            agentic,
            spoken,
            memory_paused: paused,
            memory_unused: unused,
        })
    }

    /// Ends the conversation by voice, if one is on; `error` is shown for
    /// a moment before the agent rests. The conversation with the model
    /// outlasts it ([`crate::chat`]), and so do the calls that run.
    pub(crate) fn end_conversation(&mut self, error: Option<&str>) {
        if let Some(mut talk) = self.talk.take() {
            // The line of an answer the voice was still saying is whole.
            if let Some(text) = talk.said_whole() {
                self.answered(&text);
            }
            let lasted = runtime::time::now_ns().saturating_sub(talk.started_ns());
            println!("conversation ended after {} s", lasted / 1_000_000_000);
        }
        if let Some(v) = &mut self.voice {
            v.close_speaker();
            v.duck_others(false);
        }
        self.shared.lock().save_memory();
        match error {
            Some(e) => {
                self.set_state(AgentState::Error, e);
                self.rest_at = Some(runtime::time::now_ns() + ERROR_SHOWN_NS);
                self.update_listening();
            }
            None => self.rest(),
        }
    }

    /// Tells the agent something that happened, as a turn for its
    /// language model, waking it for it: the user did not ask, so a
    /// conversation it begins is not attended.
    pub(crate) fn notice(&mut self, notice: &Notice) {
        self.on_wake.push((notice.text(), Kind::Notice));
        self.wake("a notice", false);
    }

    /// Takes what the microphone recorded through the echo gate
    /// (`agent::gate`): to the conversation by voice while one is on, to the
    /// listener while the agent is asleep.
    pub(crate) fn mic(&mut self) {
        if self.muted {
            return;
        }
        if let Some(v) = &mut self.voice {
            let (sound, echo) = v.read_mic();
            self.gate.hear(sound, echo);
        }
        let now = runtime::time::now_ns();
        while let Some(packet) = self.gate.packet() {
            if let Some(v) = &mut self.voice {
                v.meter(&packet);
            }
            if self.talk.is_some() {
                self.talk_hears(&packet, now);
            } else if let Some(l) = &mut self.listener {
                l.hears(&packet, &mut self.gate, now);
            }
        }
    }

    /// Ends conversations that are over or quiet, tells the window system
    /// when the user is there (`agent::presence`), takes in settings that
    /// changed, and rests again once an error has been shown.
    pub(crate) fn housekeeping(&mut self, now: u64) {
        // Settings or applications changed.
        let (gc, ga, gm) = {
            let s = self.shared.lock();
            (s.config_generation, s.apps_generation, s.memory_generation)
        };
        if ga != self.seen_apps {
            self.installed = worker::installed_apps();
        }
        // The user changed the memory in Settings: the instructions hold it
        // as it is now.
        if gm != self.seen_memory {
            self.seen_memory = gm;
            self.prompt_stale = true;
        }
        self.talk_housekeeping(now);
        if gc != self.seen_config {
            // The model reads the instructions as they are now with its
            // next turn: the agent's name may be another.
            self.prompt_stale = true;
            self.chat_settings_changed();
            if !self.chat.answering() {
                // A new name is listened for from now on.
                self.listener = None;
                self.rest();
            }
            // The interface shows the agent's name.
            self.publish();
        }
        self.seen_config = gc;
        self.seen_apps = ga;
        self.chat_housekeeping(now);
        // An error has been shown long enough.
        if self.state == AgentState::Error && self.rest_at.is_some_and(|at| now >= at) {
            self.rest();
        }
        // The microphone may not have been there when the agent fell
        // asleep, nor the voice and the listener; and those may have been
        // removed since, while nothing was said for the listener to hear.
        if self.state == AgentState::Asleep && now >= self.listen_retry_at {
            self.listen_retry_at = now + 5_000_000_000;
            self.speech_check(now);
            self.update_listening();
        }
    }
}
