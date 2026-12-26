// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What becomes of function calls: their results go back to the language
//! model; calls that need the user's consent wait for the shell's answer;
//! the outcome of an allowed action is told as a notice, with what the
//! action said as data ([`agent::notice`]).
//!
//! Calls of an answer that was dropped are taken out of the worker's
//! queue if they have not started (`crate::chat`). One that had started
//! runs to its end, and the model has what came of it; but if it would
//! have asked the user, ended the conversation or locked the screen, it
//! does nothing: the user had stopped the agent.
//!
//! Each call is also a step of the conversation the interface shows
//! ([`crate::thread`]), which comes further here as the call does: held
//! while the user is asked, running again once they allow it, and over as
//! it is done, fails, is declined or is dropped.
//!
//! Only the account the agent serves answers its requests: they are
//! withdrawn as the screen locks, and none is asked or answered while it
//! is ([`crate::lock`]).

use agent::notice::Notice;
use agent::said;
use agent::tools::{self, Risk};
use proto::agent::{AgentError, AgentEvent, ApprovalRequest, StepState};
use runtime::println;
use serde_json::{Value, json};

use crate::Agent;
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
            shown: self.pending.shown.clone(),
            beyond: self.pending.beyond,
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
        let Done { id, name, args, outcome, pictures } = done;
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
                Outcome::Result(r) => self.step_ended(step, &name, &args, r),
                _ => self.step(step, StepState::Failed, Some("It could not be done")),
            }
            match &outcome {
                Outcome::Result(r) => {
                    let v = outcome_value(r);
                    if v["ok"].as_bool() == Some(false) {
                        let why = v["error"].as_str().unwrap_or("it failed");
                        println!("approved action failed: {}", said::said(why));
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
        let stopped = self.chat_stopped(&id);
        let mut ending = false;
        let content = match outcome {
            Outcome::Result(r) => {
                self.step_ended(step, &name, &args, &r);
                if stopped {
                    println!("{name} ran to its end after the answer that asked for it was dropped");
                }
                r
            }
            // The user had stopped the agent meanwhile (see the module's
            // documentation).
            Outcome::End | Outcome::Approval(_) | Outcome::Lock if stopped => {
                self.step(step, StepState::Cancelled, None);
                tools::error("the user stopped you before this was done")
            }
            Outcome::End => {
                ending = true;
                tools::ok(Value::Null)
            }
            Outcome::Approval(p) => self.ask(p, step),
            Outcome::Lock => {
                let locked = match self.lock_screen() {
                    Ok(()) => tools::ok(serde_json::json!({ "locked": true })),
                    Err(e) => tools::error(e),
                };
                self.step_ended(step, &name, &args, &locked);
                locked
            }
        };
        println!("result {} {}", name, said::start(&content, 200));
        // The model has it, and goes on (`crate::chat`).
        self.chat_result(&id, &content, &pictures, ending);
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
        // Its step says what the application says this call does.
        if let Some(step) = step.filter(|_| p.titled) {
            self.feed.retitle(step, &p.action);
        }
        self.step(step, StepState::Waiting, None);
        let id = self.next_approval;
        self.next_approval += 1;
        let label = p.action.clone();
        // What would run stands for the detail, where the application
        // says it.
        let on = if p.shown.is_empty() { p.detail.clone() } else { format!("runs: {}", p.shown) };
        let reach = if p.beyond { ", beyond this computer" } else { "" };
        println!("approval {} requested: {} ({}){reach}", id, said::said(&label), said::said(&on));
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
        let Pending { name, args, copy, .. } = a.pending;
        let job = Job { id: call_id, name, args, approved: true, outside: false, copy };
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
                // Told while the conversation by voice it was asked in
                // goes on: the agent is not woken to say so.
                if self.talk.is_some() {
                    self.notice(&Notice::Expired { action: &a.pending.action });
                }
            }
        }
    }
}
