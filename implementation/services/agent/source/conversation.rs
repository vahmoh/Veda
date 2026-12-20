// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Conversations: resting and listening for the agent's name, waking,
//! what Deepgram says during a conversation, the microphone through the
//! echo gate, notices, and ending.
//!
//! * After an error the agent shows it for a moment ([`ERROR_SHOWN_NS`]),
//!   then rests, listening for its name again: a network that failed once
//!   does not leave it deaf.
//! * A conversation must be confirmed by Deepgram in time
//!   ([`crate::session::Session::overdue`]); one that is not ends, with the
//!   microphone closed and other sound back up.
//! * A conversation that a notice started (a due reminder) is not attended
//!   until the user speaks: until then, nothing that would wake the agent
//!   again runs (`agent::tools::allowed_unattended`).
//! * The user cancelling calls by speaking again takes them out of the
//!   worker's queue; those that had started run to the end, and what they
//!   did is told (see [`crate::approvals`]).
//! * While the user talks in a conversation they asked for, and while the
//!   agent's voice answers, the window system hears that the user is there
//!   ([`Agent::user_active`]), so that the screen does not lock in the
//!   middle of a conversation held hands-free. Nothing the agent hears
//!   while it only listens for its name counts, nor does a conversation a
//!   notice started (`agent::presence` says why).

use agent::deepgram::{self, Role, ServerMessage};
use agent::gate::{self, Verdict};
use agent::given::Kind;
use agent::notice::Notice;
use agent::prompt::{self, PromptContext};
use agent::said;
use agent::tools;
use proto::agent::AgentState;
use proto::shell::Mode;
use runtime::println;

use crate::session::{Connector, Incoming, Session};
use crate::voice::{MIC_PACKET, Voice};
use crate::worker::{self, Job};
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
/// What the agent shows when the connection failed.
const LOST: &str = "The connection to Deepgram was lost.";
/// How long an answer is awaited, thinking, once the user's turn ended or
/// the language model has the results it asked for: longer than a slow
/// model takes to start, and no longer, as one may say nothing at all.
const ANSWER_NS: u64 = 15_000_000_000;
/// How long after an answer's words its voice is awaited: Deepgram sends
/// both together.
const VOICE_NS: u64 = 500_000_000;

impl Agent {
    /// The resting state: asleep, or off without a key.
    pub(crate) fn rest(&mut self) {
        self.rest_at = None;
        self.speech_check(runtime::time::now_ns());
        let (configured, enabled) = {
            let s = self.shared.lock();
            let configured = s.can_ask().unwrap_or_else(|| s.key.is_some() || !deepgram::is_deepgram(&self.endpoint));
            (configured, s.config.enabled)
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
        } else if !configured {
            self.set_state(AgentState::Off, "Add your Deepgram API key in Settings to talk with me.");
        } else {
            self.set_state(AgentState::Asleep, "");
        }
        self.update_listening();
    }

    /// Listens for the agent's name while it is asleep (when the user
    /// wants that and the microphone is on), and stops otherwise.
    pub(crate) fn update_listening(&mut self) {
        // With a model it asks itself, the agent listens with the
        // listener on this computer, where there is one
        // (`crate::spoken`): otherwise hearing is Deepgram's.
        let local = self.spoken();
        let (key, name, wanted) = {
            let s = self.shared.lock();
            let wanted = s.config.enabled && s.config.listen_for_name && (local || !s.config.direct());
            (s.key.clone(), s.config.name.clone(), wanted)
        };
        let url = match &self.listen_endpoint {
            Some(e) => e.clone(),
            None => deepgram::listen_url(&[name.as_str()]),
        };
        // The key goes only to Deepgram.
        let key = if deepgram::is_deepgram(&url) { key } else { Some(String::from("test")) };
        let listen = wanted
            && (local || key.is_some())
            && !self.muted
            && !self.locked
            && self.state == AgentState::Asleep
            && self.session.is_none()
            && self.connector.is_none()
            && self.talk.is_none()
            // A listener that could not hear is begun anew, if the voice
            // and the listener are still here (`Agent::housekeeping`).
            && !self.listener.as_ref().is_some_and(listen::Listener::failed);
        if !listen {
            if self.listener.take().is_some()
                && self.session.is_none()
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
        let now = runtime::time::now_ns();
        self.listener = Some(if local {
            listen::Listener::local(&name, now, self.budget.clone())
        } else {
            listen::Listener::new(&name, &key.unwrap_or_default(), url, now, self.budget.clone())
        });
    }

    /// Starts a conversation (if none is running); `attended` if the user
    /// asked for it (a click, its name), not a notice. None starts while the
    /// screen is locked: it waits for it to be unlocked (see [`crate::lock`]).
    pub(crate) fn wake(&mut self, reason: &str, attended: bool) {
        if self.locked {
            println!("not waking ({reason}): the screen is locked");
            self.wake_on_unlock |= attended;
            return;
        }
        if let Some(s) = &mut self.session {
            s.attended |= attended;
            if attended {
                s.presence.ask();
            }
            return;
        }
        if self.connector.is_some() {
            self.attended |= attended;
            return;
        }
        let (key, enabled, local) = {
            let s = self.shared.lock();
            (s.key.clone(), s.config.enabled, s.config.direct())
        };
        if !enabled {
            self.rest();
            return;
        }
        if local {
            // With speech on this computer, a conversation by voice
            // (`crate::spoken`).
            self.speech_check(runtime::time::now_ns());
            if self.spoken() && self.shared.lock().can_ask() == Some(true) {
                self.talk_wake(reason, attended);
                return;
            }
            // Without it, a model the agent asks itself answers what woke
            // it, in writing: no conversation by voice begins
            // (`crate::chat`).
            let given = core::mem::take(&mut self.on_wake);
            if given.is_empty() {
                println!(
                    "no conversation by voice ({reason}): the agent answers in writing, with a model it asks itself"
                );
            }
            for (text, kind) in given {
                self.chat_turn(&text, kind);
            }
            return;
        }
        // The key goes only to Deepgram.
        let key = if !deepgram::is_deepgram(&self.endpoint) {
            String::from("test")
        } else if let Some(k) = key {
            k
        } else {
            self.rest();
            return;
        };
        println!("waking ({reason})");
        self.attended = attended;
        self.listener = None;
        self.rest_at = None;
        // Music and other sound play quieter during the conversation, so
        // that the agent hears the user (and the user the agent).
        if let Some(v) = &self.voice {
            v.duck_others(true);
        }
        if let Some(v) = &mut self.voice
            && !self.muted
            && !v.open_mic()
        {
            println!("listening without a microphone");
        }
        match Connector::start(self.endpoint.clone(), key) {
            Some(c) => {
                self.connector = Some(c);
                self.set_state(AgentState::Waking, "");
            }
            None => self.end_conversation(Some("The agent could not start a conversation.")),
        }
    }

    /// The prompt for a conversation, in the mode the shell shows.
    pub(crate) fn build_prompt(&self) -> String {
        self.prompt_before(None)
    }

    /// The prompt for a conversation that begins with `line`, which the
    /// user has written and the agent has kept already: as it was before
    /// that line, which the conversation itself brings.
    pub(crate) fn prompt_before(&self, line: Option<&str>) -> String {
        let installed = &self.installed;
        let agentic = self.mode == Mode::Agentic;
        let unix = runtime::time::unix_time_ns() / 1_000_000_000;
        let since = unix.saturating_sub(RECAP_AGE_S);
        let spoken = self.spoken();
        let (memory, recap, infos, name, first, written, paused, unused) = {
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
            // What the instructions hold of the memory: the profile, what
            // bears on what was said lately and on what the conversation
            // begins with (by voice: in writing, what bears on each line
            // comes with it, `crate::chat`), and more as it fits.
            let written = s.config.direct();
            s.memory.expire(&worker::today());
            let recall = s.memory.recall(&format!("{recap}{}", line.unwrap_or("")), written);
            s.memory.note_used(&recall.relevant, unix);
            (
                s.memory.prompt_section(&recall),
                recap,
                s.apps.clone(),
                s.config.name.clone(),
                s.memory.items.is_empty() && s.memory.turns.len() <= usize::from(begun),
                written,
                !s.memory.settings.learn,
                !s.memory.settings.recall,
            )
        };
        let apps = prompt::catalog(installed, &infos);
        let screen = worker::screen_summary();
        let now = worker::now_text();
        prompt::system_prompt(&PromptContext {
            agent_name: &name,
            now: &now,
            screen: &screen,
            memory: &memory,
            last_conversation: &recap,
            apps: &apps,
            first_meeting: first,
            agentic,
            written,
            spoken,
            memory_paused: paused,
            memory_unused: unused,
        })
    }

    /// The `Settings` message for a new conversation.
    fn settings(&self) -> serde_json::Value {
        let c = self.config();
        deepgram::settings(&deepgram::SessionSettings {
            listen_model: c.listen_model.clone(),
            keyterms: vec![c.name.clone()],
            think_provider: c.think_provider.clone(),
            think_model: c.think_model.clone(),
            prompt: self.build_prompt(),
            functions: tools::definitions(),
            voice: c.voice.clone(),
            speed: self.speaking_rate(),
        })
    }

    /// How fast Deepgram speaks: as set, or as fast as it can while the
    /// agent answers in writing alone (`crate::thread`), since Deepgram
    /// gives each sentence as it comes to speak it.
    pub(crate) fn speaking_rate(&self) -> f32 {
        if self.voice_on { self.config().speed } else { deepgram::FASTEST }
    }

    /// The conversation's connection is open: its settings go out, with
    /// the notices that woke the agent.
    pub(crate) fn connected(&mut self, ws: web::ws::WebSocket<web::Conn>) {
        let now = runtime::time::now_ns();
        let mut s = Session::new(ws, now, core::mem::take(&mut self.attended));
        self.outside = false;
        self.installed = worker::installed_apps();
        self.prompt_stale = false;
        let settings = self.settings();
        if let Err(e) = s.send(&settings) {
            println!("cannot configure the conversation: {}", e);
            self.session = Some(s);
            self.end_conversation(Some("The conversation could not be set up."));
            return;
        }
        for (text, kind) in core::mem::take(&mut self.on_wake) {
            let _ = s.inject(&text, kind);
        }
        let (gc, ga, gm) = {
            let sh = self.shared.lock();
            (sh.config_generation, sh.apps_generation, sh.memory_generation)
        };
        self.seen_config = gc;
        self.seen_apps = ga;
        self.seen_memory = gm;
        self.session = Some(s);
        // The applications in the background are kept while it goes on.
        self.worker.conversation(true);
    }

    /// Ends the conversation (or the attempt to start one); `error` is
    /// shown for a moment before the agent rests.
    pub(crate) fn end_conversation(&mut self, error: Option<&str>) {
        // A conversation by voice with a model the agent asks itself
        // (`crate::spoken`): the conversation with the model outlasts it
        // (`crate::chat`), and so do the calls that run.
        let talk = self.talk.take().map(|talk| talk.started_ns());
        if talk.is_none() {
            self.worker.conversation(false);
        }
        let session = self.session.take().map(|mut s| {
            s.close();
            s.started_ns
        });
        if let Some(started) = session.or(talk) {
            println!("conversation ended after {} s", (runtime::time::now_ns() - started) / 1_000_000_000);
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
        self.connector = None;
        self.attended = false;
        if talk.is_none() {
            self.calls_in_flight = 0;
        }
        self.quiet.clear();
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

    /// Sends a message to Deepgram; a failure ends the conversation.
    pub(crate) fn send(&mut self, v: &serde_json::Value) {
        let failed = match &mut self.session {
            Some(s) => s.send(v).is_err(),
            None => false,
        };
        if failed {
            self.end_conversation(Some(LOST));
        }
    }

    /// Tells the agent something that happened (as a turn of its own),
    /// waking it if no conversation is on: the user is not there then, so
    /// the conversation is not attended.
    pub(crate) fn notice(&mut self, notice: &Notice) {
        let text = notice.text();
        let kind = if matches!(notice, Notice::Stopped { .. }) { Kind::Stop } else { Kind::Notice };
        match &mut self.session {
            Some(s) => {
                if s.inject(&text, kind).is_err() {
                    self.end_conversation(Some(LOST));
                }
            }
            None => {
                self.on_wake.push((text, kind));
                self.wake("a notice", false);
            }
        }
    }

    /// An answer is due: the user's turn ended, or the language model has
    /// the results of all it asked for. The agent thinks until it comes,
    /// or for [`ANSWER_NS`] if none does; what it said before is heard out
    /// first.
    pub(crate) fn expect_answer(&mut self, now: u64) {
        let Some(s) = &mut self.session else { return };
        s.answer_due = Some(now + ANSWER_NS);
        if !self.voice.as_ref().is_some_and(Voice::speaking) {
            self.set_state(AgentState::Thinking, "");
        }
    }

    /// Keeps a turn of the conversation for the next one's context: what
    /// the user and the agent said, not the computer's notices, which
    /// Deepgram reports as the user's turns.
    fn remember(&mut self, role: Role, content: &str, unix: u64) {
        if role == Role::User && content.trim_start().starts_with(agent::notice::MARKER) {
            return;
        }
        self.shared.lock().memory.add_turn(role, content, unix);
    }

    fn handle_message(&mut self, m: ServerMessage) {
        let now = runtime::time::now_ns();
        let unix = runtime::time::unix_time_ns() / 1_000_000_000;
        // A turn this side gave Deepgram comes back like one it heard:
        // that is not the user's voice (`agent::given`).
        let mut given = None;
        let mut own = false;
        if let Some(s) = &mut self.session {
            match &m {
                ServerMessage::UserStartedSpeaking => own = s.given.started(now),
                ServerMessage::ConversationText { role: Role::User, content } => {
                    given = s.given.said(content, now);
                    own = given.is_some();
                }
                _ => {}
            }
            if !own {
                s.presence.heard(&m);
            }
        }
        match m {
            ServerMessage::Welcome { request_id } => println!("connected to Deepgram (request {request_id})"),
            ServerMessage::SettingsApplied => {
                if let Some(s) = &mut self.session
                    && s.on_ready().is_err()
                {
                    self.end_conversation(Some(LOST));
                    return;
                }
                self.set_state(AgentState::Listening, "");
            }
            ServerMessage::ConversationText { role: Role::User, content } => {
                println!("user: {}", said::said(&content));
                if let Some(s) = &mut self.session {
                    s.last_activity_ns = now;
                    // Words Deepgram heard: someone is there. Not what
                    // this side gave it, nor anything that reads as the
                    // computer's.
                    if !own && !content.trim_start().starts_with(agent::notice::MARKER) {
                        s.attended = true;
                    }
                }
                match given {
                    Some(kind) => self.quiet.given(kind == Kind::Stop, now),
                    None => self.quiet.user_said(),
                }
                self.remember(Role::User, &content, unix);
                self.said(Role::User, &content);
                if given == Some(Kind::Stop) {
                    // Stopped: the agent waits for the user.
                    if let Some(s) = &mut self.session {
                        s.answer_due = None;
                    }
                    self.set_state(AgentState::Listening, "");
                } else {
                    // The turn is over: its answer is due.
                    self.expect_answer(now);
                }
            }
            ServerMessage::ConversationText { role: Role::Assistant, content } => {
                if !self.quiet.line(now) {
                    // What it answers to being stopped.
                    println!("agent (held back): {}", said::said(&content));
                    return;
                }
                println!("agent: {}", said::said(&content));
                if let Some(s) = &mut self.session {
                    s.last_activity_ns = now;
                    // The answer came: its voice is all that is due now,
                    // and comes at once if it comes.
                    s.answer_due = s.answer_due.map(|_| now + VOICE_NS);
                }
                self.remember(Role::Assistant, &content, unix);
                self.said(Role::Assistant, &content);
            }
            // Each turn again, for Deepgram's history: one already taken
            // is not taken twice (`agent::memory`, `agent::feed`), and one
            // held back is not taken at all.
            ServerMessage::History { role, content } => {
                if role == Role::Assistant && self.quiet.waits(now) {
                    return;
                }
                self.remember(role, &content, unix);
                self.said(role, &content);
            }
            ServerMessage::UserStartedSpeaking => {
                if let Some(v) = &mut self.voice
                    && v.speaking()
                {
                    let gate = if self.gate.is_open() {
                        "open"
                    } else if self.gate.echoing() {
                        "holding"
                    } else {
                        "passing"
                    };
                    println!("interrupted: voice stopped (echo gate {gate})");
                    v.stop_speaking();
                }
                if let Some(s) = &mut self.session {
                    s.last_activity_ns = now;
                    s.agent_turn = false;
                    // Someone is there, if it is their voice.
                    s.attended |= !own;
                    // Talking over the goodbye: the conversation goes on.
                    // (Before it, the user may just be finishing the
                    // sentence the agent answered early.)
                    if s.goodbye_started {
                        s.cancel_end();
                    }
                    if !own {
                        s.answer_due = None;
                    }
                }
                self.quiet.user_started(own);
                // A turn given is no listening: the agent goes on thinking
                // about it, or waits if it was stopped.
                if !own {
                    self.set_state(AgentState::Listening, "");
                }
            }
            ServerMessage::AgentThinking { .. } => self.set_state(AgentState::Thinking, ""),
            ServerMessage::FunctionCallRequest { calls } => {
                // More work after asking to end: the conversation goes on.
                if calls.iter().any(|c| c.name != tools::names::END_CONVERSATION)
                    && let Some(s) = &mut self.session
                {
                    s.cancel_end();
                }
                let attended = self.session.as_ref().is_some_and(|s| s.attended);
                for c in calls.into_iter().filter(|c| c.client_side) {
                    println!("call {} {}", c.name, said::start(&c.arguments, 200));
                    let args = c.args();
                    if !attended && !tools::allowed_unattended(&c.name, &args) {
                        println!("refused: nobody has spoken in this conversation");
                        let refusal =
                            tools::error("only the user can ask for that; tell them, and wait until they say so");
                        self.send(&deepgram::function_response(&c.id, &c.name, &refusal));
                        continue;
                    }
                    self.calls_in_flight += 1;
                    self.begin_step(&c.id, &c.name, &args);
                    self.worker.submit(Job { args, id: c.id, name: c.name, approved: false, outside: self.outside });
                }
                if let Some(s) = &mut self.session {
                    s.answer_due = None;
                }
                self.set_state(AgentState::Thinking, "");
            }
            ServerMessage::FunctionCallCancelled { ids } => self.cancel_calls(ids),
            ServerMessage::AgentStartedSpeaking { latency } => {
                // Not what is held back (`agent::quiet`).
                if !self.quiet.voice(now) {
                    return;
                }
                if let Some(l) = latency {
                    println!("speaking (latency {:.2} s)", l);
                }
                self.agent_speaks();
            }
            ServerMessage::AgentAudioDone => {
                if let Some(v) = &mut self.voice {
                    v.answer_complete();
                }
                if let Some(s) = &mut self.session {
                    s.audio_done = true;
                    s.last_activity_ns = now;
                    if s.goodbye_started {
                        s.goodbye_sent = true;
                    }
                }
                self.quiet.answer_done();
            }
            ServerMessage::LatencyReport { total, think } => match (total, think) {
                (Some(t), Some(m)) if m > 0.0 => println!("answered in {:.2} s (language model {:.2} s)", t, m),
                (Some(t), _) => println!("answered in {:.2} s", t),
                _ => {}
            },
            ServerMessage::Updated { what } => println!("{what}"),
            ServerMessage::InjectionRefused { message } => println!("notice refused: {message}"),
            ServerMessage::Error { code, description } => {
                println!("Deepgram error {code}: {description}");
                let lower = description.to_lowercase();
                if code.contains("AUTH") || lower.contains("auth") || lower.contains("credential") {
                    self.end_conversation(Some("Deepgram did not accept the API key. Check it in Settings."));
                } else if code.contains("THINK") {
                    // The language model refused the conversation (one
                    // Deepgram lists but cannot use with functions, say).
                    self.end_conversation(Some("The language model did not answer. Choose another in Settings."));
                }
            }
            ServerMessage::Warning { code, description } => println!("Deepgram warning {code}: {description}"),
            // Echoes of what this side sent (kept by Deepgram's history),
            // and Flux's turn-taking events (its decisions are acted on by
            // Deepgram already).
            ServerMessage::Other { kind }
                if matches!(
                    kind.as_str(),
                    "FunctionCallResponse" | "History" | "StartOfTurn" | "EndOfTurn" | "EagerEndOfTurn" | "TurnResumed"
                ) => {}
            ServerMessage::Other { kind } => {
                if let Some(s) = &mut self.session
                    && s.unknown.insert(kind.clone())
                {
                    println!("Deepgram sent a message not handled here: {kind}");
                }
            }
        }
    }

    /// The agent's voice is coming: its turn starts (once per turn).
    fn agent_speaks(&mut self) {
        let Some(s) = &mut self.session else { return };
        s.last_activity_ns = runtime::time::now_ns();
        if s.end_requested_at.is_some() {
            s.goodbye_started = true;
        }
        if s.agent_turn && !s.audio_done {
            return;
        }
        s.agent_turn = true;
        s.audio_done = false;
        s.answer_due = None;
        self.set_state(AgentState::Speaking, "");
    }

    /// Handles what Deepgram sent. Returns false if more may be waiting
    /// (it stops after a while, so the rest of the loop keeps running).
    pub(crate) fn poll_session(&mut self) -> bool {
        for _ in 0..200 {
            let Some(s) = &mut self.session else { return true };
            match s.poll() {
                Ok(None) => return true,
                Ok(Some(Incoming::Message(m))) => self.handle_message(m),
                Ok(Some(Incoming::Audio(pcm))) => {
                    // Not what the user stopped or typed over, nor what
                    // answers a stop (`agent::quiet`) ...
                    if !self.quiet.voice(runtime::time::now_ns()) {
                        continue;
                    }
                    self.agent_speaks();
                    // ... and without its voice, its words are on the
                    // screen (`crate::thread`).
                    if self.voice_on
                        && let Some(v) = &mut self.voice
                    {
                        v.speak(&pcm);
                    }
                }
                Ok(Some(Incoming::Closed { code, reason })) => {
                    println!("Deepgram closed the conversation ({code} {reason})");
                    let error =
                        if code == 1000 || code == 1005 { None } else { Some("Deepgram ended the conversation.") };
                    self.end_conversation(error);
                    return true;
                }
                Err(e) => {
                    println!("connection to Deepgram lost: {}", e);
                    self.end_conversation(Some(LOST));
                    return true;
                }
            }
        }
        false
    }

    /// Takes what the microphone recorded: to the listener while asleep, to
    /// Deepgram (through the echo gate) in a conversation.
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
        if self.session.is_none()
            && let Some(l) = &mut self.listener
        {
            l.hear(&self.mic_buf, &self.playing_buf, &self.recorded_buf, runtime::time::now_ns());
            return;
        }
        if self.session.is_none() {
            return;
        }
        let out = self.gate_mic();
        let failed = match &mut self.session {
            Some(s) => s.send_mic(&out).is_err(),
            None => false,
        };
        if failed {
            self.end_conversation(Some(LOST));
        }
    }

    /// The microphone as a recogniser should hear it: 20 ms at a time,
    /// through the echo gate, so that what is left of the agent's own
    /// voice after echo cancellation is silence to it (see `agent::gate`).
    fn gate_mic(&mut self) -> Vec<i16> {
        let packets = self.gated();
        let mut out = Vec::with_capacity((packets.len() + gate::PREROLL_PACKETS) * MIC_PACKET);
        for (verdict, packet, echo_db) in packets {
            self.gate_out(verdict, &packet, echo_db, &mut out);
        }
        out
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
        // The gate works while the agent's voice is audible (and against the
        // echo of everything playing; of the voice alone if the audio
        // service does not say what plays).
        let voice_db = self.voice.as_ref().map_or(-100.0, Voice::output_db);
        let mut packets = Vec::with_capacity(whole / MIC_PACKET);
        for (k, p) in self.mic_pending[..whole].chunks(MIC_PACKET).enumerate() {
            let at = k * MIC_PACKET..(k + 1) * MIC_PACKET;
            let mic_db = rms_dbfs(p);
            let playing_db = self.playing_pending.get(at.clone()).map_or(voice_db, rms_dbfs);
            let recorded_db = self.recorded_pending.get(at).map_or(mic_db, rms_dbfs);
            // In a conversation the agent hears on this computer, all the
            // computer plays is its own, as it is while it listens for its
            // name: music under the conversation is nobody speaking.
            let own_db = if self.talk.is_some() { playing_db } else { voice_db };
            let verdict = self.gate.packet(mic_db, recorded_db, playing_db, own_db);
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

    /// Ends quiet (or unconfirmed) conversations, finishes the agent's
    /// turns, tells the window system when the user is there
    /// (`agent::presence`), brings settings that changed into the
    /// conversation, and rests again once an error has been shown.
    pub(crate) fn housekeeping(&mut self, now: u64) {
        /// How long to wait for a goodbye after the agent asked to end.
        const END_GRACE_NS: u64 = 5_000_000_000;
        /// The longest goodbye.
        const END_LIMIT_NS: u64 = 30_000_000_000;
        let idle_ns = self.config().idle_timeout_s as u64 * 1_000_000_000;
        let speaking = self.voice.as_ref().is_some_and(Voice::speaking);
        let mut end = false;
        let mut error = None;
        let mut present = false;
        if let Some(s) = &mut self.session {
            present = s.presence.tell(now, speaking);
            if s.overdue(now) {
                println!("Deepgram did not confirm the conversation's settings in time");
                error = Some("Deepgram did not answer. Check the network connection.");
            }
            if s.agent_turn && s.audio_done && !speaking {
                s.agent_turn = false;
                s.last_activity_ns = now;
            }
            // Asked to end: once the goodbye has been said, or if none
            // comes (it was said before the call) while all is quiet.
            if let Some(at) = s.end_requested_at {
                let quiet = !s.agent_turn && !speaking;
                let none_coming = !s.goodbye_started && now - at.max(s.last_activity_ns) > END_GRACE_NS;
                if (quiet && (s.goodbye_sent || none_coming)) || now - at > END_LIMIT_NS {
                    end = true;
                }
            }
            if speaking {
                s.last_activity_ns = now;
            }
            if s.ready
                && !s.agent_turn
                && self.calls_in_flight == 0
                && self.approvals.is_empty()
                && now - s.last_activity_ns > idle_ns
            {
                println!("quiet for a while; going to sleep");
                end = true;
            }
            if s.keep_alive(now).is_err() {
                error = Some(LOST);
            }
        }
        if present {
            self.user_active();
        }
        if error.is_some() {
            self.end_conversation(error);
        } else if end {
            self.end_conversation(None);
        } else if let Some(s) = &self.session
            && s.ready
            && !s.agent_turn
            && self.state == AgentState::Speaking
        {
            // Its turn is over: it listens, or thinks about what is due.
            let due = s.answer_due.is_some();
            self.set_state(if due { AgentState::Thinking } else { AgentState::Listening }, "");
        } else if let Some(s) = &mut self.session
            && s.answer_due.is_some_and(|due| now >= due)
        {
            // No answer came (a language model may say nothing).
            s.answer_due = None;
            if self.state == AgentState::Thinking && self.calls_in_flight == 0 {
                self.set_state(AgentState::Listening, "");
            }
        }
        // Settings or applications changed during a conversation.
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
        if self.session.as_ref().is_some_and(|s| s.ready) {
            if gc != self.seen_config {
                let c = self.config();
                self.send(&deepgram::update_speak(&c.voice, self.speaking_rate()));
                self.send(&deepgram::update_think(&c.think_provider, &c.think_model));
            }
            // The applications, the settings or the mode the shell shows
            // changed: the instructions say so.
            if ga != self.seen_apps || gc != self.seen_config || self.prompt_stale {
                let p = self.build_prompt();
                self.send(&deepgram::update_prompt(&p));
                self.prompt_stale = false;
            }
        }
        self.talk_housekeeping(now);
        if gc != self.seen_config {
            // A model the agent asks itself reads the instructions as
            // they are now with its next turn: its name may be another.
            if self.direct() {
                self.prompt_stale = true;
            }
            self.chat_settings_changed();
            // Whether the agent uses the speech on this computer may have
            // changed with what it thinks with.
            self.speech_changed();
            // A conversation by voice does not go on once the agent
            // asks the model itself, nor one of the agent's own once
            // Deepgram asks it.
            if self.direct() && (self.session.is_some() || self.connector.is_some()) {
                self.end_conversation(None);
            }
            if !self.direct() && self.talk.is_some() {
                self.end_conversation(None);
            }
            if self.session.is_none() && self.connector.is_none() && !self.chat.answering() {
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
        // The microphone may not have been there when the agent fell asleep.
        if self.listener.is_none() && self.state == AgentState::Asleep && now >= self.listen_retry_at {
            self.listen_retry_at = now + 5_000_000_000;
            // Nor the voice and the listener, where the agent would use
            // them.
            self.speech_check(now);
            self.update_listening();
        }
    }
}
