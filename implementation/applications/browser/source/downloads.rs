// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a downloaded file is called on disk: the name the site suggests
//! (or its address's last part), made safe, and new.

use alloc::format;
use alloc::string::{String, ToString};

/// The longest name given, in bytes.
pub const MAX_NAME: usize = 200;

/// A file name for a download that suggests `suggested`, from `url`: no
/// directories, no line ends or control characters, no name of hidden
/// files, at most [`MAX_NAME`] bytes (its extension kept); `download`
/// when nothing is left.
pub fn file_name(suggested: &str, url: &str) -> String {
    // The last part of a hierarchical address's path, or its host.
    let from_url = url
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['?', '#']).next())
        .and_then(|rest| rest.rsplit('/').find(|s| !s.is_empty()))
        .unwrap_or("");
    // An address spells a name with escapes (`my%20report.pdf`).
    let from_url = crate::url::unescape(from_url);
    let raw = if suggested.trim().is_empty() { from_url.as_str() } else { suggested };
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let mut name: String = base
        .chars()
        .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    name = name.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).to_string();
    if name.is_empty() {
        return "download".into();
    }
    if name.len() > MAX_NAME {
        let (stem, ext) = split(&name);
        // An extension is short: a longer one is as much of the name as
        // the rest, and is cut with it.
        let (stem, ext) = if ext.len() > 16 { (name.as_str(), "") } else { (stem, ext) };
        let keep = MAX_NAME.saturating_sub(ext.len());
        let mut cut = keep.min(stem.len());
        while !stem.is_char_boundary(cut) {
            cut -= 1;
        }
        name = format!("{}{}", &stem[..cut], ext);
    }
    name
}

/// `name`'s stem and extension (with its dot; `.tar.gz` as one).
fn split(name: &str) -> (&str, &str) {
    let dot = name
        .strip_suffix(".gz")
        .or_else(|| name.strip_suffix(".xz"))
        .or_else(|| name.strip_suffix(".bz2"))
        .and_then(|n| n.strip_suffix(".tar"))
        .map(|n| n.len())
        .or_else(|| name.rfind('.').filter(|&i| i > 0));
    match dot {
        Some(i) => (&name[..i], &name[i..]),
        None => (name, ""),
    }
}

/// `name`, or the first of `stem (1).ext`, `stem (2).ext`... that does not
/// `exist`.
pub fn unique(name: &str, exists: impl Fn(&str) -> bool) -> String {
    if !exists(name) {
        return name.to_string();
    }
    let (stem, ext) = split(name);
    (1..10_000).map(|n| format!("{stem} ({n}){ext}")).find(|c| !exists(c)).unwrap_or_else(|| name.to_string())
}

/// `bytes` as people read them.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if value < 10.0 { format!("{value:.1} {}", UNITS[unit]) } else { format!("{value:.0} {}", UNITS[unit]) }
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/browser/downloads/tests.rs"]
mod tests;
