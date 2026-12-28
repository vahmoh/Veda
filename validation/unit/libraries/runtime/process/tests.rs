// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `runtime::process`.

use super::*;

fn read(text: &[u8]) -> Option<(&[u8], Option<&[u8]>)> {
    interpreter(text).map(|i| (i.path, i.argument))
}

#[test]
fn scripts_name_their_interpreter_as_linux_reads_them() {
    assert_eq!(read(b"#!/system/bin/python3\nprint(1)\n"), Some((&b"/system/bin/python3"[..], None)));
    // Blanks around the path and the argument go; the rest is one
    // argument, its blanks inside kept.
    assert_eq!(read(b"#! \t/system/bin/python3 -I -u \t\nx"), Some((&b"/system/bin/python3"[..], Some(&b"-I -u"[..]))));
    // One line without its end; a carriage return is kept, as Linux
    // keeps it.
    assert_eq!(read(b"#!/system/bin/tool"), Some((&b"/system/bin/tool"[..], None)));
    assert_eq!(read(b"#!/system/bin/tool\r\n"), Some((&b"/system/bin/tool\r"[..], None)));
    // Not scripts, or no interpreter.
    for text in [&b"\x7fELF"[..], b"# comment\n", b"#!\n", b"#!   \n", b""] {
        assert_eq!(read(text), None, "{text:?}");
    }
}

#[test]
fn a_first_line_ends_within_its_limit() {
    let mut long = b"#!/".to_vec();
    long.resize(SCRIPT_LINE_MAX, b'a');
    long.extend_from_slice(b"\nprint(1)\n");
    assert_eq!(read(&long), None);
    let mut fits = b"#!/".to_vec();
    fits.resize(SCRIPT_LINE_MAX - 1, b'a');
    fits.push(b'\n');
    assert_eq!(read(&fits).map(|(path, _)| path.len()), Some(SCRIPT_LINE_MAX - 3));
}
