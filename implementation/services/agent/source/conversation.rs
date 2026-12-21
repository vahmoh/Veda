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
//!   then rests, listening for its name again: a model that failed once
//!   does not leave it deaf.
//! * A conversation that a notice started (a due reminder) is not attended
//!   until the user speaks or writes: until then, nothing that would wake
//!   the agent again runs (`agent::tools::allowed_unattended`).
//! * While the user talks in a conversation they asked for, and while the
//!   agent's voice answers, the window system hears that the user is there
//!   ([`Agent::user_active`]), so that the screen does not lock in the
//!   middle of a conversation held hands-free. Nothing the agent hears
//!   while it only listens for its name counts, nor does a conversation a
//!   notice started (`agent::presence` says why).

use agent::gate::{self, Verdict};
use agent::given::{Kind, Role};
use agent::notice::Notice;
use agent::prompt::{self, Instructions, PromptContext};
use proto::agent::AgentState;
use proto::shell::Mode;
use runtime::println;

use crate::voice::{MIC_PACKET, Voice};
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

    /// Listens for the agent's name while it is asleep (when the user
    /// wants that, the microphone is on, and the listener is on this
    /// computer: `crate::spoken`), and stops otherwise.
    pub(crate) fn update_listening(&mut self) {
        let (name, wanted) = {
            let s = self.shared.lock();
            (s.config.name.clone(), s.config.enabled && s.config.listen_for_name)
        };
        let listen = wanted
            && self.spoken()
            && !self.muted
            && !self.locked
            && self.state == AgentState::Asleep
            && self.talk.is_none()
            // A listener that could not hear is begun anew, if the voice
            // and the listener are still here (`Agent::housekeeping`).
            && !self.listener.as_ref().is_some_and(listen::Listener::failed);
        if !listen {
            if self.listener.take().is_some()
                && self.talk.is_none()
                && let Some(v) = &mut self.voice
            {
                v.close_mic();
            }
            return;
        }
        if self.listener.is_some() {
            return;
        }
        let Some(v) = &mut self.voice else { return };
        if !v.open_mic() {
            return;
        }
        self.listener = Some(listen::Listener::new(&name, runtime::time::now_ns(), self.budget.clone()));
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
        let (memory, recap, infos, name, first, paused, unused) = {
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
                s.apps.clone(),
                s.config.name.clone(),
                s.memory.items.is_empty() && s.memory.turns.len() <= usize::from(begun),
                !s.memory.settings.learn,
                !s.memory.settings.recall,
            )
        };
        let apps = prompt::catalog(installed, &infos);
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
            let g = &mut self.gate;
            if g.held > 0 {
                let (cancelled, recorded) = g.coupling_db();
                println!(
                    "kept {:.1} s of the agent's own voice from the recogniser (its echo up to {:.0} dB after cancellation, {:.0} dB before), the user talked over it {} time(s)",
                    g.held as f32 * 0.02,
                    cancelled,
                    recorded,
                    g.openings
                );
                g.held = 0;
                g.openings = 0;
            }
        }
        self.mic_pending.clear();
        self.playing_pending.clear();
        self.recorded_pending.clear();
        self.preroll.clear();
        if let Some(v) = &mut self.voice {
            v.close_mic();
            v.close_speaker();
            v.duck_others(false);
        }
        self.shared.lock().save_memory();
        match error {
            Some(e) => {
                self.set_state(AgentState::Error, e);
                self.rest_at = Some(runtime::time::now_ns() + ERROR_SHOWN_NS);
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

    /// Takes what the microphone recorded: to the listener while asleep,
    /// to the conversation by voice while one is on.
    pub(crate) fn mic(&mut self) {
        let Some(v) = &mut self.voice else { return };
        self.mic_buf.clear();
        self.playing_buf.clear();
        self.recorded_buf.clear();
        if v.read_mic(&mut self.mic_buf, &mut self.playing_buf, &mut self.recorded_buf) == 0 {
            return;
        }
        if self.muted {
            return;
        }
        if self.talk.is_some() {
            self.talk_mic();
            return;
        }
        if let Some(l) = &mut self.listener {
            l.hear(&self.mic_buf, &self.playing_buf, &self.recorded_buf, runtime::time::now_ns());
        }
    }

    /// What the microphone recorded since the last call, in whole packets
    /// of 20 ms: with each, what the echo gate makes of it, and the most
    /// its echo of the agent's voice can be (dBFS).
    pub(crate) fn gated(&mut self) -> Vec<(Verdict, Vec<i16>, f32)> {
        use audio::level::rms_dbfs;
        self.mic_pending.extend_from_slice(&self.mic_buf);
        self.playing_pending.extend_from_slice(&self.playing_buf);
        self.recorded_pending.extend_from_slice(&self.recorded_buf);
        let whole = self.mic_pending.len() / MIC_PACKET * MIC_PACKET;
        // The gate works against the echo of everything playing (of the
        // agent's voice alone if the audio service does not say what
        // plays).
        let voice_db = self.voice.as_ref().map_or(-100.0, Voice::output_db);
        let mut packets = Vec::with_capacity(whole / MIC_PACKET);
        for (k, p) in self.mic_pending[..whole].chunks(MIC_PACKET).enumerate() {
            let at = k * MIC_PACKET..(k + 1) * MIC_PACKET;
            let mic_db = rms_dbfs(p);
            let playing_db = self.playing_pending.get(at.clone()).map_or(voice_db, rms_dbfs);
            let recorded_db = self.recorded_pending.get(at).map_or(mic_db, rms_dbfs);
            // All the computer plays is its own, as it is while the agent
            // listens for its name: music under the conversation is
            // nobody speaking.
            let verdict = self.gate.packet(mic_db, recorded_db, playing_db, playing_db);
            packets.push((verdict, p.to_vec(), self.gate.expected_db()));
        }
        self.mic_pending.drain(..whole);
        let side = whole.min(self.playing_pending.len());
        self.playing_pending.drain(..side);
        let side = whole.min(self.recorded_pending.len());
        self.recorded_pending.drain(..side);
        packets
    }

    /// Adds to `out` what a recogniser hears of `packet`, which the echo
    /// gate judged `verdict`: silence in place of the agent's own voice,
    /// and what was held back from just before once the user talks over
    /// it.
    pub(crate) fn gate_out(&mut self, verdict: Verdict, packet: &[i16], echo_db: f32, out: &mut Vec<i16>) {
        match verdict {
            Verdict::Pass => {
                self.preroll.clear();
                out.extend_from_slice(packet);
            }
            Verdict::Through => out.extend_from_slice(packet),
            Verdict::Hold => {
                if self.preroll.len() == gate::PREROLL_PACKETS {
                    self.preroll.pop_front();
                }
                self.preroll.push_back(packet.to_vec());
                out.extend(core::iter::repeat_n(0i16, packet.len()));
            }
            Verdict::Open => {
                println!(
                    "the user talks over the agent (microphone at {:.0} dBFS, its echo at most {:.0})",
                    audio::level::rms_dbfs(packet),
                    echo_db
                );
                for q in self.preroll.drain(..) {
                    out.extend_from_slice(&q);
                }
                out.extend_from_slice(packet);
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
