// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The agent's conversation with its language model: it answers what the
//! user writes or says ([MODELS](../../../../documentation/MODELS.md),
//! `::agent::local`, `::agent::think`).
//!
//! The model is one the models service has on this computer
//! (`proto::models`), or one of a service's, Anthropic's or OpenAI's,
//! asked with the user's own key for it ([`crate::remote`]): set in
//! Settings as the language model the agent thinks with. Where the voice
//! and the listener are on this computer, the conversation is by voice
//! too ([`crate::spoken`]): what the user says is a turn here as what they
//! write is, and what the model answers is said as it is written. Without
//! them the agent does not listen, for its name or otherwise, the
//! microphone stays closed, and nothing is spoken.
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
//!   begins with the very same instructions. So the instructions hold
//!   nothing of the moment: the time and what is on the screen come with
//!   each thing the user writes or says
//!   (`::agent::local::History::written`). A service's model reads them
//!   ahead as the user calls the agent ([`Agent::chat_ahead`]).
//! * **A conversation ends** when the model ends it, or after a quiet
//!   spell ([`QUIET_NS`]); the next begins afresh, with how the last one
//!   went in the instructions.
//! * **A service's model** is given the conversation as it was given it
//!   before, with the new turn after it: the service keeps what it has
//!   read, and takes back what a model thought only in the conversation
//!   it was thought in (`::agent::think`). So nothing of a conversation is
//!   left out in the middle of the agent's turn, and when turns are left
//!   out, or the instructions change, those thoughts are forgotten. What
//!   is written while functions run waits for what comes of them.

use std::sync::Arc;

use ::agent::given::{Kind, Role};
use ::agent::local::{self, End, History, Reply};
use ::agent::prompt::Instructions;
use ::agent::said;
use ::agent::sight::Picture;
use ::agent::think::{self, Heard, Service, Why};
use ::agent::tools;
use abi::RawHandle;
use proto::agent::{AgentState, Speaker, StepState};
use proto::models::{Answer, Failure, Kept, ModelsError, Said, models};
use proto::shell::Mode;
use runtime::object::Event;
use runtime::println;
use runtime::sync::Mutex;

use crate::conversation::ERROR_SHOWN_NS;
use crate::remote::{Asked, Piece};
use crate::worker::{self, Job};
use crate::{Agent, lock};

/// How long a conversation in writing is kept up with nothing said: the
/// next thing written begins another.
const QUIET_NS: u64 = 600_000_000_000;
/// The most calls remembered as running when their answer was dropped.
/// The worker runs calls one after another, so there is one at a time.
const STOPPED_MAX: usize = 16;
/// The pieces of an answer taken in one round of the agent's loop.
const PIECES: usize = 256;

/// An answer being asked for, by a thread: the model may have to be
/// loaded first.
struct Asking {
    result: Arc<Mutex<Option<Result<Answer, Failure>>>>,
    event: Event,
}

/// The conversation with the language model.
#[derive(Default)]
pub(crate) struct Chat {
    history: History,
    /// The instructions this conversation is held with, and the ones a
    /// model that is not given the agent's functions is held to instead
    /// ([`local::plain`]).
    instructions: Instructions,
    plain: String,
    /// The memories the instructions hold, by id: what bears on a line the
    /// user writes comes with it only if it is not among them.
    shown: Vec<u64>,
    asking: Option<Asking>,
    answer: Option<Answer>,
    /// An answer being asked of a service, and the service.
    asked: Option<(Asked, Service)>,
    /// The answer on its way was asked for again without what the model
    /// thought before, which the service did not take back.
    again: bool,
    reply: Reply,
    /// The user wrote in this conversation: it is attended.
    attended: bool,
    /// The model asked to end the conversation after its reply.
    ending: bool,
    /// The user stopped the agent, or signed out: it asks the model
    /// nothing until it is given a turn, whatever comes of the calls that
    /// still run.
    held: bool,
    /// The calls that were running when the answer that asked for them
    /// was dropped ([`Agent::chat_drop`]): at most [`STOPPED_MAX`].
    stopped: Vec<String>,
    /// How many times in a row the model called functions.
    rounds: u32,
    turns: u64,
    last_ns: u64,
    /// The model is reading the instructions ahead of a conversation
    /// ([`Agent::chat_warm`]).
    warm: Option<Warm>,
    /// A service is having its model read them ([`Agent::chat_ahead`]).
    ahead: Option<Asked>,
    /// The service's model last asked, and when: the service has kept
    /// what it read for a while.
    kept: Option<(String, u64)>,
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
        if let Some((asked, _)) = &self.asked {
            handles.push(asked.handle());
        }
        if let Some(asked) = &self.ahead {
            handles.push(asked.handle());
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

    /// What the model has written of the answer on its way.
    pub(crate) fn written(&self) -> &str {
        &self.reply.text
    }

    /// The user cut the agent off in the answer that reads `whole`, of which
    /// they heard `heard`.
    pub(crate) fn cut_off(&mut self, whole: &str, heard: &str) {
        self.history.cut_off(whole, heard);
    }

    /// Whether the model declined to give the answer on its way.
    pub(crate) fn declined(&self) -> bool {
        self.reply.end == End::Refused
    }

    /// An answer is on its way.
    pub(crate) fn answering(&self) -> bool {
        self.asking.is_some() || self.answer.is_some() || self.asked.is_some()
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
    /// A turn for the model: what the user wrote, or a notice.
    pub(crate) fn chat_turn(&mut self, text: &str, kind: Kind) {
        let now = runtime::time::now_ns();
        // What it was answering is replaced, as talking over it does.
        if self.chat.answering() {
            self.chat_drop("the user wrote again", true);
        }
        // The settings changed since the instructions were written: the
        // agent's name may be another.
        if self.shared.lock().config_generation != self.seen_config {
            self.prompt_stale = true;
        }
        if self.chat.history.is_empty() || now.saturating_sub(self.chat.last_ns) > QUIET_NS || self.prompt_stale {
            // A conversation begins: with what the agent knew before this
            // line. Where nothing has changed since the model read the
            // instructions ahead, these are the same ones, and it has
            // only the line to read.
            if !self.chat.history.is_empty() && !self.prompt_stale {
                self.chat.history.clear();
            }
            // What a model thought, it thought with the instructions as
            // they were.
            self.chat.history.forget_thinking();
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
        self.chat.again = false;
        // A turn: the model is asked again, with what came of the calls
        // that were running when the user stopped it.
        self.chat.held = false;
        self.chat.last_ns = now;
        // A service's model has room for a long conversation: the oldest
        // turns are left out here alone, between two turns.
        if self.config().service().is_some() {
            self.chat.history.trim(think::HISTORY_CHARS);
        }
        if kind == Kind::Users {
            // Theirs comes with the moment it was written in: the time,
            // what was on the screen, and the memories that bear on it.
            let recall = {
                let mut s = self.shared.lock();
                let (line, ids) = s.memory.relevant_line(text, &self.chat.shown);
                s.memory.note_used(&ids, runtime::time::unix_time_ns() / 1_000_000_000);
                line
            };
            let now = worker::now_text(self.spoken());
            self.chat.history.written(text, &now, &worker::screen_summary(), &recall);
        } else {
            self.chat.history.user(text);
        }
        // While functions run, the model is asked once it has what came
        // of them ([`Agent::chat_result`]): it reads this after that.
        if self.chat.history.unanswered().is_empty() {
            self.chat_ask();
        } else {
            self.chat_thinks();
        }
    }

    /// The agent thinks: unless, in a conversation by voice, it is still
    /// saying what it said before (`crate::spoken`).
    fn chat_thinks(&mut self) {
        if self.talk.is_some() {
            self.talk_state();
        } else {
            self.set_state(AgentState::Thinking, "");
        }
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
        self.chat.plain = local::plain(&self.config().name, &worker::now_text(self.spoken()));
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

    /// Asks the model for its next turn: not once the user has signed out,
    /// when nothing it could call would be done (`crate::lock`).
    fn chat_ask(&mut self) {
        if self.locked && !lock::serves_session() {
            println!("the user has signed out: the model is not asked until they are back");
            self.chat_hold();
            self.chat_rest();
            return;
        }
        let config = self.config();
        if let Some(service) = config.service() {
            self.chat_ask_service(service, &config.think_model);
            return;
        }
        self.chat.history.trim(local::HISTORY_CHARS);
        let instructions = self.chat.instructions.whole();
        let acting = self.chat.history.request(&instructions, &local::tools(&tools::offered(false)));
        let conversing = self.chat.history.request(&self.chat.plain, &[]);
        let Some(asking) = self.chat_send(acting, conversing, false) else {
            self.chat_failed("The agent could not start an answer.");
            return;
        };
        self.chat.asking = Some(asking);
        self.chat.reply = Reply::default();
        self.talk_answer_begins();
        self.chat_thinks();
    }

    /// Asks a service's model for its next turn.
    fn chat_ask_service(&mut self, service: Service, model: &str) {
        let (endpoint, key) = {
            let s = self.shared.lock();
            (s.endpoint(service).to_string(), s.sent_key(service))
        };
        let Some(key) = key else {
            self.chat_failed(&format!("Add your {} API key in Settings to talk with me.", service.name()));
            return;
        };
        // A service's models see: they are offered the pictures too.
        let request =
            service.request(&endpoint, &key, model, &self.chat.history, &self.chat.instructions, &tools::offered(true));
        println!("asking {model} of {}'s ({} bytes)", service.name(), request.body.len());
        let Some(asked) = Asked::start(request) else {
            self.chat_failed("The agent could not start an answer.");
            return;
        };
        self.chat.asked = Some((asked, service));
        self.chat.kept = Some((model.to_string(), runtime::time::now_ns()));
        self.chat.reply = Reply::default();
        self.talk_answer_begins();
        self.chat_thinks();
    }

    /// Has the service whose model the agent thinks with read, as the user
    /// calls the agent, what every conversation begins with
    /// ([`Service::ahead`]): the functions and what lasts of the
    /// instructions, and nothing of the user's. By the time they have said
    /// what they want it is read, and the first answer comes as soon as the
    /// later ones. Not where the service was asked a moment ago, as it has
    /// kept what it read then. Nothing comes of its failing.
    pub(crate) fn chat_ahead(&mut self) {
        let (config, now) = (self.config(), runtime::time::now_ns());
        let Some(service) = config.service().filter(|_| config.enabled) else { return };
        let model = config.think_model;
        let kept = self.chat.kept.as_ref().is_some_and(|(asked, at)| *asked == model && now < at + think::KEPT_NS);
        if kept || self.chat.ahead.is_some() {
            return;
        }
        let (endpoint, key) = {
            let s = self.shared.lock();
            (s.endpoint(service).to_string(), s.sent_key(service))
        };
        let Some(key) = key else { return };
        // As the first turn will have them, which begins the conversation.
        self.installed = worker::installed_apps();
        let instructions = self.prompt_before(None);
        let Some(request) = service.ahead(&endpoint, &key, &model, &instructions, &tools::offered(true)) else {
            return;
        };
        println!("{model} of {}'s reads the instructions ahead ({} bytes)", service.name(), request.body.len());
        self.chat.ahead = Asked::start(request);
        self.chat.kept = Some((model, now));
    }

    /// Takes what has come of that.
    fn chat_poll_ahead(&mut self) {
        let Some(asked) = &self.chat.ahead else { return };
        for piece in asked.take() {
            let failed = match piece {
                Piece::Event(_) => continue,
                Piece::Ended => None,
                Piece::Refused(status, _) => Some(format!("the service answered {status}")),
                Piece::Failed(said) => Some(said),
            };
            match failed {
                None => println!("the instructions are read ahead"),
                Some(why) => {
                    println!("the instructions were not read ahead: {why}");
                    self.chat.kept = None;
                }
            }
            self.chat.ahead = None;
            return;
        }
    }

    /// Takes what has come of the answer a service was asked for.
    fn chat_poll_service(&mut self) {
        let Some((asked, service)) = &self.chat.asked else { return };
        let service = *service;
        for piece in asked.take() {
            let failed = match piece {
                Piece::Event(data) => match service.heard(&mut self.chat.reply, &data) {
                    Heard::More => continue,
                    Heard::Done => None,
                    Heard::Failed(said) => Some((Why::Busy, said)),
                },
                // A service that sent an answer and no word of its end has
                // answered; one that sent nothing has not.
                Piece::Ended if self.chat.reply != Reply::default() => None,
                Piece::Ended => Some((Why::Busy, String::from("it sent no answer"))),
                Piece::Refused(status, body) => {
                    let (why, said) = service.refused(status, &body);
                    Some((why, format!("{status} {said}")))
                }
                Piece::Failed(said) => Some((Why::Other, format!("not reached: {said}"))),
            };
            self.chat.asked = None;
            match failed {
                None => self.chat_answered(),
                Some((Why::Thinking, said)) if !self.chat.again => {
                    // It may answer without what the model thought before.
                    println!("{} did not take the conversation back ({said}): asked again", service.name());
                    self.chat.history.forget_thinking();
                    self.chat.again = true;
                    self.chat_ask();
                }
                Some((why, said)) => self.chat_refused_by(service, why, &said),
            }
            return;
        }
        // More of the answer has come: its line grows.
        self.chat_line();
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
        let acting = local::warming(&self.chat.instructions.whole(), &local::tools(&tools::offered(false)));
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
        self.chat_poll_ahead();
        self.chat_poll_service();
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
        let mut grew = false;
        for _ in 0..PIECES {
            let Some(answer) = &mut self.chat.answer else { break };
            match answer.poll() {
                Said::Piece(piece) => {
                    self.chat.reply.push(&piece);
                    grew = true;
                }
                Said::Nothing => break,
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
        if grew {
            self.chat_line();
        }
    }

    /// The answer's line on the screen, as far as the model has written
    /// it. Where the voice says the answer, the line follows the voice
    /// instead (`crate::spoken`).
    fn chat_line(&mut self) {
        if self.talk_voices() {
            return;
        }
        let text = local::unmarked(self.chat.written().trim());
        let line = self.feed.growing(Speaker::Agent, &text);
        if said::logs_words()
            && let Some(line) = &line
        {
            println!("writes: {}", said::start(&line.text, 200));
        }
        self.tell_line(line);
    }

    /// The model's turn has come whole: its line, and the functions it
    /// calls.
    fn chat_answered(&mut self) {
        self.chat.turns += 1;
        self.chat.last_ns = runtime::time::now_ns();
        // By voice, the rest of it is said (`crate::spoken`): not what
        // the model declined in the middle.
        if !self.chat.declined() {
            self.talk_answer(true);
        }
        let mut reply = core::mem::take(&mut self.chat.reply).finish(self.chat.turns);
        match (reply.tokens, reply.rate, reply.read) {
            (Some(tokens), Some(rate), _) => {
                let read = match (reply.read, reply.read_rate) {
                    (Some(read), Some(rate)) if read > 0 => format!(", after reading {read} at {rate:.0} a second"),
                    _ => String::new(),
                };
                println!("answered with {tokens} tokens, {rate:.0} a second{read}");
            }
            // A service says how much it read, and how much of that it
            // had kept from before.
            (Some(tokens), None, Some(read)) => {
                println!("answered with {tokens} tokens, after reading {read} ({} kept)", reply.kept.unwrap_or(0));
            }
            _ => {}
        }
        match reply.end {
            End::Whole => {}
            // What the model declined is not a turn of the conversation,
            // and the next thing written begins another: one that goes on
            // from what was declined is declined again.
            End::Refused => {
                println!("the model declined to answer");
                println!("agent: I can't help with that.");
                // What it had begun to write is not its answer.
                let begun = self.feed.withdraw(Speaker::Agent);
                self.tell_line(begun);
                self.said("I can't help with that.");
                self.talk_say("I can't help with that.");
                self.chat_end();
                self.chat_rest();
                return;
            }
            // Cut short, its calls are not run: what a function was to be
            // given may be cut too.
            End::Cut => {
                println!("the answer was cut short ({} call(s) not run)", reply.calls.len());
                reply.calls.clear();
                reply.blocks.clear();
                if reply.text.is_empty() {
                    reply.text = String::from("My answer was cut short: it grew too long.");
                    self.talk_say(&reply.text);
                }
            }
        }
        self.chat.history.assistant(&reply);
        if !reply.text.is_empty() {
            println!("agent: {}", said::start(&reply.text, 200));
            let unix = runtime::time::unix_time_ns() / 1_000_000_000;
            self.shared.lock().memory.add_turn(Role::Assistant, &reply.text, unix);
            // Its line is whole: by voice, once the voice has said it.
            if !self.talk_line_later(&reply.text) {
                self.answered(&reply.text);
            }
        } else {
            // Nothing came of what it began to write.
            let line = self.feed.withdraw(Speaker::Agent);
            self.tell_line(line);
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
            self.said("I stopped there: that took more steps than I may take in a row.");
            self.talk_say("I stopped there: that took more steps than I may take in a row.");
            self.chat_rest();
            return;
        }
        // A service's model wrote its arguments unchecked: a call that
        // is not as the function takes it is not run, and the model is
        // told why.
        let sees = self.config().service().is_some();
        let definitions = if sees { tools::definitions() } else { Vec::new() };
        for call in reply.calls {
            println!("call {} {}", call.name, said::start(&call.arguments, 200));
            // A model that was offered no pictures is shown none.
            if call.name == tools::names::LOOK_AT_PICTURES && !sees {
                println!("refused: this model does not see");
                let refusal = tools::error("the model you are cannot see pictures; say so, and go by their names");
                self.chat.history.result(&call.id, &refusal);
                continue;
            }
            if let Some(flaw) = Some(&definitions).filter(|d| !d.is_empty()).and_then(|d| think::flaw(&call, d)) {
                println!("not run: {}", said::start(&flaw, 200));
                self.chat.history.failed(&call.id, &flaw);
                continue;
            }
            let args = call.args();
            if !self.chat.attended && !tools::allowed_unattended(&call.name, &args) {
                println!("refused: nobody has written in this conversation");
                let refusal = tools::error("only the user can ask for that; tell them, and wait until they say so");
                self.chat.history.result(&call.id, &refusal);
                continue;
            }
            self.calls_in_flight += 1;
            self.begin_step(&call.id, &call.name, &args);
            let (id, name, outside) = (call.id, call.name, self.outside);
            self.worker.submit(Job { id, name, args, approved: false, outside, copy: None });
        }
        // Every call was refused: the model is told so at once.
        if self.calls_in_flight == 0 {
            self.chat_ask();
        } else {
            self.chat_thinks();
        }
    }

    /// What came of call `id`, for the model, with the `pictures` it
    /// showed: it goes on when it has all it asked for, unless the user
    /// stopped it, when it has this with its next turn. `end`: the call
    /// asked to end the conversation.
    pub(crate) fn chat_result(&mut self, id: &str, content: &str, pictures: &[Picture], end: bool) {
        self.chat.ending |= end;
        if !self.chat.history.unanswered().iter().any(|waiting| waiting == id) {
            // A call of a conversation that is over.
            return;
        }
        self.chat.history.result_shown(id, content, pictures);
        if self.chat.history.unanswered().is_empty() && !self.chat.answering() && !self.chat.held {
            self.chat_ask();
        }
    }

    /// Whether call `id` was running when the answer that asked for it
    /// was dropped: asked once, as the call ends.
    pub(crate) fn chat_stopped(&mut self, id: &str) -> bool {
        let before = self.chat.stopped.len();
        self.chat.stopped.retain(|stopped| stopped != id);
        self.chat.stopped.len() < before
    }

    /// The user stopped the agent, or signed out: it waits for a turn
    /// before it asks the model again.
    pub(crate) fn chat_hold(&mut self) {
        self.chat.held = true;
    }

    /// The agent's turn is over: it waits for the user's.
    fn chat_rest(&mut self) {
        self.shared.lock().save_memory();
        if self.chat.ending {
            // By voice, the conversation is over once the goodbye is said.
            if !self.talk_ending() {
                println!("the conversation in writing ended");
            }
            self.chat_end();
        }
        self.rest();
    }

    /// Ends the conversation: the next begins afresh.
    pub(crate) fn chat_end(&mut self) {
        self.chat_drop("the conversation ended", false);
        self.chat.history.clear();
        self.chat.ending = false;
        self.chat.held = false;
        self.chat.attended = false;
        self.worker.conversation(false);
    }

    /// Drops the answer on its way: the engine stops answering when
    /// nobody reads its answer. What it had asked for that has not started
    /// is not done, and the model is told so in its place. A call that
    /// had started runs to its end, and what comes of it is the model's
    /// then, as of any call; but it asks the user nothing and ends
    /// nothing ([`Agent::chat_stopped`]). `theirs` if the user cut the
    /// answer off: in a conversation by voice the model is told so, as its
    /// instructions say. Returns how many calls had not started.
    pub(crate) fn chat_drop(&mut self, why: &str, theirs: bool) -> usize {
        if self.chat.answering() {
            println!("the answer on its way is dropped: {why}");
        }
        self.chat.asking = None;
        self.chat.answer = None;
        self.chat.asked = None;
        // What it had said of it so far is its turn: by voice, as much as
        // was heard.
        let partial = core::mem::take(&mut self.chat.reply);
        if !partial.text.trim().is_empty() {
            let had = self.talk_heard().unwrap_or(partial.text);
            self.chat.history.broken_off(&had, theirs && self.spoken());
            // Its line ends where it stands, and says that it was cut off.
            self.cut_line();
        }
        let asked = self.chat.history.unanswered();
        let mut waiting: Vec<String> = self.steps.keys().cloned().collect();
        waiting.extend(asked.iter().filter(|id| !self.steps.contains_key(*id)).cloned());
        let taken = self.worker.cancel(&waiting);
        self.calls_in_flight = self.calls_in_flight.saturating_sub(taken.len());
        for id in &taken {
            let step = self.take_step(id);
            self.step(step, StepState::Cancelled, None);
        }
        for id in asked {
            if taken.contains(&id) {
                self.chat.history.result(&id, &tools::error("the user moved on before this was done"));
            } else {
                if self.chat.stopped.len() == STOPPED_MAX {
                    self.chat.stopped.remove(0);
                }
                self.chat.stopped.push(id);
            }
        }
        taken.len()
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

    /// A service refused, or was not reached: said in the user's words,
    /// with the service's own in the log.
    fn chat_refused_by(&mut self, service: Service, why: Why, said: &str) {
        let (name, model) = (service.name(), self.config().think_model);
        println!("{name} did not answer: {said}");
        let said = match why {
            Why::Key => format!("{name} did not accept the key. Check it in Settings."),
            Why::Model => {
                format!("{name} has no model called {model} for this key. Choose another in Settings.")
            }
            Why::Limit => format!("{name} is being asked too often just now. Try again in a moment."),
            Why::Credit => format!("The {name} account has no credit left."),
            Why::Busy => format!("{name} cannot answer just now. Try again in a moment."),
            Why::Other if said.starts_with("not reached") => {
                format!("{name} could not be reached. Check the network.")
            }
            Why::Other | Why::Thinking => format!("{name} refused the request."),
        };
        self.chat_failed(&said);
    }

    fn chat_failed(&mut self, said: &str) {
        self.chat_drop("it failed", false);
        self.shared.lock().save_memory();
        // A conversation by voice ends with it.
        if self.talk.is_some() {
            self.end_conversation(Some(said));
            return;
        }
        self.set_state(AgentState::Error, said);
        self.rest_at = Some(runtime::time::now_ns() + ERROR_SHOWN_NS);
    }

    /// What the settings changing means for the conversation: it ends
    /// when the agent is switched off, and goes on with another model.
    pub(crate) fn chat_settings_changed(&mut self) {
        let config = self.config();
        if !config.local() {
            // What was being read ahead is nobody's now.
            self.chat.warm = None;
        }
        if !config.enabled {
            if !self.chat.history.is_empty() || self.chat.answering() {
                self.chat_end();
            }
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
