// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Calls into applications, several applications at once.
//!
//! An application answers the agent on its main thread, one call at a
//! time, and an action may take a while (a command in the Terminal, a
//! folder copied). So that one application at work does not keep the
//! others waiting, each running application has a lane: a thread of the
//! worker's that holds the link to it and makes its calls, in the order
//! they were asked. The worker hands a call over once it is ready to run
//! (the application found and started, the user's consent given where it
//! is needed) and goes on to the next; what comes of the call goes to the
//! conversation from the lane.
//!
//! Calls to one application keep their order. The system's own functions
//! keep theirs as well: one waits until the applications are done with
//! what was asked before it ([`Count::idle`]), so that what a function
//! finds is what the calls before it left. Only calls into different
//! applications, asked one after the other, run together.
//!
//! A lane ends when its link is dropped (the application went away, or
//! registered again), after the calls it still holds.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use agent::tools;
use proto::agent::agentapp;
use proto::init::AppInfo;
use runtime::object::Event;
use runtime::sync::{Condvar, Mutex};
use serde_json::Value;

use super::apps::{APP_TIMEOUT_NS, describe};
use super::{Done, Outcome, Queue};
use crate::shared::Shared;

/// How long an application's action may take (copying a big folder, say);
/// it runs on the application's main thread like the user's own commands.
const INVOKE_TIMEOUT_NS: u64 = 30_000_000_000;

/// What a lane asks of its application.
pub(super) enum Work {
    /// `use_app`: runs `action` with `arguments` (JSON text).
    Invoke { action: String, arguments: String },
    /// `read_app`: what it shows.
    State,
    /// `app_actions`: what it offers, asked of it again.
    Describe,
}

/// A call handed to a lane: the function call it answers (`id`, `name`,
/// `args`, as the conversation knows it), and what to ask of `app`.
pub(super) struct Task {
    pub id: String,
    pub name: String,
    pub args: Value,
    pub app: AppInfo,
    pub work: Work,
}

/// How many calls the lanes hold, waiting or running: of all of them, for
/// the functions that wait for the applications.
#[derive(Default)]
pub(super) struct Count(AtomicUsize);

impl Count {
    /// Whether no application has anything left to do.
    pub fn idle(&self) -> bool {
        self.0.load(Ordering::Acquire) == 0
    }
}

/// What a lane's thread and its handles share.
pub(super) struct Line {
    tasks: Mutex<VecDeque<Task>>,
    wake: Condvar,
    closed: AtomicBool,
    /// The calls it holds, waiting or running.
    held: AtomicUsize,
    /// The process it calls into.
    koid: u64,
}

impl Line {
    /// Takes the calls with these ids out before they start, into `taken`.
    pub fn cancel(&self, ids: &[String], taken: &mut Vec<String>, count: &Count) {
        self.tasks.lock().retain(|t| {
            let cancelled = ids.contains(&t.id);
            if cancelled {
                taken.push(t.id.clone());
                self.held.fetch_sub(1, Ordering::AcqRel);
                count.0.fetch_sub(1, Ordering::AcqRel);
            }
            !cancelled
        });
    }

    /// Whether it ended, or will after the calls it holds.
    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
}

/// The worker's handle on an application's lane. Dropping it ends the
/// lane, after the calls it holds.
pub(super) struct Lane {
    line: Arc<Line>,
}

impl Lane {
    /// Starts the lane of the application behind `client` (process
    /// `koid`), which tells of what it did through `q` and `signal`.
    pub fn start(
        client: agentapp::Client,
        koid: u64,
        q: Arc<Queue>,
        signal: Event,
        shared: Arc<Mutex<Shared>>,
    ) -> Option<Lane> {
        let line = Arc::new(Line {
            tasks: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            closed: AtomicBool::new(false),
            held: AtomicUsize::new(0),
            koid,
        });
        let (theirs, told) = (line.clone(), q.clone());
        runtime::thread::Builder::new()
            .name("lane")
            .spawn(move || run(&theirs, &client, &told, &signal, &shared))
            .ok()?;
        q.lanes.lock().push(line.clone());
        Some(Lane { line })
    }

    /// Hands a call over: it runs after those the lane already holds.
    pub fn push(&self, task: Task, count: &Count) {
        self.line.held.fetch_add(1, Ordering::AcqRel);
        count.0.fetch_add(1, Ordering::AcqRel);
        self.line.tasks.lock().push_back(task);
        self.line.wake.notify_one();
    }

    /// Whether it holds a call, waiting or running.
    pub fn busy(&self) -> bool {
        self.line.held.load(Ordering::Acquire) > 0
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.line.closed.store(true, Ordering::Release);
        // The lock, so that a thread about to wait is not missed.
        drop(self.line.tasks.lock());
        self.line.wake.notify_one();
    }
}

/// A lane's thread: makes its calls one after the other until it is
/// closed and has none left.
fn run(line: &Line, client: &agentapp::Client, q: &Queue, signal: &Event, shared: &Mutex<Shared>) {
    loop {
        let task = {
            let mut tasks = line.tasks.lock();
            loop {
                if let Some(task) = tasks.pop_front() {
                    break task;
                }
                if line.closed() {
                    return;
                }
                tasks = line.wake.wait(tasks);
            }
        };
        let result = ask(client, &task, shared);
        q.done.lock().push_back(Done {
            id: task.id,
            name: task.name,
            args: task.args,
            outcome: Outcome::Result(result),
        });
        q.used.lock().push((line.koid, runtime::time::now_ns()));
        line.held.fetch_sub(1, Ordering::AcqRel);
        q.in_lanes.0.fetch_sub(1, Ordering::AcqRel);
        let _ = signal.signal();
        // The worker may wait for the applications to be done: the lock,
        // so that it is not missed as it goes to wait.
        drop(q.jobs.lock());
        q.wake.notify_one();
    }
}

/// Asks the application what `task` says, and gives what comes of it as
/// the language model has it (JSON text).
fn ask(client: &agentapp::Client, task: &Task, shared: &Mutex<Shared>) -> String {
    let name = &task.app.name;
    let value = |text: String| serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
    match &task.work {
        Work::Invoke { action, arguments } => {
            client.set_timeout(INVOKE_TIMEOUT_NS);
            let result = client.invoke(action.clone(), arguments.clone());
            client.set_timeout(APP_TIMEOUT_NS);
            match result {
                Ok(r) if r.ok => tools::ok(value(r.result)),
                Ok(r) => tools::error(&r.result),
                Err(_) => tools::error(&format!("{name} did not answer")),
            }
        }
        Work::State => match client.state() {
            Ok(state) => tools::ok(value(state)),
            Err(_) => tools::error(&format!("{name} did not answer")),
        },
        Work::Describe => match describe(client) {
            Ok(info) => {
                let described = tools::describe_actions(&info);
                shared.lock().set_app(&task.app.id, info);
                tools::ok(described)
            }
            Err(_) => tools::error(&format!("{name} is not answering")),
        },
    }
}
