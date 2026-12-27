// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Absolute, `/`-separated paths as the VFS uses them, and the well-known
//! places among them ([`places`]).
//!
//! Paths are plain strings. [`normalize`] and [`resolve`] produce the
//! canonical form used everywhere else: absolute, no `.` or `..`
//! components, no repeated or trailing slashes (except the root, `/`).
//!
//! **The home** is that of the account the program runs as ([`home`]): its
//! `HOME`, which `init` gives every program it starts in an account's
//! session, and the programs they start inherit. Each account's is its own,
//! `/home/<name>`, and the file system lets its programs reach no other. A
//! program of the system's (a service), which runs for no account, has the
//! first account's ([`FIRST_HOME`]); one that acts for whoever is signed in
//! (the desktop shell) asks the accounts service for theirs.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cmp::Ordering;

/// The first account's home: Veda's one user's before it had accounts, and
/// the home of a program given none.
pub const FIRST_HOME: &str = "/home/user";
/// The folders every home has, by their names in it, in the order
/// sidebars list them: the accounts service makes them with a home, and
/// the VFS in the first account's of a new home.
pub const FOLDERS: [&str; 5] = ["Desktop", "Documents", "Pictures", "Music", "Videos"];
/// The read-only system image.
pub const SYSTEM: &str = "/system";
/// Scratch space, which does not outlast a restart.
pub const TMP: &str = "/tmp";

/// The home of the account this program runs as: its `HOME` (absolute,
/// normalised), else [`FIRST_HOME`]. Read once: a program's account does
/// not change while it runs.
pub fn home() -> &'static str {
    static HOME: runtime::sync::Mutex<Option<&'static str>> = runtime::sync::Mutex::new(None);
    let mut home = HOME.lock();
    home.get_or_insert_with(|| {
        let given = runtime::env::var("HOME").filter(|h| h.starts_with('/')).map(|h| normalize(&h));
        let given = given.filter(|h| h != "/").unwrap_or_else(|| FIRST_HOME.to_string());
        Box::leak(given.into_boxed_str())
    })
}

/// The account's desktop: what is in it shows on the desktop.
pub fn desktop() -> String {
    join(home(), "Desktop")
}

/// The account's documents (where the Text Editor opens and saves).
pub fn documents() -> String {
    join(home(), "Documents")
}

/// The account's pictures (what Photos shows).
pub fn pictures() -> String {
    join(home(), "Pictures")
}

/// The account's music (what Music plays).
pub fn music() -> String {
    join(home(), "Music")
}

/// The account's videos (what Videos shows).
pub fn videos() -> String {
    join(home(), "Videos")
}

/// A well-known folder of the account's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// Its name for people.
    pub name: &'static str,
    pub path: String,
}

/// The account's places, in the order sidebars list them: the home folder,
/// then the folders every home has ([`FOLDERS`]).
pub fn places() -> Vec<Place> {
    let home = home();
    let mut out = Vec::with_capacity(1 + FOLDERS.len());
    out.push(Place { name: "Home", path: home.to_string() });
    out.extend(FOLDERS.iter().map(|&name| Place { name, path: join(home, name) }));
    out
}

/// Normalises an absolute path: collapses `.`, `..` (never above the root)
/// and repeated or trailing slashes. An empty path becomes `/`.
pub fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    let mut out = String::new();
    for p in parts {
        out.push('/');
        out.push_str(p);
    }
    if out.is_empty() {
        out.push('/');
    }
    out
}

/// Resolves `path` against the directory `cwd`: absolute paths stand on
/// their own, `~` and `~/...` start at the home directory, anything else is
/// relative to `cwd`. The result is normalised.
pub fn resolve(cwd: &str, path: &str) -> String {
    if path == "~" {
        return home().to_string();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return normalize(&format!("{}/{rest}", home()));
    }
    if path.starts_with('/') { normalize(path) } else { normalize(&format!("{cwd}/{path}")) }
}

/// `dir/name`, with exactly one slash between them.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

/// The directory containing `path` (`/a/b` → `/a`, `/a` → `/`, and `/` for
/// the root or a bare name). A trailing slash is ignored.
pub fn parent(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &trimmed[..i],
    }
}

/// The last component of `path` (`/a/b.txt` → `b.txt`); empty for `/`. A
/// trailing slash is ignored.
pub fn file_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// The file name of `path` without its extension (`/a/b.tar.gz` →
/// `b.tar`). A leading dot does not start an extension (`.profile` stays).
pub fn file_stem(path: &str) -> &str {
    let name = file_name(path);
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

/// The lower-case extension of a file name, without the dot (`Photo.JPG` →
/// `jpg`); empty if there is none. A leading dot does not start an
/// extension.
pub fn extension(name: &str) -> String {
    let name = file_name(name);
    match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// `path` with the home directory written as `~` (for prompts and titles).
pub fn display_path(path: &str) -> String {
    let home = home();
    if path == home {
        "~".to_string()
    } else if let Some(rest) = path.strip_prefix(home).filter(|r| r.starts_with('/')) {
        format!("~{rest}")
    } else {
        path.to_string()
    }
}

/// True if `path` equals `dir` or lies below it (`/a/bc` is not below `/a/b`).
pub fn is_within(path: &str, dir: &str) -> bool {
    path == dir || (path.starts_with(dir) && (dir == "/" || path.as_bytes().get(dir.len()) == Some(&b'/')))
}

/// True for paths inside the read-only system image.
pub fn is_read_only(path: &str) -> bool {
    is_within(path, SYSTEM)
}

/// Matches `name` against a shell pattern: `*` matches any run of
/// characters, `?` any single character, everything else itself.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    // Where the last `*` was, and the name position it currently covers to.
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// True if a word contains shell wildcards (`*` or `?`).
pub fn has_wildcards(s: &str) -> bool {
    s.contains('*') || s.contains('?')
}

/// A free name based on `base`: `base` itself, else `stem (2).ext`,
/// `stem (3).ext`, ... — the first that `taken` says is not in use.
pub fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    let (stem, ext) = match base.rfind('.') {
        Some(i) if i > 0 => (&base[..i], &base[i..]),
        _ => (base, ""),
    };
    let mut n = 2u64;
    loop {
        let candidate = format!("{stem} ({n}){ext}");
        if !taken(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Compares file names in natural order: case-insensitively, with runs of
/// digits compared by value (`file2` < `file10`, `007` = `7`). Names that
/// compare equal this way are ordered by their bytes, so the order is total.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a, b);
    loop {
        let (Some(cx), Some(cy)) = (x.chars().next(), y.chars().next()) else {
            return match (x.is_empty(), y.is_empty()) {
                (true, true) => a.cmp(b),
                (true, false) => Ordering::Less,
                _ => Ordering::Greater,
            };
        };
        if cx.is_ascii_digit() && cy.is_ascii_digit() {
            let nx = x.bytes().take_while(u8::is_ascii_digit).count();
            let ny = y.bytes().take_while(u8::is_ascii_digit).count();
            let (dx, dy) = (x[..nx].trim_start_matches('0'), y[..ny].trim_start_matches('0'));
            // Without leading zeros, a longer run of digits is a larger number.
            let ord = dx.len().cmp(&dy.len()).then_with(|| dx.cmp(dy));
            if ord != Ordering::Equal {
                return ord;
            }
            x = &x[nx..];
            y = &y[ny..];
        } else {
            let (lx, ly) = (cx.to_lowercase().next().unwrap_or(cx), cy.to_lowercase().next().unwrap_or(cy));
            if lx != ly {
                return lx.cmp(&ly);
            }
            x = &x[cx.len_utf8()..];
            y = &y[cy.len_utf8()..];
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/files/path/tests.rs"]
mod tests;
