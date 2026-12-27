// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gpu`.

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
    for bad in [&["status", "now"][..], &["install", "-y"], &["remove", "--agree"], &["start"], &["run"], &["run", ""]]
    {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn what_follows_a_program_s_name_is_the_program_s() {
    let parse = |words: &[&str]| Command::parse(&args(words));
    assert_eq!(
        parse(&["run", "nvidia-smi", "-L", "--help"]),
        Ok(Command::Run { file: "nvidia-smi".into(), arguments: args(&["nvidia-smi", "-L", "--help"]), set: vec![] })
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
    for bad in [&["run", "-e"][..], &["run", "-e", "NOVALUE", "p"], &["run", "-e", "=1", "p"], &["run", "-x", "p"]] {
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
