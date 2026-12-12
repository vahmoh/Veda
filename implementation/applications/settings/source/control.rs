// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Settings for the voice agent: which page is shown, what the System and
//! About pages show (the licences of the system's parts among it), the
//! agent's own voice, speaking rate, name and language model, and the
//! screensaver — so the user can say "talk a little slower" or "use the
//! nebula screensaver" and the change is made where it belongs, in the
//! system settings. The Deepgram key is never offered. The Graphics cards
//! page is shown like any page, and that is all: no action fetches
//! NVIDIA's driver or removes it, and none opens or answers the agreement
//! to NVIDIA's licence, which is the act of the person at the computer.
//!
//! The agent's settings change through the agent service like the Agent
//! page's do (only Settings may change them), one field at a time over
//! what the agent has; voices and models come from Deepgram's catalogue.
//!
//! The actions are answered on the window's thread (the toolkit asks for an
//! answer at once), so what can wait is kept short: one connection to the
//! agent service, kept ([`AgentLink`]: each new one would start a thread in
//! the service), and the catalogue fetched once (it waits on the network)
//! and kept. The screensaver service answers at once; each action calls it
//! on a connection of its own ([`saver_call`]).

use core::cell::RefCell;

use proto::agent::{AgentConfig, AgentError, ModelCatalog, ModelChoice, agent};
use proto::screensaver::{AFTER_CHOICES_S, SHUFFLE, SaverChoice, SaverError, screensaver};
use ui::agent::{self as api, Action, AppAgentInfo, Risk, Value, arg_f64, arg_opt_str, arg_str, json};

use crate::{SECTIONS, Section, Settings};

/// How long a call about the agent's own settings may take (the service
/// answers it at once), and fetching Deepgram's catalogue (on the network).
const CALL_TIMEOUT_NS: u64 = 3_000_000_000;
const CATALOG_TIMEOUT_NS: u64 = 20_000_000_000;

const PAGES: [&str; 13] = [
    "personalization",
    "screensaver",
    "users",
    "lock",
    "agent",
    "memory",
    "network",
    "bluetooth",
    "display",
    "graphics",
    "models",
    "system",
    "about",
];

/// The screensavers the agent may choose, by name, and shuffle.
const SAVERS: [&str; screensavers::KINDS.len() + 1] = {
    let mut names = [SHUFFLE; screensavers::KINDS.len() + 1];
    let mut i = 0;
    while i < screensavers::KINDS.len() {
        names[i] = screensavers::KINDS[i].id;
        i += 1;
    }
    names
};

pub fn info() -> AppAgentInfo {
    api::info(
        "System settings: the wallpaper, the screensaver, the accounts and their passwords (which only the user \
         changes), when the screen locks, \
         the agent's voice, name and language model, what the agent remembers about the user (the Memory page, \
         where only the user changes it), network, Bluetooth, display, the graphics cards and NVIDIA's \
         driver for them (which only the user fetches or removes, agreeing to NVIDIA's licence), system details, \
         and the version and the licences of the system's parts.",
        vec![
            Action::new("show_page", "Shows a page of Settings")
                .choice("page", "The page", true, &PAGES)
                .foreground()
                .build(),
            Action::new(
                "show_licences",
                "Shows the licences of the system's parts on the About page, or one part's licence texts",
            )
            .param("part", "string", "A part whose texts to show, by its name in the list of licences", false)
            .foreground()
            .build(),
            Action::new("set_agent_voice", "Changes how the agent (you) sounds: its voice, its speaking rate, or both")
                .param("voice", "string", "A voice name from list_voices, such as Helena or Orion", false)
                .param("speed", "number", "Speaking rate from 0.7 (slow) to 1.5 (fast); 1 is normal", false)
                .build(),
            Action::new("list_voices", "Lists the voices the agent can speak with")
                .param("accent", "string", "Only voices with this accent, such as British or Australian", false)
                .build(),
            Action::new("list_models", "Lists the language models the agent can think with, and their price tier")
                .build(),
            Action::new(
                "set_agent_model",
                "Changes the language model the agent thinks with (Advanced models cost more per minute)",
            )
            .param("model", "string", "A model's name or id from list_models", true)
            .risk(Risk::Sensitive)
            .build(),
            Action::new(
                "set_screensaver",
                "Changes the screensaver: which one shows (shuffle: a different one each time), after how many \
                 minutes without input it starts, and whether the time shows over it",
            )
            .choice("screensaver", "The screensaver", false, &SAVERS)
            .param(
                "minutes",
                "number",
                "Minutes without input before it starts: 0 (never), 1, 2, 5, 10, 15 or 30",
                false,
            )
            .param("show_time", "boolean", "Whether the time and the date show over it", false)
            .build(),
            Action::new(
                "start_screensaver",
                "Starts the screensaver now, until the user presses a key or moves the mouse",
            )
            .choice("screensaver", "Which one to show (the one chosen if not said)", false, &SAVERS)
            .build(),
            Action::new("rename_agent", "Changes the agent's name, which it also answers to")
                .param("name", "string", "The new name (1 to 24 characters)", true)
                .risk(Risk::Sensitive)
                .build(),
        ],
    )
}

fn section_name(s: Section) -> &'static str {
    match s {
        Section::Personalization => "personalization",
        Section::Screensaver => "screensaver",
        Section::Users => "users",
        Section::Lock => "lock",
        Section::Agent => "agent",
        Section::Memory => "memory",
        Section::Network => "network",
        Section::Bluetooth => "bluetooth",
        Section::Display => "display",
        Section::Graphics => "graphics",
        Section::Models => "models",
        Section::System => "system",
        Section::About => "about",
    }
}

fn refused(e: AgentError) -> String {
    match e {
        AgentError::BadConfig => "that setting is not valid".into(),
        e => e.to_string(),
    }
}

/// The agent service as Settings' actions reach it: one connection, kept
/// while it answers, and Deepgram's catalogue once fetched.
#[derive(Default)]
pub struct AgentLink {
    client: RefCell<Option<agent::Client>>,
    catalog: RefCell<Option<ModelCatalog>>,
}

impl AgentLink {
    /// Calls the service (connected first if need be), waiting at most
    /// `timeout_ns`; a connection that does not answer is dropped.
    fn call<T>(
        &self,
        timeout_ns: u64,
        f: impl FnOnce(&agent::Client) -> Result<Result<T, AgentError>, ipc::IpcError>,
    ) -> Result<T, String> {
        let mut slot = self.client.borrow_mut();
        if slot.is_none() {
            // A connection to a service not registered would wait for it.
            if !crate::agent::agent_running() {
                return Err("the agent service is not running".into());
            }
            let ch = proto::connect(agent::NAME).map_err(|_| "the agent service is not running")?;
            *slot = Some(agent::Client::new(ch));
        }
        let Some(c) = slot.as_ref() else { return Err("the agent service is not running".into()) };
        c.set_timeout(timeout_ns);
        match f(c) {
            Ok(r) => r.map_err(refused),
            Err(_) => {
                *slot = None;
                Err("the agent service did not answer".into())
            }
        }
    }

    /// The agent's settings as they are.
    pub fn config(&self) -> Result<AgentConfig, String> {
        self.call(CALL_TIMEOUT_NS, |c| c.config())
    }

    /// Changes the agent's settings by `f`, over what it has now.
    fn change(&self, f: impl FnOnce(&mut AgentConfig)) -> Result<AgentConfig, String> {
        let mut cfg = self.config()?;
        f(&mut cfg);
        let saved = cfg.clone();
        self.call(CALL_TIMEOUT_NS, |c| c.set_config(cfg))?;
        Ok(saved)
    }

    /// Deepgram's catalogue: fetched once (that waits on the network), then
    /// kept.
    pub fn catalog(&self) -> Result<ModelCatalog, String> {
        if let Some(c) = self.catalog.borrow().as_ref() {
            return Ok(c.clone());
        }
        let fetched = self.call(CATALOG_TIMEOUT_NS, |c| c.catalog())?;
        *self.catalog.borrow_mut() = Some(fetched.clone());
        Ok(fetched)
    }

    /// The catalogue, fetched elsewhere (by the Agent page).
    pub fn keep_catalog(&self, catalog: &ModelCatalog) {
        let mut slot = self.catalog.borrow_mut();
        if slot.is_none() {
            *slot = Some(catalog.clone());
        }
    }
}

/// How long the screensaver service may take to answer (at once).
const SAVER_TIMEOUT_NS: u64 = 3_000_000_000;

/// Calls the screensaver service, on a connection of its own, waiting at
/// most [`SAVER_TIMEOUT_NS`].
fn saver_call<T>(
    f: impl FnOnce(&screensaver::Client) -> Result<Result<T, SaverError>, ipc::IpcError>,
) -> Result<T, String> {
    let running = proto::with_registry(|r| r.list())
        .ok()
        .and_then(|r| r.ok())
        .is_some_and(|names| names.iter().any(|n| n == screensaver::NAME));
    if !running {
        return Err("the screensaver is not running".into());
    }
    let ch = proto::connect(screensaver::NAME).map_err(|_| "the screensaver is not running")?;
    let c = screensaver::Client::new(ch);
    c.set_timeout(SAVER_TIMEOUT_NS);
    match f(&c) {
        Ok(r) => r.map_err(|e| e.to_string()),
        Err(_) => Err("the screensaver did not answer".into()),
    }
}

/// A choice of screensaver as the agent hears of it.
fn saver_value(c: &SaverChoice) -> Value {
    let name = screensavers::kind(&c.saver).map_or(c.saver.as_str(), |k| k.name);
    json!({ "screensaver": name, "starts_after_minutes": c.after_s / 60, "never_starts": c.after_s == 0, "shows_time": c.clock })
}

/// The choice called `query` (its name or id, ignoring case).
fn find<'a>(choices: &'a [ModelChoice], query: &str) -> Option<&'a ModelChoice> {
    let q = query.trim().to_lowercase();
    choices
        .iter()
        .find(|c| c.id.to_lowercase() == q || c.name.to_lowercase() == q)
        .or_else(|| choices.iter().find(|c| c.id.to_lowercase().contains(&q)))
}

fn voice_value(v: &ModelChoice) -> Value {
    json!({ "name": v.name.as_str(), "about": v.detail.as_str() })
}

pub fn state(s: &Settings) -> Value {
    let agent = s.link.config().ok().map(|c| {
        json!({
            "name": c.name.as_str(),
            "voice": c.voice.as_str(),
            "speaking_rate": api::number(c.speed),
            "language_model": c.think_model.as_str(),
            "speech_recognition": c.listen_model.as_str(),
            "answers_to_its_name": c.listen_for_name,
            "enabled": c.enabled,
            "has_deepgram_key": c.has_key,
        })
    });
    let mut v = json!({
        "page": section_name(s.section),
        "pages": Value::from(PAGES.iter().map(|p| Value::from(*p)).collect::<Vec<Value>>()),
        "wallpaper": (!s.current.is_empty()).then(|| Settings::title_of(&s.current)),
        "screen": s.screen.map(|i| format!("{} x {}", i.width, i.height)),
        "agent": agent,
    });
    if s.section == Section::Screensaver
        && let Ok(c) = saver_call(|c| c.choice())
    {
        v["screensaver"] = saver_value(&c);
    }
    // What the System and About pages show, while they are shown.
    let i = &s.info;
    match s.section {
        Section::System => {
            v["system"] = json!({
                "version": crate::cstr(&i.version),
                "processor": crate::cstr(&i.cpu_brand),
                "cores": i.cpu_count,
                "memory": s.memory(),
                "uptime": crate::format_uptime(i.uptime_ns),
                "processes": i.process_count,
                "threads": i.thread_count,
            })
        }
        Section::About => v["about"] = s.about.state(&crate::cstr(&i.version)),
        _ => {}
    }
    v
}

impl Settings {
    pub(crate) fn agent_invoke(&mut self, action: &str, args: &Value) -> Result<Value, String> {
        match action {
            "show_page" => {
                let page = arg_str(args, "page")?.trim().to_lowercase();
                let section = SECTIONS
                    .iter()
                    .map(|s| s.0)
                    .find(|&s| section_name(s) == page)
                    .ok_or_else(|| format!("Settings has no page called {page}; it has {}", PAGES.join(", ")))?;
                self.section = section;
                Ok(json!({ "showing": section_name(section) }))
            }
            "show_licences" => {
                self.section = Section::About;
                self.about.show_licences(&self.fs, arg_opt_str(args, "part"))
            }
            "set_agent_voice" => {
                let voice = arg_opt_str(args, "voice");
                let speed = match args.get("speed") {
                    Some(_) => Some(arg_f64(args, "speed")? as f32),
                    None => None,
                };
                if voice.is_none() && speed.is_none() {
                    return Err("say which voice or speaking rate".into());
                }
                let voice = match voice {
                    Some(v) => {
                        let voices = self.catalog()?.voices;
                        let found = find(&voices, v).or_else(|| find(&voices, &format!("aura-2-{v}")));
                        let found = found.ok_or_else(|| {
                            let names: Vec<&str> = voices.iter().map(|v| v.name.as_str()).collect();
                            format!("there is no voice called {v}; voices: {}", names.join(", "))
                        })?;
                        Some(found.id.clone())
                    }
                    None => None,
                };
                let speed = match speed {
                    Some(sp) if !(0.7..=1.5).contains(&sp) => {
                        return Err("the speaking rate goes from 0.7 to 1.5".into());
                    }
                    Some(sp) => Some((sp * 20.0 + 0.5) as i32 as f32 / 20.0),
                    None => None,
                };
                let cfg = self.link.change(|cfg| {
                    if let Some(v) = voice {
                        cfg.voice = v;
                    }
                    if let Some(sp) = speed {
                        cfg.speed = sp;
                    }
                })?;
                self.reload_agent_page();
                Ok(json!({ "voice": cfg.voice, "speaking_rate": api::number(cfg.speed) }))
            }
            "list_voices" => {
                let voices = self.catalog()?.voices;
                let accent = arg_opt_str(args, "accent").map(str::to_lowercase);
                let list: Vec<Value> = voices
                    .iter()
                    .filter(|v| accent.as_ref().is_none_or(|a| v.detail.to_lowercase().contains(a.as_str())))
                    .take(60)
                    .map(voice_value)
                    .collect();
                Ok(json!({ "voices": list, "of": voices.len() }))
            }
            "list_models" => {
                let models = self.catalog()?.think;
                let list: Vec<Value> = models
                    .iter()
                    .map(|m| json!({ "name": m.name.as_str(), "id": m.id.as_str(), "tier": m.detail.as_str() }))
                    .collect();
                Ok(json!({ "models": list }))
            }
            "set_agent_model" => {
                let q = arg_str(args, "model")?;
                let models = self.catalog()?.think;
                let m = find(&models, q).ok_or_else(|| format!("there is no language model called {q}"))?;
                let (provider, id) = (m.provider.clone(), m.id.clone());
                self.link.change(|cfg| {
                    cfg.think_provider = provider;
                    cfg.think_model = id;
                })?;
                self.reload_agent_page();
                Ok(json!({ "model": m.name.as_str(), "tier": m.detail.as_str() }))
            }
            "set_screensaver" => {
                let mut c = saver_call(|c| c.choice())?;
                if let Some(name) = arg_opt_str(args, "screensaver") {
                    let name = name.trim().to_lowercase();
                    if !SAVERS.contains(&name.as_str()) {
                        return Err(format!("there is no screensaver called {name}; there are {}", SAVERS.join(", ")));
                    }
                    c.saver = name;
                }
                if args.get("minutes").is_some() {
                    let minutes = arg_f64(args, "minutes")?;
                    let seconds = (minutes * 60.0).round() as u32;
                    if !AFTER_CHOICES_S.contains(&seconds) || minutes < 0.0 {
                        return Err("the screensaver starts after 0 (never), 1, 2, 5, 10, 15 or 30 minutes".into());
                    }
                    c.after_s = seconds;
                }
                if let Some(on) = args.get("show_time").and_then(Value::as_bool) {
                    c.clock = on;
                }
                let chosen = c.clone();
                saver_call(|s| s.choose(chosen))?;
                if let Some(p) = &mut self.saver {
                    p.shown();
                }
                Ok(saver_value(&c))
            }
            "start_screensaver" => {
                let name = match arg_opt_str(args, "screensaver") {
                    Some(n) => n.trim().to_lowercase(),
                    None => saver_call(|c| c.choice())?.saver,
                };
                if !SAVERS.contains(&name.as_str()) {
                    return Err(format!("there is no screensaver called {name}; there are {}", SAVERS.join(", ")));
                }
                let shown = name.clone();
                saver_call(|c| c.preview(shown))?;
                Ok(json!({ "started": name }))
            }
            "rename_agent" => {
                let name = arg_str(args, "name")?.trim().to_string();
                if name.is_empty() || name.chars().count() > 24 {
                    return Err("the name must be 1 to 24 characters".into());
                }
                let to = name.clone();
                self.link.change(|cfg| cfg.name = to)?;
                self.reload_agent_page();
                Ok(json!({ "name": name }))
            }
            other => Err(format!("Settings has no action called {other}")),
        }
    }

    /// The Agent page shows the agent's settings as they are now.
    fn reload_agent_page(&mut self) {
        if let Some(p) = &mut self.agent {
            p.reload();
        }
    }

    /// Deepgram's catalogue: the Agent page's if it has it, else fetched
    /// once.
    fn catalog(&self) -> Result<ModelCatalog, String> {
        if let Some(c) = self.agent.as_ref().and_then(|p| p.catalog()) {
            self.link.keep_catalog(c);
        }
        self.link.catalog()
    }
}
