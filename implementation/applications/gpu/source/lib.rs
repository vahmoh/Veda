// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the `gpu` command decides without the compute service, tested on
//! the host: what its arguments ask for ([`Command::parse`]), what a
//! program is started with ([`environment`], [`directory`]), and how the
//! command ends when the program has ([`exit_status`]).

use proto::compute::stream::Ended;

pub const USAGE: &str = "\
usage: gpu COMMAND [ARGUMENTS]

  gpu status                      the graphics cards, NVIDIA's driver and the GPU VM
  gpu install [--agree]           fetch NVIDIA's driver from NVIDIA (asks whether you agree
                                  to NVIDIA's licence; --agree says you have read it and do)
  gpu licence                     show NVIDIA's licence for the driver
  gpu remove [-y]                 remove the driver that was fetched, and stop the GPU VM
  gpu run [-e NAME=VALUE]... PROGRAM [ARGUMENTS]
                                  run a Linux program on the card, in this directory, with
                                  the files of your home; -e sets a variable of its environment
  gpu stop                        stop the GPU VM, ending the programs on it
";

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Status,
    Install {
        agreed: bool,
    },
    Licence,
    Remove {
        yes: bool,
    },
    /// The program's name, its arguments (its own name first, as programs
    /// are given them), and the variables set for it.
    Run {
        file: String,
        arguments: Vec<String>,
        set: Vec<(String, String)>,
    },
    Stop,
}

impl Command {
    /// Reads the command's arguments; `Err` says what is wrong with them.
    pub fn parse(args: &[String]) -> Result<Command, String> {
        let Some((command, rest)) = args.split_first() else { return Ok(Command::Help) };
        let only = |flags: &[&str]| match rest.iter().find(|a| !flags.contains(&a.as_str())) {
            Some(other) => Err(format!("{command} takes no {other}")),
            None => Ok(!rest.is_empty()),
        };
        match command.as_str() {
            "-h" | "--help" | "help" => Ok(Command::Help),
            "status" => only(&[]).map(|_| Command::Status),
            "install" => only(&["--agree"]).map(|agreed| Command::Install { agreed }),
            "licence" | "license" => only(&[]).map(|_| Command::Licence),
            "remove" => only(&["-y", "--yes"]).map(|yes| Command::Remove { yes }),
            "stop" => only(&[]).map(|_| Command::Stop),
            "run" => {
                // The command's own options end at the program's name:
                // what follows it is the program's.
                let mut set = Vec::new();
                let mut rest = rest;
                loop {
                    match rest {
                        [flag, pair, more @ ..] if flag == "-e" => {
                            let (name, value) = pair
                                .split_once('=')
                                .filter(|(name, _)| !name.is_empty())
                                .ok_or_else(|| format!("-e takes NAME=VALUE, not {pair}"))?;
                            set.push((name.to_string(), value.to_string()));
                            rest = more;
                        }
                        [flag] if flag == "-e" => return Err("-e takes NAME=VALUE".into()),
                        [flag, more @ ..] if flag == "--" => {
                            rest = more;
                            break;
                        }
                        [flag, ..] if flag.starts_with('-') => return Err(format!("gpu run has no option {flag}")),
                        _ => break,
                    }
                }
                match rest {
                    [file, ..] if !file.is_empty() => {
                        Ok(Command::Run { file: file.clone(), arguments: rest.to_vec(), set })
                    }
                    _ => Err("gpu run names a program".into()),
                }
            }
            other => Err(format!("there is no command {other}")),
        }
    }
}

/// The variables of the command's own environment that a program on the
/// card gets too: what says how to write to the terminal and in which
/// language, and who runs it. The rest is Veda's (where Veda's programs
/// are), and means nothing to a Linux program.
const PASSED: [&str; 7] = ["TERM", "COLORTERM", "LANG", "LANGUAGE", "TZ", "USER", "LOGNAME"];

/// The environment a program is started with: those of `own` (the
/// command's) that are [`PASSED`] or begin with `LC_`, then what `-e` set,
/// which wins.
pub fn environment(own: impl IntoIterator<Item = (String, String)>, set: &[(String, String)]) -> Vec<(String, String)> {
    let mut environment: Vec<(String, String)> = own
        .into_iter()
        .filter(|(name, _)| PASSED.contains(&name.as_str()) || name.starts_with("LC_"))
        .filter(|(name, _)| !set.iter().any(|(set, _)| set == name))
        .collect();
    environment.extend(set.iter().cloned());
    environment
}

/// The directory a program is started in: the command's own, which has to
/// be the home or inside it, the program having no other files. `Err`
/// says so, in words.
pub fn directory(current: &str, home: &str) -> Result<String, String> {
    let home = home.trim_end_matches('/');
    let inside =
        !home.is_empty() && (current == home || current.strip_prefix(home).is_some_and(|rest| rest.starts_with('/')));
    if inside {
        Ok(current.to_string())
    } else {
        Err(format!("programs on the card have the files of your home ({home}) and no others: run it from there"))
    }
}

/// The status the command ends with when the program has: the program's
/// own, or as shells say that a signal ended it (128 and the signal).
pub fn exit_status(ended: &Ended) -> i32 {
    if ended.signal != 0 { 128 + ended.signal } else { ended.status }
}

/// `bytes` as people read them: `512 B`, `12 KiB`, `3.4 MiB`.
pub fn bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    match UNITS.get(unit) {
        Some(unit) if value < 10.0 => format!("{value:.1} {unit}"),
        Some(unit) => format!("{value:.0} {unit}"),
        None => format!("{bytes} B"),
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/gpu/tests.rs"]
mod tests;
