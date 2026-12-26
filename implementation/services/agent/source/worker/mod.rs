// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The worker thread: runs what the agent decided to do.
//!
//! Function calls from the language model arrive as [`Job`]s. The worker
//! reads what a call is given (`agent::tools::checked_call`), classifies it
//! (its [`Risk`], from the system function or from the application's
//! description of the action) and either runs it or hands it back as an
//! [`Outcome::Approval`] — nothing that needs the user's consent runs
//! before the user gave it. A call is made definite before it is
//! classified, so that what the user allows is what runs: a request to
//! forget names its memories by id (and the approval lists them), one to
//! end a program names its process, a file's destination is worked out as
//! it is then used. An application's action goes to the running copy of the
//! application that the user was asked about ([`Pending::copy`]), whichever
//! is in front by then.
//!
//! Everything slow lives here, off the conversation's thread: calls into
//! applications (with timeouts, as an application may hang), the file
//! system, the launcher, the shell and the network service. Each system
//! function has a module of its own: [`status`] (`get_status`), [`apps`]
//! (`list_apps`, `open_app`, `app_actions`, `use_app`, `read_app`),
//! [`windows`] (`window`), [`files`], [`volume`], [`wifi`], [`bluetooth`],
//! [`wallpaper`], [`reminders`] (`notify`, `timer`), [`memory`] and
//! [`system`] (`system`, `tasks`).
//!
//! Calls run in the order they were asked, but for one thing: a call into
//! an application is handed to that application's lane ([`lanes`]) once
//! it is ready to run, and the worker goes on, so that several
//! applications work at once. One of the system's own functions waits
//! until the applications are done with what was asked before it.
//!
//! The user's files are reached through a connection to the file system of
//! the worker's own ([`user_files`]), never through the one of the agent's
//! private store.
//!
//! The worker also tidies up after the agent: the applications it started
//! in the background are asked to close once it is done with them, or
//! handed to the user if they would not (`agent::background`), between
//! calls.

mod apps;
mod bluetooth;
mod files;
mod lanes;
mod look;
mod memory;
mod reminders;
mod status;
mod system;
mod volume;
mod wallpaper;
mod wifi;
mod windows;

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use abi::RawHandle;
use agent::background::{Background, Conversation, Step};
use agent::policy;
use agent::sight::Picture;
use agent::tools::{self, Risk, names};
use proto::display::display;
use proto::init::launcher;
use proto::shell::shell;
use runtime::object::{Channel, Event};
use runtime::sync::{Condvar, Mutex};
use runtime::time::DateTime;
use serde_json::Value;

use crate::lock;
use crate::shared::Shared;

pub use apps::{APP_TIMEOUT_NS, NewLink, describe};
use lanes::{Count, Line};
pub use windows::screen_summary;

/// How long the window system and the audio service may take to answer
/// (the conversation's own thread asks the window system what is on the
/// screen) ...
const SERVICE_TIMEOUT_NS: u64 = 2_000_000_000;
/// ... and the desktop shell, which may load a picture first (a new
/// wallpaper).
const DESKTOP_TIMEOUT_NS: u64 = 10_000_000_000;

/// What wakes the worker: a call, or the background's turn (see
/// [`Ctx::tidy`] and [`Ctx::adopt`]).
enum Wake {
    Call(Job),
    Tidy,
    Adopt,
}

/// A function call from the language model (`approved` once the user
/// allowed it; `outside` if words from outside the system, a file's or an
/// application's, had reached the model in this conversation: see
/// `agent::tools::reads_outside`).
pub struct Job {
    pub id: String,
    pub name: String,
    pub args: Value,
    pub approved: bool,
    pub outside: bool,
    /// The running copy of the application the user allowed it for
    /// ([`Pending::copy`]).
    pub copy: Option<u64>,
}

/// An action waiting for the user's consent.
#[derive(Debug, Clone)]
pub struct Pending {
    pub name: String,
    /// The call as it will run once allowed (made definite: see the module
    /// documentation).
    pub args: Value,
    /// Who acts ("Files", an application's name).
    pub app: String,
    pub action: String,
    pub detail: String,
    pub risk: Risk,
    /// Permission key for "always allow".
    pub key: String,
    /// Whether the user may allow it for good ("always allow").
    pub always: bool,
    /// Exactly what would run or be sent, as the application says it (a
    /// command line); empty: nothing of the kind.
    pub shown: String,
    /// It reaches beyond this computer.
    pub beyond: bool,
    /// `action` is what the application says this very call does: its
    /// step of the conversation is called so too.
    pub titled: bool,
    /// The running copy of the application it is about, by its process: a
    /// call that is allowed goes to that one or, if it has ended, to none.
    /// What the call says ("the current document") may mean something else
    /// in another copy, or in one started since.
    pub copy: Option<u64>,
}

/// What became of a call.
pub enum Outcome {
    /// The result for the language model (JSON text).
    Result(String),
    /// The call needs the user's approval first.
    Approval(Pending),
    /// The agent wants to end the conversation.
    End,
    /// The agent locks the screen. The main loop does, then gives the
    /// conversation the result, which reaches it before the lock ends it.
    Lock,
}

/// A finished call.
pub struct Done {
    pub id: String,
    pub name: String,
    pub args: Value,
    pub outcome: Outcome,
    /// The pictures it showed, for a model that sees (`look_at_pictures`).
    pub pictures: Vec<Picture>,
}

struct Queue {
    jobs: Mutex<VecDeque<Job>>,
    wake: Condvar,
    done: Mutex<VecDeque<Done>>,
    /// Applications that registered and described themselves, for the
    /// worker to take.
    links: Mutex<Vec<NewLink>>,
    /// Whether a conversation goes on, as the main loop says: the
    /// applications in the background are kept while one does.
    conversation: Mutex<Conversation>,
    /// The applications' lanes ([`lanes`]): for calls to be taken out of
    /// them before they start.
    lanes: Mutex<Vec<Arc<Line>>>,
    /// How many calls the lanes hold.
    in_lanes: Count,
    /// The applications the lanes called into, and when each call was
    /// over: for the worker to take.
    used: Mutex<Vec<(u64, u64)>>,
}

/// The main loop's handle on the worker.
pub struct Worker {
    q: Arc<Queue>,
    event: Event,
}

impl Worker {
    /// Starts the worker thread, which keeps the applications it started in
    /// the background `keep_ns` once it is done with them.
    pub fn start(shared: Arc<Mutex<Shared>>, keep_ns: u64) -> Option<Worker> {
        let event = Event::create().ok()?;
        let signal = Event::from_handle(event.0.duplicate(None).ok()?);
        let q = Arc::new(Queue {
            jobs: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            done: Mutex::new(VecDeque::new()),
            links: Mutex::new(Vec::new()),
            conversation: Mutex::new(Conversation::default()),
            lanes: Mutex::new(Vec::new()),
            in_lanes: Count::default(),
            used: Mutex::new(Vec::new()),
        });
        let wq = q.clone();
        runtime::thread::Builder::new()
            .name("actions")
            .spawn(move || {
                let mut ctx = Ctx {
                    shared,
                    q: wq,
                    signal,
                    apps: BTreeMap::new(),
                    fs: user_files(),
                    shown: Vec::new(),
                    background: Background::keeping(keep_ns),
                    seen_end: 0,
                };
                ctx.run();
            })
            .ok()?;
        Some(Worker { q, event })
    }

    /// Queues a call.
    pub fn submit(&self, job: Job) {
        self.q.jobs.lock().push_back(job);
        self.q.wake.notify_one();
    }

    /// Takes the calls with these ids out of the queue, and out of the
    /// applications' lanes, before they start; returns the ids taken (the
    /// others had started, or are not known).
    pub fn cancel(&self, ids: &[String]) -> Vec<String> {
        let mut taken = Vec::new();
        self.q.jobs.lock().retain(|j| {
            let cancelled = ids.contains(&j.id);
            if cancelled {
                taken.push(j.id.clone());
            }
            !cancelled
        });
        for line in self.q.lanes.lock().iter() {
            line.cancel(ids, &mut taken, &self.q.in_lanes);
        }
        // A function that waited for the applications may go on.
        drop(self.q.jobs.lock());
        self.q.wake.notify_one();
        taken
    }

    /// Finished work (clears the event).
    pub fn take(&self) -> Vec<Done> {
        let _ = self.event.clear();
        self.q.done.lock().drain(..).collect()
    }

    /// Signalled when work is done.
    pub fn handle(&self) -> RawHandle {
        self.event.raw()
    }

    /// Where applications that registered go once they described
    /// themselves.
    pub fn links(&self) -> Links {
        Links(self.q.clone())
    }

    /// A conversation starts (`active`) or ends, now: the applications the
    /// agent started in the background are kept while one goes on, and
    /// tidied up a while after the last (`agent::background`).
    pub fn conversation(&self, active: bool) {
        let mut c = self.q.conversation.lock();
        if c.active == active {
            return;
        }
        c.active = active;
        if !active {
            c.ended = runtime::time::now_ns();
        }
        drop(c);
        self.q.wake.notify_one();
    }
}

/// Hands applications that registered and described themselves to the
/// worker (from the registrar's thread).
#[derive(Clone)]
pub struct Links(Arc<Queue>);

impl Links {
    /// Hands over an application's link.
    pub fn push(&self, link: NewLink) {
        self.0.links.lock().push(link);
    }
}

struct Ctx {
    shared: Arc<Mutex<Shared>>,
    q: Arc<Queue>,
    signal: Event,
    /// Registered applications by id: every running instance, the newest
    /// last, which the agent works with (see [`Ctx::link`]).
    apps: BTreeMap<String, Vec<apps::AppLink>>,
    /// The user's files (see [`user_files`]).
    fs: ::files::Fs,
    /// The pictures the call that runs showed, which go with what comes
    /// of it (`look`).
    shown: Vec<Picture>,
    /// The applications the agent started in the background, which it
    /// tidies up after (see [`Ctx::tidy`]).
    background: Background,
    /// When the last conversation the worker looked at ended.
    seen_end: u64,
}

/// The worker's connection to the file system, for the user's files. It is
/// apart from the private store's ([`crate::store`]): the paths the worker
/// acts on come from the language model, from documents and from the
/// Trash's records, and although every one is checked
/// ([`agent::files`]), this connection needs no access to private
/// directories at all, so it gives that access up, for good: the file
/// system then treats it as an application's. Nor does it need any home
/// but that of the account the agent serves (`crate::lock`): it confines
/// itself to that home and `/tmp`, and the system image to read, so that
/// another account's files are not there for it, whatever a path says. A
/// connection that could not give all that up is not used: file actions
/// then fail.
fn user_files() -> ::files::Fs {
    use proto::fs::Place;
    let fs = ::files::Fs::connect();
    if let Err(e) = fs.renounce_private() {
        println!("the file system did not take the worker's private access away ({e}): no file actions");
        return ::files::Fs::unavailable();
    }
    let places = vec![
        Place { path: agent::files::HOME.into(), write: true },
        Place { path: ::files::path::TMP.into(), write: true },
        Place { path: ::files::path::SYSTEM.into(), write: false },
    ];
    match fs.client().map(|c| c.confine(places)) {
        Some(Ok(Ok(()))) => fs,
        other => {
            println!("the file system did not confine the worker's files ({other:?}): no file actions");
            ::files::Fs::unavailable()
        }
    }
}

/// A service's client.
fn connect<T>(name: &str, make: fn(Channel) -> T) -> Option<T> {
    proto::connect(name).ok().map(make)
}

/// The window system, which must answer in time.
fn window_system() -> Option<display::Client> {
    let d = connect(display::NAME, display::Client::new)?;
    d.set_timeout(SERVICE_TIMEOUT_NS);
    Some(d)
}

/// The desktop shell, which must answer in time.
fn desktop() -> Option<shell::Client> {
    let s = connect(shell::NAME, shell::Client::new)?;
    s.set_timeout(DESKTOP_TIMEOUT_NS);
    Some(s)
}

/// The launcher (in init).
fn launcher() -> Option<launcher::Client> {
    connect(launcher::NAME, launcher::Client::new)
}

/// How a path reads aloud ("~/Documents/notes.txt").
fn show(path: &str) -> String {
    ::files::path::display_path(path)
}

/// Whether calls of function `name` go to an application's lane
/// ([`lanes`]).
fn lanes_take(name: &str) -> bool {
    matches!(name, names::USE_APP | names::READ_APP | names::APP_ACTIONS)
}

/// Today's local date as the memory keeps dates ("2026-12-12").
pub fn today() -> String {
    let t = DateTime::now();
    format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
}

/// The hour of the day, local time.
pub fn hour() -> u32 {
    u32::from(DateTime::now().hour)
}

/// Local date and time as people write them, or say them `aloud`.
pub fn now_text(aloud: bool) -> String {
    let t = DateTime::now();
    let time = match aloud {
        true => ::agent::local::time_said(t.hour.into(), t.minute.into()),
        false => format!("{:02}:{:02}", t.hour, t.minute),
    };
    format!("{} {} {} {}, {time}", t.weekday_name(), t.day, t.month_name(), t.year)
}

/// The installed applications (for the prompt).
pub fn installed_apps() -> Vec<proto::init::AppInfo> {
    launcher().and_then(|l| l.apps().ok()).unwrap_or_default()
}

impl Ctx {
    fn run(&mut self) {
        self.adopt();
        loop {
            // A call; or, once a conversation ends, a look at what works in
            // the background; or its tidying up once it is due. Nothing
            // slow happens while the queue is held.
            let q = self.q.clone();
            let wake = {
                let mut jobs = q.jobs.lock();
                loop {
                    // A call into an application goes to its lane; one of
                    // the system's own functions waits for the lanes.
                    let ready = jobs.front().is_some_and(|j| lanes_take(&j.name) || q.in_lanes.idle());
                    if ready && let Some(j) = jobs.pop_front() {
                        break Wake::Call(j);
                    }
                    self.note_used();
                    let conversation = *self.q.conversation.lock();
                    if !conversation.active && conversation.ended != self.seen_end {
                        self.seen_end = conversation.ended;
                        break Wake::Adopt;
                    }
                    match self.background.deadline(conversation) {
                        None => jobs = self.q.wake.wait(jobs),
                        Some(at) if at <= runtime::time::now_ns() => break Wake::Tidy,
                        Some(at) => jobs = self.q.wake.wait_until(jobs, at).0,
                    }
                }
            };
            let mut job = match wake {
                Wake::Call(job) => job,
                Wake::Tidy => {
                    self.tidy();
                    continue;
                }
                Wake::Adopt => {
                    self.adopt();
                    continue;
                }
            };
            // Done here, or handed to an application's lane, which tells
            // of what comes of it.
            if let Some(outcome) = self.call(&mut job) {
                let pictures = std::mem::take(&mut self.shown);
                self.q.done.lock().push_back(Done { id: job.id, name: job.name, args: job.args, outcome, pictures });
                let _ = self.signal.signal();
            }
        }
    }

    /// Counts the applications the lanes called into as used: those whose
    /// calls are over, when they were, and those at work, now. None of
    /// them is tidied up meanwhile.
    fn note_used(&mut self) {
        for (koid, at) in core::mem::take(&mut *self.q.used.lock()) {
            self.background.used(koid, at);
        }
        let now = runtime::time::now_ns();
        for link in self.apps.values().flatten().filter(|l| l.busy()) {
            self.background.used(link.koid(), now);
        }
        self.q.lanes.lock().retain(|line| !line.closed());
    }

    /// Takes the applications working in the background as the agent's: as
    /// it starts (again), and as each conversation ends, whatever it lost
    /// track of meanwhile (a call to the desktop that failed). It started
    /// them, as only it can.
    fn adopt(&mut self) {
        let now = runtime::time::now_ns();
        for w in windows::app_windows().unwrap_or_default().iter().filter(|w| w.headless) {
            self.background.started(w.process, &w.app_id, now);
        }
    }

    /// Tidies up the applications in the background (see
    /// `agent::background`): asks those the agent is done with to close, as
    /// their close buttons would, and hands those that would not to the
    /// user, on the taskbar. Only windows still headless are touched: one
    /// the user brought to the front is the user's.
    fn tidy(&mut self) {
        let now = runtime::time::now_ns();
        let conversation = *self.q.conversation.lock();
        let steps = self.background.steps(now, conversation);
        if steps.is_empty() {
            return;
        }
        let windows = windows::app_windows().unwrap_or_default();
        let headless = |koid: u64| -> Vec<u32> {
            windows.iter().filter(|w| w.headless && w.process == koid).map(|w| w.id).collect()
        };
        for step in steps {
            match step {
                Step::Close(koid) => {
                    let ids = headless(koid);
                    if ids.is_empty() {
                        // Gone, or brought to the front: no longer the agent's.
                        self.background.forget(koid);
                        continue;
                    }
                    println!("done with process {koid} in the background: asked to close");
                    for id in ids {
                        let _ = self.window_action(id, "close");
                    }
                }
                Step::HandOver(koid) => {
                    let ids = headless(koid);
                    let Some(&first) = ids.first() else { continue };
                    println!("process {koid} did not close: handed to the user on the taskbar");
                    for id in ids {
                        let _ = self.window_action(id, "minimize");
                    }
                    let app = windows.iter().find(|w| w.id == first).map(|w| w.app_id.clone()).unwrap_or_default();
                    self.tell_handed_over(&app);
                }
            }
        }
    }

    /// Tells the user that application `app`, which the agent used in the
    /// background and which would not close, is on the taskbar.
    fn tell_handed_over(&self, app: &str) {
        let name = self.find_app(app).map_or_else(|| String::from("An application"), |a| a.name);
        let agent = self.shared.lock().config.name.clone();
        let body = format!("{agent} used it in the background, and it has work that is not saved or not finished.");
        if let Some(s) = desktop() {
            let _ = s.notify(format!("{name} is on the taskbar"), body, app.into());
        }
    }

    /// Runs (or classifies) one call. `None`: it was handed to an
    /// application's lane, which tells of what comes of it.
    fn call(&mut self, job: &mut Job) -> Option<Outcome> {
        // Nothing is done in another account's session (`crate::lock`).
        if !lock::serves_session() {
            return Some(Outcome::Result(tools::error(
                "the user has signed out: nothing is done for them until they are back, when you can try it again",
            )));
        }
        // An allowed call was read, and made definite, when it was asked
        // about.
        if !job.approved {
            match tools::checked_call(&job.name, &job.args) {
                Ok(args) => job.args = args,
                Err(e) => return Some(Outcome::Result(tools::error(&e))),
            }
        }
        self.take_links();
        let handed = match job.name.as_str() {
            names::USE_APP => Some(self.use_app(job)),
            names::READ_APP => Some(self.read_app(job)),
            names::APP_ACTIONS => Some(self.app_actions(job)),
            _ => None,
        };
        if let Some(handed) = handed {
            return match handed {
                Ok(outcome) => outcome,
                Err(e) => Some(Outcome::Result(tools::error(&e))),
            };
        }
        Some(self.system_call(&job.name, &job.args, job.approved, job.outside))
    }

    /// Runs (or classifies) one of the system's own functions.
    fn system_call(&mut self, name: &str, args: &Value, approved: bool, outside: bool) -> Outcome {
        let pinned = match self.pin(name, args, approved, outside) {
            Ok(p) => p,
            Err(e) => return Outcome::Result(tools::error(&e)),
        };
        let args = pinned.as_ref().unwrap_or(args);
        let fs = &self.fs;
        let exists = |p: &str| agent::files::resolve(p).map(|p| fs.exists(&p)).unwrap_or(false);
        let risk = tools::risk(name, args, &exists);
        let operation = args["operation"].as_str().unwrap_or("");
        let key = policy::key(policy::SYSTEM, &format!("{name}.{operation}"));
        if !approved && self.needs_approval(&key, risk) {
            let (action, detail) = tools::describe(name, args);
            let app = match name {
                names::FILES => "Files",
                names::WIFI => "Wi-Fi",
                names::BLUETOOTH => "Bluetooth",
                names::MEMORY => "Memory",
                _ => "System",
            };
            return Outcome::Approval(Pending {
                name: name.into(),
                args: args.clone(),
                app: app.into(),
                action,
                detail,
                risk,
                key,
                always: risk == Risk::Sensitive && tools::may_always_allow(name, operation),
                shown: String::new(),
                beyond: false,
                titled: false,
                copy: None,
            });
        }
        let result = match name {
            names::GET_STATUS => Ok(self.status()),
            names::LIST_APPS => Ok(self.list_apps()),
            names::OPEN_APP => self.open_app(args),
            names::WINDOW => self.window(args),
            names::FILES => self.files(args),
            names::LOOK_AT_PICTURES => self.look(args),
            names::VOLUME => self.volume(args),
            names::WIFI => self.wifi(args),
            names::BLUETOOTH => self.bluetooth(args),
            names::WALLPAPER => self.wallpaper(args),
            names::NOTIFY => self.notify(args),
            names::TIMER => self.timer(args),
            names::MEMORY => self.memory(args),
            names::SYSTEM if args["operation"].as_str() == Some("lock") => return Outcome::Lock,
            names::SYSTEM => self.system(args),
            names::TASKS => self.tasks(args),
            names::END_CONVERSATION => return Outcome::End,
            _ => Err("not implemented".into()),
        };
        Outcome::Result(match result {
            Ok(v) => tools::ok(v),
            Err(e) => tools::error(&e),
        })
    }

    /// The call made definite before it is classified, if it needs to be: a
    /// memory call ([`Ctx::pin_memory`]: a request to forget names its
    /// memories by id, one to remember carries what would be kept), and one
    /// to end a program ([`Ctx::pin_task`]). An allowed call was made
    /// definite when it was asked about.
    fn pin(&self, name: &str, args: &Value, approved: bool, outside: bool) -> Result<Option<Value>, String> {
        match name {
            _ if approved => Ok(None),
            names::MEMORY => self.pin_memory(args, outside),
            names::TASKS if args["operation"].as_str() == Some("end") => self.pin_task(args).map(Some),
            _ => Ok(None),
        }
    }

    fn needs_approval(&self, key: &str, risk: Risk) -> bool {
        self.shared.lock().permissions.needs_approval(key, risk)
    }
}
