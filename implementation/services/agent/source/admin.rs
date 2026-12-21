// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Serving Settings: the agent's configuration, the keys for the language
//! model services and their models, memory and permissions.
//!
//! Only the Settings application gets here (the main loop checks the
//! registry's identity of every connection). Its requests may wait on the
//! network — a service is asked for its models, which also says whether
//! the key works — so
//! they are served off the main loop, on one thread for all of Settings'
//! connections (Settings opens one for each change it makes for the
//! agent), in turn, sharing the agent's state.

use std::sync::Arc;

use ::agent::config::{self, Config};
use ::agent::memory::{self, Moment};
use ::agent::think::Service;
use abi::{WaitItem, signals};
use proto::agent::{
    AgentConfig, AgentError, AgentStatus, MemoryEdit, MemoryOverview, ModelChoice, Permission, ThinkService, UiLink,
    agent,
};
use proto::init::ClientIdentity;
use runtime::object::{Channel, Event};
use runtime::sync::Mutex;
use runtime::time::Duration;

use crate::registrar::Registrar;
use crate::shared::Shared;

const NET_TIMEOUT: Duration = Duration::from_secs(15);
/// Settings' connections served at once; one beyond them is closed.
const MAX_CONNECTIONS: usize = 16;

/// Logs how long a request to a service took (the path only: queries can
/// be long).
fn log_fetch(url: &str, start: u64, bytes: Option<usize>) {
    let ms = (runtime::time::now_ns() - start) / 1_000_000;
    let path = url.split('?').next().unwrap_or(url);
    match bytes {
        Some(b) => println!("{path}: {b} bytes in {ms} ms"),
        None => println!("{path}: failed after {ms} ms"),
    }
}

/// New Settings connections, handed from the main loop to Settings'
/// thread.
struct Incoming {
    channels: Mutex<Vec<(Channel, ClientIdentity)>>,
    /// Signalled when one is added.
    added: Event,
}

/// The main loop's handle on Settings' thread.
pub struct SettingsServer(Arc<Incoming>);

impl SettingsServer {
    /// Starts the thread that serves Settings.
    pub fn start(
        shared: Arc<Mutex<Shared>>,
        status: Arc<Mutex<AgentStatus>>,
        registrar: Registrar,
    ) -> Option<SettingsServer> {
        let added = Event::create().ok()?;
        let incoming = Arc::new(Incoming {
            channels: Mutex::new(Vec::new()),
            added: Event::from_handle(added.0.duplicate(None).ok()?),
        });
        let theirs = incoming.clone();
        let admin = Admin { shared, status, registrar };
        runtime::thread::Builder::new().name("settings").spawn(move || serve(&theirs, &admin, &added)).ok()?;
        Some(SettingsServer(incoming))
    }

    /// Serves a connection from Settings (`who`).
    pub fn add(&self, channel: Channel, who: ClientIdentity) {
        self.0.channels.lock().push((channel, who));
        let _ = self.0.added.signal();
    }
}

/// Settings' thread: serves every request of every connection, in turn.
fn serve(incoming: &Incoming, admin: &Admin, added: &Event) {
    let mut conns: Vec<(Channel, ClientIdentity)> = Vec::new();
    let mut items: Vec<WaitItem> = Vec::new();
    loop {
        // Cleared before the connections are taken, so that one added
        // meanwhile signals again.
        let _ = added.clear();
        for (channel, who) in incoming.channels.lock().drain(..) {
            if conns.len() < MAX_CONNECTIONS {
                conns.push((channel, who));
            } else {
                println!("too many connections from Settings; one is closed");
            }
        }
        items.clear();
        items.push(WaitItem { handle: added.raw(), signals: signals::SIGNALED, ..Default::default() });
        items.extend(conns.iter().map(|(c, _)| WaitItem {
            handle: c.raw(),
            signals: signals::READABLE | signals::PEER_CLOSED,
            ..Default::default()
        }));
        let _ = runtime::object::wait_many(&mut items, abi::DEADLINE_INFINITE);
        // The connections' items follow the event's, in order.
        let mut item = items.iter().skip(1);
        conns.retain(|(channel, who)| {
            let observed = item.next().map_or(0, |it| it.observed);
            let open = observed == 0 || serve_connection(admin, channel, who);
            open && (observed & signals::PEER_CLOSED == 0 || observed & signals::READABLE != 0)
        });
    }
}

/// Answers every request waiting on one connection; `false` once it closed.
fn serve_connection(admin: &Admin, channel: &Channel, who: &ClientIdentity) -> bool {
    loop {
        match channel.read() {
            Ok(msg) => {
                if let Ok(reply) = agent::dispatch(&mut Session { admin, who }, msg) {
                    let _ = reply.send(channel);
                }
            }
            Err(abi::Error::ShouldWait) => return true,
            Err(_) => return false,
        }
    }
}

/// What serving Settings shares with the agent.
struct Admin {
    shared: Arc<Mutex<Shared>>,
    status: Arc<Mutex<AgentStatus>>,
    registrar: Registrar,
}

/// One request from Settings (`who`).
struct Session<'a> {
    admin: &'a Admin,
    who: &'a ClientIdentity,
}

/// The configuration as Settings sees it.
pub fn to_message(c: &Config) -> AgentConfig {
    AgentConfig {
        enabled: c.enabled,
        name: c.name.clone(),
        think_provider: c.think_provider.clone(),
        think_model: c.think_model.clone(),
        listen_for_name: c.listen_for_name,
        idle_timeout_s: c.idle_timeout_s,
    }
}

impl agent::Server for Session<'_> {
    fn status(&mut self) -> AgentStatus {
        self.admin.status.lock().clone()
    }

    /// Settings offers the agent its own actions like any application.
    fn register_app(&mut self, app: Channel) -> Result<(), AgentError> {
        self.admin.registrar.register(self.who, app)
    }

    fn attach_ui(&mut self) -> Result<UiLink, AgentError> {
        Err(AgentError::Denied)
    }

    fn decide(&mut self, _id: u64, _allow: bool, _always: bool) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn wake(&mut self) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn sleep(&mut self) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn set_window_open(&mut self, _open: bool) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn set_muted(&mut self, _muted: bool) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn say(&mut self, _text: String) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn interrupt(&mut self) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn set_voice(&mut self, _on: bool) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn set_mode(&mut self, _mode: proto::shell::Mode) -> Result<(), AgentError> {
        Err(AgentError::Denied)
    }

    fn config(&mut self) -> Result<AgentConfig, AgentError> {
        Ok(to_message(&self.admin.shared.lock().config))
    }

    fn set_config(&mut self, c: AgentConfig) -> Result<(), AgentError> {
        let mut s = self.admin.shared.lock();
        let new = Config {
            enabled: c.enabled,
            name: c.name.trim().to_string(),
            think_provider: c.think_provider,
            think_model: c.think_model,
            listen_for_name: c.listen_for_name,
            idle_timeout_s: c.idle_timeout_s,
        };
        if let Err(e) = new.validate() {
            println!("refused settings: {}", e);
            return Err(AgentError::BadConfig);
        }
        s.config = new;
        s.save_config();
        println!("settings changed");
        Ok(())
    }

    fn memories(&mut self, before: u64) -> Result<MemoryOverview, AgentError> {
        Ok(memory::admin::overview(&self.admin.shared.lock().memory, before))
    }

    fn forget(&mut self, id: u64) -> Result<(), AgentError> {
        let mut s = self.admin.shared.lock();
        if !s.memory.forget(id) {
            return Err(AgentError::NotFound);
        }
        s.save_memory_changed();
        Ok(())
    }

    fn forget_all(&mut self) -> Result<(), AgentError> {
        let mut s = self.admin.shared.lock();
        s.memory.forget_all();
        s.save_memory_changed();
        println!("memory erased");
        Ok(())
    }

    fn edit_memory(&mut self, edit: MemoryEdit) -> Result<u64, AgentError> {
        let today = crate::worker::today();
        let now = runtime::time::unix_time_ns() / 1_000_000_000;
        let mut s = self.admin.shared.lock();
        let id = memory::admin::edit(&mut s.memory, &edit, &Moment { now, today: &today, said: "" })?;
        s.save_memory_changed();
        Ok(id)
    }

    fn set_memory_settings(&mut self, learn: bool, recall: bool, habits: bool) -> Result<(), AgentError> {
        let mut s = self.admin.shared.lock();
        s.memory.settings = memory::Settings { learn, recall, habits };
        s.save_memory_changed();
        println!("memory: learning {learn}, using memories {recall}, noting habits {habits}");
        Ok(())
    }

    fn forget_habits(&mut self) -> Result<(), AgentError> {
        let mut s = self.admin.shared.lock();
        s.memory.forget_habits();
        s.save_memory_changed();
        Ok(())
    }

    fn forget_conversation(&mut self) -> Result<(), AgentError> {
        let mut s = self.admin.shared.lock();
        s.memory.forget_turns();
        s.save_memory_changed();
        Ok(())
    }

    fn services(&mut self) -> Result<Vec<ThinkService>, AgentError> {
        let s = self.admin.shared.lock();
        let shown = |service: Service| {
            let key = s.service_key(service);
            ThinkService {
                id: service.id().to_string(),
                name: service.name().to_string(),
                model: service.model().to_string(),
                has_key: key.is_some(),
                key_hint: key.map(config::key_hint).unwrap_or_default(),
            }
        };
        Ok(Service::ALL.into_iter().map(shown).collect())
    }

    fn set_service_key(&mut self, service: String, key: String) -> Result<(), AgentError> {
        let service = Service::of(&service).ok_or(AgentError::NotFound)?;
        let key = key.trim().to_string();
        let mut s = self.admin.shared.lock();
        if key.is_empty() {
            s.set_service_key(service, None);
            println!("{} key removed", service.name());
            return Ok(());
        }
        if !service.valid_key(&key) {
            return Err(AgentError::BadConfig);
        }
        s.set_service_key(service, Some(key));
        println!("{} key stored", service.name());
        Ok(())
    }

    /// The service is asked with the key: that it answers says the key
    /// works.
    fn service_models(&mut self, service: String) -> Result<Vec<ModelChoice>, AgentError> {
        let service = Service::of(&service).ok_or(AgentError::NotFound)?;
        let (endpoint, key) = {
            let s = self.admin.shared.lock();
            (s.endpoint(service).to_string(), s.sent_key(service))
        };
        let request = service.models(&endpoint, &key.ok_or(AgentError::NoKey)?);
        let headers: Vec<(&str, &str)> = request.headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
        let start = runtime::time::now_ns();
        let r = web::http::fetch("GET", &request.url, &headers, &[], NET_TIMEOUT, 4 << 20);
        log_fetch(&request.url, start, r.as_ref().map(|r| r.body.len()).ok());
        match r {
            Ok(r) if r.status == 401 || r.status == 403 => Err(AgentError::BadKey),
            Ok(r) if (200..300).contains(&r.status) => Ok(service
                .listed(&r.text())
                .into_iter()
                .map(|(id, name)| ModelChoice { id, name, provider: service.id().to_string(), detail: String::new() })
                .collect()),
            Ok(r) => {
                println!("{} answered {} for its models", service.name(), r.status);
                Err(AgentError::Network)
            }
            Err(e) => {
                println!("cannot reach {}: {}", service.name(), e);
                Err(AgentError::Network)
            }
        }
    }

    fn permissions(&mut self) -> Result<Vec<Permission>, AgentError> {
        let s = self.admin.shared.lock();
        Ok(s.permissions.list().into_iter().map(|(key, label)| Permission { key, label }).collect())
    }

    fn revoke(&mut self, key: String) -> Result<(), AgentError> {
        let mut s = self.admin.shared.lock();
        if !s.permissions.revoke(&key) {
            return Err(AgentError::NotFound);
        }
        s.save_permissions();
        Ok(())
    }

    fn trusted(&mut self) -> Result<Vec<String>, AgentError> {
        Ok(self.admin.shared.lock().permissions.trusted().to_vec())
    }

    fn trust(&mut self, folder: String) -> Result<String, AgentError> {
        let path = ::agent::files::resolve(&folder).map_err(|_| AgentError::BadConfig)?;
        if !::agent::policy::trustable(&path) {
            return Err(AgentError::BadConfig);
        }
        if !::files::Fs::connect().stat(&path).is_ok_and(|s| s.is_dir) {
            return Err(AgentError::NotFound);
        }
        let mut s = self.admin.shared.lock();
        if !s.permissions.trust(&path) {
            return Err(AgentError::Full);
        }
        s.save_permissions();
        println!("the user trusts {path}");
        Ok(path)
    }

    fn distrust(&mut self, folder: String) -> Result<(), AgentError> {
        let mut s = self.admin.shared.lock();
        if !s.permissions.distrust(&folder) {
            return Err(AgentError::NotFound);
        }
        s.save_permissions();
        println!("the user no longer trusts {folder}");
        Ok(())
    }
}
