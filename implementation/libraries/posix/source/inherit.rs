// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a POSIX program inherits from the POSIX program that starts it,
//! beyond the handles behind its descriptors: what `exec` keeps on Linux of
//! the signals (those ignored, and the mask), the nice value and the
//! `umask`, the descriptors that are no kernel object (a directory, the
//! empty input, the kernel log), and what makes a handle a socket (a Unix
//! domain socket's names, peer and options, a listening Internet socket's
//! address: `crate::carry`).
//!
//! They travel as `KEY=VALUE` entries of the new program's startup message,
//! where a Veda program's environment goes (a POSIX program's environment
//! is on its stack, `runtime::process`):
//!
//! | Key | Value |
//! |-----|-------|
//! | `posix.sigign` | the signals it ignores, in hexadecimal: bit `n - 1` for signal `n` |
//! | `posix.sigmask` | its main thread's signal mask, likewise |
//! | `posix.nice` | its nice value (`crate::sched`), in decimal |
//! | `posix.umask` | its `umask` (`crate::vfs`), in octal |
//! | `posix.name` | the name it was started by, where its process was named before that was known (`crate::process::reserve_child`) |
//! | `posix.fd.N` | descriptor `N`: `dir:PATH`, `null` or `log` |
//! | `posix.closed` | the standard descriptors (0, 1, 2) it starts without, which the parent left closed: their numbers, separated by commas |
//! | `posix.stack` | the main thread's stack: its top and size, in hexadecimal (`TOP:SIZE`), as the loader made it (`abi::startup::MAIN_STACK`) |
//! | `posix.carried.N` | descriptor `N` is a socket or a memory file, carried by the handles of roles `FD + N` and (a network connection's channel) `FD_EXTRA + N`, as `crate::carry` says, in hexadecimal |
//!
//! A program started by anything else inherits nothing of these: no signal
//! ignored or blocked, a nice value of 0, a `umask` of 022, and
//! descriptors only from handles (and standard ones, which it has whether
//! given them or not).

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// A descriptor that is no kernel object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pseudo {
    /// A directory, by its path.
    Dir(String),
    /// The empty input.
    Null,
    /// The kernel log.
    Log,
}

/// What a program inherits that its handles do not carry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inherited {
    /// The signals it ignores.
    pub ignored: u64,
    /// Its main thread's signal mask.
    pub mask: u64,
    /// Its nice value.
    pub nice: i32,
    /// Its `umask`; none for the usual one (`crate::vfs::USUAL_UMASK`).
    pub umask: Option<u32>,
    /// The name it was started by, if its process has another.
    pub name: Option<String>,
    /// Its descriptors that are no kernel object.
    pub fds: Vec<(i32, Pseudo)>,
    /// The standard descriptors it starts without.
    pub closed: Vec<i32>,
    /// Its descriptors that are sockets or memory files: what makes their
    /// handles what they are.
    pub carried: Vec<(i32, Vec<u8>)>,
    /// Its main thread's stack: its top and size.
    pub main_stack: Option<(usize, usize)>,
}

const IGNORED: &str = "posix.sigign";
const MASK: &str = "posix.sigmask";
const NICE: &str = "posix.nice";
const UMASK: &str = "posix.umask";
const NAME: &str = "posix.name";
const FD: &str = "posix.fd.";
const CLOSED: &str = "posix.closed";
const CARRIED: &str = "posix.carried.";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// A descriptor number of an entry's key, after its prefix.
fn fd_number(key: &str, prefix: &str) -> Option<i32> {
    key.strip_prefix(prefix).and_then(|n| n.parse::<i32>().ok()).filter(|&n| n >= 0)
}

impl Inherited {
    /// The startup message's entries that say it.
    pub fn entries(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.fds.len() + self.carried.len() + 2);
        if self.ignored != 0 {
            out.push(format!("{IGNORED}={:x}", self.ignored));
        }
        if self.mask != 0 {
            out.push(format!("{MASK}={:x}", self.mask));
        }
        if self.nice != 0 {
            out.push(format!("{NICE}={}", self.nice));
        }
        if let Some(umask) = self.umask {
            out.push(format!("{UMASK}={umask:o}"));
        }
        if let Some(name) = &self.name {
            out.push(format!("{NAME}={name}"));
        }
        for (n, fd) in &self.fds {
            out.push(match fd {
                Pseudo::Dir(path) => format!("{FD}{n}=dir:{path}"),
                Pseudo::Null => format!("{FD}{n}=null"),
                Pseudo::Log => format!("{FD}{n}=log"),
            });
        }
        for (n, carried) in &self.carried {
            out.push(format!("{CARRIED}{n}={}", hex(carried)));
        }
        if !self.closed.is_empty() {
            let numbers: Vec<String> = self.closed.iter().map(i32::to_string).collect();
            out.push(format!("{CLOSED}={}", numbers.join(",")));
        }
        out
    }

    /// What the startup message's entries `(key, value)` say; any entry not
    /// of these, or malformed, is left out.
    pub fn parse<'a>(entries: impl IntoIterator<Item = (&'a str, &'a str)>) -> Inherited {
        let mut out = Inherited::default();
        for (key, value) in entries {
            match key {
                IGNORED => out.ignored = u64::from_str_radix(value, 16).unwrap_or(0),
                abi::startup::MAIN_STACK => {
                    out.main_stack = value.split_once(':').and_then(|(top, size)| {
                        Some((usize::from_str_radix(top, 16).ok()?, usize::from_str_radix(size, 16).ok()?))
                    })
                }
                MASK => out.mask = u64::from_str_radix(value, 16).unwrap_or(0),
                NICE => out.nice = value.parse().ok().filter(|n| (-20..=19).contains(n)).unwrap_or(0),
                UMASK => out.umask = u32::from_str_radix(value, 8).ok().filter(|&m| m <= 0o777),
                NAME => out.name = Some(value.to_string()),
                CLOSED => {
                    out.closed =
                        value.split(',').filter_map(|n| n.parse().ok()).filter(|n| (0..=2).contains(n)).collect()
                }
                _ if key.starts_with(CARRIED) => {
                    let (Some(n), Some(carried)) = (fd_number(key, CARRIED), unhex(value)) else { continue };
                    out.carried.push((n, carried));
                }
                _ => {
                    let Some(n) = fd_number(key, FD) else {
                        continue;
                    };
                    let fd = match value {
                        "null" => Pseudo::Null,
                        "log" => Pseudo::Log,
                        v => match v.strip_prefix("dir:") {
                            Some(path) if path.starts_with('/') => Pseudo::Dir(path.to_string()),
                            _ => continue,
                        },
                    };
                    out.fds.push((n, fd));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inheritance_round_trips() {
        let i = Inherited {
            ignored: 1 << 12,
            mask: (1 << 9) | (1 << 63),
            nice: -7,
            umask: Some(0o077),
            name: Some("a=b".into()),
            fds: alloc::vec![(3, Pseudo::Dir("/home/user/a=b".into())), (0, Pseudo::Null), (2, Pseudo::Log),],
            carried: alloc::vec![(4, b"/tmp/s:1=".to_vec()), (5, alloc::vec![]), (6, alloc::vec![0xff, 0])],
            closed: alloc::vec![0, 2],
            main_stack: None,
        };
        let entries = i.entries();
        assert_eq!(entries[0], "posix.sigign=1000");
        let pairs: Vec<(&str, &str)> = entries.iter().map(|e| e.split_once('=').unwrap()).collect();
        assert_eq!(Inherited::parse(pairs), i);
        // Nothing to say, nothing said.
        assert!(Inherited::default().entries().is_empty());
    }

    #[test]
    fn malformed_entries_are_left_out() {
        let parsed = Inherited::parse([
            ("posix.sigign", "zz"),
            ("posix.sigmask", "10000000000000000"),
            ("posix.nice", "20"),
            ("posix.nice", "x"),
            ("posix.umask", "8"),
            ("posix.umask", "1000"),
            ("posix.closed", "3,-1,x"),
            ("posix.fd.-1", "null"),
            ("posix.fd.x", "null"),
            ("posix.fd.4", "pipe"),
            ("posix.fd.5", "dir:relative"),
            ("posix.fd.6", "log"),
            ("PATH", "/system/bin"),
            ("posix.carried.7", "zz"),
            ("posix.carried.8", "abc"),
            ("posix.carried.-9", "00"),
            ("posix.carried.x", "00"),
        ]);
        assert_eq!(parsed, Inherited { fds: alloc::vec![(6, Pseudo::Log)], ..Default::default() });
    }

    #[test]
    fn the_main_stack_comes_from_the_loader_alone() {
        let parsed = Inherited::parse([("posix.stack", "7ffff0000000:800000")]);
        assert_eq!(parsed.main_stack, Some((0x7fff_f000_0000, 0x80_0000)));
        // It is never passed on to a child, whose loader says its own.
        assert!(parsed.entries().is_empty());
        for bad in ["7ffff0000000", "x:800000", "1:y", ""] {
            assert_eq!(Inherited::parse([("posix.stack", bad)]).main_stack, None, "{bad}");
        }
    }
}
