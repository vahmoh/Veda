// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The agent's configuration: what it is called, which language model it
//! thinks with, and how it behaves. Stored as JSON in the agent's private
//! directory; the keys for the language model services are kept apart
//! from it.
//!
//! How the agent listens and speaks is not set: the listener and the
//! voice are the ones the models service has on this computer
//! ([MODELS](../../../../documentation/MODELS.md)).

use alloc::string::{String, ToString};

use serde::Serialize;

/// Defaults: a language model on this computer, whichever the models
/// service has ready, so that nothing leaves the computer until the user
/// chooses a service.
pub const DEFAULT_NAME: &str = "Veda";
pub const DEFAULT_PROVIDER: &str = crate::local::PROVIDER;
pub const DEFAULT_THINK: &str = crate::local::AUTO;
pub const DEFAULT_IDLE_S: u32 = 40;

/// The agent's settings, stored as JSON in this order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Config {
    pub enabled: bool,
    /// What the agent is called and answers to.
    pub name: String,
    /// Who has the language model the agent thinks with: this computer
    /// (`"local"`) or a service (`"anthropic"`, `"openai"`), and which
    /// model of theirs.
    pub think_provider: String,
    pub think_model: String,
    /// Listen for the agent's name while asleep.
    pub listen_for_name: bool,
    /// Seconds of silence that end a conversation.
    pub idle_timeout_s: u32,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            enabled: true,
            name: DEFAULT_NAME.into(),
            think_provider: DEFAULT_PROVIDER.into(),
            think_model: DEFAULT_THINK.into(),
            listen_for_name: true,
            idle_timeout_s: DEFAULT_IDLE_S,
        }
    }
}

/// Why a setting was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub &'static str);

impl core::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.0)
    }
}

/// The ids of providers and models are short ASCII words.
pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':'))
}

impl Config {
    /// The agent thinks with a model on this computer (`crate::local`).
    pub fn local(&self) -> bool {
        self.think_provider == crate::local::PROVIDER
    }

    /// The service whose model the agent thinks with, asked directly with
    /// the user's own key for it (`crate::think`), if it is one.
    pub fn service(&self) -> Option<crate::think::Service> {
        crate::think::Service::of(&self.think_provider)
    }

    /// The provider is one the agent asks: this computer, or a service
    /// it knows.
    fn known_provider(&self) -> bool {
        self.local() || self.service().is_some()
    }

    /// Checks a configuration from Settings.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 24 || name.chars().any(|c| c.is_control()) {
            return Err(ConfigError("the name must be 1 to 24 characters"));
        }
        if ![&self.think_provider, &self.think_model].iter().all(|s| valid_id(s)) {
            return Err(ConfigError("invalid language model"));
        }
        if !self.known_provider() {
            return Err(ConfigError("the agent asks no such language model provider"));
        }
        if !(10..=600).contains(&self.idle_timeout_s) {
            return Err(ConfigError("the conversation timeout must be between 10 and 600 seconds"));
        }
        Ok(())
    }

    /// The settings as stored: indented JSON.
    pub fn to_json(&self) -> String {
        // Strings, numbers and booleans always serialize.
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Reads stored settings; anything missing or invalid keeps its
    /// default. What an earlier version stored and this one does not
    /// have (the models of a speech service, its voice) is passed over,
    /// and a provider this version does not ask gives way to the default
    /// model, with the rest as it was set.
    pub fn from_json(text: &str) -> Config {
        let d = Config::default();
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else { return d };
        let s = |k: &str, def: &str| v[k].as_str().filter(|s| !s.is_empty()).unwrap_or(def).to_string();
        let mut c = Config {
            enabled: v["enabled"].as_bool().unwrap_or(d.enabled),
            name: s("name", &d.name),
            think_provider: s("think_provider", &d.think_provider),
            think_model: s("think_model", &d.think_model),
            listen_for_name: v["listen_for_name"].as_bool().unwrap_or(d.listen_for_name),
            idle_timeout_s: v["idle_timeout_s"].as_u64().map(|n| n.min(600) as u32).unwrap_or(d.idle_timeout_s),
        };
        if !c.known_provider() {
            c.think_provider = d.think_provider.clone();
            c.think_model = d.think_model.clone();
        }
        if c.validate().is_ok() { c } else { d }
    }
}

/// How the key is shown: its last four characters.
pub fn key_hint(key: &str) -> String {
    let tail: String = key.chars().rev().take(4).collect::<String>().chars().rev().collect();
    if key.is_empty() { String::new() } else { alloc::format!("\u{2026}{tail}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_validates() {
        let mut c = Config::default();
        assert!(c.validate().is_ok());
        c.name = "Sam".into();
        c.think_provider = "anthropic".into();
        c.think_model = "claude-haiku-5-5".into();
        c.idle_timeout_s = 90;
        let back = Config::from_json(&c.to_json());
        assert_eq!(back, c);
        assert_eq!(Config::from_json("garbage"), Config::default());
        assert_eq!(Config::from_json(r#"{"name":""}"#).name, DEFAULT_NAME);
        // An invalid stored value falls back to the defaults.
        assert_eq!(Config::from_json(r#"{"idle_timeout_s":1}"#), Config::default());
        for bad in [
            Config { name: "".into(), ..Config::default() },
            Config { think_provider: "groq".into(), ..Config::default() },
            Config { think_provider: "Anthropic".into(), ..Config::default() },
            Config { think_model: "bad model".into(), ..Config::default() },
            Config { idle_timeout_s: 1, ..Config::default() },
        ] {
            assert!(bad.validate().is_err());
        }
    }

    #[test]
    fn a_fresh_agent_thinks_with_a_model_on_this_computer() {
        let c = Config::default();
        assert!(c.local() && c.service().is_none());
        assert_eq!((c.think_provider.as_str(), c.think_model.as_str()), ("local", "auto"));
    }

    #[test]
    fn the_agent_asks_this_computer_or_a_service_it_knows() {
        let with = |provider: &str| Config { think_provider: provider.into(), ..Config::default() };
        for (provider, local, service) in [
            ("local", true, None),
            ("anthropic", false, Some(crate::think::Service::Anthropic)),
            ("openai", false, Some(crate::think::Service::OpenAi)),
        ] {
            let c = with(provider);
            assert!(c.validate().is_ok(), "{provider}");
            assert_eq!((c.local(), c.service()), (local, service), "{provider}");
        }
        for provider in ["open_ai", "google", "deepgram"] {
            assert!(with(provider).validate().is_err(), "{provider}");
        }
    }

    #[test]
    fn settings_an_earlier_version_stored_are_read() {
        // It had a speech service ask a model of a provider's, and kept
        // that service's recogniser, voice and speaking rate.
        let stored = r#"{"enabled": true, "name": "Sam", "listen_model": "flux-general-en",
            "think_provider": "open_ai", "think_model": "gpt-4.1-mini", "voice": "aura-2-helena-en",
            "speed": 1.2, "listen_for_name": false, "idle_timeout_s": 90}"#;
        let c = Config::from_json(stored);
        // The model is the default one, on this computer; the rest is as
        // it was set.
        let expected = Config { name: "Sam".into(), listen_for_name: false, idle_timeout_s: 90, ..Config::default() };
        assert_eq!(c, expected);
        // Stored again, nothing of the speech service is left.
        let again = c.to_json();
        assert!(!again.contains("voice") && !again.contains("speed") && !again.contains("listen_model"), "{again}");
    }

    #[test]
    fn hides_the_key() {
        assert_eq!(key_hint("0123456789abcdefwxyz"), "\u{2026}wxyz");
        assert_eq!(key_hint(""), "");
    }
}
