// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The check that no image names the machine it was built on.
//!
//! Compilers write the paths of sources into programs (what a panic or an
//! assertion says), and builds note how they were configured. Veda's are
//! told to call this machine's directories by fixed names
//! ([`util::path_remaps`], and `PREFIX_MAP` in the ports' build scripts):
//! an image would tell everyone who has it who built it, and where. What a
//! new program, port or flag leaks all the same is found here, whenever an
//! image is made.

use std::path::{Path, PathBuf};

use crate::databases;
use crate::util::{self, Result};

/// Directories on Veda itself that its programs name and that may be the
/// home directory of a build machine too, where they say nothing of it: the
/// first account's home, and the Linux root from before accounts.
const ON_VEDA: [&str; 2] = [databases::HOME, "/home/linux"];

/// How many files the error lists.
const LISTED: usize = 20;

/// How much of a path the error shows after the directory, in bytes.
const SHOWN: usize = 200;

/// Fails if one of `files` (what each is called, and what it holds) names
/// this machine's home directory, the checkout, Cargo's home or the target
/// directory: the error lists those files, with a path of each. Compressed
/// data is not looked into, such as the driver VM's kernel.
pub fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Result {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let leaks = find(&directories(home, util::path_remaps()), files);
    if leaks.is_empty() { Ok(()) } else { Err(error(&leaks)) }
}

/// A file that names a directory of this machine's: the first path it
/// names there, and how many it names.
#[derive(Debug, PartialEq)]
struct Leak {
    file: String,
    path: String,
    paths: usize,
}

/// The directories no image may name: the home directory, and those that
/// Veda is built from (`remaps`, with the fixed name each gets), but one
/// inside another. Left out are those that any image names, wherever it was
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

/// Those of `files` that name one of `dirs`. Where its name goes on, it is
/// another's: `/home/adam` is not `/home/ada`.
fn find<'a>(dirs: &[PathBuf], files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<Leak> {
    let goes_on = |b: &u8| b.is_ascii_alphanumeric() || b"-._".contains(b);
    let mut leaks = Vec::new();
    for (file, data) in files {
        let mut first = None;
        let mut paths = 0;
        for dir in dirs {
            let dir = dir.as_os_str().as_encoded_bytes();
            let mut at = 0;
            while let Some(found) = util::find(&data[at..], dir) {
                let start = at + found;
                at = start + dir.len();
                if data.get(at).is_some_and(goes_on) {
                    continue;
                }
                first.get_or_insert_with(|| path(&data[start..], dir.len()));
                paths += 1;
            }
        }
        if let Some(path) = first {
            leaks.push(Leak { file: file.to_string(), path, paths });
        }
    }
    leaks
}

/// The path that `data` starts with, whose first `known` bytes are one: up
/// to what ends a path in a program's or a script's text.
fn path(data: &[u8], known: usize) -> String {
    let ends = |b: &u8| !b.is_ascii_graphic() || b"\"'`:;,=()<>|".contains(b);
    let more = data[known..].iter().take(SHOWN).position(ends).unwrap_or(SHOWN.min(data.len() - known));
    String::from_utf8_lossy(&data[..known + more]).into_owned()
}

/// What the build says of `leaks`.
fn error(leaks: &[Leak]) -> String {
    let mut text = String::from(
        "the image names directories of this machine, which tell everyone who has it who built it (\"No paths of the \
         build machine\" in documentation/DEVELOPING.md says what keeps them out):\n",
    );
    for Leak { file, path, paths } in leaks.iter().take(LISTED) {
        let more = if *paths > 1 { format!(" (and {} more)", paths - 1) } else { String::new() };
        text += &format!("  {file}: {path}{more}\n");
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
        let dirs = dirs("/home/ada", &[("/srv/Veda", "/veda")]);
        let program: &[u8] =
            b"\x7fELF\0/home/ada/.cargo/a-1.0/source/a.rs\0/veda/b.rs\0compiler: /srv/Veda/target/gcc -O2\0";
        let files: [(&str, &[u8]); 6] = [
            ("bin/clean", b"\0/cargo/a-1.0/source/a.rs\0/veda/b.rs\0/home/user/.local\0/srv/veda\0"),
            ("bin/others", b"\0/home/adam/a.rs\0/home/ada.rs\0/home/ada_/a.rs\0/srv/Veda-2/a.rs\0"),
            ("bin/leaky", program),
            ("lib/data.json", b"{\"userbase\": \"/home/ada/.local\"}"),
            // As the last thing in a file, and with nothing after it.
            ("lib/end", b"/home/ada"),
            ("lib/empty", b""),
        ];
        let leak = |file: &str, path: &str, paths| Leak { file: file.into(), path: path.into(), paths };
        assert_eq!(
            find(&dirs, files),
            [
                leak("bin/leaky", "/home/ada/.cargo/a-1.0/source/a.rs", 2),
                leak("lib/data.json", "/home/ada/.local", 1),
                leak("lib/end", "/home/ada", 1),
            ]
        );
    }

    #[test]
    fn a_path_ends_where_its_text_does() {
        let shown = |text: &str| path(text.as_bytes(), "/home/ada".len());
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
    fn the_error_lists_the_files_and_their_paths() {
        let leak = |n: usize| Leak { file: format!("bin/{n}"), path: "/home/ada/a.rs".into(), paths: n };
        let text = error(&[leak(1), leak(3)]);
        assert!(text.contains("\n  bin/1: /home/ada/a.rs\n  bin/3: /home/ada/a.rs (and 2 more)\n"), "{text}");
        assert!(!text.contains("more files"), "{text}");
        let many: Vec<Leak> = (0..LISTED + 5).map(leak).collect();
        assert!(error(&many).contains("\n  and 5 more files\n"));
    }
}
