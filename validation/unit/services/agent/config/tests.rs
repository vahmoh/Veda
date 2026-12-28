// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::config`.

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

/// Whoever built the system with a key for a service has the agent think
/// with that service's model until Settings says otherwise.
#[test]
fn a_fresh_agent_thinks_with_the_service_whose_key_came_with_the_system() {
    use crate::think::Service;
    assert_eq!(Config::first([]), Config::default());
    for service in Service::ALL {
        let c = Config::first([service]);
        assert_eq!((c.service(), c.think_model.as_str()), (Some(service), service.model()));
        assert!(c.validate().is_ok());
        // The rest is as it always is.
        let d = Config::default();
        assert_eq!(Config { think_provider: d.think_provider.clone(), think_model: d.think_model.clone(), ..c }, d);
    }
    assert_eq!(Config::first(Service::ALL).service(), Some(Service::Anthropic));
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
