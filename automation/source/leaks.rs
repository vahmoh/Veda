// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The check that no image names the machine it was built on, or its user.
//!
//! Compilers write the paths of sources into programs (what a panic or an
//! assertion says), builds note how they were configured, and those of
//! Linux and of NVIDIA's modules note who ran them, on which computer.
//! Veda's are told to call this machine's directories, its user and itself
//! by fixed names ([`util::path_remaps`], `PREFIX_MAP` in the ports' build
//! scripts, and `veda@veda` in `linux/build.sh`): an image would tell
//! everyone who has it who built it, and where. What a new program, port or
//! flag leaks all the same is found here, whenever an image is made.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::databases;
use crate::util::{self, Result};

/// Directories on Veda itself that its programs name and that may be the
/// home directory of a build machine too, where they say nothing of it: the
/// first account's home, and the Linux root from before accounts.
const ON_VEDA: [&str; 2] = [databases::HOME, "/home/linux"];

/// Names of a computer that say nothing of it: Veda's own, which its
/// terminal's prompt has (`alice@veda`), and what every computer calls
/// itself.
const ANY_COMPUTER: [&str; 2] = ["veda", "localhost"];

/// How many files the error lists.
const LISTED: usize = 20;

/// How much of a path the error shows after the directory, in bytes.
const SHOWN: usize = 200;

/// Fails if one of `files` (what each is called, and what it holds) names
/// this machine's home directory, the checkout, Cargo's home or the target
/// directory, or its user and itself (`USER@COMPUTER`): the error lists
/// those files, with what each says. Compressed data is not looked into,
/// such as AMD64's kernel, all but its version.
pub fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Result {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let names = names(home, util::path_remaps(), &said("whoami", &[]), &said("uname", &["-n"]));
    let leaks = find(&names, files);
    if leaks.is_empty() { Ok(()) } else { Err(error(&leaks)) }
}

/// What `program` says of this machine; nothing if it cannot.
fn said(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program).args(arguments).output();
    output.map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string()).unwrap_or_default()
}

/// A file that names this machine: the first text in it that does, and how
/// many do.
#[derive(Debug, PartialEq)]
struct Leak {
    file: String,
    text: String,
    count: usize,
}

/// What no image may name: this machine's [`directories`], and its
/// [`builder`].
fn names(home: Option<PathBuf>, remaps: Vec<(PathBuf, &str)>, user: &str, computer: &str) -> Vec<OsString> {
    let directories = directories(home, remaps).into_iter().map(PathBuf::into_os_string);
    directories.chain(builder(user, computer).map(OsString::from)).collect()
}

/// The user and the computer as the builds of Linux and of NVIDIA's modules
/// write them, unless they are given others: `USER@COMPUTER`. `None` if one
/// is not known, or the computer's name is one of [`ANY_COMPUTER`].
fn builder(user: &str, computer: &str) -> Option<String> {
    let known = !user.is_empty() && !computer.is_empty() && !ANY_COMPUTER.contains(&computer);
    known.then(|| format!("{user}@{computer}"))
}

/// The directories among them: the home directory, and those that Veda is
/// built from (`remaps`, with the fixed name each gets), but one inside
/// another. Left out are those that any image names, wherever it was
/// built: [`ON_VEDA`], the fixed names themselves, and a directory at the
/// root (`/root`, `/src`), which other paths have as a part.
fn directories(home: Option<PathBuf>, remaps: Vec<(PathBuf, &str)>) -> Vec<PathBuf> {
    let home = home.filter(|home| !ON_VEDA.iter().any(|dir| home == Path::new(dir)));
    let built_from = remaps.into_iter().filter(|(dir, name)| dir != Path::new(name)).map(|(dir, _)| dir);
    let mut dirs: Vec<PathBuf> = home
        .into_iter()
        .chain(built_from)
        .filter(|dir| dir.is_absolute() && dir.components().count() > 2)
        // Without a slash at the end, which an environment variable may have.
        .map(|dir| dir.components().collect())
        .collect();
    // One inside another comes after it.
    dirs.sort();
    dirs.dedup_by(|dir, before| dir.starts_with(before));
    dirs
}

/// Those of `files` that have one of `names`. Where a name goes on, it is
/// another's: `/home/adam` is not `/home/ada`, and `nevada@pc` not `ada@pc`.
fn find<'a>(names: &[OsString], files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<Leak> {
    let goes_on = |b: &u8| b.is_ascii_alphanumeric() || b"-._".contains(b);
    let mut leaks = Vec::new();
    for (file, data) in files {
        let mut first = None;
        let mut count = 0;
        for name in names {
            let name = name.as_encoded_bytes();
            let mut at = 0;
            while let Some(found) = util::find(&data[at..], name) {
                let start = at + found;
                at = start + name.len();
                // A path starts at its slash, whatever is before it (`-I/home/ada`).
                let started_before = !name.starts_with(b"/") && data[..start].last().is_some_and(goes_on);
                if started_before || data.get(at).is_some_and(goes_on) {
                    continue;
                }
                first.get_or_insert_with(|| shown(&data[start..], name.len()));
                count += 1;
            }
        }
        if let Some(text) = first {
            leaks.push(Leak { file: file.to_string(), text, count });
        }
    }
    leaks
}

/// The text that `data` starts with, whose first `known` bytes are a name:
/// up to what ends a path in a program's or a script's text.
fn shown(data: &[u8], known: usize) -> String {
    let ends = |b: &u8| !b.is_ascii_graphic() || b"\"'`:;,=()<>|".contains(b);
    let more = data[known..].iter().take(SHOWN).position(ends).unwrap_or(SHOWN.min(data.len() - known));
    String::from_utf8_lossy(&data[..known + more]).into_owned()
}

/// What the build says of `leaks`.
fn error(leaks: &[Leak]) -> String {
    let mut text = String::from(
        "the image tells everyone who has it who built it, or where (\"No paths or names of the build machine\" in \
         documentation/DEVELOPING.md says what keeps them out):\n",
    );
    for leak in leaks.iter().take(LISTED) {
        let more = if leak.count > 1 { format!(" (and {} more)", leak.count - 1) } else { String::new() };
        text += &format!("  {}: {}{more}\n", leak.file, leak.text);
    }
    if leaks.len() > LISTED {
        text += &format!("  and {} more files\n", leaks.len() - LISTED);
    }
    text + "A part built before its script kept them out has to be built again: `cargo automation toolchain`, `linux`, \
            `web`, `python` or `models`."
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(home: &str, remaps: &[(&str, &'static str)]) -> Vec<PathBuf> {
        directories(Some(home.into()), remaps.iter().map(|(dir, name)| (dir.into(), *name)).collect())
    }

    #[test]
    fn a_file_that_names_this_machine_is_a_leak() {
        let names = names(Some("/home/ada".into()), vec![("/srv/Veda".into(), "/veda")], "ada", "pc");
        let program: &[u8] =
            b"\x7fELF\0/home/ada/.cargo/a-1.0/source/a.rs\0/veda/b.rs\0compiler: /srv/Veda/target/gcc -O2\0";
        let files: [(&str, &[u8]); 9] = [
            ("bin/clean", b"\0/cargo/a-1.0/source/a.rs\0/veda/b.rs\0/home/user/.local\0/srv/veda\0"),
            ("bin/others", b"\0/home/adam/a.rs\0/home/ada.rs\0/home/ada_/a.rs\0/srv/Veda-2/a.rs\0"),
            ("linux/clean", b"Linux version 7.2.9 (veda@veda) (gcc 15.2.0) #1 SMP"),
            ("linux/others", b"nevada@pc, ada@pc2, ada@pc.example.org, ada@PC, ada at pc"),
            ("linux/kernel", b"Linux version 7.2.9 (ada@pc) (gcc 15.2.0) #1 SMP"),
            ("bin/leaky", program),
            ("lib/data.json", b"{\"userbase\": \"/home/ada/.local\"}"),
            // As the last thing in a file, and with nothing after it.
            ("lib/end", b"/home/ada"),
            ("lib/empty", b""),
        ];
        let leak = |file: &str, text: &str, count| Leak { file: file.into(), text: text.into(), count };
        assert_eq!(
            find(&names, files),
            [
                leak("linux/kernel", "ada@pc", 1),
                leak("bin/leaky", "/home/ada/.cargo/a-1.0/source/a.rs", 2),
                leak("lib/data.json", "/home/ada/.local", 1),
                leak("lib/end", "/home/ada", 1),
            ]
        );
    }

    #[test]
    fn a_path_ends_where_its_text_does() {
        let shown = |text: &str| shown(text.as_bytes(), "/home/ada".len());
        assert_eq!(shown("/home/ada/a b"), "/home/ada/a");
        assert_eq!(shown("/home/ada/a=/veda"), "/home/ada/a");
        assert_eq!(shown("/home/ada/a.rs:12"), "/home/ada/a.rs");
        // A program's texts may have nothing between them.
        assert_eq!(shown(&format!("/home/ada/{}", "a".repeat(9999))).len(), "/home/ada".len() + SHOWN);
    }

    #[test]
    fn directories_that_say_nothing_of_this_machine_are_not_looked_for() {
        let remaps = [("/home/ada/.cargo", "/cargo"), ("/srv/Veda", "/veda"), ("/srv/Veda/target", "/veda/target")];
        assert_eq!(dirs("/home/ada", &remaps), [Path::new("/home/ada"), Path::new("/srv/Veda")]);
        // The target directory apart from the checkout.
        let apart = [("/home/ada/Veda", "/veda"), ("/big disk/target", "/veda/target")];
        assert_eq!(dirs("/home/ada", &apart), [Path::new("/big disk/target"), Path::new("/home/ada")]);
        // One whose name only starts as another's does is not inside it.
        assert_eq!(dirs("/home/ada", &[("/home/ada2/Veda", "/veda")]).len(), 2);
        // A slash at the end is not part of the name.
        assert_eq!(dirs("/home/ada/", &[])[0].as_os_str(), "/home/ada");
        // Names that Veda has itself, and root's home; the checkout in one is looked for.
        for home in ["/home/user", "/home/user/", "/home/linux", "/root", "/", ""] {
            assert_eq!(dirs(home, &[]), Vec::<PathBuf>::new(), "{home}");
        }
        let checkout = "/home/user/Veda";
        assert_eq!(dirs(databases::HOME, &[(checkout, "/veda")]), [Path::new(checkout)]);
        // A checkout where its fixed name says, in a container.
        assert_eq!(dirs("/root", &[("/veda", "/veda"), ("/veda/target", "/veda/target")]), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_computer_without_a_name_of_its_own_is_not_looked_for() {
        assert_eq!(builder("ada", "pc").as_deref(), Some("ada@pc"));
        for (user, computer) in [("ada", "veda"), ("root", "localhost"), ("", "pc"), ("ada", "")] {
            assert_eq!(builder(user, computer), None, "{user}@{computer}");
        }
        // What is asked for them says something, or nothing.
        assert_eq!(said("echo", &["pc"]), "pc");
        assert_eq!(said("no-such-program", &[]), "");
    }

    #[test]
    fn the_error_lists_the_files_and_what_they_say() {
        let leak = |n: usize| Leak { file: format!("bin/{n}"), text: "/home/ada/a.rs".into(), count: n };
        let text = error(&[leak(1), leak(3)]);
        assert!(text.contains("\n  bin/1: /home/ada/a.rs\n  bin/3: /home/ada/a.rs (and 2 more)\n"), "{text}");
        assert!(!text.contains("more files"), "{text}");
        let many: Vec<Leak> = (0..LISTED + 5).map(leak).collect();
        assert!(error(&many).contains("\n  and 5 more files\n"));
    }
}
