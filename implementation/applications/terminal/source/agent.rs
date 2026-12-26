// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Terminal for the voice agent: what it shows (the latest output, the
//! folder it is in, the command running) and what it does (running a
//! command line as the user would type it, waiting for one that takes
//! long, stopping it, clearing the screen, the text size), through the
//! same paths as the keyboard.
//!
//! Running a command line takes the user's consent. Before they are asked,
//! the Terminal says what the line would do (`agent_preview`), as
//! `terminal::classify` reads it: the line itself, for the question to
//! show it as it is; how much it matters; whether it reaches beyond this
//! computer, as `git push` does; where it can tell, what that is in plain
//! words ("Publish v0.1.0 to example.org/project"); and, of a line that
//! only compiles and runs programs given by their path, where it builds
//! and what it starts, since the user is not asked about such work in a
//! folder they trust (Settings → Agent).
//!
//! The user may allow command lines once and for all ("always allow").
//! That covers only those that look or change something without losing
//! anything. One that deletes, replaces, moves or ends something, forgets
//! the history or runs a program is said to be destructive, and is asked
//! about every time. What a line does can change after it was said (a
//! file is there now that it would replace, or the folder is another), so
//! such a line runs only if this was said of it, in the folder it is in
//! ([`Terminal::warned`]).
//!
//! A command the agent started it may stop as it likes. One the user
//! started is theirs: stopping it can lose what it was doing, so they are
//! asked, about the command by its line, and nothing is stopped if another
//! runs by then.
//!
//! Command lines read back by the agent have Wi-Fi passwords hidden, as in
//! the command history.
//!
//! The Terminal does not stand still while a command of the agent's runs:
//! it starts the command, goes on drawing what it prints, and answers the
//! agent when the command ends, or after ten seconds if it has not
//! ([`AgentRun`]; `ui::agent::AgentServer`). A command that takes longer
//! (a build, the tests) is waited for with `wait_for_command`, in the
//! same way, while the agent works in other applications.

use terminal::classify::{Effect, Reach};
use terminal::syntax::redact;
use ui::agent::{
    self, Action, AppAgentInfo, Preview, Risk, Value, arg_f64, arg_opt_int, arg_str, clip, json, show_path,
};

use crate::{DEFAULT_FONT_SIZE, Terminal};

/// The longest command line the agent may run: short enough for the
/// approval card to show all of it.
const MAX_COMMAND: usize = 80;
/// What the command of `run_command` is.
const COMMAND_PARAM: &str = "The command line exactly as the user would type it: one line of at most 80 characters, \
                             such as ls ~/Documents. It runs in the terminal's current folder (cd changes it). To \
                             copy, move or pack files, Files' actions, which never replace anything, are better. \
                             Returns what it printed, waiting up to 10 seconds; a longer command keeps running.";
/// How many command lines the Terminal remembers having called
/// destructive: more than the agent asks about at once.
const MAX_WARNED: usize = 16;
/// How long `run_command` waits for the command (an application has 30
/// seconds to answer the agent; most commands finish well within this).
const RUN_WAIT_NS: u64 = 10_000_000_000;
/// How long `wait_for_command` waits unless asked otherwise, and at most
/// (seconds): within the time an application has to answer.
const WAIT_SECS: i64 = 20;
const MAX_WAIT_SECS: i64 = 25;
/// How long `interrupt` waits for the command to stop.
const STOP_WAIT_NS: u64 = 1_000_000_000;
/// The most output the agent gets at once (bytes).
const MAX_OUTPUT: usize = 6000;
/// The most output in the state (bytes).
const STATE_OUTPUT: usize = 2500;
/// The lines of output `read_output` returns unless asked for more, and the
/// most it returns.
const READ_LINES: i64 = 40;
const MAX_READ_LINES: i64 = 200;

/// A command of the agent's that runs: the agent is answered once it
/// ends, or at `until`.
pub(crate) struct AgentRun {
    /// The command line as the agent may read it.
    shown: String,
    /// The line of the screen its output starts on, for a command the
    /// agent has just started; for one it waits for, the latest output is
    /// what it is told.
    from: Option<u64>,
    until: u64,
}

impl AgentRun {
    /// When the agent is answered at the latest.
    pub(crate) fn until(&self) -> u64 {
        self.until
    }
}

pub fn info() -> AppAgentInfo {
    agent::info(
        "A terminal with vsh, the Veda command shell: it runs commands for files, programs, the network and the \
         system, and shows what they print.",
        vec![
            Action::new("run_command", "Runs a command in the terminal")
                .param("command", "string", COMMAND_PARAM, true)
                .risk(Risk::Sensitive)
                .previews()
                .build(),
            Action::new("read_output", "Returns the terminal's latest output and whether a command is still running")
                .param("lines", "integer", "How many lines from the end (40 by default, at most 200)", false)
                .build(),
            Action::new(
                "wait_for_command",
                "Waits for the command that is running to end, and returns its latest output and exit status",
            )
            .param("seconds", "integer", "How long to wait at most (20 by default, at most 25)", false)
            .build(),
            Action::new("interrupt", "Stops the command that is running, like Ctrl+C, if the agent started it").build(),
            Action::new("stop_command", "Stops a command the user started, like Ctrl+C")
                .param("command", "string", "The command line that is running, as read_app tells it", true)
                .risk(Risk::Destructive)
                .build(),
            Action::new("clear_screen", "Clears the terminal's screen, like Ctrl+L (the command history stays)")
                .build(),
            Action::new("set_text_size", "Changes the size of the terminal's text")
                .param("points", "number", "The size in points, 9 to 28 (14 is normal)", true)
                .build(),
        ],
    )
}

/// `text`, or its start and its end when it is longer than `max` bytes
/// (whole lines, with a note of how many were left out).
fn clip_middle(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_string(), false);
    }
    let lines: Vec<&str> = text.lines().collect();
    // Whole lines from the start (about two thirds), then from the end.
    let (mut head, mut size) = (0, 0);
    while head < lines.len() && size + lines[head].len() < max * 2 / 3 {
        size += lines[head].len() + 1;
        head += 1;
    }
    let (mut tail, mut tail_size) = (lines.len(), 0);
    while tail > head && tail_size + lines[tail - 1].len() < max / 3 {
        tail_size += lines[tail - 1].len() + 1;
        tail -= 1;
    }
    let mut out = String::new();
    for l in &lines[..head] {
        out.push_str(l);
        out.push('\n');
    }
    if head == 0 {
        // A first line longer than all that: its start.
        out.push_str(clip(lines[0], max / 2).0);
        out.push_str("\u{2026}\n");
        head = 1;
    }
    if tail > head {
        out.push_str(&format!("[{} lines left out]\n", tail - head));
    }
    for l in &lines[tail.max(head)..] {
        out.push_str(l);
        out.push('\n');
    }
    (out, true)
}

pub fn state(t: &Terminal) -> Value {
    let (output, earlier) = t.tail(usize::MAX, STATE_OUTPUT);
    let mut v = json!({ "folder": t.folder(), "running": t.running() });
    if t.job.is_none() {
        v["last_exit_status"] = json!(t.last_status);
    }
    if !t.line.is_empty() {
        v["typed"] = json!(redact(t.line.text()));
    }
    v["output"] = output.into();
    v["earlier_lines"] = earlier.into();
    v["text_size"] = agent::number(t.font_size);
    v
}

impl Terminal {
    /// The working folder as it reads aloud (as of the last command while
    /// one runs).
    fn folder(&self) -> String {
        show_path(self.shell.as_ref().map_or(self.cwd.as_str(), |s| s.cwd.as_str()))
    }

    /// What the agent can do about the command that runs.
    fn can_do(&self) -> String {
        let stops = match &self.job {
            Some(job) if !job.is_agents => "stop_command stops it, once the user allows it",
            _ => "interrupt stops it",
        };
        format!("wait_for_command waits for it, read_output shows what it prints, {stops}")
    }

    /// The command running and for how long, or null.
    fn running(&self) -> Value {
        match &self.job {
            Some(job) if !job.finished() => json!({
                "command": job.shown.as_str(),
                "seconds": runtime::time::now_ns().saturating_sub(job.started) / 1_000_000_000,
            }),
            _ => Value::Null,
        }
    }

    /// Line `abs` of the screen as text (a command line as the agent may
    /// read it).
    fn line_text(&self, abs: u64) -> String {
        if let Ok(i) = self.echoes.binary_search_by_key(&abs, |(line, _)| *line) {
            return self.echoes[i].1.clone();
        }
        let text: String = self.screen.line(abs).unwrap_or(&[]).iter().map(|c| c.ch).collect();
        text.trim_end().to_string()
    }

    /// Lines `from..to` of the screen as text.
    fn text(&self, from: u64, to: u64) -> String {
        let mut out = String::new();
        for abs in from.max(self.screen.base())..to.min(self.screen.end()) {
            out.push_str(&self.line_text(abs));
            out.push('\n');
        }
        out
    }

    /// The last `lines` lines of the screen, at most `max` bytes of them,
    /// and how many lines come before them.
    fn tail(&self, lines: usize, max: usize) -> (String, u64) {
        let (base, end) = (self.screen.base(), self.screen.end());
        let (mut start, mut size) = (end, 0);
        while start > base && ((end - start) as usize) < lines {
            let len = self.line_text(start - 1).len() + 1;
            if size + len > max {
                break;
            }
            size += len;
            start -= 1;
        }
        if start == end && end > base && lines > 0 {
            // A last line longer than all that: its end.
            let line = self.line_text(end - 1);
            let mut cut = line.len() - max.min(line.len());
            while !line.is_char_boundary(cut) {
                cut += 1;
            }
            return (format!("\u{2026}{}\n", &line[cut..]), end - 1 - base);
        }
        (self.text(start, end), start - base)
    }

    /// What the agent is told of the command it runs, once the command
    /// has ended or has run for ten seconds.
    pub(crate) fn agent_finished(&mut self) -> Option<Result<Value, String>> {
        self.collect();
        let finished = self.job.is_none();
        if !finished && self.agent_run.as_ref().is_some_and(|run| runtime::time::now_ns() < run.until) {
            return None;
        }
        let AgentRun { shown, from, .. } = self.agent_run.take()?;
        let (output, cut) = match from {
            Some(from) => clip_middle(&self.text(from, self.screen.end()), MAX_OUTPUT),
            None => (self.tail(READ_LINES as usize, MAX_OUTPUT).0, false),
        };
        let mut v = json!({ "command": shown, "finished": finished, "output": output });
        if cut {
            v["output_cut_short"] = json!(true);
        }
        if finished {
            v["exit_status"] = json!(self.last_status);
            v["folder"] = json!(self.folder());
        } else {
            v["note"] = json!(format!("it is still running: {}", self.can_do()));
        }
        Some(Ok(v))
    }

    /// What running a command line for the agent would do: the line as
    /// it is, how much it matters, whether it reaches beyond this
    /// computer, and what that is in plain words, where the Terminal can
    /// tell.
    pub(crate) fn agent_preview(&mut self, action: &str, args: &Value) -> Preview {
        let mut preview = agent::no_preview();
        if action != "run_command" {
            return preview;
        }
        self.collect();
        let command = match self.runnable(args) {
            Ok(command) => command,
            Err(why) => return Preview { refused: why, ..preview },
        };
        preview.shown = redact(command);
        // While a command runs, nobody can tell what the line would find.
        let mut effect = Effect::Destroys;
        if let Some(shell) = self.shell.as_mut() {
            let verdict = shell.judge(command);
            if let Some(name) = verdict.missing {
                let why = format!(
                    "there is no command or program called {name} here: help lists the commands, and an \
                     application's action may do it instead"
                );
                return Preview { refused: why, ..agent::no_preview() };
            }
            effect = verdict.effect;
            preview.beyond = verdict.reach == Reach::Beyond;
            preview.work = verdict.work;
            preview.title = shell.says(command).unwrap_or_default();
        }
        // What was last said of a line is what counts.
        let line = self.here(command);
        self.warned.retain(|warned| *warned != line);
        if effect == Effect::Destroys {
            preview.risk = Risk::Destructive;
            if self.warned.len() == MAX_WARNED {
                self.warned.pop_front();
            }
            self.warned.push_back(line);
        }
        preview
    }

    /// The command line of a call, or why it cannot run now.
    fn runnable<'a>(&self, args: &'a Value) -> Result<&'a str, String> {
        let command = arg_str(args, "command")?.trim();
        if command.is_empty() {
            return Err("which command? Give the command line to run".into());
        }
        if command.chars().any(char::is_control) {
            return Err("the command must be a single line".into());
        }
        if command.chars().count() > MAX_COMMAND {
            return Err(format!("the command is longer than {MAX_COMMAND} characters; run it in shorter steps"));
        }
        if let Some(job) = &self.job {
            return Err(format!("\u{201c}{}\u{201d} is still running: {}", job.shown, self.can_do()));
        }
        Ok(command)
    }

    /// `command` with the folder it would run in.
    fn here(&self, command: &str) -> (String, String) {
        (self.shell.as_ref().map_or(&self.cwd, |s| &s.cwd).clone(), command.to_string())
    }

    pub(crate) fn agent_invoke(&mut self, action: &str, args: &Value) -> Result<Value, String> {
        self.collect();
        match action {
            "run_command" => {
                let command = self.runnable(args)?;
                // What may lose something runs only if that was said of it
                // (read as the shell will run it, now): the user may have
                // allowed for good what loses nothing.
                if self.shell.as_mut().is_none_or(|shell| shell.classify(command) == Effect::Destroys)
                    && !self.warned.contains(&self.here(command))
                {
                    return Err("what this command line would do has changed since it was asked about (the \
                                folder, or a file that is there now): run it again"
                        .into());
                }
                let shown = redact(command);
                // What the user was typing waits while the agent's command
                // runs.
                let typed = core::mem::take(&mut self.line);
                self.hsearch = None;
                self.line.set(command);
                // As Enter does: the line is echoed and starts.
                self.submit();
                if let Some(job) = &mut self.job {
                    job.is_agents = true;
                }
                let from = self.echoes.back().map_or(self.screen.end(), |(line, _)| line + 1);
                self.line = typed;
                // The window goes on while it runs: the agent has its
                // answer when it ends (`Terminal::agent_finished`).
                let until = runtime::time::now_ns().saturating_add(RUN_WAIT_NS);
                self.agent_run = Some(AgentRun { shown, from: Some(from), until });
                Ok(Value::Null)
            }
            "wait_for_command" => {
                let seconds = arg_opt_int(args, "seconds")?.unwrap_or(WAIT_SECS).clamp(1, MAX_WAIT_SECS) as u64;
                // None runs: what the last one left.
                let Some(shown) = self.job.as_ref().map(|j| j.shown.clone()) else {
                    return self.agent_invoke("read_output", &json!({}));
                };
                let until = runtime::time::now_ns().saturating_add(seconds * 1_000_000_000);
                self.agent_run = Some(AgentRun { shown, from: None, until });
                Ok(Value::Null)
            }
            "read_output" => {
                let lines = arg_opt_int(args, "lines")?.unwrap_or(READ_LINES).clamp(1, MAX_READ_LINES) as usize;
                let (output, earlier) = self.tail(lines, MAX_OUTPUT);
                let mut v = json!({
                    "output": output,
                    "earlier_lines": earlier,
                    "folder": self.folder(),
                    "running": self.running(),
                });
                if self.job.is_none() {
                    v["last_exit_status"] = json!(self.last_status);
                }
                Ok(v)
            }
            "interrupt" | "stop_command" => {
                let Some(job) = &self.job else {
                    return Err("no command is running in the terminal".into());
                };
                let shown = job.shown.clone();
                if action == "interrupt" && !job.is_agents {
                    return Err(format!(
                        "the user started \u{201c}{shown}\u{201d}: stop_command stops it, once they allow it"
                    ));
                }
                if action == "stop_command" && arg_str(args, "command")?.trim() != shown.trim() {
                    return Err(format!("another command is running: \u{201c}{shown}\u{201d}"));
                }
                self.interrupt();
                let stopped = self.wait_for_job(STOP_WAIT_NS);
                let mut v = json!({ "command": shown, "stopped": stopped });
                if !stopped {
                    v["note"] = json!(
                        "it is waiting for something it cannot leave at once (such as the network) and stops when \
                         that ends"
                    );
                }
                Ok(v)
            }
            "clear_screen" => {
                self.clear_screen();
                Ok(json!({ "cleared": true }))
            }
            "set_text_size" => {
                let points = arg_f64(args, "points")? as f32;
                self.font_size = if points <= 0.0 { DEFAULT_FONT_SIZE } else { points.clamp(9.0, 28.0) };
                Ok(json!({ "text_size": agent::number(self.font_size) }))
            }
            other => Err(format!("the Terminal has no action called {other}")),
        }
    }
}
