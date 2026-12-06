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
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_commands_are_read() {
        let parse = |words: &[&str]| Command::parse(&args(words));
        assert_eq!(parse(&[]), Ok(Command::Help));
        assert_eq!(parse(&["--help"]), Ok(Command::Help));
        assert_eq!(parse(&["status"]), Ok(Command::Status));
        assert_eq!(parse(&["install"]), Ok(Command::Install { agreed: false }));
        assert_eq!(parse(&["install", "--agree"]), Ok(Command::Install { agreed: true }));
        assert_eq!(parse(&["license"]), Ok(Command::Licence));
        assert_eq!(parse(&["remove", "-y"]), Ok(Command::Remove { yes: true }));
        assert_eq!(parse(&["stop"]), Ok(Command::Stop));
        for bad in
            [&["status", "now"][..], &["install", "-y"], &["remove", "--agree"], &["start"], &["run"], &["run", ""]]
        {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn what_follows_a_program_s_name_is_the_program_s() {
        let parse = |words: &[&str]| Command::parse(&args(words));
        assert_eq!(
            parse(&["run", "nvidia-smi", "-L", "--help"]),
            Ok(Command::Run {
                file: "nvidia-smi".into(),
                arguments: args(&["nvidia-smi", "-L", "--help"]),
                set: vec![]
            })
        );
        assert_eq!(
            parse(&["run", "-e", "CUDA_VISIBLE_DEVICES=0", "-e", "A=", "./train", "-e", "x"]),
            Ok(Command::Run {
                file: "./train".into(),
                arguments: args(&["./train", "-e", "x"]),
                set: pairs(&[("CUDA_VISIBLE_DEVICES", "0"), ("A", "")]),
            })
        );
        // A program whose name begins with a dash, after `--`.
        assert_eq!(
            parse(&["run", "--", "-odd", "1"]),
            Ok(Command::Run { file: "-odd".into(), arguments: args(&["-odd", "1"]), set: vec![] })
        );
        for bad in [&["run", "-e"][..], &["run", "-e", "NOVALUE", "p"], &["run", "-e", "=1", "p"], &["run", "-x", "p"]]
        {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_program_gets_the_terminal_s_words_and_not_veda_s_places() {
        let own = pairs(&[
            ("PATH", "/system/bin"),
            ("TERM", "xterm-256color"),
            ("LC_ALL", "C"),
            ("HOME", "/home/ada"),
            ("LANG", "en"),
        ]);
        assert_eq!(
            environment(own.clone(), &pairs(&[("LANG", "fa"), ("PATH", "/home/ada/bin")])),
            pairs(&[("TERM", "xterm-256color"), ("LC_ALL", "C"), ("LANG", "fa"), ("PATH", "/home/ada/bin")])
        );
        assert_eq!(environment(own, &[]), pairs(&[("TERM", "xterm-256color"), ("LC_ALL", "C"), ("LANG", "en")]));
    }

    #[test]
    fn a_program_starts_in_the_home_or_inside_it() {
        assert_eq!(directory("/home/ada", "/home/ada").as_deref(), Ok("/home/ada"));
        assert_eq!(directory("/home/ada/work", "/home/ada/").as_deref(), Ok("/home/ada/work"));
        for outside in ["/home/adam", "/tmp", "/", "/home"] {
            assert!(directory(outside, "/home/ada").is_err(), "{outside}");
        }
        assert!(directory("/anywhere", "").is_err());
    }

    #[test]
    fn the_command_ends_as_the_program_did() {
        let ended = |status, signal| Ended { status, signal, problem: String::new() };
        assert_eq!(exit_status(&ended(0, 0)), 0);
        assert_eq!(exit_status(&ended(3, 0)), 3);
        assert_eq!(exit_status(&ended(0, 9)), 137);
        assert_eq!([512, 12 * 1024, 412_406_429].map(bytes), ["512 B", "12 KiB", "393 MiB"]);
    }
}
