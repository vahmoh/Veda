// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The conversation on the screen: what the interface is told of it, and
//! what the user does to it there (`proto::agent`, [`::agent::feed`]).
//!
//! * **Told as it goes.** What the agent answers becomes a line as it
//!   is written, or by voice as it is said, and is whole in the end
//!   ([`Agent::answered`]), or cut off where the user stopped it
//!   (`crate::chat`, `crate::spoken`); what it says of its own accord is
//!   a line at once ([`Agent::said`]), as what the user says or writes
//!   is; each
//!   function the language model calls becomes a step as it is queued
//!   ([`Agent::begin_step`]), which comes further as the call does
//!   ([`crate::approvals`]): done, failed, held for the user, declined,
//!   dropped. An interface that attaches later is told the conversation as
//!   it stands ([`Agent::replay`]).
//! * **Typed turns** ([`Agent::type_line`]). What the user writes is their
//!   turn as what they say is: it goes to the language model as it is,
//!   waking the agent for it if it sleeps, and takes the place of what the
//!   agent was saying as talking over it does (`crate::chat`). The
//!   conversation is attended from then on: the user is plainly there. A
//!   line is the user's, never the computer's: the marker of the
//!   computer's notices is taken out of it. None is taken behind the lock
//!   or in another account's session, where the conversation is not told
//!   either ([`Agent::replay`]).
//! * **Stopping** ([`Agent::interrupt`]). The voice stops at once, the
//!   calls that have not started are dropped, and the answer the model
//!   was giving is dropped where it was: the agent waits for the user. A
//!   call that had started runs to its end, and the model has what came
//!   of it with the user's next turn; what it would have asked the user,
//!   it does not ask (`crate::chat`, `crate::approvals`).
//! * **Without its voice** ([`Agent::set_voice`]) the agent answers in
//!   writing alone: nothing of what it answers is said aloud.
//! * **The mode** the shell shows ([`Agent::set_mode`]) is in the
//!   instructions, which the model reads anew with its next turn.

use ::agent::activity::{self, Described};
use ::agent::feed::Item;
use ::agent::given::{Kind, Role};
use ::agent::notice;
use ::agent::said;
use proto::agent::{AgentError, AgentEvent, Line, SAY_MAX, Shown, Step, StepState, TimerInfo};
use proto::shell::Mode;
use runtime::println;
use serde_json::Value;

use crate::Agent;

impl Agent {
    /// Sends the interface `ev`, a line or a step of the conversation, if
    /// one is attached and the account the agent serves is at the screen:
    /// otherwise it is told once that account is back ([`Agent::replay`]).
    fn tell(&mut self, ev: AgentEvent) {
        if self.locked {
            return;
        }
        if let Some(ui) = &self.ui
            && !ui.send(ev)
        {
            self.ui = None;
        }
    }

    /// Tells the interface that the agent heard its name, and a
    /// conversation begins.
    pub(crate) fn tell_called(&mut self) {
        self.tell(AgentEvent::Called {});
    }

    pub(crate) fn tell_line(&mut self, line: Option<Line>) {
        if let Some(line) = line {
            self.tell(AgentEvent::Said { line });
        }
    }

    fn tell_step(&mut self, step: Option<Step>) {
        if let Some(step) = step {
            self.tell(AgentEvent::Step { step });
        }
    }

    /// Tells the interface the conversation as it stands: as it attaches,
    /// and as the screen is unlocked for the account the agent serves. Not
    /// behind the lock, nor in another account's session (`crate::lock`):
    /// the conversation is that account's.
    pub(crate) fn replay(&mut self) {
        let items: Vec<Item> = self.feed.items().cloned().collect();
        for item in items {
            self.tell(match item {
                Item::Line(line) => AgentEvent::Said { line },
                Item::Step(step) => AgentEvent::Step { step },
            });
        }
        self.tell_timers(true);
    }

    /// The agent says `text` of its own accord: a line of the
    /// conversation, whole at once.
    pub(crate) fn said(&mut self, text: &str) {
        let line = self.feed.remark(text);
        self.tell_line(line);
    }

    /// The model's answer is whole and reads `text`: the line that grew
    /// as it was written or said, or a line at once where none did.
    pub(crate) fn answered(&mut self, text: &str) {
        let line = self.feed.said(text);
        self.tell_line(line);
    }

    /// The agent was cut off in what it was saying: its line ends where
    /// it stands, and says so.
    pub(crate) fn cut_line(&mut self) {
        let Some(line) = self.feed.stop() else { return };
        println!("agent (cut): {}", said::said(&line.text));
        self.tell_line(Some(line));
    }

    /// The call `call` of function `name` with `args` was queued: a step
    /// of the conversation, unless it is none of the user's concern.
    pub(crate) fn begin_step(&mut self, call: &str, name: &str, args: &Value) {
        if !activity::shown(name) {
            return;
        }
        let what: Described = activity::describe(name, args, &self.installed);
        let step = self.feed.begin(what);
        self.steps.insert(call.to_string(), step.id);
        self.tell_step(Some(step));
    }

    /// The step of call `call`, which is over (or held for the user).
    pub(crate) fn take_step(&mut self, call: &str) -> Option<u64> {
        self.steps.remove(call)
    }

    /// Step `step` (if the call had one) is now `state`, with `detail` in
    /// place of its own if given.
    pub(crate) fn step(&mut self, step: Option<u64>, state: StepState, detail: Option<&str>) {
        let Some(id) = step else { return };
        let step = self.feed.advance(id, state, detail);
        self.tell_step(step);
    }

    /// Step `step`, the call of function `name` with `args`, ended with
    /// `result`, its result for the language model (`{"ok": …}`): done,
    /// with what it shows of what came of it, or failed with what it says.
    pub(crate) fn step_ended(&mut self, step: Option<u64>, name: &str, args: &Value, result: &str) {
        let v: Value = serde_json::from_str(result).unwrap_or(Value::Null);
        if v["ok"].as_bool() == Some(false) {
            let why = activity::failure(v["error"].as_str().unwrap_or(""));
            self.step(step, StepState::Failed, Some(&why));
        } else if let Some(id) = step {
            let shown = activity::outcome(name, args, &v["result"]);
            match &shown {
                Shown::Nothing {} => {}
                Shown::Words { text, .. } => println!("step shows: {}", said::said(text)),
                Shown::Wallpaper { name } => println!("step shows: the wallpaper {name}"),
            }
            let step = self.feed.done(id, shown);
            self.tell_step(step);
        }
        // A call may have set or cancelled a timer.
        self.tell_timers(false);
    }

    /// The timers still to come due, as the interface shows them.
    fn timers(&self) -> Vec<TimerInfo> {
        let shared = self.shared.lock();
        shared.timers.iter().map(|t| TimerInfo { id: t.id, label: t.label.clone(), due: t.due }).collect()
    }

    /// Tells the interface the timers if they are not as it was told last,
    /// or whatever it was told if `again` (it has just attached).
    pub(crate) fn tell_timers(&mut self, again: bool) {
        let timers = self.timers();
        if again || timers != self.timers_told {
            self.timers_told = timers.clone();
            self.tell(AgentEvent::Timers { timers });
        }
    }

    /// Stops the agent's voice here and now. Whether it was speaking.
    fn silence(&mut self) -> bool {
        match &mut self.voice {
            Some(v) if v.speaking() => {
                v.stop_speaking();
                true
            }
            _ => false,
        }
    }

    /// The user's turn, typed (see the module's documentation).
    pub(crate) fn type_line(&mut self, text: &str) -> Result<(), AgentError> {
        if text.len() > SAY_MAX || text.trim().is_empty() {
            return Err(AgentError::BadConfig);
        }
        // Not behind the lock, nor from another account's session
        // (`crate::lock`): nothing of it is kept for later either.
        if self.locked {
            return Err(AgentError::Denied);
        }
        // One line, without the marker of the computer's own notices: what
        // starts with it is the computer's, whoever types.
        let text = &notice::untrusted_line(text, SAY_MAX);
        let (configured, enabled) = {
            let s = self.shared.lock();
            (s.can_ask(), s.config.enabled)
        };
        if !enabled || !configured {
            self.rest();
            return Err(AgentError::NoKey);
        }
        let Some(line) = self.feed.typed(text) else { return Err(AgentError::BadConfig) };
        let text = line.text.clone();
        println!("user (typed): {}", said::said(&text));
        self.tell_line(Some(line));
        let unix = runtime::time::unix_time_ns() / 1_000_000_000;
        self.shared.lock().memory.add_turn(Role::User, &text, unix);
        // The model is given it as the user's turn, in the conversation
        // there is or in one it begins.
        self.on_wake.push((text, Kind::Users));
        self.wake("a typed line", true);
        Ok(())
    }

    /// Stops the agent in what it says and does (see the module's
    /// documentation).
    pub(crate) fn interrupt(&mut self) {
        let spoke = self.silence() | self.talk_hush();
        if spoke {
            println!("the user stops the agent: voice stopped");
            // An answer it was still saying ends where it was heard.
            self.talk_cut();
        }
        // The model's answer is dropped where it was, what it had asked
        // for that has not started is not done, and the agent waits for
        // the user (`crate::chat`).
        if self.chat.answering() || self.calls_in_flight > 0 {
            let dropped = self.chat_drop("the user stopped it", true);
            self.chat_hold();
            println!("stopped by the user ({dropped} call(s) not started)");
            self.rest();
        }
    }

    /// Whether the agent answers aloud.
    pub(crate) fn set_voice(&mut self, on: bool) {
        if self.voice_on == on {
            return;
        }
        self.voice_on = on;
        println!("voice {}", if on { "on" } else { "off: answers in writing" });
        if !on {
            self.silence();
            self.talk_hush();
        }
        self.publish();
    }

    /// The mode the shell shows: the instructions follow it.
    pub(crate) fn set_mode(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        println!("the shell shows the {} mode", mode.name());
        self.prompt_stale = true;
        // Where the user writes: a model on this computer reads its
        // instructions ahead of what they will write.
        self.chat_warm();
    }
}
