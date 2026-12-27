// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `nvidia::installer::script`.

use super::*;

/// The first lines of release 620.73.04's script, as NVIDIA wrote them.
const REAL: &str = "#! /bin/sh\n\
    skip=1015\n\
    skip_decompress=842\n\
    size_decompress=173\n\
    label=\"NVIDIA Accelerated Graphics Driver for Linux-x86_64 620.73.04\"\n\
    version_string=620.73.04\n\
    targetdir=NVIDIA-Linux-x86_64-620.73.04-no-compat32\n\
    TMPROOT=${TMPDIR:=/tmp}\n";

#[test]
fn the_real_scripts_first_lines_are_read() {
    assert_eq!(
        Header::read(REAL.as_bytes()),
        Ok(Header {
            skip: 1015,
            version: String::from("620.73.04"),
            label: String::from("NVIDIA Accelerated Graphics Driver for Linux-x86_64 620.73.04"),
            target_directory: String::from("NVIDIA-Linux-x86_64-620.73.04-no-compat32"),
        })
    );
}

#[test]
fn a_variable_is_read_where_it_is_first_set_and_before_the_archive() {
    // A later line does not change a variable, and one indented or
    // exported is not a line that sets it.
    let later = std::format!("{REAL}skip=7\nversion_string=1.0\n  label=other\nexport targetdir=x\n");
    assert_eq!(Header::read(later.as_bytes()), Header::read(REAL.as_bytes()));
    // Lines from `skip` on are the archive's: `label` on line 3 is
    // read, `targetdir` on line 4 is not.
    let script = b"version_string=1.0\nskip=4\nlabel=x\ntargetdir=y\n";
    assert_eq!(Header::read(script), Err(Error::Unset("targetdir")));
    assert!(Header::read(b"version_string=1.0\nskip=5\nlabel=x\ntargetdir=y\n").is_ok());
    // A last line that the head cuts is not read.
    let cut = REAL.strip_suffix("-no-compat32\nTMPROOT=${TMPDIR:=/tmp}\n").unwrap_or_default();
    assert_eq!(Header::read(cut.as_bytes()), Err(Error::Unset("targetdir")));
}

#[test]
fn a_missing_variable_is_named() {
    for variable in ["skip", "version_string", "label", "targetdir"] {
        let without = REAL.replace(&std::format!("\n{variable}="), "\nnot=");
        assert_eq!(Header::read(without.as_bytes()), Err(Error::Unset(variable)));
    }
    assert_eq!(Header::read(b""), Err(Error::Unset("skip")));
}

#[test]
fn a_value_is_text_a_shell_would_not_change() {
    assert_eq!(text(b"620.73.04"), Some("620.73.04"));
    assert_eq!(text(b"\"NVIDIA Accelerated Graphics Driver\""), Some("NVIDIA Accelerated Graphics Driver"));
    assert_eq!(text(b"'a (b) c'"), Some("a (b) c"));
    // Empty, unquoted with a space or what a shell reads otherwise,
    // quoted with what a shell expands, half quoted, not ASCII, too
    // long.
    for value in [
        &b""[..],
        b"\"\"",
        b"a b",
        b"a;b",
        b"${TMPDIR:=/tmp}",
        b"\"$HOME\"",
        b"\"`id`\"",
        b"\"a\\\"b\"",
        b"\"a\"b\"",
        b"\"a",
        b"a\"",
        b"\"",
        b"'a\"",
        b"\"caf\xC3\xA9\"",
        b"\"a\tb\"",
    ] {
        assert_eq!(text(value), None, "{}", value.escape_ascii());
    }
    assert!(text(&[b'a'; limits::VALUE]).is_some());
    assert!(text(&[b'a'; limits::VALUE + 1]).is_none());
}

#[test]
fn a_wrong_value_is_named() {
    let with = |from: &str, to: &str| Header::read(REAL.replace(from, to).as_bytes());
    for skip in ["skip=\n", "skip=1\n", "skip=0\n", "skip=-3\n", "skip=+3\n", "skip=0x10\n", "skip=99999999999\n"] {
        assert_eq!(with("skip=1015\n", skip), Err(Error::Value("skip")), "{skip}");
    }
    assert_eq!(with("skip=1015", "skip=\"1015\"").map(|header| header.skip), Ok(1015));
    assert_eq!(with("=620.73.04", "=\"620 73\""), Err(Error::Value("version_string")));
    assert_eq!(with("=620.73.04", "=$version"), Err(Error::Value("version_string")));
    assert_eq!(with("targetdir=NVIDIA", "targetdir=../NVIDIA"), Err(Error::Value("targetdir")));
    assert_eq!(with("=NVIDIA-Linux-x86_64-620.73.04-no-compat32", "=.."), Err(Error::Value("targetdir")));
    assert_eq!(with("label=\"NVIDIA", "label=\"$(id) NVIDIA"), Err(Error::Value("label")));
    // A script with DOS line ends is not one makeself wrote.
    assert_eq!(Header::read(REAL.replace('\n', "\r\n").as_bytes()), Err(Error::Value("skip")));
}
