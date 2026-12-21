// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the system's own programs do with their arguments, for
//! [`classify`](crate::classify): a program can do anything, so a command
//! line that runs one counts as the worst, but for the few the system
//! ships whose command lines say what they do. Here: `git`, and the
//! compiler ([`compiles`]), whose command lines say what they write.
//!
//! Only the system's own copy is read this way (`Lookup::system_program`),
//! and only the forms known here: a subcommand or an option this does not
//! know [destroys](Effect::Destroys), as any program may. The system's
//! `git` starts no program but its own parts (no hooks, editors, pagers or
//! helpers named by a repository's configuration: see the port), which is
//! what lets its subcommands be told apart at all.
//!
//! `git push` sends what is here to another computer: it reaches
//! [beyond](Reach::Beyond) this one, which the user is asked about every
//! time. [`git_push`] says what it would publish, and where, for the
//! question.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::classify::{Effect, Reach};

/// What the system's program `name` may do with `args` (`None` for an
/// argument not known beforehand), if its command lines are read here.
pub fn judge(name: &str, args: &[Option<&str>]) -> Option<(Effect, Reach)> {
    match name {
        "git" => Some(git(args)),
        _ => None,
    }
}

/// The files the system's compiler `name` is told to write with `args`
/// (`None` for an argument not known beforehand), if the command line is
/// of the forms read here: what `-o` names. With none it writes into the
/// folder it runs in, where it also leaves what a few options ask for
/// beside the program (a profile's notes), so that folder counts with
/// every form.
///
/// Only plain compiling is read: source files and objects, `-o`, `-c`,
/// warnings, optimisation, debugging, the standard, macros, where headers
/// and libraries are looked for (which only reads), and options that are
/// one word of letters (`-fPIC`, `-static`, `-march=native`). Anything
/// that could name another program or another file to write is not known
/// here: an option given to the assembler or the linker (`-Wl,`), a
/// wrapper, a plug-in, a specs file, a response file (`@file`), a dump
/// with a name.
pub fn compiles<'a>(name: &str, args: &[Option<&'a str>]) -> Option<Vec<&'a str>> {
    if !matches!(name, "gcc" | "cc") {
        return None;
    }
    let args = args.iter().copied().collect::<Option<Vec<&str>>>()?;
    let word = |s: &str, also: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || also.contains(c));
    let mut outputs = Vec::new();
    let mut rest = args.iter().copied();
    while let Some(a) = rest.next() {
        match a {
            // What is compiled or linked, which is only read.
            _ if !a.starts_with('-') => {
                if a.starts_with('@') {
                    return None;
                }
            }
            "-o" => outputs.push(rest.next().filter(|v| !v.is_empty())?),
            "-D" | "-U" | "-I" | "-L" | "-l" => {
                rest.next()?;
            }
            "-x" => {
                if !word(rest.next()?, "+-") {
                    return None;
                }
            }
            "-c" | "-S" | "-E" | "-w" | "-s" | "-v" | "-pipe" | "-ansi" | "-pedantic" | "-pedantic-errors"
            | "-pthread" | "-static" | "-static-pie" | "-pie" | "-shared" | "-rdynamic" | "--version" | "--help" => {}
            _ if a.starts_with("-o") => outputs.push(&a[2..]),
            _ if ["-D", "-U", "-I", "-L", "-l"].iter().any(|o| a.starts_with(o)) => {}
            // Not for the assembler, the preprocessor or the linker.
            _ if a.starts_with("-W") && !a.contains(',') && word(&a[2..], "=_-") => {}
            _ if a.starts_with("-std=") && word(&a[5..], "+:.-") => {}
            _ if a.starts_with("-O") && (a.len() == 2 || word(&a[2..], "")) => {}
            _ if a.starts_with("-g") && (a.len() == 2 || word(&a[2..], "-")) => {}
            _ if a.starts_with("-x") && word(&a[2..], "+-") => {}
            _ if a.starts_with("-f") && word(&a[2..], "-") => {}
            _ if a.starts_with("-m") && word(&a[2..], ".=-") => {}
            _ => return None,
        }
    }
    Some(outputs)
}

/// The arguments of a subcommand that are not options, if every option is
/// one of `flags` (which change nothing about what the command may do) or
/// of `valued`, which take a value: the next argument, or what follows
/// `=` in the long form. After `--` everything is an argument.
fn plain<'a>(args: &[&'a str], flags: &[&str], valued: &[&str]) -> Option<Vec<&'a str>> {
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i];
        i += 1;
        if a == "--" {
            rest.extend_from_slice(&args[i..]);
            break;
        }
        if !a.starts_with('-') || a == "-" {
            rest.push(a);
        } else if valued.contains(&a) {
            // Its value is the next argument, whatever it looks like.
            if i == args.len() {
                return None;
            }
            i += 1;
        } else if !(flags.contains(&a)
            || a.split_once('=').is_some_and(|(k, _)| k.starts_with("--") && valued.contains(&k)))
        {
            return None;
        }
    }
    Some(rest)
}

/// What `git` may do with `args`.
fn git(args: &[Option<&str>]) -> (Effect, Reach) {
    // Not known beforehand: it may be anything, a push among them.
    let Some(args) = args.iter().copied().collect::<Option<Vec<&str>>>() else {
        return (Effect::Destroys, Reach::Beyond);
    };
    let Some((&sub, rest)) = args.split_first() else { return (Effect::Looks, Reach::Here) };
    let here = |effect| (effect, Reach::Here);
    let quiet = ["-q", "--quiet", "-v", "--verbose"];
    match sub {
        "--version" | "version" => here(Effect::Looks),
        // What shows the project: anything but writing it to a file.
        "status" | "log" | "diff" | "show" | "describe" | "rev-parse" | "ls-files" | "blame" | "shortlog" => {
            let writes = rest.iter().any(|a| a.starts_with("--output") || *a == "--ext-diff");
            here(if writes { Effect::Destroys } else { Effect::Looks })
        }
        "branch" => match plain(rest, &["-a", "--all", "-r", "--remotes", "--list", "-l", "--show-current", "-v"], &[])
        {
            Some(names) if names.is_empty() => here(Effect::Looks),
            // A new branch, where it starts.
            Some(names) if names.len() <= 2 && rest.len() == names.len() => here(Effect::Changes),
            _ => here(Effect::Destroys),
        },
        "tag" => match plain(rest, &["-l", "--list", "-a", "--annotate"], &["-m", "--message"]) {
            Some(names) if names.is_empty() => here(Effect::Looks),
            // A new tag, which never moves one that is there.
            Some(names) if names.len() <= 2 => here(Effect::Changes),
            _ => here(Effect::Destroys),
        },
        "init" => match plain(rest, &quiet, &["-b", "--initial-branch"]) {
            Some(names) if names.len() <= 1 => here(Effect::Changes),
            _ => here(Effect::Destroys),
        },
        "add" => {
            let flags = ["-A", "--all", "-u", "--update", "-N", "--intent-to-add", "-f", "--force", "-v", "--verbose"];
            here(if plain(rest, &flags, &[]).is_some() { Effect::Changes } else { Effect::Destroys })
        }
        // A new commit; rewriting one (`--amend`) is not known here.
        "commit" => {
            let flags = ["-a", "--all", "--allow-empty", "-s", "--signoff", "-q", "--quiet", "-v", "--verbose"];
            here(if plain(rest, &flags, &["-m", "--message"]).is_some() { Effect::Changes } else { Effect::Destroys })
        }
        "remote" => match rest {
            [] | ["-v"] | ["get-url", _] => here(Effect::Looks),
            ["add", name, url] if !name.starts_with('-') && !url.starts_with('-') => here(Effect::Changes),
            _ => here(Effect::Destroys),
        },
        // Asking another computer for what it has loses nothing here,
        // unless it may move what is here (`+`, `--force`, `--prune`).
        "fetch" => {
            let flags = ["--tags", "-t", "--all", "-q", "--quiet", "-v", "--verbose"];
            match plain(rest, &flags, &["--depth"]) {
                Some(refs) if refs.iter().all(|r| !r.starts_with('+')) => here(Effect::Changes),
                _ => here(Effect::Destroys),
            }
        }
        "ls-remote" => {
            let flags = ["--tags", "-t", "--heads", "--refs", "-q", "--quiet"];
            here(if plain(rest, &flags, &[]).is_some() { Effect::Looks } else { Effect::Destroys })
        }
        "clone" => {
            let flags = ["--single-branch", "--no-tags", "--bare", "-q", "--quiet", "-v", "--verbose"];
            match plain(rest, &flags, &["-b", "--branch", "--depth"]) {
                Some(names) if (1..=2).contains(&names.len()) => here(Effect::Changes),
                _ => here(Effect::Destroys),
            }
        }
        // Sending what is here to another computer. It loses nothing
        // there unless it is told to (`--force`, `--delete`, `--mirror`,
        // a `+` before a name, or nothing before its `:`).
        "push" => {
            let flags = [
                "--tags",
                "--all",
                "--follow-tags",
                "-u",
                "--set-upstream",
                "--atomic",
                "-n",
                "--dry-run",
                "-q",
                "--quiet",
                "-v",
                "--verbose",
            ];
            let adds = plain(rest, &flags, &[])
                .is_some_and(|names| names.iter().skip(1).all(|r| !r.starts_with('+') && !r.starts_with(':')));
            (if adds { Effect::Changes } else { Effect::Destroys }, Reach::Beyond)
        }
        _ => here(Effect::Destroys),
    }
}

/// The longest name of a place shown (characters).
const MAX_PLACE: usize = 60;

/// Where the address `url` of a repository is, for the user to read: the
/// computer and the path, without how it is reached, who signs in, or
/// `.git` (`github.com/someone/project`).
pub fn place(url: &str) -> String {
    let url = url.trim();
    let (rest, scheme) = match url.split_once("://") {
        Some((_, rest)) => (rest, true),
        None => (url, false),
    };
    // Who signs in is nobody's to read, a password least of all.
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let mut place = if path.is_empty() { host.to_string() } else { format!("{host}/{path}") };
    // `someone@host:path`, as ssh takes it.
    if !scheme
        && let Some((h, p)) = place.split_once(':')
        && !h.contains('/')
    {
        place = format!("{h}/{}", p.trim_start_matches('/'));
    }
    let place = place.trim_end_matches('/');
    let place = place.strip_suffix(".git").unwrap_or(place);
    let shown: String = place.chars().filter(|c| !c.is_control()).take(MAX_PLACE).collect();
    if place.chars().count() > MAX_PLACE { format!("{shown}\u{2026}") } else { shown }
}

/// The address a repository's configuration (`.git/config`) gives the
/// remote `name` for pushing: its `pushurl`, or else its `url`.
pub fn remote_url(config: &str, name: &str) -> Option<String> {
    let header = format!("[remote \"{name}\"]");
    let (mut inside, mut url, mut pushurl) = (false, None, None);
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == header;
            continue;
        }
        if !inside {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        match key.trim() {
            "url" => url = Some(value.trim().to_string()),
            "pushurl" => pushurl = Some(value.trim().to_string()),
            _ => {}
        }
    }
    pushurl.or(url)
}

/// The names of the remotes a repository's configuration has.
fn remotes(config: &str) -> Vec<&str> {
    config
        .lines()
        .filter_map(|l| l.trim().strip_prefix("[remote \"")?.strip_suffix("\"]"))
        .filter(|n| !n.is_empty())
        .collect()
}

/// What `git push` with `args` would publish, and where, in a line for
/// the user ("Publish v0.1.0 to example.org/project"), if `args` are a
/// push this knows. `config` is the repository's configuration, if it
/// could be read: without it, the remote is called by its name.
pub fn git_push(args: &[&str], config: Option<&str>) -> Option<String> {
    let (&sub, rest) = args.split_first()?;
    if sub != "push" {
        return None;
    }
    let names: Vec<&str> = rest.iter().copied().filter(|a| !a.starts_with('-')).collect();
    let flag = |f: &str| rest.contains(&f);
    // The remote is named first; without one, it is the only one there is.
    let known = config.map(remotes).unwrap_or_default();
    let remote = match names.first() {
        Some(r) => Some(*r),
        None if known.len() == 1 => Some(known[0]),
        None => None,
    };
    let to = remote.map(|r| {
        let url = config.and_then(|c| remote_url(c, r));
        // A remote may be given by its address.
        let is_address = r.contains("://") || r.contains('@') || r.contains('/');
        match url {
            Some(url) => place(&url),
            None if is_address => place(r),
            None => r.chars().filter(|c| !c.is_control()).take(MAX_PLACE).collect(),
        }
    });
    let refs = names.get(1..).unwrap_or_default();
    let what = if flag("--all") {
        "all branches".to_string()
    } else if flag("--tags") && refs.is_empty() {
        "all tags".to_string()
    } else {
        match refs {
            [] => "this branch".to_string(),
            [one] => (*one).to_string(),
            [first, second] => format!("{first} and {second}"),
            [first, more @ ..] => format!("{first} and {} more", more.len()),
        }
    };
    Some(match to {
        Some(to) => format!("Publish {what} to {to}"),
        None => format!("Publish {what}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn git(line: &str) -> (Effect, Reach) {
        let args: Vec<Option<&str>> = line.split_whitespace().map(Some).collect();
        judge("git", &args).unwrap()
    }

    fn compile(line: &str) -> Option<Vec<&str>> {
        let args: Vec<Option<&str>> = line.split_whitespace().map(Some).collect();
        compiles("gcc", &args)
    }

    #[test]
    fn the_compiler_says_what_it_writes() {
        assert_eq!(compile("-O2 -Wall -o wc wc.c"), Some(vec!["wc"]));
        assert_eq!(compile("-c wc.c count.c"), Some(vec![]));
        let plain = "-std=c11 -Wall -Wextra -Werror=format -g -O2 -fPIC -DNDEBUG -DV=2 -Iinclude";
        assert_eq!(compile(&format!("{plain} -o build/wc.o -c wc.c")).map(|o| o.len()), Some(1));
        let linked = "-obuild/wc wc.o count.o -L lib -lm -l count -static -march=native";
        assert_eq!(compile(linked), Some(vec!["build/wc"]));
        assert_eq!(compile("-x c -E -D DEBUG wc.c"), Some(vec![]));
        assert_eq!(compile("--version"), Some(vec![]));
        assert_eq!(compiles("cc", &[Some("wc.c")]), Some(vec![]));
        // What could name another program, or another file to write.
        for line in [
            "-wrapper /tmp/tool wc.c",
            "-B/tmp wc.c",
            "-specs=/tmp/specs wc.c",
            "-fplugin=/tmp/p.so wc.c",
            "-Wl,-Map=/home/user/notes.txt wc.c",
            "-Wa,-o,/tmp/x wc.c",
            "-Wp,-MD,/tmp/x wc.c",
            "-MF /tmp/deps -MD wc.c",
            "-fdump-tree-all=/tmp/x wc.c",
            "-T script.ld wc.c",
            "-include /tmp/x.h wc.c",
            "@options wc.c",
            "-o",
            "-x",
            "-Xlinker -Map=x wc.c",
            "-dumpdir /tmp/ wc.c",
            "-save-temps wc.c",
            "-",
        ] {
            assert_eq!(compile(line), None, "{line}");
        }
        // An argument not known beforehand, and a program that is no
        // compiler.
        assert_eq!(compiles("gcc", &[Some("-o"), None]), None);
        assert_eq!(compiles("gcc", &[None]), None);
        assert_eq!(compiles("ld", &[Some("wc.o")]), None);
        assert_eq!(compiles("git", &[Some("status")]), None);
    }

    #[test]
    fn only_the_programs_known_here_are_read() {
        assert_eq!(judge("curl", &[Some("https://example.org")]), None);
        assert_eq!(judge("python3", &[]), None);
    }

    #[test]
    fn git_looks_changes_or_destroys() {
        for line in [
            "",
            "--version",
            "status",
            "status --short",
            "log --oneline -5",
            "diff HEAD~1",
            "show v0.1.0",
            "branch",
            "branch --show-current",
            "tag",
            "tag -l",
            "remote -v",
            "remote get-url origin",
            "ls-remote --tags origin",
        ] {
            assert_eq!(git(line), (Effect::Looks, Reach::Here), "{line}");
        }
        for line in [
            "init",
            "init -b main project",
            "add .",
            "add -A",
            "add -- -odd-name",
            "commit -m Release",
            "commit -a --message=Release",
            "branch release",
            "tag v0.1.0",
            "tag -a v0.1.0 -m Release",
            "remote add origin https://example.org/project.git",
            "fetch",
            "fetch --tags origin",
            "clone https://example.org/project.git",
            "clone --depth 1 https://example.org/project.git copy",
        ] {
            assert_eq!(git(line), (Effect::Changes, Reach::Here), "{line}");
        }
        // What loses, moves or replaces something, what writes a file, and
        // whatever is not known here.
        for line in [
            "log --output=notes.txt",
            "diff --output notes.txt",
            "branch -D release",
            "branch -m old new",
            "tag -d v0.1.0",
            "tag -f v0.1.0",
            "init --template=/tmp/hooks",
            "commit --amend -m Again",
            "commit -m",
            "remote remove origin",
            "remote set-url origin https://example.org/other.git",
            "fetch --prune",
            "fetch origin +main:main",
            "clone -c core.fsmonitor=/tmp/tool https://example.org/project.git",
            "clone",
            "checkout -- notes.txt",
            "reset --hard",
            "clean -fd",
            "rm notes.txt",
            "config user.name Someone",
            "-c core.pager=/tmp/tool log",
            "-C /tmp status",
            "pull",
            "gc",
        ] {
            assert_eq!(git(line), (Effect::Destroys, Reach::Here), "{line}");
        }
    }

    #[test]
    fn git_push_reaches_beyond_this_computer() {
        for line in [
            "push",
            "push origin v0.1.0",
            "push origin main v0.1.0",
            "push --tags origin",
            "push -u origin main",
            "push origin main:release",
            "push --dry-run origin main",
        ] {
            assert_eq!(git(line), (Effect::Changes, Reach::Beyond), "{line}");
        }
        // Told to lose something there, or in a way not known here.
        for line in [
            "push --force origin main",
            "push -f",
            "push --force-with-lease origin main",
            "push origin +main",
            "push origin :old",
            "push --delete origin old",
            "push --mirror",
            "push --prune origin",
            "push --receive-pack=/tmp/tool origin main",
        ] {
            assert_eq!(git(line), (Effect::Destroys, Reach::Beyond), "{line}");
        }
        // An argument that is not known beforehand may be any of them.
        assert_eq!(judge("git", &[Some("push"), None]), Some((Effect::Destroys, Reach::Beyond)));
        assert_eq!(judge("git", &[None, Some("origin")]), Some((Effect::Destroys, Reach::Beyond)));
    }

    #[test]
    fn a_place_is_shown_without_how_it_is_reached_or_who_signs_in() {
        for (url, shown) in [
            ("https://github.com/someone/project.git", "github.com/someone/project"),
            ("https://someone:secret@example.org/project.git/", "example.org/project"),
            ("git@github.com:someone/project.git", "github.com/someone/project"),
            ("ssh://git@example.org:2222/srv/project", "example.org:2222/srv/project"),
            ("git://10.0.2.2:9418/project", "10.0.2.2:9418/project"),
            ("example.org", "example.org"),
        ] {
            assert_eq!(place(url), shown, "{url}");
        }
        assert!(!place("https://x:tok@example.org/a").contains("tok"));
        let long = format!("https://example.org/{}", "a".repeat(200));
        assert_eq!(place(&long).chars().count(), MAX_PLACE + 1);
    }

    #[test]
    fn a_push_says_what_it_publishes_and_where() {
        let config = "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = https://github.com/someone/project.git\n\
                      \tfetch = +refs/heads/*:refs/remotes/origin/*\n[remote \"mirror\"]\n\turl = \
                      https://example.org/read.git\n\tpushurl = git@example.org:write.git\n[branch \"main\"]\n\tremote \
                      = origin\n";
        let says = |line: &str, config: Option<&str>| {
            let args: Vec<&str> = line.split_whitespace().collect();
            git_push(&args, config)
        };
        assert_eq!(
            says("push origin v0.1.0", Some(config)).as_deref(),
            Some("Publish v0.1.0 to github.com/someone/project")
        );
        assert_eq!(
            says("push -u origin main v0.1.0", Some(config)).as_deref(),
            Some("Publish main and v0.1.0 to github.com/someone/project")
        );
        assert_eq!(
            says("push origin a b c", Some(config)).as_deref(),
            Some("Publish a and 2 more to github.com/someone/project")
        );
        // Where it pushes to, if that differs from where it fetches from.
        assert_eq!(says("push mirror --tags", Some(config)).as_deref(), Some("Publish all tags to example.org/write"));
        assert_eq!(
            says("push --all origin", Some(config)).as_deref(),
            Some("Publish all branches to github.com/someone/project")
        );
        // Two remotes, none named: where it goes is the branch's to say.
        assert_eq!(says("push", Some(config)).as_deref(), Some("Publish this branch"));
        let one = "[remote \"origin\"]\n\turl = git://10.0.2.2/project\n";
        assert_eq!(says("push", Some(one)).as_deref(), Some("Publish this branch to 10.0.2.2/project"));
        // A remote given by its address, and one nothing is known of.
        assert_eq!(
            says("push https://tok@example.org/p.git main", None).as_deref(),
            Some("Publish main to example.org/p")
        );
        assert_eq!(says("push origin main", None).as_deref(), Some("Publish main to origin"));
        assert_eq!(says("status", Some(config)), None);
        assert_eq!(remote_url(config, "nowhere"), None);
    }
}
