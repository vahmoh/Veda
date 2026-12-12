// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The agent with a language model on this computer: it answers what the
//! user writes, in writing ([MODELS](../../../../documentation/MODELS.md),
//! `::agent::local`).
//!
//! The model is one the models service has (`proto::models`), set in
//! Settings as the language model the agent thinks with. Speech is
//! Deepgram's, and this mode asks nothing of Deepgram: the agent does not
//! listen, for its name or otherwise, the microphone stays closed, and
//! nothing is spoken. Everything else is as in a conversation by voice:
//!
//! * **Turns** ([`Agent::chat_turn`]). What the user writes
//!   (`crate::thread`) and what the computer tells the agent
//!   (`::agent::notice`) are given to the model with the instructions,
//!   what it knows and the functions it may call, and what it says is told
//!   to the interface as its line. A turn of the user's that comes while
//!   it answers takes the place of that answer.
//! * **Functions** run on the worker, behind the same approvals
//!   (`crate::approvals`); the model has what came of them
//!   ([`Agent::chat_result`]) and goes on, until it answers or has called
//!   as often as it may (`::agent::local::MAX_ROUNDS`). What a notice
//!   started is not attended: nothing that would wake the agent again
//!   runs then (`::agent::tools::allowed_unattended`).
//! * **Asking takes a while** when the model has to be loaded first, and
//!   longer for a large one: a thread asks ([`Asking`]), and the agent
//!   goes on serving everyone meanwhile.
//! * **Reading ahead** ([`Agent::chat_warm`]). The instructions and the
//!   functions are thousands of tokens, which a model on the processors
//!   reads for minutes before its first word. When the shell shows Agentic
//!   Mode, where the user writes, the model is loaded and reads them
//!   ahead; the engine keeps what it has read for a conversation that
//!   begins with the very same instructions. So the instructions of a
//!   conversation in writing hold nothing of the moment: the time and
//!   what is on the screen come with each thing the user writes
//!   (`::agent::local::History::written`).
//! * **A conversation ends** when the model ends it, or after a quiet
//!   spell ([`QUIET_NS`]); the next begins afresh, with how the last one
//!   went in the instructions, as by voice.

use std::sync::Arc;

use ::agent::deepgram::Role;
use ::agent::given::Kind;
use ::agent::local::{self, History, Reply};
use ::agent::said;
use ::agent::tools;
use abi::RawHandle;
use proto::agent::AgentState;
use proto::models::{Answer, Failure, Kept, ModelsError, Said, models};
use proto::shell::Mode;
use runtime::object::Event;
use runtime::println;
use runtime::sync::Mutex;

use crate::Agent;
use crate::conversation::ERROR_SHOWN_NS;
use crate::worker::{self, Job};

/// How long a conversation in writing is kept up with nothing said: the
/// next thing written begins another.
const QUIET_NS: u64 = 600_000_000_000;
/// The pieces of an answer taken in one round of the agent's loop.
const PIECES: usize = 256;

/// An answer being asked for, by a thread: the model may have to be
/// loaded first.
struct Asking {
    result: Arc<Mutex<Option<Result<Answer, Failure>>>>,
    event: Event,
}

/// The conversation in writing with a model on this computer.
#[derive(Default)]
pub(crate) struct Chat {
    history: History,
    /// The instructions this conversation is held with, and the ones a
    /// model that is not given the agent's functions is held to instead
    /// ([`local::plain`]).
    instructions: String,
    plain: String,
    /// The memories the instructions hold, by id: what bears on a line the
    /// user writes comes with it only if it is not among them.
    shown: Vec<u64>,
    asking: Option<Asking>,
    answer: Option<Answer>,
    reply: Reply,
    /// The user wrote in this conversation: it is attended.
    attended: bool,
    /// The model asked to end the conversation after its reply.
    ending: bool,
    /// How many times in a row the model called functions.
    rounds: u32,
    turns: u64,
    last_ns: u64,
    /// The model is reading the instructions ahead of a conversation
    /// ([`Agent::chat_warm`]).
    warm: Option<Warm>,
}

/// The reading ahead: asked, and then answered with a token that is
/// nobody's.
struct Warm {
    asking: Option<Asking>,
    answer: Option<Answer>,
    reply: Reply,
}

impl Warm {
    /// What has come of it: nothing yet (`None`), its end, or why there
    /// is none.
    fn poll(&mut self) -> Option<Result<(), Failure>> {
        if let Some(asking) = &self.asking {
            let _ = asking.event.clear();
            let asked = asking.result.lock().take()?;
            self.asking = None;
            match asked {
                Ok(answer) => self.answer = Some(answer),
                Err(failure) => return Some(Err(failure)),
            }
        }
        for _ in 0..PIECES {
            match self.answer.as_mut()?.poll() {
                Said::Piece(piece) => self.reply.push(&piece),
                Said::Nothing => return None,
                Said::Done => return Some(Ok(())),
                Said::Failed(failure) => return Some(Err(failure)),
            }
        }
        None
    }
}

impl Chat {
    /// What says that an answer came, or more of one.
    pub(crate) fn handles(&self) -> Vec<(RawHandle, u32)> {
        let mut handles = Vec::new();
        if let Some(asking) = &self.asking {
            handles.push((asking.event.raw(), abi::signals::SIGNALED));
        }
        if let Some(answer) = &self.answer {
            handles.push((answer.channel().raw(), abi::signals::READABLE | abi::signals::PEER_CLOSED));
        }
        if let Some(asking) = self.warm.as_ref().and_then(|warm| warm.asking.as_ref()) {
            handles.push((asking.event.raw(), abi::signals::SIGNALED));
        }
        if let Some(answer) = self.warm.as_ref().and_then(|warm| warm.answer.as_ref()) {
            handles.push((answer.channel().raw(), abi::signals::READABLE | abi::signals::PEER_CLOSED));
        }
        handles
    }

    /// The model is reading the instructions ahead.
    pub(crate) fn warming(&self) -> bool {
        self.warm.is_some()
    }

    /// An answer is on its way.
    pub(crate) fn answering(&self) -> bool {
        self.asking.is_some() || self.answer.is_some()
    }
}

/// Asks the models service which model answers: the one set, if it is
/// here; else, for "auto", the one loaded or the first of those here.
/// With it, whether it is given the agent's functions.
fn model(service: &models::Client, set: &str) -> Result<(String, bool), Failure> {
    let gone = |_| Failure::new(ModelsError::Engine, "the models service is not there");
    let status = service.status().map_err(gone)?;
    let all = service.list().map_err(gone)?;
    let here: Vec<&str> = all.iter().filter(|m| m.kept == Kept::Here).map(|m| m.id.as_str()).collect();
    let id = local::choose(set, &status.loaded, &here).ok_or_else(|| Failure::new(ModelsError::Absent, ""))?;
    let tools = all.iter().any(|m| m.id == id && m.tools);
    Ok((id.to_string(), tools))
}

impl Agent {
    /// Whether the agent thinks with a model on this computer.
    pub(crate) fn local(&self) -> bool {
        self.shared.lock().config.local()
    }

    /// A turn for the model: what the user wrote, or a notice.
    pub(crate) fn chat_turn(&mut self, text: &str, kind: Kind) {
        let now = runtime::time::now_ns();
        // What it was answering is replaced, as talking over it does.
        if self.chat.answering() {
            self.chat_drop("the user wrote again");
        }
        if self.chat.history.is_empty() || now.saturating_sub(self.chat.last_ns) > QUIET_NS || self.prompt_stale {
            // A conversation begins: with what the agent knew before this
            // line. Where nothing has changed since the model read the
            // instructions ahead, these are the same ones, and it has
            // only the line to read.
            if !self.chat.history.is_empty() && !self.prompt_stale {
                self.chat.history.clear();
            }
            self.chat_instructions(Some(text));
            self.chat.attended = false;
            self.chat.ending = false;
            // Words from outside last as long as what the model reads holds
            // them: here, until its history starts afresh.
            if self.chat.history.is_empty() {
                self.outside = false;
            }
            self.worker.conversation(true);
        }
        self.chat.attended |= kind == Kind::Users;
        self.chat.rounds = 0;
        self.chat.last_ns = now;
        if kind == Kind::Users {
            // Theirs comes with the moment it was written in: the time,
            // what was on the screen, and the memories that bear on it.
            let recall = {
                let mut s = self.shared.lock();
                let (line, ids) = s.memory.relevant_line(text, &self.chat.shown);
                s.memory.note_used(&ids, runtime::time::unix_time_ns() / 1_000_000_000);
                line
            };
            self.chat.history.written(text, &worker::now_text(), &worker::screen_summary(), &recall);
        } else {
            self.chat.history.user(text);
        }
        self.chat_ask();
    }

    /// The instructions a conversation is held with, as things are now:
    /// before `line`, where the conversation begins with a line of the
    /// user's, which is not yet part of what was said.
    fn chat_instructions(&mut self, line: Option<&str>) {
        self.installed = worker::installed_apps();
        self.chat.instructions = self.prompt_before(line);
        // In writing, what the instructions hold of the memory does not
        // depend on the moment (`agent::memory::Memory::recall`).
        self.chat.shown = self.shared.lock().memory.recall("", true).shown();
        self.chat.plain = local::plain(&self.config().name, &worker::now_text());
        self.prompt_stale = false;
    }

    /// Has the models service asked, on a thread of its own: `acting` is
    /// what a model that is given the functions is sent, `conversing`
    /// what one that only converses is (which model answers is known once
    /// the service is asked). `None` if the thread could not be started.
    fn chat_send(&self, acting: Vec<u8>, conversing: Vec<u8>, ahead: bool) -> Option<Asking> {
        let set = self.config().think_model;
        let (event, result) = (Event::create().ok()?, Arc::new(Mutex::new(None)));
        let signal = event.0.duplicate(None).ok().map(Event::from_handle)?;
        let slot = result.clone();
        let started = runtime::thread::Builder::new().name("ask").spawn(move || {
            let asked = (|| {
                let channel = proto::connect(models::NAME)
                    .map_err(|_| Failure::new(ModelsError::Engine, "the models service is not there"))?;
                let service = models::Client::new(channel);
                let (id, tools) = model(&service, &set)?;
                // Loading a model takes as long as it takes.
                service.set_timeout(0);
                match (ahead, tools) {
                    (false, true) => println!("asking {id}"),
                    (false, false) => println!("asking {id}, which only converses"),
                    (true, true) => println!("{id} reads the instructions ahead"),
                    (true, false) => println!("{id}, which only converses, reads the instructions ahead"),
                }
                Answer::ask(&service, &id, if tools { &acting } else { &conversing })
            })();
            *slot.lock() = Some(asked);
            let _ = signal.signal();
        });
        started.ok().map(|_| Asking { result, event })
    }

    /// Asks the model for its next turn.
    fn chat_ask(&mut self) {
        self.chat.history.trim(local::HISTORY_CHARS);
        let acting = self.chat.history.request(&self.chat.instructions, &local::tools(&tools::definitions()));
        let conversing = self.chat.history.request(&self.chat.plain, &[]);
        let Some(asking) = self.chat_send(acting, conversing, false) else {
            self.chat_failed("The agent could not start an answer.");
            return;
        };
        self.chat.asking = Some(asking);
        self.chat.reply = Reply::default();
        self.set_state(AgentState::Thinking, "");
    }

    /// Has the model read the agent's instructions and functions ahead of
    /// what the user will write: the shell shows Agentic Mode, which is
    /// where they write. On the processors that reading takes longer than
    /// any answer (minutes, for all the functions), and the engine keeps
    /// what it has read: the conversation that follows is held with the
    /// very same instructions, which hold nothing of the moment
    /// ([`local::warming`]), so the model then has only what the user
    /// wrote to read. The model is loaded by it too. Where the model has
    /// read them before and kept them, this costs it one token. Nothing
    /// comes of its failing: the first thing written is then answered as
    /// it would have been. The interface is told that the model is
    /// getting ready (`AgentStatus::preparing`), and no more. What the user
    /// writes meanwhile waits its turn behind it at the models service,
    /// which is the wait it would have had.
    pub(crate) fn chat_warm(&mut self) {
        let config = self.config();
        if !config.enabled
            || !config.local()
            || self.mode != Mode::Agentic
            || self.chat.warming()
            || self.chat.answering()
            || !self.chat.history.is_empty()
        {
            return;
        }
        self.chat_instructions(None);
        let acting = local::warming(&self.chat.instructions, &local::tools(&tools::definitions()));
        let conversing = local::warming(&self.chat.plain, &[]);
        let Some(asking) = self.chat_send(acting, conversing, true) else { return };
        self.chat.warm = Some(Warm { asking: Some(asking), answer: None, reply: Reply::default() });
        // The interface says that the model is getting ready.
        self.publish();
    }

    /// Takes what has come of the reading ahead.
    fn chat_poll_warm(&mut self) {
        let Some(warm) = &mut self.chat.warm else { return };
        let Some(ended) = warm.poll() else { return };
        match (ended, warm.reply.read, warm.reply.read_rate) {
            (Err(failure), ..) => println!("the instructions were not read ahead: {failure}"),
            (Ok(()), Some(read), Some(rate)) => println!(
                "the instructions are read ahead ({read} tokens at {rate:.0} a second, {} kept from before)",
                warm.reply.kept.unwrap_or(0)
            ),
            (Ok(()), ..) => println!("the instructions are read ahead"),
        }
        self.chat.warm = None;
        // The interface no longer says that the model is getting ready.
        self.publish();
    }

    /// Takes what has come of the answer.
    pub(crate) fn chat_poll(&mut self) {
        self.chat_poll_warm();
        if let Some(asking) = &self.chat.asking {
            let _ = asking.event.clear();
            let Some(asked) = asking.result.lock().take() else { return };
            self.chat.asking = None;
            match asked {
                Ok(answer) => self.chat.answer = Some(answer),
                Err(failure) => {
                    self.chat_refused(&failure);
                    return;
                }
            }
        }
        for _ in 0..PIECES {
            let Some(answer) = &mut self.chat.answer else { return };
            match answer.poll() {
                Said::Piece(piece) => self.chat.reply.push(&piece),
                Said::Nothing => return,
                Said::Done => {
                    self.chat.answer = None;
                    self.chat_answered();
                    return;
                }
                Said::Failed(failure) => {
                    self.chat.answer = None;
                    self.chat_refused(&failure);
                    return;
                }
            }
        }
    }

    /// The model's turn has come whole: its line, and the functions it
    /// calls.
    fn chat_answered(&mut self) {
        self.chat.turns += 1;
        self.chat.last_ns = runtime::time::now_ns();
        let reply = core::mem::take(&mut self.chat.reply).finish(self.chat.turns);
        if let (Some(tokens), Some(rate)) = (reply.tokens, reply.rate) {
            let read = match (reply.read, reply.read_rate) {
                (Some(read), Some(rate)) if read > 0 => format!(", after reading {read} at {rate:.0} a second"),
                _ => String::new(),
            };
            println!("answered with {tokens} tokens, {rate:.0} a second{read}");
        }
        self.chat.history.assistant(&reply);
        if !reply.text.is_empty() {
            println!("agent: {}", said::start(&reply.text, 200));
            let unix = runtime::time::unix_time_ns() / 1_000_000_000;
            self.shared.lock().memory.add_turn(Role::Assistant, &reply.text, unix);
            self.said(Role::Assistant, &reply.text);
        }
        if reply.calls.is_empty() {
            self.chat_rest();
            return;
        }
        self.chat.rounds += 1;
        if self.chat.rounds > local::MAX_ROUNDS {
            println!("the model went on calling functions: stopped");
            for call in &reply.calls {
                self.chat.history.result(&call.id, &tools::error("too many steps in a row: answer the user now"));
            }
            self.said(Role::Assistant, "I stopped there: that took more steps than I may take in a row.");
            self.chat_rest();
            return;
        }
        for call in reply.calls {
            println!("call {} {}", call.name, said::start(&call.arguments, 200));
            let args = call.args();
            if !self.chat.attended && !tools::allowed_unattended(&call.name, &args) {
                println!("refused: nobody has written in this conversation");
                let refusal = tools::error("only the user can ask for that; tell them, and wait until they say so");
                self.chat.history.result(&call.id, &refusal);
                continue;
            }
            self.calls_in_flight += 1;
            self.begin_step(&call.id, &call.name, &args);
            self.worker.submit(Job { args, id: call.id, name: call.name, approved: false, outside: self.outside });
        }
        // Every call was refused: the model is told so at once.
        if self.calls_in_flight == 0 {
            self.chat_ask();
        } else {
            self.set_state(AgentState::Thinking, "");
        }
    }

    /// What came of call `id`, for the model: it goes on when it has all
    /// it asked for. `end`: the call asked to end the conversation.
    pub(crate) fn chat_result(&mut self, id: &str, content: &str, end: bool) {
        self.chat.ending |= end;
        if !self.chat.history.unanswered().iter().any(|waiting| waiting == id) {
            // A call of an answer the user wrote over.
            return;
        }
        self.chat.history.result(id, content);
        if self.chat.history.unanswered().is_empty() && !self.chat.answering() {
            self.chat_ask();
        }
    }

    /// The agent's turn is over: it waits for the user's.
    fn chat_rest(&mut self) {
        self.shared.lock().save_memory();
        if self.chat.ending {
            println!("the conversation in writing ended");
            self.chat_end();
        }
        self.rest();
    }

    /// Ends the conversation: the next begins afresh.
    pub(crate) fn chat_end(&mut self) {
        self.chat_drop("the conversation ended");
        self.chat.history.clear();
        self.chat.ending = false;
        self.chat.attended = false;
        self.worker.conversation(false);
    }

    /// Drops the answer on its way, and gives the calls that wait an end:
    /// the engine stops answering when nobody reads its answer.
    pub(crate) fn chat_drop(&mut self, why: &str) {
        if self.chat.answering() {
            println!("the answer on its way is dropped: {why}");
        }
        self.chat.asking = None;
        self.chat.answer = None;
        // What it had said of it so far is its turn.
        let partial = core::mem::take(&mut self.chat.reply);
        if !partial.text.trim().is_empty() {
            let partial = Reply { text: partial.text.trim().to_string(), ..Reply::default() };
            self.chat.history.assistant(&partial);
        }
        for id in self.chat.history.unanswered() {
            self.chat.history.result(&id, &tools::error("the user moved on before this was done"));
        }
    }

    /// The models service refused, or the model failed: said in the
    /// user's words.
    fn chat_refused(&mut self, failure: &Failure) {
        println!("the model did not answer: {failure}");
        let said = match failure.error {
            ModelsError::Absent | ModelsError::Unknown => {
                "The model set for me is not on this computer. Fetch it, or choose another, in Settings."
            }
            ModelsError::TooLarge => "This computer has too little memory free for the model set for me.",
            ModelsError::Busy => "The model is answering someone else. Try again in a moment.",
            ModelsError::Denied => "I may not use the models on this computer.",
            ModelsError::Engine => "The model could not be started.",
            _ => "The model could not answer.",
        };
        self.chat_failed(said);
    }

    fn chat_failed(&mut self, said: &str) {
        self.chat_drop("it failed");
        self.shared.lock().save_memory();
        self.set_state(AgentState::Error, said);
        self.rest_at = Some(runtime::time::now_ns() + ERROR_SHOWN_NS);
    }

    /// What the settings changing means for a conversation in writing: it
    /// ends when the agent is switched off or given a model of
    /// Deepgram's, and goes on with another model of this computer's.
    pub(crate) fn chat_settings_changed(&mut self) {
        let config = self.config();
        if !config.enabled || !config.local() {
            if !self.chat.history.is_empty() || self.chat.answering() {
                self.chat_end();
            }
            // What was being read ahead is nobody's now.
            self.chat.warm = None;
        } else {
            // It may be another model that answers now, which has read
            // nothing yet.
            self.chat_warm();
        }
    }

    /// A quiet spell ends the conversation ([`QUIET_NS`]).
    pub(crate) fn chat_housekeeping(&mut self, now: u64) {
        let quiet = now.saturating_sub(self.chat.last_ns) > QUIET_NS;
        if quiet && !self.chat.history.is_empty() && !self.chat.answering() && self.calls_in_flight == 0 {
            println!("the conversation in writing ended after a quiet spell");
            self.chat_end();
        }
    }
}
