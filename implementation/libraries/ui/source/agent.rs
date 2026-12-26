// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Making an application available to the voice agent.
//!
//! Agent compatibility is part of the application platform: an [`App`]
//! describes what it can do ([`App::agent_info`]), what it shows
//! ([`App::agent_state`]) and runs actions ([`App::agent_invoke`]); [`run`]
//! registers it with the agent service and answers the agent's requests on
//! the main thread, between frames, then redraws. Applications with their
//! own event loop (games) keep a [`Registration`] and call
//! [`Registration::serve`] with their [`AgentServer`] between frames.
//!
//! **In the background.** An application that is not open when the agent
//! needs it starts in the background: its window is headless (see
//! `proto::display`), and the user watches it in the agent's window, a
//! click away from bringing it on the screen. Nothing in the application
//! changes for it: it draws, configures and answers as ever. An action that
//! exists to put something in front of the user (showing a picture,
//! playing a song) says so ([`Action::foreground`]): the application then
//! comes to the front for it.
//!
//! ```ignore
//! impl ui::App for Editor {
//!     fn agent_info(&self) -> Option<AppAgentInfo> {
//!         Some(agent::info("A text editor with tabs.", alloc::vec![
//!             Action::new("open_file", "Opens a text file in a new tab")
//!                 .param("path", "string", "Path of the file", true)
//!                 .build(),
//!         ]))
//!     }
//!     fn agent_invoke(&mut self, action: &str, args: &Value) -> Result<Value, String> {
//!         match action {
//!             "open_file" => { /* ... */ Ok(Value::Null) }
//!             _ => Err("unknown action".into()),
//!         }
//!     }
//! }
//! ```
//!
//! [`App`]: crate::App
//! [`App::agent_info`]: crate::App::agent_info
//! [`App::agent_state`]: crate::App::agent_state
//! [`App::agent_invoke`]: crate::App::agent_invoke
//! [`run`]: crate::run

use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::{RawHandle, signals};
use proto::agent::{ActionResult, AgentError, agent, agentapp};
pub use proto::agent::{ActionSpec, AppAgentInfo, ParamSpec, Presentation, Preview, Risk};
use runtime::object::{Channel, Event};
use runtime::sync::{Condvar, Mutex};
use runtime::time::Duration;

pub use serde_json::{Map, Value, json};

pub mod names;

/// How long registering with the agent service may take before the
/// application gives up and runs without it.
const REGISTER_TIMEOUT_NS: u64 = 500_000_000;
/// The pause before trying to register again.
const REGISTER_RETRY: Duration = Duration::from_secs(2);

/// Builds an [`ActionSpec`].
pub struct Action(ActionSpec);

impl Action {
    /// A routine action (see [`Action::risk`]), which may run with the
    /// application in the background (see [`Action::foreground`]).
    pub fn new(name: &str, description: &str) -> Action {
        Action(ActionSpec {
            name: name.into(),
            description: description.into(),
            params: Vec::new(),
            risk: Risk::Routine,
            presentation: Presentation::Background,
            previews: false,
        })
    }

    /// Adds a parameter: `kind` is `"string"`, `"integer"`, `"number"`,
    /// `"boolean"` or `"array"` (a list of text; read it with
    /// [`arg_list`]).
    pub fn param(mut self, name: &str, kind: &str, description: &str, required: bool) -> Action {
        self.0.params.push(ParamSpec {
            name: name.into(),
            kind: kind.into(),
            description: description.into(),
            required,
            choices: Vec::new(),
        });
        self
    }

    /// Adds a string parameter that takes one of `choices`.
    pub fn choice(mut self, name: &str, description: &str, required: bool, choices: &[&str]) -> Action {
        self.0.params.push(ParamSpec {
            name: name.into(),
            kind: "string".into(),
            description: description.into(),
            required,
            choices: choices.iter().map(|c| c.to_string()).collect(),
        });
        self
    }

    /// How much the action can affect the user (the agent asks the user
    /// before [`Risk::Sensitive`] and [`Risk::Destructive`] actions).
    pub fn risk(mut self, risk: Risk) -> Action {
        self.0.risk = risk;
        self
    }

    /// The action exists to put something in front of the user: it shows a
    /// picture, a page or a document to read, plays a song or a video, goes
    /// full screen, starts a game ([`Presentation::Foreground`]). The
    /// application comes to the front for it, out of the background if the
    /// agent started it there. Other actions do their work whether or not
    /// anyone watches, and may run in the background, as by default (the
    /// agent shows the application anyway when the user asks to see it).
    pub fn foreground(mut self) -> Action {
        self.0.presentation = Presentation::Foreground;
        self
    }

    /// What a call of the action would do depends on its arguments, as
    /// with a command line, and the application says it beforehand
    /// ([`AgentServer::agent_preview`]): the agent asks before each call,
    /// and the user's consent is asked in those words.
    pub fn previews(mut self) -> Action {
        self.0.previews = true;
        self
    }

    pub fn build(self) -> ActionSpec {
        self.0
    }
}

/// A [`Preview`] that says nothing more than the action itself does.
pub fn no_preview() -> Preview {
    Preview {
        title: String::new(),
        shown: String::new(),
        beyond: false,
        risk: Risk::Routine,
        work: Vec::new(),
        refused: String::new(),
    }
}

/// An [`AppAgentInfo`] with state.
pub fn info(summary: &str, actions: Vec<ActionSpec>) -> AppAgentInfo {
    AppAgentInfo { summary: summary.into(), actions, has_state: true }
}

/// Reads a string argument.
pub fn arg_str<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    args.get(name).and_then(Value::as_str).ok_or_else(|| alloc::format!("missing text argument '{name}'"))
}

/// Reads an optional string argument.
pub fn arg_opt_str<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    args.get(name).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Reads a number argument (integers and numbers in strings accepted, as
/// language models sometimes quote them).
pub fn arg_f64(args: &Value, name: &str) -> Result<f64, String> {
    match args.get(name) {
        Some(Value::Number(n)) => n.as_f64().ok_or_else(|| alloc::format!("'{name}' must be a number")),
        Some(Value::String(s)) => s.trim().parse().map_err(|_| alloc::format!("'{name}' must be a number")),
        _ => Err(alloc::format!("missing number argument '{name}'")),
    }
}

/// An `f32` as a JSON number with the decimals it was set with (0.85, not
/// the 0.8500000238418579 a widening to `f64` gives); `null` if it is not
/// finite.
pub fn number(f: f32) -> Value {
    alloc::format!("{f}").parse::<f64>().map_or(Value::Null, Value::from)
}

/// Reads a boolean argument (`"true"`/`"false"` accepted).
pub fn arg_bool(args: &Value, name: &str) -> Option<bool> {
    match args.get(name) {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::String(s)) => match s.as_str() {
            "true" | "yes" => Some(true),
            "false" | "no" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Reads a list of text: a JSON array of strings, or one item per line
/// (language models sometimes send either).
pub fn arg_list(args: &Value, name: &str) -> Result<Vec<String>, String> {
    let items: Vec<String> = match args.get(name) {
        Some(Value::Array(a)) => a
            .iter()
            .map(|item| item.as_str().map(|s| s.trim().to_string()))
            .collect::<Option<_>>()
            .ok_or_else(|| alloc::format!("'{name}' must be a list of text"))?,
        Some(Value::String(s)) => s.lines().map(|l| l.trim().to_string()).collect(),
        _ => return Err(alloc::format!("missing list argument '{name}'")),
    };
    let items: Vec<String> = items.into_iter().filter(|s| !s.is_empty()).collect();
    if items.is_empty() {
        return Err(alloc::format!("'{name}' is empty"));
    }
    Ok(items)
}

/// Reads a list of text, as [`arg_list`], that may be left out: empty if it
/// is, or is blank. One that cannot be read is an error: it does not stand
/// for what leaving it out does (which may be everything).
pub fn arg_opt_list(args: &Value, name: &str) -> Result<Vec<String>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(Vec::new()),
        Some(_) => arg_list(args, name),
    }
}

/// Reads an optional whole-number argument (`None` when absent).
pub fn arg_opt_int(args: &Value, name: &str) -> Result<Option<i64>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(_) => {
            let f = arg_f64(args, name)?;
            let n = f as i64;
            if n as f64 != f {
                return Err(alloc::format!("'{name}' must be a whole number"));
            }
            Ok(Some(n))
        }
    }
}

/// Reads a path argument the way the agent speaks of files: `~` is the
/// home directory, and relative paths start there too. The agent's private
/// storage is refused.
pub fn arg_path(args: &Value, name: &str) -> Result<String, String> {
    let p = arg_str(args, name)?.trim();
    if p.is_empty() {
        return Err(alloc::format!("'{name}' is empty"));
    }
    let p = files::path::resolve(files::path::home(), p);
    if files::path::is_within(&p, "/home/.private") {
        return Err("that location is private".into());
    }
    Ok(p)
}

/// How a path reads aloud ("~/Documents/notes.txt").
pub fn show_path(path: &str) -> String {
    files::path::display_path(path)
}

/// `text` cut to at most `max` bytes (at a character boundary), and
/// whether it was cut: application state stays small for the agent.
pub fn clip(text: &str, max: usize) -> (&str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

/// What a program implements to serve the agent.
///
/// An action that takes a while (a command that runs) need not hold the
/// program's frames up: [`AgentServer::agent_invoke`] starts it, and the
/// program says that it works on it ([`AgentServer::agent_working`]). What
/// `agent_invoke` returned is then put aside, and the agent has its
/// answer when the program gives it ([`AgentServer::agent_finished`],
/// asked between frames). The agent asks the program nothing else
/// meanwhile.
pub trait AgentServer {
    fn agent_info(&self) -> AppAgentInfo;
    fn agent_state(&self) -> Value;
    fn agent_invoke(&mut self, action: &str, args: &Value) -> Result<Value, String>;
    /// What a call of `action` with `args` would do, for an action that
    /// [previews](Action::previews). Nothing runs.
    fn agent_preview(&mut self, _action: &str, _args: &Value) -> Preview {
        no_preview()
    }
    /// Whether the program still works on the action it was asked last.
    fn agent_working(&self) -> bool {
        false
    }
    /// The answer to the action the program works on, once it has it.
    fn agent_finished(&mut self) -> Option<Result<Value, String>> {
        None
    }
    /// The agent service went away while the program worked on an action:
    /// nobody waits for its answer any more.
    fn agent_gone(&mut self) {}
}

/// An action's outcome as the agent is sent it.
fn outcome(result: Result<Value, String>) -> ActionResult {
    match result {
        Ok(v) => ActionResult { ok: true, result: v.to_string() },
        Err(e) => ActionResult { ok: false, result: e },
    }
}

/// Adapts an [`AgentServer`] to the generated protocol server. `later`:
/// the action it was asked is not done yet, and what it answered stands
/// for nothing.
struct Dispatch<'a, S: AgentServer + ?Sized> {
    server: &'a mut S,
    later: bool,
}

impl<S: AgentServer + ?Sized> agentapp::Server for Dispatch<'_, S> {
    fn describe(&mut self) -> AppAgentInfo {
        self.server.agent_info()
    }

    fn state(&mut self) -> String {
        self.server.agent_state().to_string()
    }

    fn invoke(&mut self, action: String, args: String) -> ActionResult {
        let args = match serde_json::from_str::<Value>(&args) {
            Ok(v @ Value::Object(_)) => v,
            Ok(Value::Null) => json!({}),
            Ok(_) | Err(_) => return ActionResult { ok: false, result: "the arguments must be a JSON object".into() },
        };
        let result = self.server.agent_invoke(&action, &args);
        self.later = result.is_ok() && self.server.agent_working();
        outcome(result)
    }

    fn preview(&mut self, action: String, args: String) -> Preview {
        match serde_json::from_str::<Value>(&args) {
            Ok(v @ Value::Object(_)) => self.server.agent_preview(&action, &v),
            _ => self.server.agent_preview(&action, &json!({})),
        }
    }
}

/// The agent service refused the program for good.
struct Denied;

/// An application's link to the agent service.
pub struct AgentLink {
    channel: Channel,
    /// The request whose answer comes later (see [`AgentServer`]).
    later: Option<ipc::Header>,
}

impl AgentLink {
    /// Registers with the agent service, if it is running.
    pub fn connect() -> Option<AgentLink> {
        AgentLink::register().ok()?
    }

    /// Registers with the agent service: `None` if it is not running, or
    /// did not take the program now; `Denied` if it never will (the agent
    /// serves another account than the program's).
    fn register() -> Result<Option<AgentLink>, Denied> {
        let running = proto::with_registry(|r| r.list().map(|l| l.iter().any(|n| n == agent::NAME)))
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or(false);
        if !running {
            return Ok(None);
        }
        let (Ok(channel), Ok((ours, theirs))) = (proto::connect(agent::NAME), Channel::create()) else {
            return Ok(None);
        };
        let client = agent::Client::new(channel);
        client.set_timeout(REGISTER_TIMEOUT_NS);
        match client.register_app(theirs) {
            Ok(Ok(())) => Ok(Some(AgentLink { channel: ours, later: None })),
            Ok(Err(AgentError::Denied)) => Err(Denied),
            _ => Ok(None),
        }
    }

    /// Whether the program works on an action whose answer the agent
    /// waits for: [`AgentLink::serve`] is then to be called between
    /// frames, until the program has it.
    pub fn working(&self) -> bool {
        self.later.is_some()
    }

    /// Readable when the agent asks something (for wait sets).
    pub fn handle(&self) -> RawHandle {
        self.channel.raw()
    }

    /// Answers every waiting request, but for an action the program
    /// still works on, which is answered once it is done; no other
    /// request is read before that. Returns `false` once the agent
    /// service has gone away.
    pub fn serve<S: AgentServer + ?Sized>(&mut self, server: &mut S) -> bool {
        loop {
            if let Some(request) = self.later {
                let Some(result) = server.agent_finished() else {
                    // Whether the service is still there to wait for it.
                    return self.channel.wait(signals::PEER_CLOSED, 0).is_err();
                };
                self.later = None;
                let mut reply = ipc::Encoder::with_header(request.ordinal, request.txid, ipc::FLAG_RESPONSE);
                ipc::Encode::encode(outcome(result), &mut reply);
                let _ = reply.send(&self.channel);
            }
            match self.channel.read() {
                Ok(msg) => {
                    let request = ipc::Header::parse(&msg.bytes).ok();
                    let mut dispatch = Dispatch { server: &mut *server, later: false };
                    let reply = agentapp::dispatch(&mut dispatch, msg);
                    if dispatch.later {
                        self.later = request;
                    } else if let Ok(reply) = reply {
                        let _ = reply.send(&self.channel);
                    }
                }
                Err(abi::Error::ShouldWait) => return true,
                Err(_) => return false,
            }
        }
    }
}

/// An application's registration with the agent service, kept up in the
/// background.
///
/// Registering waits for the service's answer, and a frame must not wait:
/// a helper thread registers, retries every few seconds while the service
/// is not there, and registers again when it went away (init restarts it).
/// It stops where the agent serves another account than the application's.
/// The application takes the link between frames ([`Registration::serve`])
/// and never waits itself; an event-driven loop also waits on
/// [`Registration::wait_items`] so it wakes for the agent's requests.
pub struct Registration {
    link: Option<AgentLink>,
    shared: Arc<RegistrationSlot>,
    /// Signalled by the helper when it registered.
    ready: Event,
}

struct RegistrationSlot {
    state: Mutex<Pending>,
    wake: Condvar,
}

struct Pending {
    /// A registration the helper made, for the application to take.
    link: Option<AgentLink>,
    /// The application needs a registration.
    wanted: bool,
}

impl Registration {
    /// Starts registering in the background.
    pub fn start() -> Option<Registration> {
        let ready = Event::create().ok()?;
        let signal = Event::from_handle(ready.0.duplicate(None).ok()?);
        let shared = Arc::new(RegistrationSlot {
            state: Mutex::new(Pending { link: None, wanted: true }),
            wake: Condvar::new(),
        });
        let helper = shared.clone();
        runtime::thread::Builder::new()
            .name("agent-link")
            .stack_size(64 * 1024)
            .spawn(move || register_in_background(&helper, &signal))
            .ok()?;
        Some(Registration { link: None, shared, ready })
    }

    /// What to wait on: the link once registered (a request, or the service
    /// went away), otherwise the helper's signal that it registered.
    pub fn wait_items(&self) -> (RawHandle, u32) {
        match &self.link {
            Some(l) => (l.handle(), signals::READABLE | signals::PEER_CLOSED),
            None => (self.ready.raw(), signals::SIGNALED),
        }
    }

    /// Whether the program works on an action whose answer the agent
    /// waits for: [`Registration::serve`] is then to be called between
    /// frames, until the program has it.
    pub fn working(&self) -> bool {
        self.link.as_ref().is_some_and(AgentLink::working)
    }

    /// Takes a new registration and answers the requests waiting on it,
    /// without waiting.
    pub fn serve<S: AgentServer + ?Sized>(&mut self, server: &mut S) {
        if self.link.is_none()
            && let Some(mut p) = self.shared.state.try_lock()
        {
            self.link = p.link.take();
            let _ = self.ready.clear();
        }
        if let Some(link) = &mut self.link
            && !link.serve(server)
        {
            if link.working() {
                server.agent_gone();
            }
            // The agent service went away: register with the next one.
            self.link = None;
            self.shared.state.lock().wanted = true;
            self.shared.wake.notify_one();
        }
    }
}

/// The helper thread: registers whenever the application needs it.
fn register_in_background(shared: &RegistrationSlot, ready: &Event) {
    loop {
        let mut p = shared.state.lock();
        while !p.wanted {
            p = shared.wake.wait(p);
        }
        drop(p);
        match AgentLink::register() {
            Ok(Some(link)) => {
                let mut p = shared.state.lock();
                p.link = Some(link);
                p.wanted = false;
                drop(p);
                let _ = ready.signal();
            }
            Ok(None) => runtime::time::sleep(REGISTER_RETRY),
            Err(Denied) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_run_in_the_background_unless_they_are_for_the_user_to_see() {
        let edit = Action::new("write", "Writes text").param("text", "string", "The text", true).build();
        assert_eq!((edit.presentation, edit.risk), (Presentation::Background, Risk::Routine));
        let show = Action::new("show_picture", "Shows a picture").foreground().risk(Risk::Sensitive).build();
        assert_eq!((show.presentation, show.risk), (Presentation::Foreground, Risk::Sensitive));
    }

    #[test]
    fn a_list_that_cannot_be_read_is_not_one_left_out() {
        let read = |args: Value| arg_opt_list(&args, "names");
        for given in [json!({ "names": "a.txt\n\n b.txt " }), json!({ "names": ["a.txt", " b.txt"] })] {
            assert_eq!(read(given), Ok(alloc::vec!["a.txt".to_string(), "b.txt".to_string()]));
        }
        for unsaid in [json!({}), json!({ "names": null }), json!({ "names": " \n" })] {
            assert_eq!(read(unsaid.clone()), Ok(Vec::new()));
            assert!(arg_list(&unsaid, "names").is_err());
        }
        for unclear in [json!({ "names": 5 }), json!({ "names": ["a.txt", 5] }), json!({ "names": { "1": "a" } })] {
            assert!(read(unclear.clone()).is_err(), "{unclear}");
        }
    }
}
