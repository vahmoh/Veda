// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The `agent` protocol for programs other than Settings, served on the
//! main loop. Who may do what is decided by the registry's identity of each
//! connection: any program may ask for the status and register its
//! abilities (through the [`crate::registrar`]); only the desktop shell
//! attaches the interface, answers approvals, wakes the agent, puts it to
//! sleep and mutes it, writes to it, stops it, and says whether it answers
//! aloud and which mode the screen shows ([`crate::thread`]). Settings' connections are handed to Settings' own
//! thread ([`crate::admin`]), as it runs as the account the agent serves
//! (the first): the agent's settings, its memory and its permissions are
//! that account's, and no other account's Settings sees or changes them.

use ::agent::deepgram;
use proto::accounts::FIRST_UID;
use proto::agent::{
    AgentConfig, AgentError, AgentEvent, AgentStatus, MemoryEdit, MemoryOverview, ModelCatalog, Permission, UiLink,
    agent,
};
use proto::init::ClientIdentity;
use runtime::object::Channel;
use runtime::println;

use crate::Agent;
use crate::ui::Ui;

/// Connections of the programs that are not system services, all of
/// them and one: the main loop waits on each, and the kernel on no more
/// than `abi::WAIT_MANY_MAX` handles at once (past that, the loop would
/// wait on none, and serve nobody again).
const MAX_CONNS: usize = 256;
const MAX_CONNS_PER_PROCESS: usize = 16;
const _: () = assert!(MAX_CONNS + 64 < abi::WAIT_MANY_MAX);

/// A client connection.
pub struct Conn {
    pub channel: Channel,
    who: ClientIdentity,
}

impl Agent {
    /// Takes the new connections (Settings' to its own thread, as it runs
    /// as the account the agent serves; another account's is refused what
    /// is that account's, as any program is).
    pub(crate) fn accept(&mut self, listener: &Channel) {
        while let Some((channel, who)) = proto::accept_with_identity(listener) {
            if who.app && who.name == "settings" && who.uid == FIRST_UID {
                self.settings.add(channel, who);
                continue;
            }
            let theirs = self.conns.values().filter(|c| c.who.koid == who.koid).count();
            let others = self.conns.values().filter(|c| !c.who.service).count();
            if !who.service && (others >= MAX_CONNS || theirs >= MAX_CONNS_PER_PROCESS) {
                println!("{} has too many connections; refused one", who.name);
                continue;
            }
            self.next_key += 1;
            self.conns.insert(self.next_key, Conn { channel, who });
        }
    }

    /// Serves every request waiting on connection `key`; `false` once it
    /// closed.
    pub(crate) fn serve(&mut self, key: u64) -> bool {
        loop {
            let Some(c) = self.conns.get(&key) else { return false };
            match c.channel.read() {
                Ok(msg) => {
                    let who = c.who.clone();
                    let reply = agent::dispatch(&mut Client { agent: self, who }, msg);
                    if let (Ok(reply), Some(c)) = (reply, self.conns.get(&key)) {
                        let _ = reply.send(&c.channel);
                    }
                }
                Err(abi::Error::ShouldWait) => return true,
                Err(_) => return false,
            }
        }
    }

    /// Connection `key` closed.
    pub(crate) fn disconnect(&mut self, key: u64) {
        if let Some(c) = self.conns.remove(&key)
            && c.who.name == "shell"
            && c.who.service
        {
            self.ui = None;
        }
    }
}

/// Requests from programs other than Settings.
struct Client<'a> {
    agent: &'a mut Agent,
    who: ClientIdentity,
}

impl Client<'_> {
    fn shell(&self) -> Result<(), AgentError> {
        if self.who.service && self.who.name == "shell" { Ok(()) } else { Err(AgentError::Denied) }
    }
}

impl agent::Server for Client<'_> {
    fn status(&mut self) -> AgentStatus {
        self.agent.status()
    }

    fn register_app(&mut self, app: Channel) -> Result<(), AgentError> {
        self.agent.registrar.register(&self.who, app)
    }

    fn attach_ui(&mut self) -> Result<UiLink, AgentError> {
        self.shell()?;
        let (ui, link) = Ui::attach()?;
        self.agent.ui = Some(ui);
        println!("interface attached");
        self.agent.publish();
        // The conversation as it stands, then the approvals that were
        // waiting when the shell (re)started: none while the screen is
        // locked, which withdraws them.
        self.agent.replay();
        let requests: Vec<_> =
            if self.agent.locked { Vec::new() } else { self.agent.approvals.iter().map(|a| a.request()).collect() };
        if let Some(ui) = &self.agent.ui {
            for request in requests {
                ui.send(AgentEvent::Approval { request });
            }
        }
        Ok(link)
    }

    fn decide(&mut self, id: u64, allow: bool, always: bool) -> Result<(), AgentError> {
        self.shell()?;
        self.agent.decide(id, allow, always)
    }

    fn wake(&mut self) -> Result<(), AgentError> {
        self.shell()?;
        // With what it needs to ask its language model: nothing for one
        // on this computer, a key for a service's or for Deepgram.
        let ready = {
            let s = self.agent.shared.lock();
            s.can_ask().unwrap_or_else(|| s.key.is_some() || !deepgram::is_deepgram(&self.agent.endpoint))
        };
        if !ready {
            self.agent.rest();
            return Err(AgentError::NoKey);
        }
        self.agent.wake("asked", true);
        Ok(())
    }

    fn sleep(&mut self) -> Result<(), AgentError> {
        self.shell()?;
        // Sent to sleep in a conversation by voice, the agent says no
        // more of what it was answering.
        if self.agent.talk.is_some() {
            self.agent.chat_drop("the user sent the agent to sleep");
        }
        self.agent.end_conversation(None);
        Ok(())
    }

    fn set_window_open(&mut self, open: bool) -> Result<(), AgentError> {
        self.shell()?;
        self.agent.window_open = open;
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) -> Result<(), AgentError> {
        self.shell()?;
        self.agent.muted = muted;
        println!("microphone {}", if muted { "muted" } else { "on" });
        if let Some(v) = &mut self.agent.voice {
            if muted {
                v.close_mic();
            } else if self.agent.session.is_some() || self.agent.talk.is_some() {
                v.open_mic();
            }
        }
        if let Some(talk) = self.agent.talk.as_mut().filter(|_| muted) {
            talk.deaf();
        }
        self.agent.update_listening();
        self.agent.publish();
        Ok(())
    }

    fn say(&mut self, text: String) -> Result<(), AgentError> {
        self.shell()?;
        self.agent.type_line(&text)
    }

    fn interrupt(&mut self) -> Result<(), AgentError> {
        self.shell()?;
        self.agent.interrupt();
        Ok(())
    }

    fn set_voice(&mut self, on: bool) -> Result<(), AgentError> {
        self.shell()?;
        self.agent.set_voice(on);
        Ok(())
    }

    fn set_mode(&mut self, mode: proto::shell::Mode) -> Result<(), AgentError> {
        self.shell()?;
        self.agent.set_mode(mode);
        Ok(())
    }

    fn config(&mut self) -> Result<AgentConfig, AgentError> {
        Err(AgentError::Denied)
    }

    fn set_config(&mut self, _config: AgentConfig) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn set_api_key(&mut self, _key: String) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn check_key(&mut self) -> Result<String, AgentError> {
        Err(AgentError::Denied)
    }

    fn catalog(&mut self) -> Result<ModelCatalog, AgentError> {
        Err(AgentError::Denied)
    }

    fn preview_voice(&mut self, _voice: String) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn memories(&mut self, _before: u64) -> Result<MemoryOverview, AgentError> {
        Err(AgentError::Denied)
    }

    fn forget(&mut self, _id: u64) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn forget_all(&mut self) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn permissions(&mut self) -> Result<Vec<Permission>, AgentError> {
        Err(AgentError::Denied)
    }

    fn revoke(&mut self, _key: String) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn edit_memory(&mut self, _edit: MemoryEdit) -> Result<u64, AgentError> {
        Err(AgentError::Denied)
    }

    fn set_memory_settings(&mut self, _learn: bool, _recall: bool, _habits: bool) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn forget_habits(&mut self) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn forget_conversation(&mut self) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn services(&mut self) -> Result<Vec<proto::agent::ThinkService>, AgentError> {
        Err(AgentError::Denied)
    }

    fn set_service_key(&mut self, _service: String, _key: String) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn service_models(&mut self, _service: String) -> Result<Vec<proto::agent::ModelChoice>, AgentError> {
        Err(AgentError::Denied)
    }
}
