// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What becomes of function calls: their results go back to the language
//! model; calls that need the user's consent wait for the shell's answer;
//! the outcome of an allowed action is told as a notice, with what the
//! action said as data ([`agent::notice`]).
//!
//! Calls the user cancelled by speaking again (`FunctionCallCancelled`) are
//! taken out of the worker's queue if they have not started; one that had
//! started runs to the end, is not answered as a call (Deepgram no longer
//! waits for it), and if it may have changed something, what it did is
//! told. A cancelled call that would have asked the user, or ended the
//! conversation, does nothing.
//!
//! Each call is also a step of the conversation the interface shows
//! ([`crate::thread`]), which comes further here as the call does: held
//! while the user is asked, running again once they allow it, and over as
//! it is done, fails, is declined or is dropped.
//!
//! Only the account the agent serves answers its requests: they are
//! withdrawn as the screen locks, and none is asked or answered while it
//! is ([`crate::lock`]).

use agent::deepgram;
use agent::notice::Notice;
use agent::said;
use agent::tools::{self, Risk};
use proto::agent::{AgentError, AgentEvent, AgentState, ApprovalRequest, StepState};
use runtime::println;
use serde_json::{Value, json};

use crate::Agent;
use crate::voice::Voice;
use crate::worker::{Done, Job, Outcome, Pending};

/// An approval request expires after this long.
const APPROVAL_TTL_NS: u64 = 180_000_000_000;

/// An action waiting for the user.
pub struct Approval {
    pub id: u64,
    pub pending: Pending,
    pub created: u64,
    /// Its step of the conversation ([`crate::thread`]), if it has one.
    pub step: Option<u64>,
}

/// An action the user allowed, which runs: what it is, as the agent is
/// told of its outcome, and its step of the conversation.
pub struct Allowed {
    pub label: String,
    pub step: Option<u64>,
}

impl Approval {
    /// The request as the shell shows it.
    pub fn request(&self) -> ApprovalRequest {
        ApprovalRequest {
            id: self.id,
            app: self.pending.app.clone(),
            action: self.pending.action.clone(),
            detail: self.pending.detail.clone(),
            risk: self.pending.risk,
            allow_always: self.pending.always,
        }
    }
}

/// A call's result (JSON text) as a value; one that is not JSON is the
/// text.
fn outcome_value(result: &str) -> Value {
    serde_json::from_str(result).unwrap_or_else(|_| Value::String(result.to_string()))
}

impl Agent {
    /// A call finished: its result goes to the language model, an approval
    /// is asked for, or an allowed action's outcome is told.
    pub(crate) fn finished(&mut self, done: Done) {
        let Done { id, name, args, outcome } = done;
        // Words from outside the system reach the model with the result (or
        // with the notice that tells it), and stay in what it reads: what it
        // would remember for the rest of the conversation is asked about
        // first, unless it is in the user's own words.
        if matches!(outcome, Outcome::Result(_)) && tools::reads_outside(&name, &args) {
            self.outside = true;
        }
        if let Some(Allowed { label, step }) = self.approved.remove(&id) {
            // An approved action: tell the agent how it went (a result can
            // be a failure: the file was gone by then, say).
            match &outcome {
                Outcome::Result(r) => self.step_ended(step, r),
                _ => self.step(step, StepState::Failed, Some("It could not be done")),
            }
            match &outcome {
                Outcome::Result(r) => {
                    let v = outcome_value(r);
                    if v["ok"].as_bool() == Some(false) {
                        let why = v["error"].as_str().unwrap_or("it failed");
                        println!("approved action failed: {why}");
                        self.notice(&Notice::Failed { action: &label, error: why });
                    } else {
                        self.notice(&Notice::Done { action: &label, result: &v["result"] });
                    }
                }
                _ => self.notice(&Notice::NotDone { action: &label }),
            }
            return;
        }
        self.calls_in_flight = self.calls_in_flight.saturating_sub(1);
        let step = self.take_step(&id);
        if self.session.as_ref().is_some_and(|s| s.cancelled.contains(&id)) {
            // It ran to its end all the same; what would have asked the
            // user, or ended the conversation, did nothing.
            match &outcome {
                Outcome::Result(r) => self.step_ended(step, r),
                _ => self.step(step, StepState::Cancelled, None),
            }
            if let Outcome::Result(r) = &outcome
                && tools::changes_something(&name, &args)
            {
                println!("{name} ran although the user had moved on");
                self.notice(&Notice::RanAnyway { function: &name, outcome: &outcome_value(r) });
            }
            return;
        }
        let mut ending = false;
        let content = match outcome {
            Outcome::Result(r) => {
                self.step_ended(step, &r);
                r
            }
            Outcome::End => {
                if let Some(s) = &mut self.session {
                    s.request_end(runtime::time::now_ns());
                }
                ending = true;
                tools::ok(Value::Null)
            }
            Outcome::Approval(p) => self.ask(p, step),
            Outcome::Lock => {
                let locked = match self.lock_screen() {
                    Ok(()) => tools::ok(serde_json::json!({ "locked": true })),
                    Err(e) => tools::error(e),
                };
                self.step_ended(step, &locked);
                locked
            }
        };
        println!("result {} {}", name, said::start(&content, 200));
        if self.direct() {
            // A model the agent asks itself has it, and goes on
            // (`crate::chat`).
            self.chat_result(&id, &content, ending);
            return;
        }
        self.send(&deepgram::function_response(&id, &name, &content));
        if self.calls_in_flight == 0 && self.state == AgentState::Thinking {
            // The language model has all it asked for: its answer is due.
            // What it said before the call may still be playing.
            if self.voice.as_ref().is_some_and(Voice::speaking) {
                self.set_state(AgentState::Speaking, "");
            }
            self.expect_answer(runtime::time::now_ns());
        }
    }

    /// The user cancelled these calls by speaking again (see the module
    /// documentation).
    pub(crate) fn cancel_calls(&mut self, ids: Vec<String>) {
        let taken = self.worker.cancel(&ids);
        if !taken.is_empty() {
            println!("{} call(s) cancelled before they ran", taken.len());
        }
        self.calls_in_flight = self.calls_in_flight.saturating_sub(taken.len());
        for call in &taken {
            let step = self.take_step(call);
            self.step(step, StepState::Cancelled, None);
        }
        if let Some(s) = &mut self.session {
            s.cancelled.extend(ids.into_iter().filter(|id| !taken.contains(id)));
        }
    }

    /// Asks the user (through the shell) to approve an action, whose step
    /// of the conversation is `step`; returns the function result that
    /// tells the agent to wait.
    fn ask(&mut self, p: Pending, step: Option<u64>) -> String {
        if self.ui.is_none() {
            self.step(step, StepState::Failed, Some("The screen is not available to ask you"));
            return tools::error("this needs the user's approval on screen, but the screen is not available");
        }
        // Nobody answers for the account the agent serves while the
        // screen is locked, nor in another account's session.
        if self.locked {
            self.step(step, StepState::Failed, Some("The screen is locked"));
            return tools::error("this needs the user's approval on screen, but the screen is locked");
        }
        self.step(step, StepState::Waiting, None);
        let id = self.next_approval;
        self.next_approval += 1;
        let label = p.action.clone();
        println!("approval {} requested: {} ({})", id, said::said(&label), said::said(&p.detail));
        let approval = Approval { id, pending: p, created: runtime::time::now_ns(), step };
        let request = approval.request();
        self.approvals.push(approval);
        if let Some(ui) = &self.ui
            && !ui.send(AgentEvent::Approval { request })
        {
            self.ui = None;
        }
        self.publish();
        json!({
            "ok": false,
            "waiting_for_approval": true,
            "message": "The system is asking the user to allow this on screen. Tell them briefly; the outcome will follow.",
            "action": label,
        })
        .to_string()
    }

    /// The user's answer to approval request `id` (`always`: allow such
    /// actions for good, if they are sensitive).
    pub(crate) fn decide(&mut self, id: u64, allow: bool, always: bool) -> Result<(), AgentError> {
        // None waits while the screen is locked ([`Agent::withdraw_approvals`]);
        // an answer that comes then is not the user's.
        if self.locked {
            return Err(AgentError::Denied);
        }
        let i = self.approvals.iter().position(|a| a.id == id).ok_or(AgentError::NotFound)?;
        let a = self.approvals.remove(i);
        if let Some(ui) = &self.ui {
            let _ = ui.send(AgentEvent::ApprovalDone { id });
        }
        self.publish();
        let label = a.pending.action.clone();
        println!("approval {} {}: {}", id, if allow { "allowed" } else { "declined" }, said::said(&label));
        if !allow {
            self.step(a.step, StepState::Declined, None);
            self.notice(&Notice::Declined { action: &label });
            return Ok(());
        }
        self.step(a.step, StepState::Running, None);
        if always && a.pending.always {
            let mut s = self.shared.lock();
            if s.permissions.allow_always(&a.pending.key, &format!("{}: {}", a.pending.app, label), Risk::Sensitive) {
                s.save_permissions();
            }
        }
        let call_id = format!("approved-{id}");
        self.approved.insert(call_id.clone(), Allowed { label, step: a.step });
        let job = Job { id: call_id, name: a.pending.name, args: a.pending.args, approved: true, outside: false };
        self.worker.submit(job);
        Ok(())
    }

    /// Withdraws every request, as the screen locks: whoever unlocks it
    /// next, the user or another account, answers none of them, and the
    /// shell takes their cards away.
    pub(crate) fn withdraw_approvals(&mut self) {
        if self.approvals.is_empty() {
            return;
        }
        for a in core::mem::take(&mut self.approvals) {
            if let Some(ui) = &self.ui {
                let _ = ui.send(AgentEvent::ApprovalDone { id: a.id });
            }
            println!("approval {} withdrawn: the screen is locked", a.id);
            self.step(a.step, StepState::Cancelled, Some("The screen was locked"));
        }
        self.publish();
    }

    /// Withdraws the requests nobody answered in time.
    pub(crate) fn expire_approvals(&mut self, now: u64) {
        let expired: Vec<u64> =
            self.approvals.iter().filter(|a| now - a.created > APPROVAL_TTL_NS).map(|a| a.id).collect();
        for id in expired {
            if let Some(i) = self.approvals.iter().position(|a| a.id == id) {
                let a = self.approvals.remove(i);
                if let Some(ui) = &self.ui {
                    let _ = ui.send(AgentEvent::ApprovalDone { id });
                }
                self.step(a.step, StepState::Cancelled, Some("Nobody answered in time"));
                if self.session.is_some() {
                    self.notice(&Notice::Expired { action: &a.pending.action });
                }
            }
        }
    }
}
