// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Stand-ins for the language model services the agent may think with
//! (Anthropic's and OpenAI's; `agent::think`): offline, free and
//! deterministic.
//!
//! The host web server answers for them under `/v1/` ([`answer`]); the
//! agent in Veda is pointed at it with `agent.anthropic=http://{web}` or
//! `agent.openai=http://{web}`, and sends the word "test" in place of a
//! key (a real key never goes anywhere but to its service). Each speaks
//! its service's protocol, an answer as a stream of events, and is as
//! strict about what it is sent as the service is, so that a request the
//! service would refuse fails a test here:
//!
//! * **Anthropic** (`POST /v1/messages`): the key and the version of the
//!   API in the headers; no way of choosing words (`temperature` and its
//!   like); turns that alternate, beginning and ending with the user's;
//!   what came of every call in the turn right after it, as text or as
//!   blocks of text and pictures, each picture a file that reads as the
//!   kind it is said to be; and what a model
//!   thought given back only in the conversation it was thought in. Every
//!   answer here begins with such a thought, whose signature is made of
//!   the instructions, the functions and the turns before it ([`bound`]):
//!   one given back after any of those changed is refused, in the
//!   service's words.
//! * **OpenAI** (`POST /v1/chat/completions`): the key; `messages` with
//!   roles and nothing else in them; what came of a call after the turn
//!   that called; a turn of the user's as text, or as parts of text and
//!   pictures.
//! * **The models** (`GET /v1/models`), in the form of whichever service
//!   the key's header is of.
//!
//! What is read ahead (Anthropic, `max_tokens` 0) is answered with nothing.
//! What else they answer goes by what the user wrote last:
//!
//! * `call NAME ARGUMENTS` is answered with a call of that function, the
//!   arguments as written (cut off or not); with more such lines after
//!   it, with all of those calls in the one answer;
//! * after what came of a call, with `The tool said: …` (`The tool
//!   failed: …` for one that was not run), and after the pictures a call
//!   showed, with those too: `[shown: NAME WIDTHxHEIGHT; …]`, each by the
//!   words before it and the size the stand-in read from its file;
//! * `slowly …` with a word a second, for a script to stop it in;
//! * `refuse …` with a refusal of the model's, `long …` with an answer cut
//!   short, `status N …` with that status in place of an answer;
//! * `mistrust …` (Anthropic) refuses a conversation that gives thoughts
//!   back, as the service does one it does not take for the same;
//! * `speak N …` with sentences that the stand-in for the voice takes about
//!   N seconds to say;
//! * anything else with `You said: … [N messages; MODEL; it was MOMENT]`,
//!   the moment being the computer's lines before what the user wrote (the
//!   time, what was on the screen, what else it has to say), where there are
//!   any.
//!
//! A script can play the model instead ([`play`]; `agent.test=` on the
//! kernel command line has the agent of a test ask Anthropic's stand-in).
//! Everything the agent asks is then left waiting, its connection open,
//! until the script says what the model does about it ([`act`]): call a
//! function, say something, or end its turn without a word. A script
//! that has the model act while the agent asks nothing first has the
//! agent given a notice to ask about. The agent of a test also asks for
//! turns (`GET /v1/turns`, answered when there is one): what a script
//! writes to it as the user ([`user_says`]), and those notices. What the
//! agent asks is kept for a script to look at ([`Board`]): the
//! instructions, the functions, and what is new in the conversation,
//! with what came of each call ([`call`]).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use base64ct::{Base64, Encoding};
use serde_json::{Value, json};

/// The paths the stand-ins answer for.
pub const PREFIX: &[u8] = b"/v1/";
/// The key a stand-in is sent.
const KEY: &str = "test";
/// The version of Anthropic's API the stand-in speaks.
const VERSION: &str = "2026-10-21";
/// The most of a request that is read.
const REQUEST_BYTES: usize = 8 << 20;

/// How long the agent's question for a turn is left unanswered when no
/// script gives one: it asks again.
const TURN_WAIT: Duration = Duration::from_secs(20);
/// How often a question that waits for a script is looked at: whether
/// the agent still waits, and whether the script has had the model act.
const LOOK: Duration = Duration::from_millis(20);
/// How often a question that waits is told that its answer will come.
const PING: Duration = Duration::from_secs(1);
/// How many functions in a row a script's model calls before it answers:
/// the agent stops a model that goes on calling (`MAX_ROUNDS` in
/// implementation/services/agent/source/local.rs).
const ROUNDS: usize = 10;
/// The notice the agent is given when a script has the model do
/// something and the agent has asked it nothing.
const GO_ON: &str = "[System] A test has the model go on.";
/// How long a script waits for the agent to ask its model by itself
/// before it has it given that notice: what the user has just written
/// to it may be on its way.
const OWN: Duration = Duration::from_millis(500);

/// What a script has given the stand-in for the agent, and what the
/// stand-in has seen of the agent.
struct Board {
    /// A script plays the model: what the agent asks Anthropic's
    /// stand-in waits for what the script has the model do.
    played: bool,
    /// The turns given to the agent, each with its kind before it
    /// (`says` the user's, `notice` the computer's), and how many of
    /// them the agent has said it took.
    turns: Vec<String>,
    taken: usize,
    /// When the agent last asked for a turn.
    asked: Option<Instant>,
    /// What the agent asked a model, each time: its instructions, the
    /// functions it offered, and what was new in the conversation.
    asked_of_model: Vec<String>,
    /// What came of each call, in the order the agent told of it, and
    /// the calls told of (a conversation is sent whole every time).
    results: Vec<String>,
    told: Vec<String>,
    /// The question of the agent's that waits for the script, by its
    /// number among those it asked, and what the script has the model do
    /// about a question.
    waiting: Option<usize>,
    act: Option<(usize, String)>,
    /// How many functions in a row the model has called in the agent's
    /// turn.
    rounds: usize,
}

impl Board {
    const fn new() -> Board {
        Board {
            played: false,
            turns: Vec::new(),
            taken: 0,
            asked: None,
            asked_of_model: Vec::new(),
            results: Vec::new(),
            told: Vec::new(),
            waiting: None,
            act: None,
            rounds: 0,
        }
    }

    /// Keeps what the agent asked a model (see [`keep`]).
    fn keep(&mut self, system: &str, tools: &[&str], news: &[Value], holds: bool) -> (usize, bool) {
        let mut text = format!("{system}\n[functions: {}]\n", tools.join(" "));
        let outcome = |block: &Value| block["type"] == "tool_result" || block["role"] == "tool";
        for block in news {
            // What came of a call, as the agent tells the model.
            if let Some(result) = Some(block).filter(|b| outcome(b)).and_then(|b| told(&b["content"])) {
                let call =
                    block["tool_use_id"].as_str().or(block["tool_call_id"].as_str()).unwrap_or_default().to_string();
                if !self.told.contains(&call) {
                    self.told.push(call);
                    self.results.push(result.clone());
                }
                text.push_str(&result);
            } else if let Some(said) = block["text"].as_str().or_else(|| block["content"].as_str()) {
                text.push_str(said);
            }
            text.push('\n');
        }
        self.asked_of_model.push(text);
        // A turn that ends with what came of a call goes on from it.
        self.rounds = if news.last().is_some_and(outcome) { self.rounds + 1 } else { 0 };
        let (number, held) = (self.asked_of_model.len(), holds && self.played);
        if held {
            self.waiting = Some(number);
        }
        (number, held)
    }

    /// The agent asks for a turn after the first `after`: which turn it
    /// is given next, counted from none.
    fn asks(&mut self, after: Option<usize>) -> usize {
        self.asked = Some(Instant::now());
        match after {
            Some(taken) => self.taken = self.taken.max(taken),
            // What an agent before this one asked a model waits no
            // longer.
            None => self.waiting = None,
        }
        after.unwrap_or(self.taken)
    }

    /// Turn `from`, counted from none, with its number before it.
    fn given(&self, from: usize) -> Option<String> {
        self.turns.get(from).map(|turn| format!("{} {turn}", from + 1))
    }
}

static BOARD: Mutex<Board> = Mutex::new(Board::new());
/// Told whenever the board changes.
static CHANGED: Condvar = Condvar::new();
/// How many calls the stand-ins have had models make: each has a name of
/// its own, whichever conversation it is made in.
static CALLS: AtomicUsize = AtomicUsize::new(1);

fn board() -> std::sync::MutexGuard<'static, Board> {
    BOARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Waits until `ready` has something of the board, `timeout` at most.
fn wait_for<T>(timeout: Duration, mut ready: impl FnMut(&mut Board) -> Option<T>) -> Option<T> {
    let until = Instant::now() + timeout;
    let mut board = board();
    loop {
        if let Some(found) = ready(&mut board) {
            return Some(found);
        }
        let left = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
        board = CHANGED.wait_timeout(board, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
    }
}

/// Has a script play the model from here on.
pub fn play() {
    board().played = true;
}

/// Waits until the agent asks for turns.
pub fn wait_asking(timeout: Duration) -> Result<(), String> {
    let asking = |board: &mut Board| board.asked.filter(|at| at.elapsed() < TURN_WAIT * 2).map(|_| ());
    wait_for(timeout, asking).ok_or_else(|| format!("the agent did not ask for turns within {timeout:?}"))
}

/// The user writes `words` to the agent, which asks the model about
/// them: that is waited for.
pub fn user_says(words: &str, timeout: Duration) -> Result<(), String> {
    let before = {
        let mut board = board();
        board.turns.push(format!("says {words}"));
        board.asked_of_model.len()
    };
    CHANGED.notify_all();
    wait_for(timeout, |board| board.waiting.filter(|number| *number > before))
        .map(|_| ())
        .ok_or_else(|| format!("the agent asked a model nothing about what the user wrote within {timeout:?}"))
}

/// The question of the agent's that waits for the model: the agent is
/// given a notice to ask about if none does.
fn waiting(timeout: Duration) -> Result<usize, String> {
    if !board().played {
        return Err(String::from("no script plays the model"));
    }
    if let Some(number) = wait_for(OWN.min(timeout), |board| board.waiting) {
        return Ok(number);
    }
    {
        let mut board = board();
        if board.waiting.is_none() {
            board.turns.push(format!("notice {GO_ON}"));
        }
    }
    CHANGED.notify_all();
    wait_for(timeout, |board| board.waiting)
        .ok_or_else(|| format!("the agent asked a model nothing within {timeout:?}"))
}

/// Has the model do what `words` say about what the agent asked it last:
/// `call NAME ARGUMENTS`, `say WORDS`, `write WORDS`, `speak SECONDS`, or `nothing` (it
/// ends its turn without a word). The number of what the agent asked,
/// among all it asked.
pub fn act(words: &str, timeout: Duration) -> Result<usize, String> {
    let until = Instant::now() + timeout;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let number = waiting(left)?;
        {
            let mut board = board();
            if board.waiting != Some(number) {
                continue;
            }
            board.act = Some((number, words.to_string()));
        }
        CHANGED.notify_all();
        // The stand-in takes it, unless the agent stopped waiting for
        // that answer meanwhile.
        let taken = wait_for(left, |board| match (&board.act, board.waiting) {
            (None, _) => Some(true),
            (Some(_), waiting) if waiting != Some(number) => Some(false),
            _ => None,
        });
        match taken {
            Some(true) => return Ok(number),
            Some(false) => board().act = None,
            None => {
                board().act = None;
                return Err(format!("the agent did not wait for its model within {timeout:?}"));
            }
        }
    }
}

/// Has the model call function `name`, and waits for what comes of it,
/// as the agent tells the model.
pub fn call(name: &str, arguments: &str, timeout: Duration) -> Result<String, String> {
    let until = Instant::now() + timeout;
    loop {
        // A model that went on calling would be stopped: it ends its
        // turn first, and is asked to go on.
        if board().rounds >= ROUNDS {
            act("nothing", until.saturating_duration_since(Instant::now()))?;
        }
        let told = board().results.len();
        let asked = act(&format!("call {name} {arguments}"), until.saturating_duration_since(Instant::now()))?;
        // What came of it is in what the agent asks next. Where that
        // holds no such thing, the agent dropped the answer with the
        // call for something it was told meanwhile, and the model calls
        // again.
        let next = wait_for(until.saturating_duration_since(Instant::now()), |board| {
            let result = board.results.get(told).cloned();
            result.map(Some).or_else(|| (board.asked_of_model.len() > asked).then_some(None))
        });
        match next {
            Some(Some(result)) => return Ok(result),
            Some(None) => {}
            None => return Err(format!("what came of {name} did not reach the model within {timeout:?}")),
        }
    }
}

/// How many times the agent has asked a model: where a script marks
/// them.
pub fn mark() -> usize {
    board().asked_of_model.len()
}

/// Waits until the agent asks a model something that holds `needle`,
/// after the first `skip` times: in its instructions, in the names of its
/// functions, or in what is new in the conversation.
pub fn wait_asked(needle: &str, skip: usize, timeout: Duration) -> Result<String, String> {
    let found = |board: &mut Board| board.asked_of_model.iter().skip(skip).find(|t| t.contains(needle)).cloned();
    wait_for(timeout, found).ok_or_else(|| {
        let last = board().asked_of_model.last().cloned().unwrap_or_default();
        let last: String = last.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
        format!("the agent asked no model anything with \"{needle}\" within {timeout:?}; it last asked: …{last}")
    })
}

/// Keeps what the agent asked a model: `system` its instructions, `tools`
/// the names of its functions, `news` the conversation's last turn. The
/// question's number among those asked, and whether it waits for a
/// script (one a stand-in `holds` does, where a script plays the model).
fn keep(system: &str, tools: &[&str], news: &[Value], holds: bool) -> (usize, bool) {
    let kept = board().keep(system, tools, news, holds);
    CHANGED.notify_all();
    kept
}

/// The agent asks for a turn after the first `after` (an agent that has
/// just started says no number, and is given what none before it took):
/// the turn's number and the turn, or after a while the number of the
/// last one alone.
fn turn(after: Option<usize>) -> Answer {
    let from = board().asks(after);
    CHANGED.notify_all();
    let turn = wait_for(TURN_WAIT, |board| board.given(from));
    board().asked = Some(Instant::now());
    let text = turn.unwrap_or_else(|| from.to_string());
    Answer { status: 200, kind: "text/plain; charset=utf-8", parts: vec![(Duration::ZERO, text)] }
}

/// Leaves the agent's question `number` waiting on `stream` until a
/// script has the model act: what it has it do, or nothing if the agent
/// went away or asked again. The answer's head is sent at once (`begun`).
fn held(number: usize, stream: &mut TcpStream, begun: &mut bool) -> Option<String> {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\
                Connection: close\r\n\r\n";
    let mut pinged = Instant::now();
    let acted = if stream.write_all(head.as_bytes()).is_ok() && stream.set_nonblocking(true).is_ok() {
        *begun = true;
        loop {
            // The agent sends nothing more: a read ends once it has gone.
            match stream.read(&mut [0u8; 64]) {
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Ok(read) if read > 0 => {}
                _ => break None,
            }
            let mut board = board();
            // It asked again: this question is not the one it waits for.
            if board.waiting != Some(number) {
                return None;
            }
            if board.act.as_ref().is_some_and(|(of, _)| *of == number) {
                board.waiting = None;
                let words = board.act.take().map(|(_, words)| words);
                drop(board);
                CHANGED.notify_all();
                break words;
            }
            drop(CHANGED.wait_timeout(board, LOOK));
            if pinged.elapsed() >= PING {
                pinged = Instant::now();
                let ping = event(&json!({ "type": "ping" }));
                match write!(stream, "{:x}\r\n{ping}\r\n", ping.len()) {
                    Err(e) if e.kind() != std::io::ErrorKind::WouldBlock => break None,
                    _ => {}
                }
            }
        }
    } else {
        None
    };
    if acted.is_some() && stream.set_nonblocking(false).is_ok() {
        return acted;
    }
    let mut board = board();
    if board.waiting == Some(number) {
        board.waiting = None;
    }
    drop(board);
    CHANGED.notify_all();
    None
}

/// What a stand-in answers: a status, the kind of its body, and the body
/// in parts, each after a wait.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub kind: &'static str,
    pub parts: Vec<(Duration, String)>,
}

impl Answer {
    /// A refusal, as both services word one.
    fn refusal(status: u16, kind: &str, message: &str) -> Answer {
        let body = json!({ "type": "error", "error": { "type": kind, "message": message } });
        Answer { status, kind: "application/json", parts: vec![(Duration::ZERO, body.to_string())] }
    }

    fn json(body: &Value) -> Answer {
        Answer { status: 200, kind: "application/json", parts: vec![(Duration::ZERO, body.to_string())] }
    }

    /// The whole body, for a test.
    #[cfg(test)]
    fn text(&self) -> String {
        self.parts.iter().map(|(_, part)| part.as_str()).collect()
    }
}

/// The value of header `name` in a request's head.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then_some(value.trim())
    })
}

/// Answers the request whose head (and perhaps some of its body) is in
/// `read`, on `stream`.
pub fn answer(read: &[u8], stream: &mut TcpStream) {
    let Some(end) = read.windows(4).position(|w| w == b"\r\n\r\n") else { return };
    let head = String::from_utf8_lossy(&read[..end]).into_owned();
    let mut body = read[end + 4..].to_vec();
    let length = header(&head, "content-length").and_then(|l| l.parse::<usize>().ok()).unwrap_or(0);
    if length > REQUEST_BYTES {
        return;
    }
    let mut buf = [0u8; 8192];
    while body.len() < length {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => body.extend_from_slice(&buf[..n]),
        }
    }
    // Where a script plays the model, the answer begins before the
    // script says what it is.
    let mut begun = false;
    let Some(answer) = route(&head, &body, &mut |number| held(number, stream, &mut begun)) else { return };
    let reason = if answer.status == 200 { "OK" } else { "Refused" };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        answer.status, answer.kind
    );
    if !begun && stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    for (wait, part) in &answer.parts {
        std::thread::sleep(*wait);
        // Whoever asked may have stopped listening: the answer ends there.
        if write!(stream, "{:x}\r\n{part}\r\n", part.len()).and_then(|()| stream.flush()).is_err() {
            return;
        }
    }
    let _ = stream.write_all(b"0\r\n\r\n");
}

/// What a stand-in answers to a request, where no script plays the
/// model.
#[cfg(test)]
pub fn respond(head: &str, body: &[u8]) -> Answer {
    route(head, body, &mut |_| None)
        .unwrap_or_else(|| Answer::refusal(503, "overloaded_error", "nobody waits for the script that plays the model"))
}

/// What a stand-in answers to a request: where a script plays the model,
/// `hold` leaves the question (by its number) waiting until the script
/// has the model act, and nothing is answered if it gives nothing.
fn route(head: &str, body: &[u8], hold: &mut dyn FnMut(usize) -> Option<String>) -> Option<Answer> {
    let mut line = head.lines().next().unwrap_or_default().split(' ');
    let (method, path) = (line.next().unwrap_or_default(), line.next().unwrap_or_default());
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    Some(match (method, path) {
        ("POST", "/v1/messages") => return anthropic(head, body, hold),
        ("POST", "/v1/chat/completions") => openai(head, body),
        ("GET", "/v1/models") => models(head),
        ("GET", "/v1/turns") => turn(query.split('&').find_map(|part| part.strip_prefix("after=")?.parse().ok())),
        _ => Answer::refusal(404, "not_found_error", "there is nothing at this address"),
    })
}

fn models(head: &str) -> Answer {
    if let Some(key) = header(head, "x-api-key") {
        if key != KEY {
            return Answer::refusal(401, "authentication_error", "invalid x-api-key");
        }
        return Answer::json(&json!({ "data": [
            { "type": "model", "id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5" },
            { "type": "model", "id": "claude-sonnet-5-5", "display_name": "Claude Sonnet 5.5" },
            { "type": "model", "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5" },
        ], "has_more": false }));
    }
    if header(head, "authorization") != Some("Bearer test") {
        return Answer::refusal(401, "invalid_request_error", "Incorrect API key provided");
    }
    Answer::json(&json!({ "object": "list", "data": [
        { "id": "gpt-5-mini", "object": "model" }, { "id": "whisper-1", "object": "model" },
        { "id": "gpt-4.1-mini", "object": "model" }, { "id": "text-embedding-3-small", "object": "model" },
    ] }))
}

/// What the stand-ins do with what the user wrote last.
#[derive(Debug, PartialEq)]
enum Rule {
    /// A call of this function, with these arguments as written.
    /// Calls of functions in one answer, each with its arguments as
    /// written.
    Call(Vec<(String, String)>),
    /// These words; a word a second if `slowly`.
    Say {
        words: String,
        slowly: bool,
    },
    Refuse,
    /// These words, and then no room for more.
    Cut(String),
    Status(u16),
}

/// The rule for a turn: `text` is what the user's last turn reads,
/// `result` what came of a call if that is what the turn ends with, and
/// whether the function was not run.
fn rule(text: &str, result: Option<(&str, bool)>, tools: bool, messages: usize, model: &str) -> Rule {
    let (moment, said) = words(text);
    if let Some((content, failed)) = result {
        let how = if failed { "The tool failed" } else { "The tool said" };
        return Rule::Say { words: format!("{how}: {content}"), slowly: false };
    }
    if let (true, Some(calls)) = (tools, said.strip_prefix("call ")) {
        // One call to a line: all of them in one answer.
        let call = |call: &str| {
            let (name, arguments) = call.split_once(' ').unwrap_or((call, "{}"));
            (name.to_string(), arguments.to_string())
        };
        return Rule::Call(calls.split("\ncall ").map(call).collect());
    }
    if said.starts_with("refuse") {
        return Rule::Refuse;
    }
    if said.starts_with("long") {
        return Rule::Cut(String::from("This answer goes on and"));
    }
    if let Some(status) = said.strip_prefix("status ").and_then(|s| s.split(' ').next()?.parse().ok()) {
        return Rule::Status(status);
    }
    // Sentences of a little over two seconds, as the stand-in for the voice
    // says them, with the pause after each.
    if let Some(secs) = said.strip_prefix("speak ").and_then(|s| s.split(' ').next()?.parse::<usize>().ok()) {
        let sentence = format!("{}.", ["abcd"; 4].join(" "));
        let sentences: Vec<&str> = std::iter::repeat_n(sentence.as_str(), secs.clamp(2, 60) / 2).collect();
        return Rule::Say { words: sentences.join(" "), slowly: false };
    }
    let moment = moment.map(|moment| format!("; it was {moment}")).unwrap_or_default();
    Rule::Say {
        words: format!("You said: {said} [{messages} messages; {model}{moment}]"),
        slowly: said.starts_with("slowly"),
    }
}

/// What a script has the model do: `say WORDS`, `write WORDS` (the same,
/// a word a second), `nothing` (the model ends its turn without a word),
/// or what a rule has it do (`call`, `speak`, `refuse`, `long`).
fn played(words: &str, model: &str) -> Rule {
    if words == "nothing" {
        return Rule::Say { words: String::new(), slowly: false };
    }
    if let Some(written) = words.strip_prefix("write ") {
        return Rule::Say { words: written.to_string(), slowly: true };
    }
    match words.strip_prefix("say ") {
        Some(said) => Rule::Say { words: said.to_string(), slowly: false },
        None => rule(words, None, true, 0, model),
    }
}

/// The computer's lines before what the user wrote (`[the time. what is on
/// the screen]`, and any after it), as one, if there are any, and what they
/// wrote.
fn words(text: &str) -> (Option<String>, &str) {
    let (mut lines, mut text) = (Vec::new(), text);
    while let Some((line, rest)) = text.split_once('\n') {
        let Some(inner) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) else { break };
        lines.push(inner);
        text = rest;
    }
    ((!lines.is_empty()).then(|| lines.join(" ")), text)
}

/// A status in place of an answer, as a service words it.
fn status(status: u16) -> Answer {
    let (kind, message) = match status {
        401 => ("authentication_error", "invalid x-api-key"),
        404 => ("not_found_error", "model: the stand-in has no such model"),
        429 => ("rate_limit_error", "This request would exceed your rate limit."),
        400 => ("invalid_request_error", "Your credit balance is too low to access the API."),
        _ => ("overloaded_error", "Overloaded"),
    };
    Answer::refusal(status, kind, message)
}

/// The words of an answer in the pieces they are sent in, each with the
/// wait before it.
fn pieces(words: &str, slowly: bool) -> Vec<(Duration, String)> {
    let wait = if slowly { Duration::from_secs(1) } else { Duration::ZERO };
    words.split_inclusive(' ').map(|word| (wait, word.to_string())).collect()
}

/// Hashes text (FNV-1a).
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// A turn without what a model thought in it: thoughts given back are
/// not part of what later thoughts are bound to, so that all of them may
/// be left out.
fn without_thoughts(message: &Value) -> Value {
    let mut message = message.clone();
    if let Some(blocks) = message.get_mut("content").and_then(Value::as_array_mut) {
        blocks.retain(|b| !matches!(b["type"].as_str(), Some("thinking" | "redacted_thinking")));
    }
    message
}

/// The instructions of a request to Anthropic: text, or blocks of it (one
/// of which may be marked to be kept), as the service takes either.
fn instructions(request: &Value) -> String {
    match &request["system"] {
        Value::Array(blocks) => blocks.iter().filter_map(|b| b["text"].as_str()).collect(),
        text => text.as_str().unwrap_or_default().to_string(),
    }
}

/// The signature of a thought thought after `before`, with these
/// instructions and functions: what the conversation was then.
fn bound(request: &Value, before: &[Value]) -> String {
    let mut names: Vec<&str> =
        request["tools"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
    names.sort_unstable();
    let turns: Vec<Value> = before.iter().map(without_thoughts).collect();
    let conversation = json!({ "system": instructions(request), "tools": names, "messages": turns });
    format!("stand-in-{:016x}", hash(&conversation.to_string()))
}

/// What is wrong with a request to Anthropic's stand-in, in the service's
/// words, if anything.
/// A picture as a service takes one: base64 of a file that reads as the
/// `kind` of picture it is said to be. Its size in pixels, or what is
/// wrong with it. (The stand-ins read JPEG and PNG, of the kinds the
/// services take: the agent sends the first.)
fn pictured(kind: &str, data: &str) -> Result<(u32, u32), String> {
    let format = match kind {
        "image/jpeg" => image::Format::Jpeg,
        "image/png" => image::Format::Png,
        other => return Err(format!("'{other}' is not a kind of picture the stand-in takes")),
    };
    let file = Base64::decode_vec(data).map_err(|_| String::from("invalid base64 data"))?;
    match image::read_info(&file) {
        Ok(info) if info.format == format => Ok((info.width, info.height)),
        _ => Err(format!("the data is not a valid {kind} picture")),
    }
}

/// The pictures among `parts` (blocks of Anthropic's, or parts of a turn
/// of OpenAI's), each by the words before it and its size:
/// `\n[shown: NAME WIDTHxHEIGHT; …]`, or nothing where there is none.
fn shown(parts: &[Value]) -> String {
    let (mut name, mut pictures) = ("", Vec::new());
    for part in parts {
        let url = part["image_url"]["url"].as_str().and_then(|u| u.strip_prefix("data:")?.split_once(";base64,"));
        let source = &part["source"];
        let file = url.or_else(|| Some((source["media_type"].as_str()?, source["data"].as_str()?)));
        match (part["text"].as_str(), file) {
            (Some(text), _) => name = text.trim_end_matches(':'),
            (None, Some((kind, data))) => {
                let size = pictured(kind, data).map_or_else(|why| why, |(w, h)| format!("{w}x{h}"));
                pictures.push(format!("{name} {size}"));
            }
            (None, None) => {}
        }
    }
    if pictures.is_empty() { String::new() } else { format!("\n[shown: {}]", pictures.join("; ")) }
}

/// What came of a call, as the agent told a model: its words, and the
/// pictures it showed ([`shown`]), where it is given as blocks.
fn told(content: &Value) -> Option<String> {
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => {
            let words = blocks.first().and_then(|b| b["text"].as_str()).unwrap_or_default();
            Some(format!("{words}{}", shown(blocks.get(1..).unwrap_or_default())))
        }
        _ => None,
    }
}

/// What is wrong with what a `tool_result` holds, if anything: it is
/// text, or blocks of text and pictures.
fn result_flaw(content: &Value) -> Option<String> {
    let blocks = match content {
        Value::Null | Value::String(_) => return None,
        Value::Array(blocks) => blocks,
        _ => return Some(String::from(": Input should be a valid string or a list of blocks")),
    };
    for (at, block) in blocks.iter().enumerate() {
        match block["type"].as_str().unwrap_or_default() {
            "text" if block["text"].as_str().is_some_and(|t| !t.trim().is_empty()) => {}
            "text" => return Some(format!(".{at}: text content blocks must be non-empty")),
            "image" if block["source"]["type"] == "base64" => {
                let (kind, data) = (&block["source"]["media_type"], &block["source"]["data"]);
                if let Err(why) = pictured(kind.as_str().unwrap_or_default(), data.as_str().unwrap_or_default()) {
                    return Some(format!(".{at}.image.source.base64: {why}"));
                }
            }
            "image" => return Some(format!(".{at}.image.source: the stand-in takes a picture as base64")),
            kind => return Some(format!(".{at}: a block of type `{kind}` does not belong in a `tool_result`")),
        }
    }
    None
}

fn anthropic_flaw(head: &str, request: &Value) -> Option<String> {
    let wrong = |what: &str| Some(what.to_string());
    if header(head, "anthropic-version") != Some(VERSION) {
        return wrong("anthropic-version: the stand-in speaks 2026-10-21");
    }
    if request["model"].as_str().is_none_or(str::is_empty) || !request["max_tokens"].is_u64() {
        return wrong("model and max_tokens: required");
    }
    // Without room for an answer it only reads, and that is no stream.
    let ahead = request["max_tokens"] == 0;
    if ahead && request["stream"] == true {
        return wrong("stream: not permitted when max_tokens is 0");
    }
    if !ahead && request["stream"] != true {
        return wrong("stream: the stand-in answers as a stream");
    }
    for sampling in ["temperature", "top_p", "top_k"] {
        if request.get(sampling).is_some() {
            return Some(format!("{sampling}: Extra inputs are not permitted"));
        }
    }
    if request.get("fallbacks").is_some() && header(head, "anthropic-beta").is_none() {
        return wrong("fallbacks: Extra inputs are not permitted");
    }
    // The instructions are text, or blocks of it, any of them marked to be
    // kept.
    let text = |b: &Value| {
        b["type"] == "text"
            && b["text"].as_str().is_some_and(|t| !t.trim().is_empty())
            && b.get("cache_control").is_none_or(|kept| kept["type"] == "ephemeral")
    };
    let sound = |s: &Value| s.is_string() || s.as_array().is_some_and(|blocks| blocks.iter().all(text));
    if request.get("system").is_some_and(|s| !sound(s)) {
        return wrong("system: text content blocks must be non-empty");
    }
    for tool in request["tools"].as_array().into_iter().flatten() {
        if tool["name"].as_str().is_none() || !tool["input_schema"].is_object() {
            return wrong("tools: each needs a name and an input_schema");
        }
    }
    let Some(messages) = request["messages"].as_array().filter(|m| !m.is_empty()) else {
        return wrong("messages: at least one message is required");
    };
    let mut called: Vec<&str> = Vec::new();
    for (at, message) in messages.iter().enumerate() {
        let role = if at % 2 == 0 { "user" } else { "assistant" };
        if message["role"] != role {
            return Some(format!("messages.{at}: roles must alternate between \"user\" and \"assistant\""));
        }
        let Some(blocks) = message["content"].as_array().filter(|b| !b.is_empty()) else {
            return Some(format!("messages.{at}: content must be blocks, and at least one"));
        };
        // What came of the calls of the turn before leads this one.
        let results: Vec<&str> = blocks
            .iter()
            .take_while(|b| b["type"] == "tool_result")
            .filter_map(|b| b["tool_use_id"].as_str())
            .collect();
        if called.iter().any(|id| !results.contains(id)) || results.iter().any(|id| !called.contains(id)) {
            return Some(format!(
                "messages.{at}: `tool_use` ids were found without `tool_result` blocks immediately after"
            ));
        }
        called.clear();
        for (index, block) in blocks.iter().enumerate() {
            let place = format!("messages.{at}.content.{index}");
            match (role, block["type"].as_str().unwrap_or_default()) {
                (_, "text") if block["text"].as_str().is_some_and(|t| !t.trim().is_empty()) => {}
                (_, "text") => return Some(format!("{place}: text content blocks must be non-empty")),
                ("user", "tool_result") if index < results.len() => {
                    if let Some(flaw) = result_flaw(&block["content"]) {
                        return Some(format!("{place}.content{flaw}"));
                    }
                }
                ("assistant", "tool_use") => match (block["id"].as_str(), block["name"].as_str()) {
                    (Some(id), Some(_)) if block["input"].is_object() => called.push(id),
                    _ => return Some(format!("{place}: a `tool_use` block needs an id, a name and an input")),
                },
                ("assistant", "thinking") => {
                    if block["signature"] != bound(request, &messages[..at]).as_str() {
                        return Some(format!(
                            "{place}: Invalid `signature` in `thinking` block. The block is bound to a different \
                             conversation. Remove the block."
                        ));
                    }
                }
                ("assistant", "redacted_thinking" | "fallback") => {}
                (_, kind) => return Some(format!("{place}: a block of type `{kind}` does not belong here")),
            }
        }
    }
    if messages.len() % 2 == 0 {
        return wrong("messages: the conversation must end with a turn of the user's");
    }
    None
}

/// One event of Anthropic's, as it is sent.
fn event(data: &Value) -> String {
    format!("event: {}\ndata: {data}\n\n", data["type"].as_str().unwrap_or_default())
}

fn anthropic(head: &str, body: &[u8], hold: &mut dyn FnMut(usize) -> Option<String>) -> Option<Answer> {
    if header(head, "x-api-key") != Some(KEY) {
        return Some(Answer::refusal(401, "authentication_error", "invalid x-api-key"));
    }
    let Ok(request) = serde_json::from_slice::<Value>(body) else {
        return Some(Answer::refusal(400, "invalid_request_error", "the request is not JSON"));
    };
    if let Some(flaw) = anthropic_flaw(head, &request) {
        return Some(Answer::refusal(400, "invalid_request_error", &flaw));
    }
    // What is read ahead is no turn of a conversation: no script plays it.
    if request["max_tokens"] == 0 {
        let usage = json!({ "input_tokens": 1, "output_tokens": 0, "cache_creation_input_tokens": body.len() / 4 });
        return Some(Answer::json(&json!({ "id": "msg_stand_in", "type": "message", "role": "assistant",
            "model": request["model"], "content": [], "stop_reason": "max_tokens", "usage": usage })));
    }
    let messages = request["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let last = messages.last().and_then(|m| m["content"].as_array()).map_or(&[][..], Vec::as_slice);
    let text = last.iter().rev().find_map(|b| b["text"].as_str()).unwrap_or_default();
    let said = words(text).1;
    let result = last
        .last()
        .filter(|b| b["type"] == "tool_result")
        .map(|b| (told(&b["content"]).unwrap_or_default(), b["is_error"] == true));
    let result = result.as_ref().map(|(told, failed)| (told.as_str(), *failed));
    let thoughts = messages.iter().flat_map(|m| m["content"].as_array().into_iter().flatten());
    if said.starts_with("mistrust") && thoughts.filter(|b| b["type"] == "thinking").count() > 0 {
        let flaw = "messages.1.content.0: Invalid `signature` in `thinking` block. The block is bound to a \
                    different conversation. Remove the block.";
        return Some(Answer::refusal(400, "invalid_request_error", flaw));
    }
    let model = request["model"].as_str().unwrap_or_default();
    let tools = request["tools"].as_array().is_some_and(|t| !t.is_empty());
    let names: Vec<&str> =
        request["tools"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
    let (number, waits) = keep(&instructions(&request), &names, last, true);
    // A script's model does what the script has it do, when it does.
    let acted = if waits { Some(hold(number)?) } else { None };
    let rule = match &acted {
        Some(words) => played(words, model),
        None => rule(text, result, tools, messages.len(), model),
    };
    Some(anthropic_answer(&request, body.len(), &rule, acted.is_some()))
}

/// The answer of Anthropic's stand-in to `request`, of `size` bytes,
/// that `rule` has it give: `played` by a script, or its own.
fn anthropic_answer(request: &Value, size: usize, rule: &Rule, played: bool) -> Answer {
    if let Rule::Status(code) = rule {
        return status(*code);
    }
    let messages = request["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let model = request["model"].as_str().unwrap_or_default();
    let now = |data: Value| (Duration::ZERO, event(&data));
    let usage = json!({ "input_tokens": size / 4, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0 });
    let mut parts = vec![now(json!({ "type": "message_start", "message": {
        "id": "msg_stand_in", "type": "message", "role": "assistant", "model": model, "content": [], "usage": usage } }))];
    // Every answer begins with a thought, of which only its signature
    // comes: bound to the conversation as it was sent.
    parts.push(now(json!({ "type": "content_block_start", "index": 0,
        "content_block": { "type": "thinking", "thinking": "", "signature": "" } })));
    parts.push(now(json!({ "type": "content_block_delta", "index": 0,
        "delta": { "type": "signature_delta", "signature": bound(request, messages) } })));
    parts.push(now(json!({ "type": "content_block_stop", "index": 0 })));
    parts.push(now(json!({ "type": "ping" })));
    let text = |parts: &mut Vec<(Duration, String)>, words: &str, slowly: bool| {
        if words.is_empty() {
            return;
        }
        parts.push(now(
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } }),
        ));
        for (wait, piece) in pieces(words, slowly) {
            let delta =
                json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": piece } });
            parts.push((wait, event(&delta)));
        }
        parts.push(now(json!({ "type": "content_block_stop", "index": 1 })));
    };
    let reason = match rule {
        Rule::Say { words, slowly } => {
            text(&mut parts, words, *slowly);
            "end_turn"
        }
        Rule::Cut(words) => {
            text(&mut parts, words, false);
            "max_tokens"
        }
        Rule::Refuse => "refusal",
        Rule::Call(calls) => {
            // A script's model calls without a word.
            let first = if played { 1 } else { 2 };
            if first == 2 {
                text(&mut parts, "One moment.", false);
            }
            for (index, (name, arguments)) in (first..).zip(calls) {
                let id = format!("toolu_stand_in_{}", CALLS.fetch_add(1, Ordering::Relaxed));
                parts.push(now(json!({ "type": "content_block_start", "index": index,
                    "content_block": { "type": "tool_use", "id": id, "name": name, "input": {} } })));
                // The arguments as they were written, in two pieces.
                let half = (0..=arguments.len() / 2).rev().find(|at| arguments.is_char_boundary(*at)).unwrap_or(0);
                for piece in [&arguments[..half], &arguments[half..]] {
                    parts.push(now(json!({ "type": "content_block_delta", "index": index,
                        "delta": { "type": "input_json_delta", "partial_json": piece } })));
                }
                parts.push(now(json!({ "type": "content_block_stop", "index": index })));
            }
            "tool_use"
        }
        Rule::Status(_) => "end_turn",
    };
    parts.push(now(
        json!({ "type": "message_delta", "delta": { "stop_reason": reason }, "usage": { "output_tokens": 9 } }),
    ));
    parts.push(now(json!({ "type": "message_stop" })));
    Answer { status: 200, kind: "text/event-stream", parts }
}

/// What is wrong with a request to OpenAI's stand-in, if anything.
fn openai_flaw(request: &Value) -> Option<String> {
    let wrong = |what: &str| Some(what.to_string());
    if request["model"].as_str().is_none_or(str::is_empty) {
        return wrong("you must provide a model parameter");
    }
    if request["stream"] != true {
        return wrong("stream: the stand-in answers as a stream");
    }
    for sampling in ["temperature", "top_p", "max_tokens"] {
        if request.get(sampling).is_some() {
            return Some(format!("Unsupported parameter: '{sampling}'"));
        }
    }
    let Some(messages) = request["messages"].as_array().filter(|m| !m.is_empty()) else {
        return wrong("'messages' must contain at least one message");
    };
    let mut called: Vec<&str> = Vec::new();
    for (at, message) in messages.iter().enumerate() {
        let role = message["role"].as_str().unwrap_or_default();
        let known: &[&str] = match role {
            "system" | "user" => &["role", "content"],
            "assistant" => &["role", "content", "tool_calls"],
            "tool" => &["role", "content", "tool_call_id"],
            _ => return Some(format!("messages[{at}].role: '{role}' is not one of the roles")),
        };
        if let Some(extra) = message.as_object().and_then(|m| m.keys().find(|k| !known.contains(&k.as_str()))) {
            return Some(format!("Unrecognized request argument supplied: messages[{at}].{extra}"));
        }
        // A turn of the user's may be parts: text and pictures.
        let parts = message["content"].as_array().filter(|_| role == "user");
        for (index, part) in parts.into_iter().flatten().enumerate() {
            let place = format!("messages[{at}].content[{index}]");
            let url = part["image_url"]["url"].as_str().unwrap_or_default();
            match part["type"].as_str().unwrap_or_default() {
                "text" if part["text"].is_string() => {}
                "image_url" => match url.strip_prefix("data:").and_then(|u| u.split_once(";base64,")) {
                    Some((kind, data)) => {
                        if let Err(why) = pictured(kind, data) {
                            return Some(format!("{place}.image_url: {why}"));
                        }
                    }
                    None => return Some(format!("{place}.image_url: the stand-in takes a picture as a data URL")),
                },
                kind => {
                    return Some(format!(
                        "{place}: Invalid value: '{kind}'. Supported values are: 'text' and 'image_url'."
                    ));
                }
            }
        }
        match role {
            "tool" => {
                let id = message["tool_call_id"].as_str().unwrap_or_default();
                let Some(found) = called.iter().position(|c| *c == id) else {
                    return Some(format!(
                        "messages[{at}]: messages with role 'tool' must be a response to a preceding message with \
                         'tool_calls'"
                    ));
                };
                called.remove(found);
            }
            _ if !called.is_empty() => {
                return Some(format!(
                    "messages[{at}]: an assistant message with 'tool_calls' must be followed by tool messages \
                     responding to each 'tool_call_id'"
                ));
            }
            "assistant" => {
                called.extend(message["tool_calls"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()))
            }
            _ => {}
        }
    }
    None
}

fn openai(head: &str, body: &[u8]) -> Answer {
    if header(head, "authorization") != Some("Bearer test") {
        return Answer::refusal(401, "invalid_request_error", "Incorrect API key provided");
    }
    let Ok(request) = serde_json::from_slice::<Value>(body) else {
        return Answer::refusal(400, "invalid_request_error", "the request is not JSON");
    };
    if let Some(flaw) = openai_flaw(&request) {
        return Answer::refusal(400, "invalid_request_error", &flaw);
    }
    let messages = request["messages"].as_array().map_or(&[][..], Vec::as_slice);
    // The pictures the calls of a turn showed follow what came of them,
    // as a turn of the user's in parts: a conversation that ends so ends
    // with what came of a call.
    let (last, pictures) = match messages {
        [.., result, parts] if result["role"] == "tool" && parts["role"] == "user" && parts["content"].is_array() => {
            (result, shown(parts["content"].as_array().map_or(&[][..], Vec::as_slice)))
        }
        _ => (messages.last().unwrap_or(&Value::Null), String::new()),
    };
    let text = format!("{}{pictures}", last["content"].as_str().unwrap_or_default());
    let text = text.as_str();
    let result = (last["role"] == "tool").then(|| (text, text.contains("INVALID_JSON")));
    let model = request["model"].as_str().unwrap_or_default();
    let tools = request["tools"].as_array().is_some_and(|t| !t.is_empty());
    let names: Vec<&str> =
        request["tools"].as_array().into_iter().flatten().filter_map(|t| t["function"]["name"].as_str()).collect();
    let system = messages.first().filter(|m| m["role"] == "system").and_then(|m| m["content"].as_str());
    keep(system.unwrap_or_default(), &names, std::slice::from_ref(last), false);
    let rule = rule(text, result, tools, messages.len(), model);
    if let Rule::Status(code) = rule {
        return status(code);
    }
    let piece = |delta: Value, finish: Value| {
        let chunk = json!({ "id": "chatcmpl-stand-in", "object": "chat.completion.chunk", "model": model,
            "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] });
        format!("data: {chunk}\n\n")
    };
    let mut parts = vec![(Duration::ZERO, piece(json!({ "role": "assistant", "content": "" }), Value::Null))];
    let finish = match &rule {
        Rule::Say { words, slowly } => {
            parts.extend(
                pieces(words, *slowly).into_iter().map(|(w, p)| (w, piece(json!({ "content": p }), Value::Null))),
            );
            "stop"
        }
        Rule::Cut(words) => {
            parts.push((Duration::ZERO, piece(json!({ "content": words }), Value::Null)));
            "length"
        }
        Rule::Refuse => "content_filter",
        Rule::Call(calls) => {
            for (index, (name, arguments)) in calls.iter().enumerate() {
                let id = format!("call_stand_in_{}", CALLS.fetch_add(1, Ordering::Relaxed));
                let first = json!({ "tool_calls": [{ "index": index, "id": id, "type": "function",
                    "function": { "name": name, "arguments": "" } }] });
                parts.push((Duration::ZERO, piece(first, Value::Null)));
                let half = (0..=arguments.len() / 2).rev().find(|at| arguments.is_char_boundary(*at)).unwrap_or(0);
                for written in [&arguments[..half], &arguments[half..]] {
                    let more = json!({ "tool_calls": [{ "index": index, "function": { "arguments": written } }] });
                    parts.push((Duration::ZERO, piece(more, Value::Null)));
                }
            }
            "tool_calls"
        }
        Rule::Status(_) => "stop",
    };
    parts.push((Duration::ZERO, piece(json!({}), json!(finish))));
    let usage = json!({ "id": "chatcmpl-stand-in", "object": "chat.completion.chunk", "model": model, "choices": [],
        "usage": { "prompt_tokens": body.len() / 4, "completion_tokens": 9, "prompt_tokens_details": { "cached_tokens": 0 } } });
    parts.push((Duration::ZERO, format!("data: {usage}\n\n")));
    parts.push((Duration::ZERO, String::from("data: [DONE]\n\n")));
    Answer { status: 200, kind: "text/event-stream", parts }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANTHROPIC: &str = "POST /v1/messages HTTP/1.1\r\nx-api-key: test\r\nanthropic-version: 2026-10-21";
    const OPENAI: &str = "POST /v1/chat/completions HTTP/1.1\r\nAuthorization: Bearer test";

    fn tools() -> Value {
        json!([{ "name": "get_status", "description": "d", "input_schema": { "type": "object" } }])
    }

    fn asked(messages: Value) -> Value {
        json!({ "model": "claude-haiku-5-5", "max_tokens": 16000, "stream": true,
            "system": [{ "type": "text", "text": "Be brief.", "cache_control": { "type": "ephemeral" } }],
            "tools": tools(), "messages": messages })
    }

    /// The events of an answer, as values.
    fn events(answer: &Answer) -> Vec<Value> {
        assert_eq!((answer.status, answer.kind), (200, "text/event-stream"), "{}", answer.text());
        let text = answer.text();
        text.split("\n\n")
            .filter_map(|event| event.lines().find_map(|line| line.strip_prefix("data: ")))
            .filter_map(|data| serde_json::from_str(data).ok())
            .collect()
    }

    fn user(text: &str) -> Value {
        json!({ "role": "user", "content": [{ "type": "text", "text": text }] })
    }

    /// The signature of the thought an answer begins with.
    fn signature(answer: &Answer) -> String {
        let events = events(answer);
        let delta = events.iter().find(|e| e["delta"]["type"] == "signature_delta").unwrap();
        delta["delta"]["signature"].as_str().unwrap().to_string()
    }

    #[test]
    fn the_board_keeps_what_the_agent_asks_and_each_outcome_once() {
        let mut board = Board::new();
        let outcome = |id: &str, content: &str| json!({ "type": "tool_result", "tool_use_id": id, "content": content });
        let said = json!({ "type": "text", "text": "Open the editor." });
        // No script plays the model: nothing waits.
        assert_eq!(board.keep("Be brief.", &["open_app", "files"], std::slice::from_ref(&said), true), (1, false));
        assert_eq!(board.asked_of_model[0], "Be brief.\n[functions: open_app files]\nOpen the editor.\n");
        assert_eq!((board.waiting, board.rounds), (None, 0));
        // One does: what a stand-in holds waits, and what came of a call
        // is kept once, however often the conversation is sent.
        board.played = true;
        assert_eq!(board.keep("Be brief.", &[], &[outcome("toolu_1", "opened")], true), (2, true));
        assert_eq!((board.waiting, board.rounds), (Some(2), 1));
        assert_eq!(board.keep("Be brief.", &[], &[outcome("toolu_1", "opened")], true), (3, true));
        assert_eq!(board.keep("Be brief.", &[], &[outcome("toolu_2", "saved")], true), (4, true));
        assert_eq!(board.results, ["opened", "saved"]);
        assert_eq!(board.rounds, 3);
        assert!(board.asked_of_model[3].ends_with("saved\n"));
        // OpenAI's form of an outcome, which its stand-in does not hold.
        let theirs = json!({ "role": "tool", "tool_call_id": "call_3", "content": "gone" });
        assert_eq!(board.keep("", &[], &[theirs], false), (5, false));
        assert_eq!((board.results.len(), board.waiting), (3, Some(4)));
        // A turn of the user's begins the count of calls anew.
        board.keep("", &[], &[said], true);
        assert_eq!((board.rounds, board.waiting), (0, Some(6)));
    }

    #[test]
    fn the_agent_is_given_each_turn_once_and_one_that_starts_anew_what_none_took() {
        let mut board = Board::new();
        board.turns.push(String::from("says Hello."));
        // An agent that has just started says no number.
        assert_eq!(board.asks(None), 0);
        assert_eq!(board.given(0).as_deref(), Some("1 says Hello."));
        assert!(board.asked.is_some());
        // It took the first: the second, once there is one.
        assert_eq!(board.asks(Some(1)), 1);
        assert_eq!(board.given(1), None);
        board.turns.push(String::from("notice [System] A timer is due."));
        assert_eq!(board.given(1).as_deref(), Some("2 notice [System] A timer is due."));
        // The agent starts again before it took that one: it is given
        // again, and what the agent before it asked waits no longer.
        board.waiting = Some(7);
        assert_eq!(board.asks(None), 1);
        assert_eq!(board.waiting, None);
        // A number below what was taken does not give a turn twice to
        // an agent that starts again later.
        assert_eq!(board.asks(Some(2)), 2);
        assert_eq!(board.asks(Some(1)), 1);
        assert_eq!(board.asks(None), 2);
    }

    #[test]
    fn a_script_has_the_model_call_say_and_end_its_turn() {
        let request = asked(json!([user("[System] A test has the model go on.")]));
        let kinds = |answer: &Answer| -> Vec<String> {
            let starts = events(answer).into_iter().filter(|e| e["type"] == "content_block_start");
            starts.map(|e| e["content_block"]["type"].as_str().unwrap().to_string()).collect()
        };
        let reason = |answer: &Answer| -> String {
            let events = events(answer);
            let delta = events.iter().find(|e| e["type"] == "message_delta").unwrap();
            delta["delta"]["stop_reason"].as_str().unwrap().to_string()
        };
        let model = "claude-haiku-5-5";
        // A call comes without a word before it, its arguments as given.
        let rule = played(r#"call open_app {"app":"editor"}"#, model);
        let answer = anthropic_answer(&request, 400, &rule, true);
        assert_eq!(
            (kinds(&answer), reason(&answer).as_str()),
            (vec!["thinking".into(), "tool_use".into()], "tool_use")
        );
        let events_ = events(&answer);
        let json: String = events_.iter().filter_map(|e| e["delta"]["partial_json"].as_str()).collect();
        assert_eq!(json, r#"{"app":"editor"}"#);
        let call = events_.iter().find(|e| e["content_block"]["type"] == "tool_use").unwrap();
        assert_eq!((call["index"].as_u64(), call["content_block"]["name"].as_str()), (Some(1), Some("open_app")));
        // By its own rule the stand-in says a word first.
        let own = anthropic_answer(&request, 400, &rule, false);
        assert_eq!(kinds(&own), ["thinking", "text", "tool_use"]);
        // Calls on lines of their own come in one answer, in their order.
        let both = played("call open_app {\"app\":\"editor\"}\ncall get_status {}", model);
        let answer = anthropic_answer(&request, 400, &both, true);
        assert_eq!(kinds(&answer), ["thinking", "tool_use", "tool_use"]);
        let called: Vec<(u64, String)> = events(&answer)
            .iter()
            .filter(|e| e["content_block"]["type"] == "tool_use")
            .map(|e| (e["index"].as_u64().unwrap(), e["content_block"]["name"].as_str().unwrap().to_string()))
            .collect();
        assert_eq!(called, [(1, String::from("open_app")), (2, String::from("get_status"))]);
        let written: Vec<String> = [1, 2]
            .iter()
            .map(|index| {
                let of = events(&answer).into_iter().filter(|e| e["index"] == *index);
                of.filter_map(|e| e["delta"]["partial_json"].as_str().map(String::from)).collect()
            })
            .collect();
        assert_eq!(written, [r#"{"app":"editor"}"#, "{}"]);
        // Two calls have two names.
        let again = anthropic_answer(&request, 400, &rule, true);
        let id = |answer: &Answer| {
            let events = events(answer);
            let call = events.iter().find(|e| e["content_block"]["type"] == "tool_use").unwrap();
            call["content_block"]["id"].as_str().unwrap().to_string()
        };
        assert_ne!(id(&answer), id(&again));
        // What it says, as written; and nothing at all.
        let answer = anthropic_answer(&request, 400, &played("say call me Sam. Goodbye.", model), true);
        let text: String = events(&answer).iter().filter_map(|e| e["delta"]["text"].as_str()).collect();
        assert_eq!((text.as_str(), reason(&answer).as_str()), ("call me Sam. Goodbye.", "end_turn"));
        let answer = anthropic_answer(&request, 400, &played("nothing", model), true);
        assert_eq!((kinds(&answer), reason(&answer).as_str()), (vec![String::from("thinking")], "end_turn"));
        // Sentences of two seconds each for the stand-in's voice.
        let answer = anthropic_answer(&request, 400, &played("speak 6", model), true);
        let text: String = events(&answer).iter().filter_map(|e| e["delta"]["text"].as_str()).collect();
        assert_eq!(text, ["abcd abcd abcd abcd."; 3].join(" "));
    }

    #[test]
    fn anthropics_stand_in_answers_by_what_was_written() {
        let request =
            asked(json!([user("[Sunday, 18:02. Open windows: none.]\n[They cut you off there.]\nHello there")]));
        let answer = respond(ANTHROPIC, request.to_string().as_bytes());
        let events = events(&answer);
        assert_eq!(events[0]["type"], "message_start");
        assert_eq!(events.last().unwrap()["type"], "message_stop");
        let said: String = events.iter().filter_map(|e| e["delta"]["text"].as_str()).collect();
        assert_eq!(
            said,
            "You said: Hello there [1 messages; claude-haiku-5-5; it was Sunday, 18:02. Open windows: none. They cut you \
             off there.]"
        );
        assert!(events.iter().any(|e| e["delta"]["stop_reason"] == "end_turn"));
        // A call, its arguments as they were written, in pieces.
        let request = asked(json!([user("call get_status {\"a\": 1, \"b\"")]));
        let events = self::events(&respond(ANTHROPIC, request.to_string().as_bytes()));
        let start = events.iter().find(|e| e["content_block"]["type"] == "tool_use").unwrap();
        assert_eq!(start["content_block"]["name"], "get_status");
        let written: String = events.iter().filter_map(|e| e["delta"]["partial_json"].as_str()).collect();
        assert_eq!(written, "{\"a\": 1, \"b\"");
        assert!(events.iter().any(|e| e["delta"]["stop_reason"] == "tool_use"));
        for (written, reason) in [("refuse this", "refusal"), ("long story", "max_tokens")] {
            let events = self::events(&respond(ANTHROPIC, asked(json!([user(written)])).to_string().as_bytes()));
            assert!(events.iter().any(|e| e["delta"]["stop_reason"] == reason), "{written}");
        }
        let refused = respond(ANTHROPIC, asked(json!([user("status 429 now")])).to_string().as_bytes());
        assert_eq!(refused.status, 429);
        assert!(refused.text().contains("rate_limit_error"));
        // A word a second.
        let slow = respond(ANTHROPIC, asked(json!([user("slowly now")])).to_string().as_bytes());
        assert!(slow.parts.iter().filter(|(wait, _)| *wait == Duration::from_secs(1)).count() >= 4);
    }

    #[test]
    fn a_thought_is_taken_back_in_its_own_conversation_alone() {
        let first = asked(json!([user("Hello")]));
        let thought = signature(&respond(ANTHROPIC, first.to_string().as_bytes()));
        let turn = |signature: &str| {
            json!({ "role": "assistant", "content": [
                { "type": "thinking", "thinking": "", "signature": signature },
                { "type": "text", "text": "You said: Hello" },
            ] })
        };
        // Given back with a turn after it: taken.
        let second = asked(json!([user("Hello"), turn(&thought), user("And again")]));
        assert_eq!(respond(ANTHROPIC, second.to_string().as_bytes()).status, 200);
        // The turn before it changed, or the instructions: refused, in the
        // service's words.
        let edited = asked(json!([user("Hello!"), turn(&thought), user("And again")]));
        let mut other = second.clone();
        other["system"] = json!("Be long.");
        for request in [edited, other] {
            let refused = respond(ANTHROPIC, request.to_string().as_bytes());
            assert_eq!(refused.status, 400);
            assert!(refused.text().contains("Invalid `signature` in `thinking` block"), "{}", refused.text());
        }
        // Without the thought, the changed conversation is taken.
        let mut bare = second.clone();
        bare["messages"][0] = user("Hello!");
        bare["messages"][1]["content"].as_array_mut().unwrap().remove(0);
        assert_eq!(respond(ANTHROPIC, bare.to_string().as_bytes()).status, 200);
        // A later thought is not bound to the earlier ones: all of them
        // may be left out.
        let third = asked(json!([user("Hello"), turn(&thought), user("And again")]));
        let later = signature(&respond(ANTHROPIC, third.to_string().as_bytes()));
        let mut kept = json!([user("Hello"), turn(&thought), user("And again"), turn(&later), user("More")]);
        assert_eq!(respond(ANTHROPIC, asked(kept.clone()).to_string().as_bytes()).status, 200);
        kept[1]["content"].as_array_mut().unwrap().remove(0);
        assert_eq!(respond(ANTHROPIC, asked(kept).to_string().as_bytes()).status, 200);
        // One that mistrusts a conversation refuses the thoughts in it.
        let mistrusted = asked(json!([user("Hello"), turn(&thought), user("mistrust this")]));
        assert_eq!(respond(ANTHROPIC, mistrusted.to_string().as_bytes()).status, 400);
    }

    #[test]
    fn what_is_read_ahead_is_no_turn() {
        let mut ahead = asked(json!([user("warmup")]));
        ahead["max_tokens"] = json!(0);
        assert_eq!(respond(ANTHROPIC, ahead.to_string().as_bytes()).status, 400, "a stream of nothing");
        ahead.as_object_mut().unwrap().remove("stream");
        let answer = respond(ANTHROPIC, ahead.to_string().as_bytes());
        let answered: Value = serde_json::from_str(&answer.text()).unwrap();
        assert_eq!(
            (answer.status, &answered["content"], &answered["stop_reason"]),
            (200, &json!([]), &json!("max_tokens"))
        );
    }

    #[test]
    fn anthropics_stand_in_is_as_strict_as_the_service() {
        let good = asked(json!([user("Hello")]));
        let refused = |head: &str, request: &Value| {
            let answer = respond(head, request.to_string().as_bytes());
            (answer.status, answer.text())
        };
        assert_eq!(refused("POST /v1/messages HTTP/1.1\r\nx-api-key: sk-ant-real", &good).0, 401);
        assert_eq!(refused("POST /v1/messages HTTP/1.1\r\nx-api-key: test", &good).0, 400);
        let with = |name: &str, value: Value| {
            let mut request = good.clone();
            request[name] = value;
            request
        };
        for (request, said) in [
            (with("temperature", json!(1)), "temperature: Extra inputs"),
            (with("stream", json!(false)), "stream"),
            (with("fallbacks", json!("default")), "fallbacks"),
            (with("system", json!([{ "type": "text", "text": "\n" }])), "system: text content blocks"),
            (with("messages", json!([])), "at least one message"),
            (with("messages", json!([user("a"), user("b")])), "roles must alternate"),
            (with("messages", json!([{ "role": "user", "content": "text" }])), "content must be blocks"),
            (with("messages", json!([user(" ")])), "must be non-empty"),
            (
                with(
                    "messages",
                    json!([user("a"), { "role": "assistant", "content": [{ "type": "text", "text": "b" }] }]),
                ),
                "end with a turn of the user's",
            ),
            // What came of a call is to follow the call at once.
            (
                with(
                    "messages",
                    json!([
                        user("a"),
                        { "role": "assistant", "content": [{ "type": "tool_use", "id": "t1", "name": "get_status", "input": {} }] },
                        user("b"),
                    ]),
                ),
                "without `tool_result` blocks immediately after",
            ),
        ] {
            let (status, text) = refused(ANTHROPIC, &request);
            assert_eq!(status, 400, "{said}");
            assert!(text.contains(said), "{said}: {text}");
        }
        // With what came of it first, and words after, it is a turn.
        let answered = with(
            "messages",
            json!([
                user("a"),
                { "role": "assistant", "content": [{ "type": "tool_use", "id": "t1", "name": "get_status", "input": {} }] },
                { "role": "user", "content": [
                    { "type": "tool_result", "tool_use_id": "t1", "content": "fine", "is_error": true },
                    { "type": "text", "text": "And?" },
                ] },
            ]),
        );
        let answer = respond(ANTHROPIC, answered.to_string().as_bytes());
        let said: String = events(&answer).iter().filter_map(|e| e["delta"]["text"].as_str()).collect();
        assert_eq!(said, "You said: And? [3 messages; claude-haiku-5-5]");
        // Asked to have another model answer, with the header that allows it.
        let head = format!("{ANTHROPIC}\r\nanthropic-beta: server-side-fallback-2026-07-01");
        assert_eq!(refused(&head, &with("fallbacks", json!("default"))).0, 200);
        // What came of a call may show pictures: files that read as what
        // they are said to be, which the stand-in tells the size of.
        let showing = |content: Value| {
            with(
                "messages",
                json!([
                    user("a"),
                    { "role": "assistant", "content": [{ "type": "tool_use", "id": "t1", "name": "get_status", "input": {} }] },
                    { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": content }] },
                ]),
            )
        };
        let image = |kind: &str, data: &str| json!({ "type": "image", "source": { "type": "base64", "media_type": kind, "data": data } });
        let text = |text: &str| json!({ "type": "text", "text": text });
        let seen = showing(json!([
            text("two"),
            text("~/a.jpg:"),
            image("image/jpeg", &jpeg(6, 4)),
            text("b:"),
            image("image/jpeg", &jpeg(3, 9))
        ]));
        let answer = respond(ANTHROPIC, seen.to_string().as_bytes());
        let said: String = events(&answer).iter().filter_map(|e| e["delta"]["text"].as_str()).collect();
        assert_eq!(said, "The tool said: two\n[shown: ~/a.jpg 6x4; b 3x9]");
        for (content, said) in [
            (
                json!([text("one"), image("image/jpeg", "not base64!")]),
                "content.1.image.source.base64: invalid base64 data",
            ),
            (json!([text("one"), image("image/png", &jpeg(6, 4))]), "the data is not a valid image/png picture"),
            (json!([text("one"), image("image/tiff", &jpeg(6, 4))]), "not a kind of picture"),
            (
                json!([text("one"), { "type": "image", "source": { "type": "url", "url": "http://x/a.jpg" } }]),
                "as base64",
            ),
            (json!([text(" ")]), "content.0: text content blocks must be non-empty"),
            (json!([{ "type": "tool_use" }]), "does not belong in a `tool_result`"),
            (json!(7), "valid string or a list of blocks"),
        ] {
            let (status, text) = refused(ANTHROPIC, &showing(content));
            assert_eq!(status, 400, "{said}");
            assert!(text.contains(said), "{said}: {text}");
        }
    }

    /// A JPEG file of `width` by `height` pixels, in base64.
    fn jpeg(width: u32, height: u32) -> String {
        let picture = image::Image::filled(width, height, 0xFF40_80C0);
        Base64::encode_string(&image::encode_jpeg(&picture, &image::JpegOptions::default()).unwrap())
    }

    #[test]
    fn openais_stand_in_answers_and_is_strict() {
        let asked = |messages: Value| {
            json!({ "model": "gpt-5-mini", "stream": true, "messages": messages,
                "tools": [{ "type": "function", "function": { "name": "get_status" } }] })
        };
        let system = json!({ "role": "system", "content": "Be brief." });
        let hello = json!({ "role": "user", "content": "[Sunday 20 December 2026, 18:02]\nHello there" });
        let answer = respond(OPENAI, asked(json!([system, hello])).to_string().as_bytes());
        let text = answer.text();
        assert!(text.ends_with("data: [DONE]\n\n"));
        let said: String =
            events(&answer).iter().filter_map(|e| e["choices"][0]["delta"]["content"].as_str()).collect();
        assert_eq!(said, "You said: Hello there [2 messages; gpt-5-mini; it was Sunday 20 December 2026, 18:02]");
        // A call, and what follows what came of it.
        let call = json!({ "role": "user", "content": "call get_status {}" });
        let answer = respond(OPENAI, asked(json!([system, call])).to_string().as_bytes());
        let events = events(&answer);
        let first = events.iter().find(|e| e["choices"][0]["delta"]["tool_calls"][0]["id"].is_string()).unwrap();
        assert_eq!(first["choices"][0]["delta"]["tool_calls"][0]["function"]["name"], "get_status");
        assert!(events.iter().any(|e| e["choices"][0]["finish_reason"] == "tool_calls"));
        assert!(events.iter().any(|e| e["usage"]["completion_tokens"] == 9));
        let turn = json!({ "role": "assistant", "content": "", "tool_calls": [
            { "id": "c1", "type": "function", "function": { "name": "get_status", "arguments": "{}" } }] });
        let result = json!({ "role": "tool", "tool_call_id": "c1", "content": "fine" });
        let answer = respond(OPENAI, asked(json!([system, call, turn, result])).to_string().as_bytes());
        let said: String =
            self::events(&answer).iter().filter_map(|e| e["choices"][0]["delta"]["content"].as_str()).collect();
        assert_eq!(said, "The tool said: fine");
        // The pictures a call showed follow what came of it, in a turn of
        // the user's: the stand-in tells their sizes after the result.
        let url = |kind: &str, data: &str| json!({ "type": "image_url", "image_url": { "url": format!("data:{kind};base64,{data}") } });
        let parts = |parts: Value| json!({ "role": "user", "content": parts });
        let name = json!({ "type": "text", "text": "~/a.jpg:" });
        let pictures =
            parts(json!([{ "type": "text", "text": "[System] The pictures." }, name, url("image/jpeg", &jpeg(8, 5))]));
        let answer = respond(OPENAI, asked(json!([system, call, turn, result, pictures])).to_string().as_bytes());
        let said: String =
            self::events(&answer).iter().filter_map(|e| e["choices"][0]["delta"]["content"].as_str()).collect();
        assert_eq!(said, "The tool said: fine\n[shown: ~/a.jpg 8x5]");
        for (part, said) in [
            (url("image/jpeg", "@@"), "content[0].image_url: invalid base64 data"),
            (url("image/png", &jpeg(8, 5)), "not a valid image/png picture"),
            (json!({ "type": "image_url", "image_url": { "url": "http://x/a.jpg" } }), "as a data URL"),
            (json!({ "type": "input_audio" }), "Supported values are: 'text' and 'image_url'"),
        ] {
            let answer = respond(OPENAI, asked(json!([system, parts(json!([part]))])).to_string().as_bytes());
            assert_eq!(answer.status, 400, "{said}");
            assert!(answer.text().contains(said), "{said}: {}", answer.text());
        }
        // What it refuses.
        let mut marked = turn.clone();
        marked["blocks"] = json!([]);
        for (messages, said) in [
            (json!([system, call, turn, hello]), "must be followed by tool messages"),
            (json!([system, call, result]), "must be a response to a preceding message"),
            (json!([system, call, marked, result]), "Unrecognized request argument supplied: messages[2].blocks"),
            (json!([]), "at least one message"),
        ] {
            let answer = respond(OPENAI, asked(messages).to_string().as_bytes());
            assert_eq!(answer.status, 400, "{said}");
            assert!(answer.text().contains(said), "{said}: {}", answer.text());
        }
        assert_eq!(respond("POST /v1/chat/completions HTTP/1.1\r\nAuthorization: Bearer sk-real", b"{}").status, 401);
    }

    #[test]
    fn the_models_are_listed_in_the_form_of_the_keys_service() {
        let anthropic = respond("GET /v1/models?limit=1000 HTTP/1.1\r\nX-Api-Key: test", b"");
        assert!(anthropic.text().contains("\"display_name\":\"Claude Haiku 5.5\""));
        let openai = respond("GET /v1/models HTTP/1.1\r\nAuthorization: Bearer test", b"");
        assert!(openai.text().contains("\"id\":\"gpt-4.1-mini\""));
        assert_eq!(respond("GET /v1/models HTTP/1.1\r\nx-api-key: other", b"").status, 401);
        assert_eq!(respond("GET /v1/models HTTP/1.1\r\nHost: h", b"").status, 401);
        assert_eq!(respond("GET /v1/other HTTP/1.1\r\nx-api-key: test", b"").status, 404);
    }

    #[test]
    fn the_stand_ins_answer_over_a_connection() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // As the host web server does: the head, and what came with it.
            let (mut read, mut buf) = (Vec::new(), [0u8; 512]);
            while !read.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                read.extend_from_slice(&buf[..n]);
            }
            answer(&read, &mut stream);
        });
        let body = asked(json!([user("Hello")])).to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "{ANTHROPIC}\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
        // The body comes after the head, in pieces.
        for piece in body.as_bytes().chunks(100) {
            stream.write_all(piece).unwrap();
            stream.flush().unwrap();
        }
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        server.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n"), "{response}");
        assert!(response.contains("Transfer-Encoding: chunked"));
        assert!(response.contains("event: message_stop"));
        assert!(response.ends_with("0\r\n\r\n"));
    }
}
