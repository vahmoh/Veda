// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A file's permission bits as people write them, for `chmod`: a number in
//! octal (`755`) or what is to change (`+x`, `u=rw,go-w`), as POSIX has
//! them; and as `ls -l` shows them (`rwxr-xr-x`).

use alloc::string::String;
use alloc::vec::Vec;

/// All that a file has: may be read, written and run (`rwx`) by its owner,
/// its group and others, and set-user-ID, set-group-ID and sticky.
const ALL: u32 = 0o7777;
/// What a change that does not say for whom gives nobody: to write what is
/// not theirs. (POSIX has it go by the user's umask, which is usually this.)
const UNASKED: u32 = 0o022;

/// What is to become of a file's permission bits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// They are to be these.
    To(u32),
    /// Each of these is done to them, in turn.
    By(Vec<Step>),
}

/// One change of a list: `u+x`, `=r`, `g=u`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The bits of those it is for; `None`: everybody, as it does not say.
    of: Option<u32>,
    /// `+`, `-` or `=`.
    operator: char,
    bits: Bits,
}

/// The bits a [`Step`] adds, takes away or sets, before those of others than
/// it is for are left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bits {
    /// These, and with `run` also `x`, if it is a folder's or somebody has
    /// it already (`X`).
    Letters { bits: u32, run: bool },
    /// As the owner (6), the group (3) or others (0: how far their bits are
    /// up) have it now.
    As(u32),
}

impl Change {
    /// Reads `text`; `None` if it says nothing of the kind.
    pub fn parse(text: &str) -> Option<Change> {
        if text.starts_with(|c: char| c.is_ascii_digit()) {
            return u32::from_str_radix(text, 8).ok().filter(|bits| bits & !ALL == 0).map(Change::To);
        }
        let mut steps = Vec::new();
        for clause in text.split(',') {
            let at = clause.find(['+', '-', '='])?;
            let of = match &clause[..at] {
                "" => None,
                who => Some(who.chars().try_fold(0, |of, c| Some(of | whose(c)?))?),
            };
            // One or more operators, each with its letters.
            let mut rest = &clause[at..];
            while let Some(operator) = rest.chars().next() {
                let end = rest[1..].find(['+', '-', '=']).map_or(rest.len(), |i| i + 1);
                steps.push(Step { of, operator, bits: Bits::parse(&rest[1..end])? });
                rest = &rest[end..];
            }
        }
        Some(Change::By(steps))
    }

    /// The bits of a file, or a folder (`is_dir`), that has `mode`, once
    /// changed.
    pub fn apply(&self, mode: u32, is_dir: bool) -> u32 {
        match self {
            Change::To(bits) => *bits,
            Change::By(steps) => steps.iter().fold(mode & ALL, |mode, step| step.apply(mode, is_dir)),
        }
    }
}

/// The bits of whom the letter `c` names.
fn whose(c: char) -> Option<u32> {
    match c {
        'u' => Some(0o4700),
        'g' => Some(0o2070),
        'o' => Some(0o1007),
        'a' => Some(ALL),
        _ => None,
    }
}

impl Bits {
    /// Reads what follows an operator: letters, or whose bits to take.
    fn parse(letters: &str) -> Option<Bits> {
        match letters {
            "u" => return Some(Bits::As(6)),
            "g" => return Some(Bits::As(3)),
            "o" => return Some(Bits::As(0)),
            _ => {}
        }
        let (mut bits, mut run) = (0, false);
        for c in letters.chars() {
            bits |= match c {
                'r' => 0o444,
                'w' => 0o222,
                'x' => 0o111,
                's' => 0o6000,
                't' => 0o1000,
                'X' => {
                    run = true;
                    0
                }
                _ => return None,
            };
        }
        Some(Bits::Letters { bits, run })
    }
}

impl Step {
    fn apply(&self, mode: u32, is_dir: bool) -> u32 {
        let bits = match self.bits {
            Bits::Letters { bits, run: true } if is_dir || mode & 0o111 != 0 => bits | 0o111,
            Bits::Letters { bits, .. } => bits,
            Bits::As(up) => (mode >> up & 0o7) * 0o111,
        };
        let of = self.of.unwrap_or(ALL);
        let given = bits & self.of.unwrap_or(ALL & !UNASKED);
        match self.operator {
            '+' => mode | given,
            '-' => mode & !(bits & of),
            _ => mode & !of | given,
        }
    }
}

/// `mode`'s nine letters: `rwxr-xr-x`, an `s` or `t` (a capital where there
/// is no `x` with it) for the special ones.
pub fn letters(mode: u32) -> String {
    let mut out = String::new();
    for (up, special, letter) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
        let of = mode >> up;
        out.push(if of & 4 != 0 { 'r' } else { '-' });
        out.push(if of & 2 != 0 { 'w' } else { '-' });
        out.push(match (of & 1 != 0, mode & special != 0) {
            (true, true) => letter,
            (false, true) => letter.to_ascii_uppercase(),
            (true, false) => 'x',
            (false, false) => '-',
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `text` makes of a file's `mode`.
    fn file(text: &str, mode: u32) -> u32 {
        Change::parse(text).unwrap_or_else(|| panic!("{text}")).apply(mode, false)
    }

    fn folder(text: &str, mode: u32) -> u32 {
        Change::parse(text).unwrap_or_else(|| panic!("{text}")).apply(mode, true)
    }

    #[test]
    fn numbers_are_octal() {
        assert_eq!(file("755", 0o600), 0o755);
        assert_eq!(file("0644", 0o777), 0o644);
        assert_eq!(file("4755", 0), 0o4755);
        assert_eq!(file("0", 0o777), 0);
        assert_eq!(folder("700", 0o2755), 0o700);
    }

    #[test]
    fn letters_say_what_changes_and_for_whom() {
        for (text, before, after) in [
            ("u+x", 0o644, 0o744),
            ("go-w", 0o666, 0o644),
            ("a=r", 0o755, 0o444),
            ("ug=rw,o=", 0o755, 0o660),
            ("u=rwx,go=rx", 0, 0o755),
            ("u+r-w+x", 0o200, 0o500),
            ("ugo+rwx", 0, 0o777),
            ("o=", 0o777, 0o770),
            ("g+s", 0o755, 0o2755),
            ("u+s,o+t", 0o755, 0o5755),
            ("a-s", 0o6755, 0o755),
            ("+t", 0o777, 0o1777),
            // Only others' bits have the sticky one, and only the owner's
            // and the group's the other two.
            ("u+t", 0o755, 0o755),
            ("o+s", 0o755, 0o755),
            // Setting somebody's bits takes their special one too.
            ("u=rwx", 0o6755, 0o2755),
            // As somebody else has it.
            ("g=u", 0o640, 0o660),
            ("o+g", 0o750, 0o755),
            ("u-o", 0o775, 0o275),
            ("go=u,go-w", 0o700, 0o755),
        ] {
            assert_eq!(file(text, before), after, "{text} of {before:o}");
        }
    }

    #[test]
    fn a_change_for_nobody_named_lets_nobody_else_write() {
        for (text, before, after) in [
            ("+x", 0o644, 0o755),
            ("-x", 0o755, 0o644),
            ("+w", 0o444, 0o644),
            ("-w", 0o666, 0o444),
            ("=rw", 0o777, 0o644),
            ("=", 0o777, 0),
            ("a+w", 0o444, 0o666),
        ] {
            assert_eq!(file(text, before), after, "{text} of {before:o}");
        }
    }

    #[test]
    fn a_capital_x_is_for_folders_and_programs() {
        assert_eq!(file("a+X", 0o644), 0o644);
        assert_eq!(file("a+X", 0o744), 0o755);
        assert_eq!(folder("a+X", 0o644), 0o755);
        assert_eq!(folder("go=rX", 0o700), 0o755);
        assert_eq!(file("go=rX", 0o600), 0o644);
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            "x",
            "8",
            "799",
            "10000",
            "77777777777777777777",
            "0x1",
            "7 5 5",
            "755,+x",
            "u",
            "u+q",
            "q+x",
            "u+ug",
            "+ x",
            "+x,",
            ",+x",
            "u+x,,g+x",
            "é+x",
            "u+é",
        ] {
            assert_eq!(Change::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn bits_read_as_ls_writes_them() {
        for (mode, text) in [
            (0o755, "rwxr-xr-x"),
            (0o644, "rw-r--r--"),
            (0o000, "---------"),
            (0o777, "rwxrwxrwx"),
            (0o4755, "rwsr-xr-x"),
            (0o2755, "rwxr-sr-x"),
            (0o1777, "rwxrwxrwt"),
            (0o7000, "--S--S--T"),
            // A type's bits above them make no difference.
            (0o100_640, "rw-r-----"),
        ] {
            assert_eq!(letters(mode), text);
        }
    }
}
