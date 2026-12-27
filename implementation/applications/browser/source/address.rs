// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the address bar's text means: an address to go to, or words to
//! search for.
//!
//! * An address with its scheme (`https://`, `file:`, `about:`, `data:`)
//!   goes as typed, spaces in its path or a data URL's content too (the
//!   engine escapes them); `javascript:` addresses are searched for
//!   instead, as a page's script typed in the address bar is a trick to run
//!   it there.
//! * A host, with or without a port and a path (`example.com/a`,
//!   `localhost:8080`, `192.168.1.1`, `[::1]`), is a web address: over
//!   HTTPS, but for this machine, a network's own names (no dot) and bare
//!   addresses, which are HTTP's (local devices seldom have certificates).
//! * Anything else (words, a question) is searched for.

use alloc::format;
use alloc::string::{String, ToString};

use crate::search::Engine;
use crate::url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Meaning {
    /// An address.
    Go(String),
    /// Words.
    Search(String),
}

/// Schemes an address may be typed with.
const SCHEMES: [&str; 6] = ["http", "https", "file", "about", "data", "view-source"];

/// What `text` means; `None` for blank text.
pub fn interpret(text: &str) -> Option<Meaning> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(scheme) = url::scheme(text)
        && SCHEMES.iter().any(|s| s.eq_ignore_ascii_case(scheme))
        && whitespace_fits(scheme, &text[scheme.len() + 1..])
    {
        return Some(Meaning::Go(text.to_string()));
    }
    if text.contains(char::is_whitespace) {
        return Some(Meaning::Search(text.to_string()));
    }
    match host_kind(text) {
        Some(Host::Local) => Some(Meaning::Go(format!("http://{text}"))),
        Some(Host::Public) => Some(Meaning::Go(format!("https://{text}"))),
        None => Some(Meaning::Search(text.to_string())),
    }
}

/// The address `text` goes to: its own, or `engine`'s results for it.
pub fn resolve(text: &str, engine: &Engine) -> Option<String> {
    Some(match interpret(text)? {
        Meaning::Go(address) => address,
        Meaning::Search(words) => engine.results(&words),
    })
}

/// Whether an address of `scheme` (`rest` following its colon) is one to
/// go to with the whitespace it has, if any: a data URL's content may have
/// it, and so may a web or file address's path and query, its host whole;
/// words after `about:` or `http:` are a search.
fn whitespace_fits(scheme: &str, rest: &str) -> bool {
    if !rest.contains(char::is_whitespace) {
        return true;
    }
    match scheme.to_ascii_lowercase().as_str() {
        "data" => true,
        "about" => false,
        "view-source" => url::scheme(rest).is_some_and(|inner| {
            !inner.eq_ignore_ascii_case("view-source") && whitespace_fits(inner, &rest[inner.len() + 1..])
        }),
        // http, https and file: a host without any.
        _ => rest.strip_prefix("//").is_some_and(|after| {
            let authority = &after[..after.find(['/', '?', '#']).unwrap_or(after.len())];
            !authority.contains(char::is_whitespace)
        }),
    }
}

enum Host {
    /// This machine, a network's own name, a bare address.
    Local,
    Public,
}

/// What kind of host `text` (`host[:port][/path...]`) starts with, if it
/// starts with one.
fn host_kind(text: &str) -> Option<Host> {
    let end = text.find(['/', '?', '#']).unwrap_or(text.len());
    let authority = &text[..end];
    if let Some(rest) = authority.strip_prefix('[') {
        // An IPv6 address, with its port perhaps.
        let (address, after) = rest.split_once(']')?;
        let port_ok = after.is_empty() || after.strip_prefix(':').is_some_and(is_port);
        return (port_ok && address.contains(':') && address.chars().all(|c| c.is_ascii_hexdigit() || c == ':'))
            .then_some(Host::Local);
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if port.is_some_and(|p| !is_port(p)) || host.is_empty() {
        return None;
    }
    if host.eq_ignore_ascii_case("localhost") || is_ipv4(host) {
        return Some(Host::Local);
    }
    let labels: alloc::vec::Vec<&str> = host.split('.').collect();
    let label_ok = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_alphanumeric() || c == '-')
    };
    if !labels.iter().all(label_ok) {
        return None;
    }
    match labels.len() {
        // A name of the network's own, with a port to say it is a host.
        1 => port.map(|_| Host::Local),
        // A top-level domain is letters (or an internationalized one).
        _ => {
            let top = labels[labels.len() - 1];
            let letters = top.chars().all(|c| c.is_alphabetic()) && top.chars().count() >= 2;
            (letters || top.starts_with("xn--")).then_some(Host::Public)
        }
    }
}

fn is_port(p: &str) -> bool {
    !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| n <= 65535)
}

fn is_ipv4(host: &str) -> bool {
    let parts: alloc::vec::Vec<&str> = host.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/browser/address/tests.rs"]
mod tests;
