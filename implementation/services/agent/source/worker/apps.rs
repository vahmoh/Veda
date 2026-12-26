// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Applications: `list_apps`, `open_app`, `app_actions`, `use_app` and
//! `read_app`, and the links to the running ones.
//!
//! An application registers with the agent service, which asks it what it
//! offers (off the path of calls: [`crate::registrar`]) and hands the
//! worker a link to it ([`NewLink`]). A process registering again replaces
//! its previous link; another instance of the application keeps its own,
//! as dropping a link makes that instance register again and take over,
//! and two instances would take turns for ever. The agent works with the
//! newest; what the user allowed goes to the one they were asked about
//! ([`Pending::copy`]). What is asked of an application is asked on its
//! lane ([`super::lanes`]), so that several work at once.
//!
//! **In the background.** An application that is not open when the agent
//! needs it starts in the background (`launcher::launch_headless`, with the
//! window system's token), its windows headless, unless the action is for
//! the user to see or the call asks to show it (`agent::background`):
//! then it starts on the screen, or comes to the front from where it is.
//! Looking at what an application offers (`app_actions`) starts it in the
//! background too. `open_app` brings one in the background to the front.

use abi::RawHandle;
use agent::background;
use agent::policy;
use agent::tools::{self, Risk, names};
use ipc::IpcError;
use proto::agent::{AppAgentInfo, Presentation, agentapp};
use proto::init::AppInfo;
use runtime::time::{DateTime, Duration};
use serde_json::{Value, json};

use super::lanes::{Asked, Lane, Task, Work};
use super::windows::app_windows;
use super::{Ctx, Job, Outcome, Pending, launcher, show, window_system};

/// How long an application may take to answer.
pub const APP_TIMEOUT_NS: u64 = 3_000_000_000;
/// How long a starting application has to register.
const START_TIMEOUT: Duration = Duration::from_secs(6);
/// Running instances of one application the agent keeps links to.
const MAX_INSTANCES: usize = 8;

/// An application that registered and described itself.
pub struct NewLink {
    /// The application's id (the registering process's name).
    pub id: String,
    /// The registering process.
    pub koid: u64,
    pub client: agentapp::Client,
}

/// A registered application: its lane, which holds the link to it.
pub(super) struct AppLink {
    lane: Lane,
    /// The link's channel, which the lane's thread owns and keeps open
    /// while the lane lives: looked at only to see whether the
    /// application is still there.
    channel: RawHandle,
    koid: u64,
}

impl AppLink {
    fn alive(&self) -> bool {
        let mut item = abi::WaitItem { handle: self.channel, signals: abi::signals::PEER_CLOSED, ..Default::default() };
        let _ = runtime::object::wait_many(core::slice::from_mut(&mut item), 0);
        item.observed & abi::signals::PEER_CLOSED == 0
    }

    /// Whether the application has a call of the agent's to do, or does
    /// one.
    pub(super) fn busy(&self) -> bool {
        self.lane.busy()
    }

    /// The application's process.
    pub(super) fn koid(&self) -> u64 {
        self.koid
    }
}

/// What an application offers, asked of it and made safe to use
/// ([`tools::sanitize`]).
pub fn describe(client: &agentapp::Client) -> Result<AppAgentInfo, IpcError> {
    client.describe().map(tools::sanitize)
}

impl Ctx {
    /// Takes the applications that registered since the last look (see the
    /// module documentation).
    pub(super) fn take_links(&mut self) {
        let new: Vec<NewLink> = core::mem::take(&mut *self.q.links.lock());
        for l in new {
            let channel = l.client.channel().raw();
            let Ok(signal) = self.signal.0.duplicate(None).map(runtime::object::Event::from_handle) else { continue };
            let Some(lane) = Lane::start(l.client, l.koid, self.q.clone(), signal, self.shared.clone()) else {
                println!("no thread for {}: the agent does not work in it", l.id);
                continue;
            };
            let links = self.apps.entry(l.id).or_default();
            links.retain(|x| x.koid != l.koid && x.alive());
            if links.len() == MAX_INSTANCES {
                links.remove(0);
            }
            links.push(AppLink { lane, channel, koid: l.koid });
        }
    }

    /// Hands a call to the lane of the instance of `app` it is for
    /// ([`Ctx::link`]), which tells of what comes of it.
    fn hand(&mut self, job: &Job, app: AppInfo, work: Work) -> Result<(), String> {
        let link = self.link(&app.id, job.copy).ok_or_else(|| format!("{} went away", app.name))?;
        let koid = link.koid;
        let others = self.apps.values().flatten().filter(|l| l.koid != koid && l.busy()).count();
        if others > 0 {
            println!("{} works at once with {others} other application(s)", app.id);
        }
        let task = Task { id: job.id.clone(), name: job.name.clone(), args: job.args.clone(), app, work };
        link.lane.push(task, &self.q.in_lanes);
        self.background.used(koid, runtime::time::now_ns());
        Ok(())
    }

    /// The link to the newest running instance of application `id`, or to
    /// process `copy` where that one is meant, and no other
    /// ([`Pending::copy`]).
    fn link(&self, id: &str, copy: Option<u64>) -> Option<&AppLink> {
        self.apps.get(id)?.iter().rev().find(|l| copy.is_none_or(|koid| l.koid == koid) && l.alive())
    }

    /// The installed applications.
    fn installed(&self) -> Vec<AppInfo> {
        super::installed_apps()
    }

    /// Finds an installed application by id or name.
    pub(super) fn find_app(&self, query: &str) -> Option<AppInfo> {
        agent::activity::find_app(&self.installed(), query).cloned()
    }

    /// The live link to an application, starting it if needed: on the
    /// screen for an action that is for the user to see (`presentation`),
    /// in the background otherwise.
    fn ensure_running(&mut self, app: &AppInfo, presentation: Presentation) -> Result<(), String> {
        self.take_links();
        if let Some(koid) = self.link(&app.id, None).map(|l| l.koid) {
            self.background.used(koid, runtime::time::now_ns());
            return Ok(());
        }
        self.apps.remove(&app.id);
        // An open application that has not registered yet (the agent
        // restarted) registers again on its own: wait for it rather than
        // starting a second copy.
        if self.find_window(&app.id).is_none() {
            match presentation {
                Presentation::Background => self.start_in_background(app)?,
                Presentation::Foreground => self.start_on_screen(app)?,
            }
            self.note_use(&app.id);
        }
        let end = runtime::time::deadline_after(START_TIMEOUT);
        while runtime::time::now_ns() < end {
            runtime::time::sleep(Duration::from_millis(50));
            self.take_links();
            if self.link(&app.id, None).is_some() {
                return Ok(());
            }
        }
        Err(format!("{} started but does not take requests from the agent", app.name))
    }

    /// Starts application `app` on the screen, as the user would.
    fn start_on_screen(&mut self, app: &AppInfo) -> Result<(), String> {
        let launcher = launcher().ok_or("the launcher is not available")?;
        match launcher.launch_app(app.id.clone(), Vec::new()) {
            Ok(Ok(_)) => Ok(()),
            _ => Err(format!("{} could not be started", app.name)),
        }
    }

    /// Starts application `app` in the background: with the window system's
    /// token, which makes its windows headless once it presents it. Without
    /// one (the window system does not answer, or gives no more for now),
    /// it starts on the screen, as it would have before.
    fn start_in_background(&mut self, app: &AppInfo) -> Result<(), String> {
        let token = window_system().and_then(|d| d.headless_token().ok()).and_then(|t| t.ok());
        let Some(token) = token else {
            println!("no token to start {} in the background: it starts on the screen", app.id);
            return self.start_on_screen(app);
        };
        let launcher = launcher().ok_or("the launcher is not available")?;
        match launcher.launch_headless(app.id.clone(), Vec::new(), token) {
            Ok(Ok(koid)) => {
                println!("{} starts in the background (process {koid})", app.id);
                self.background.started(koid, &app.id, runtime::time::now_ns());
                Ok(())
            }
            Ok(Err(e)) => Err(format!("{} could not be started: {e}", app.name)),
            // A launcher that starts nothing in the background: on the
            // screen, then.
            Err(_) => self.start_on_screen(app),
        }
    }

    /// Brings application `app` to the front, out of the background if it
    /// is there: its window (that of the instance meant, if it has one:
    /// [`Ctx::link`]) is raised and focused, as the user would. It is the
    /// user's from then on.
    fn bring_to_front(&mut self, app: &AppInfo, copy: Option<u64>) -> Result<(), String> {
        let koid = self.link(&app.id, copy).map(|l| l.koid);
        let windows = app_windows().ok_or("the window system did not answer")?;
        let w = match koid {
            Some(koid) => windows.iter().rev().find(|w| w.process == koid),
            None => windows.iter().rev().find(|w| w.app_id == app.id),
        };
        let Some(w) = w else { return Ok(()) };
        self.background.forget(w.process);
        if w.focused && !w.headless {
            return Ok(());
        }
        self.window_action(w.id, "focus")
    }

    /// Counts application `app` being opened now (for the agent's memory of
    /// the user's habits).
    pub(super) fn note_use(&self, app: &str) {
        let t = DateTime::now();
        let mut s = self.shared.lock();
        s.memory.note_app_use(app, runtime::time::unix_time_ns() / 1_000_000_000, t.hour as u32);
        s.save_memory();
    }

    /// `list_apps`: the installed applications, whether they run (and
    /// where), and their actions.
    pub(super) fn list_apps(&mut self) -> Value {
        let infos = self.shared.lock().apps.clone();
        let apps: Vec<Value> = self
            .installed()
            .iter()
            .map(|a| {
                let link = self.link(&a.id, None);
                let mut v = json!({
                    "id": a.id.as_str(),
                    "name": a.name.as_str(),
                    "about": a.description.as_str(),
                    "running": link.is_some(),
                });
                if link.is_some_and(|l| self.background.holds(l.koid)) {
                    v["in_background"] = json!(true);
                }
                if let Some(info) = infos.get(&a.id) {
                    v["actions"] = json!(info.actions.iter().map(|x| Value::from(x.name.as_str())).collect::<Vec<_>>());
                }
                v
            })
            .collect();
        Value::Array(apps)
    }

    fn app_arg(&self, args: &Value) -> Result<AppInfo, String> {
        let q = args["app"].as_str().ok_or("which application?")?;
        self.find_app(q).ok_or_else(|| format!("there is no application called {q}"))
    }

    /// `open_app`: starts an application (with a file), or brings it to the
    /// front, out of the background if it is there.
    pub(super) fn open_app(&mut self, args: &Value) -> Result<Value, String> {
        let app = self.app_arg(args)?;
        let file = args["file"].as_str().filter(|f| !f.trim().is_empty()).map(agent::files::resolve).transpose()?;
        // An open application without a file to open comes to the front.
        if file.is_none()
            && let Some(w) = self.find_window(&app.id)
        {
            self.window_action(w.id, "focus")?;
            self.background.forget(w.process);
            return Ok(json!({ "brought_to_front": app.name.as_str() }));
        }
        let launcher = launcher().ok_or("the launcher is not available")?;
        let argv: Vec<String> = file.iter().cloned().collect();
        match launcher.launch_app(app.id.clone(), argv) {
            Ok(Ok(_)) => {
                self.note_use(&app.id);
                Ok(json!({ "opened": app.name.as_str(), "file": file.as_deref().map(show) }))
            }
            _ => Err(format!("{} could not be started", app.name)),
        }
    }

    /// `app_actions`: what an application offers, asked of it again
    /// (started in the background if it is not open), on its lane.
    pub(super) fn app_actions(&mut self, job: &Job) -> Result<Option<Outcome>, String> {
        let app = self.app_arg(&job.args)?;
        self.ensure_running(&app, Presentation::Background)?;
        self.hand(job, app, Work::Describe)?;
        Ok(None)
    }

    /// `use_app`: runs an action of an application on its lane, or asks
    /// the user first if its risk says so; in front if it is for the user
    /// to see or the call asks to show the application, wherever the
    /// application is otherwise (the background, if it was not open).
    pub(super) fn use_app(&mut self, job: &mut Job) -> Result<Option<Outcome>, String> {
        let app = self.app_arg(&job.args)?;
        let action = job.args["action"].as_str().ok_or("which action?")?.to_string();
        let show = job.args["show"].as_bool() == Some(true);
        if job.copy.is_some() {
            // Allowed: for the copy the user was asked about, if it still
            // runs.
            if self.link(&app.id, job.copy).is_none() {
                return Err(format!("{} was closed since the user was asked: nothing was done", app.name));
            }
        } else {
            let known =
                self.shared.lock().apps.get(&app.id).and_then(|i| i.actions.iter().find(|a| a.name == action).cloned());
            self.ensure_running(&app, background::presentation(known.as_ref(), show))?;
        }
        let info = self.shared.lock().apps.get(&app.id).cloned();
        let spec = info.as_ref().and_then(|i| i.actions.iter().find(|a| a.name == action)).cloned();
        let Some(spec) = spec else {
            let known: Vec<&str> = info.iter().flat_map(|i| i.actions.iter().map(|a| a.name.as_str())).collect();
            return Err(format!("{} has no action called {action}; it offers: {}", app.name, known.join(", ")));
        };
        // What the user is shown is what the application is given.
        let arguments = tools::checked_args(&tools::action_schema(&spec.params), &job.args["arguments"])
            .map_err(|e| format!("{action} of {}: {e}", app.name))?;
        job.args["arguments"] = arguments.clone();
        let key = policy::key(&app.id, &action);
        // What a call of it would do depends on its arguments: its
        // application is asked first, on its lane, which then runs
        // the action or has the user asked, in the application's
        // words.
        if !job.approved && spec.previews {
            let asked = Asked { description: spec.description.clone(), risk: spec.risk, key };
            self.hand(job, app, Work::Previewed { action, arguments: arguments.to_string(), asked })?;
            return Ok(None);
        }
        if !job.approved && self.needs_approval(&key, spec.risk) {
            return Ok(Some(Outcome::Approval(Pending {
                name: names::USE_APP.into(),
                args: job.args.clone(),
                copy: self.link(&app.id, None).map(|l| l.koid),
                app: app.name,
                action: spec.description,
                detail: tools::describe_args(&arguments),
                risk: spec.risk,
                key,
                always: spec.risk == Risk::Sensitive,
                shown: String::new(),
                beyond: false,
                titled: false,
            })));
        }
        // For the user to see: in front, as the user would have it.
        if background::presentation(Some(&spec), show) == Presentation::Foreground
            && let Err(e) = self.bring_to_front(&app, job.copy)
        {
            println!("{} could not be brought to the front: {e}", app.id);
        }
        self.hand(job, app, Work::Invoke { action, arguments: arguments.to_string() })?;
        Ok(None)
    }

    /// `read_app`: what an open application shows (in the background
    /// too), asked on its lane.
    pub(super) fn read_app(&mut self, job: &Job) -> Result<Option<Outcome>, String> {
        let app = self.app_arg(&job.args)?;
        if self.link(&app.id, None).is_none() {
            return Err(format!("{} is not open", app.name));
        }
        self.hand(job, app, Work::State)?;
        Ok(None)
    }
}
