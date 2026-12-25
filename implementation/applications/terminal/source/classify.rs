// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a command line may do: only look, change something without losing
//! anything, or destroy something.
//!
//! The voice agent may run command lines in the Terminal with the user's
//! consent, and the user may give that consent once and for all ("always
//! allow"). Such standing consent must not cover a command line that
//! deletes files, replaces them, ends programs or forgets the history, so
//! the Terminal runs those only through an action the user approves every
//! time; [`classify`] tells them apart. It reads the line exactly as the
//! shell does, before it runs, and errs on the side of
//! [`Effect::Destroys`]: a command it does not know, a program (which can
//! do anything), a command whose name comes from a variable, and the like.
//!
//! A redirection that empties a file (`> FILE`) destroys what the file
//! held, so it only [changes](Effect::Changes) something when no file is
//! there yet; likewise `open` only changes something when what it opens
//! goes to an application, not when it is a program, which is started.
//! What a relative path names depends on the folder the command runs in,
//! which a `cd` before it in the line may change, or not, if the folder is
//! not there: every folder the command may run in is followed, and a path
//! counts as the worst of what it names in any of them. Once the line made
//! a link, any path after it may lead to any file: what it names is then
//! not known.
//!
//! A program can do anything, but for the few of the system's own whose
//! command lines say what they do ([`crate::programs`]): those are read
//! as the built-in commands are, when the name runs the system's copy
//! ([`Lookup::system_program`]) and nothing earlier in the line changed
//! where programs are found.
//!
//! Apart from what a command line may lose, it may reach
//! [beyond](Reach::Beyond) this computer: send what is here to another
//! one, as `git push` does. No standing consent covers that: the user is
//! asked every time ([`judge`]).

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::syntax::{Lexer, Redirect, Word, parse, tokenize};

/// What a command line may do, from the least to the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effect {
    /// Only looks: lists, reads, prints, asks the network.
    Looks,
    /// Changes something without losing anything: changes folder, makes
    /// folders and new files, starts applications, joins a network,
    /// appends to a file.
    Changes,
    /// May delete, replace, move, end or forget something, or does what
    /// cannot be known beforehand (programs).
    Destroys,
}

/// How far a command line reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reach {
    /// It stays on this computer, or only asks the network something (a
    /// name, an address, what another computer has).
    Here,
    /// It sends what is here to another computer, or changes something
    /// there.
    Beyond,
}

/// What a command line may do, and how far it reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub effect: Effect,
    pub reach: Reach,
    /// Where it builds and which programs it starts, as absolute paths,
    /// if that is all that makes it [destroy](Effect::Destroys): the
    /// system's compiler writing where it runs or where `-o` says
    /// ([`crate::programs::compiles`]), and programs given by their path
    /// (`./tests`). Empty for a line that destroys in any other way, or
    /// not at all, or whose places are not known beforehand or are
    /// somewhere else than their paths say, which lead there by a link. A
    /// user who trusts the folder these are in is not asked about such a
    /// line.
    pub work: Vec<String>,
    /// The first command the line names that is not there: no built-in
    /// command, application or program of that name. Nobody need be asked
    /// about such a line.
    pub missing: Option<String>,
}

/// The most places a line's [work](Verdict::work) is told of; a line with
/// more has none.
const MAX_WORK: usize = 16;

/// What [`classify`] needs to know of the system.
pub trait Lookup {
    /// The built-in command `name` stands for (its own name for an alias),
    /// if it is one.
    fn builtin(&self, name: &str) -> Option<&'static str>;
    /// Whether `name` starts an installed application.
    fn is_app(&self, name: &str) -> bool;
    /// The absolute path that `path` names in the folder `cwd`, as the
    /// shell's commands read it.
    fn resolve(&self, cwd: &str, path: &str) -> String;
    /// Whether anything is at the absolute `path` (when that cannot be
    /// told, something may be).
    fn exists(&self, path: &str) -> bool;
    /// Whether the absolute `path` is a folder (when that cannot be told,
    /// it is not known to be one).
    fn is_dir(&self, path: &str) -> bool;
    /// Whether the absolute `path` is a symbolic link (when that cannot be
    /// told, it may be one).
    fn is_link(&self, path: &str) -> bool;
    /// Whether a file at the absolute `path` is of a type that an
    /// application opens (its name says so, whatever it holds).
    fn opens_in_app(&self, path: &str) -> bool;
    /// Whether the command name `name` runs the system's own program of
    /// that name, as the shell finds programs now: the one the system
    /// image holds, which nothing can have changed.
    fn system_program(&self, name: &str) -> bool;
    /// Whether the command name `name` runs a program, whoever put it
    /// there, as the shell finds programs now.
    fn is_program(&self, name: &str) -> bool;
}

/// The most folders followed; with more, the folder counts as not known.
const MAX_FOLDERS: usize = 8;

/// What is known while a line is read: the folders a command may run in
/// (`None`: not known), whether its variables still stand for what they do
/// now, and whether its paths still lead where they do now.
struct Reading<'a> {
    lookup: &'a dyn Lookup,
    folders: Option<Vec<String>>,
    vars_known: bool,
    paths_known: bool,
}

impl Reading<'_> {
    /// Whether the command will get `w` as it reads now (a pattern may
    /// stand for any number of names).
    fn known(&self, w: &Word) -> bool {
        (self.vars_known || !w.expanded) && !w.glob
    }

    /// Every place the path `w` may name when its command runs (`None`:
    /// not known). Patterns are not expanded here.
    fn places(&self, w: &Word) -> Option<Vec<String>> {
        if w.expanded && !self.vars_known {
            return None;
        }
        self.places_of(&w.text)
    }

    /// Every place the path `text` may name when its command runs
    /// (`None`: the folder it runs in, or where paths lead by then, is not
    /// known).
    fn places_of(&self, text: &str) -> Option<Vec<String>> {
        // No line makes anything in `/dev`.
        if !self.paths_known && text != "/dev/null" {
            return None;
        }
        if text.starts_with('/') {
            return Some(vec![self.lookup.resolve("/", text)]);
        }
        let folders = self.folders.as_ref()?;
        let mut places: Vec<String> = folders.iter().map(|c| self.lookup.resolve(c, text)).collect();
        places.sort();
        places.dedup();
        Some(places)
    }

    /// Every place the path `text` may name, for work done there (`None`:
    /// not known, or one of them is somewhere else than the path says).
    fn work_at(&self, text: &str) -> Option<Vec<String>> {
        let places = self.places_of(text)?;
        let root = [String::from("/")];
        let folders = if text.starts_with('/') { &root[..] } else { self.folders.as_deref()? };
        (!folders.iter().any(|folder| self.leads_elsewhere(folder, text))).then_some(places)
    }

    /// Whether the path `text`, in the folder `folder`, leads through a
    /// symbolic link. One before a `..` counts too: programs go up from
    /// where it leads.
    fn leads_elsewhere(&self, folder: &str, text: &str) -> bool {
        let mut at = String::from("/");
        folder.split('/').chain(text.split('/')).filter(|name| !matches!(*name, "" | ".")).any(|name| {
            at = self.lookup.resolve(&at, name);
            name != ".." && self.lookup.is_link(&at)
        })
    }

    /// Where the system's compiler works when given `words`: the folders
    /// it may run in and the files it is told to write (`None`: not
    /// known, or not a command line read here).
    fn compiles(&self, name: &str, words: &[Word]) -> Option<Vec<String>> {
        // A pattern stands for names in a folder; one that cannot stand
        // for an option (it starts with a name, or with `./`) is read as
        // the files it names, which the compiler only reads.
        let named = |w: &Word| {
            let first = w.text.chars().next();
            w.glob
                && (self.vars_known || !w.expanded)
                && first.is_some_and(|c| !matches!(c, '-' | '@' | '*' | '?' | '['))
        };
        let args: Vec<Option<&str>> =
            words.iter().map(|w| (self.known(w) || named(w)).then_some(w.text.as_str())).collect();
        let outputs = crate::programs::compiles(name, &args)?;
        let mut places = self.work_at(".")?;
        for output in outputs {
            places.extend(self.work_at(output)?);
        }
        Some(places)
    }

    /// What a redirection may do: `> FILE` empties the file, so it
    /// destroys unless there is none (wherever the command may run);
    /// `>> FILE` only adds to it; `/dev/null` loses nothing.
    fn redirect(&self, r: &Redirect) -> Effect {
        let (path, append) = match r {
            Redirect::Input(_) | Redirect::Dup { .. } => return Effect::Looks,
            Redirect::Output { path, append, .. } => (path, *append),
        };
        match self.places(path) {
            Some(places) if places.iter().all(|p| p == "/dev/null") => Effect::Looks,
            _ if append => Effect::Changes,
            Some(places) if places.iter().all(|p| !self.lookup.exists(p)) => Effect::Changes,
            _ => Effect::Destroys,
        }
    }

    /// Follows `cd` with `args`: the folder changes, or stays if the new
    /// one may not be there.
    fn cd(&mut self, args: &[Option<&str>], home: &str) {
        let Some(folders) = self.folders.take() else { return };
        let next = match args {
            [] => vec![home.to_string()],
            [Some(a)] if *a != "-" => {
                let mut next: Vec<String> = Vec::new();
                for c in folders {
                    let t = self.lookup.resolve(&c, a);
                    if !self.lookup.is_dir(&t) {
                        next.push(c);
                    }
                    next.push(t);
                }
                next.sort();
                next.dedup();
                next
            }
            // Too many arguments: it fails, and the folder stays.
            [_, _, ..] if args.iter().all(Option::is_some) => folders,
            // Back to the folder before (`cd -`), or one not known here.
            _ => return,
        };
        self.folders = (next.len() <= MAX_FOLDERS).then_some(next);
    }
}

/// What `line` may do when the shell runs it in the folder `cwd`. A line
/// that does not parse runs nothing, so it only [looks](Effect::Looks).
pub fn classify(line: &str, lx: &Lexer, cwd: &str, lookup: &dyn Lookup) -> Effect {
    judge(line, lx, cwd, lookup).effect
}

/// The words of `line`, if it is one command and nothing else: no list,
/// pipe or redirection, and no word that stands for something not known
/// until it runs (a pattern). Its first word is the command's name.
pub fn single_command(line: &str, lx: &Lexer) -> Option<Vec<String>> {
    let list = parse(tokenize(line, lx).ok()?.toks).ok()?;
    let [(_, pipeline)] = list.as_slice() else { return None };
    let [cmd] = pipeline.as_slice() else { return None };
    if !cmd.redirects.is_empty() || cmd.words.is_empty() || cmd.words.iter().any(|w| w.glob) {
        return None;
    }
    Some(cmd.words.iter().map(|w| w.text.clone()).collect())
}

/// What `line` may do when the shell runs it in the folder `cwd`, and how
/// far it reaches. A line that does not parse runs nothing: it only
/// [looks](Effect::Looks), [here](Reach::Here).
pub fn judge(line: &str, lx: &Lexer, cwd: &str, lookup: &dyn Lookup) -> Verdict {
    let mut verdict = Verdict { effect: Effect::Looks, reach: Reach::Here, work: Vec::new(), missing: None };
    let Ok(toks) = tokenize(line, lx) else { return verdict };
    let Ok(list) = parse(toks.toks) else { return verdict };
    let mut effect = Effect::Looks;
    // Where the line builds and what it starts; `None` once it destroys
    // in another way.
    let mut work = Some(Vec::new());
    let mut reading = Reading { lookup, folders: Some(vec![cwd.to_string()]), vars_known: true, paths_known: true };
    // Whether programs are still found where they are now: `export` and
    // `unset` may change that for the commands after them.
    let mut path_known = true;
    for (_, pipeline) in &list {
        for cmd in pipeline {
            // Redirections are made first, even if the command then fails.
            for r in &cmd.redirects {
                let e = reading.redirect(r);
                if e == Effect::Destroys {
                    work = None;
                }
                effect = effect.max(e);
            }
            let Some(first) = cmd.words.first() else { continue };
            let args: Vec<Option<&str>> =
                cmd.words[1..].iter().map(|w| reading.known(w).then_some(w.text.as_str())).collect();
            let written = !first.expanded && !first.glob;
            let name = if written { lookup.builtin(&first.text) } else { None };
            // Where this command builds or what it starts, if that is
            // what it does.
            let mut own = None;
            let e = match name {
                Some(name) => builtin_effect(name, &args, &cmd.words[1..], &reading),
                None if written && lookup.is_app(&first.text) => Effect::Changes,
                // One of the system's own programs, whose command line
                // says what it does; any other can do anything.
                None if written && path_known && lookup.system_program(&first.text) => {
                    match crate::programs::judge(&first.text, &args) {
                        Some((e, reach)) => {
                            verdict.reach = verdict.reach.max(reach);
                            e
                        }
                        None => {
                            own = reading.compiles(&first.text, &cmd.words[1..]);
                            Effect::Destroys
                        }
                    }
                }
                // A program given by its path: it can do anything, and
                // it is the one at that path.
                None if written && first.text.contains('/') => {
                    own = reading.work_at(&first.text);
                    Effect::Destroys
                }
                None => {
                    if written && path_known && verdict.missing.is_none() && !lookup.is_program(&first.text) {
                        verdict.missing = Some(first.text.clone());
                    }
                    Effect::Destroys
                }
            };
            if e == Effect::Destroys {
                match (own, work.as_mut()) {
                    (Some(places), Some(work)) => work.extend(places),
                    _ => work = None,
                }
            }
            effect = effect.max(e);
            if name == Some("cd") {
                reading.cd(&args, lx.home);
            }
            if matches!(name, Some("export" | "unset")) {
                path_known = false;
            }
            if name == Some("ln") {
                reading.paths_known = false;
            }
        }
        // The next item's variables expand when its turn comes, after this
        // one ran: `$?`, `$PWD` and what `export` sets may then stand for
        // something else than now.
        reading.vars_known = false;
    }
    verdict.effect = effect;
    if let Some(mut work) = work {
        work.sort();
        work.dedup();
        if work.len() <= MAX_WORK {
            verdict.work = work;
        }
    }
    verdict
}

/// What the built-in command `name` may do with `args` (`None` for an
/// argument not known here), `words` as written.
fn builtin_effect(name: &str, args: &[Option<&str>], words: &[Word], reading: &Reading) -> Effect {
    match name {
        "ls" | "pwd" | "cat" | "head" | "tail" | "wc" | "grep" | "find" | "tree" | "stat" | "readlink" | "df"
        | "ps" | "apps" | "uptime" | "free" | "sysinfo" | "date" | "dmesg" | "whoami" | "hostname" | "help"
        | "echo" | "clear" | "sleep" | "env" | "which" | "ifconfig" | "ping" | "nslookup" | "netstat" | "route"
        | "firewall" => Effect::Looks,
        "cd" | "mkdir" | "touch" | "chmod" | "edit" | "sync" | "logger" | "export" | "unset" => Effect::Changes,
        // A link is made where nothing is, but for `ln -f`, which replaces
        // what is there.
        "ln" if args.iter().all(|a| a.is_some_and(|a| !(a.starts_with('-') && a.contains('f')))) => Effect::Changes,
        // `history -c` forgets the history.
        "history" if args.iter().any(|a| a.is_none_or(|a| a == "-c")) => Effect::Destroys,
        "history" => Effect::Looks,
        "wifi" => match args.first() {
            None => Effect::Looks,
            Some(None) => Effect::Destroys,
            Some(Some(sub)) => match *sub {
                "status" | "scan" | "list" | "networks" | "saved" | "aps" | "log" | "diag" | "diagnostics" | "help"
                | "-h" | "--help" => Effect::Looks,
                "connect" | "disconnect" | "on" | "off" | "auto" => Effect::Changes,
                // `forget`, and whatever else.
                _ => Effect::Destroys,
            },
        },
        // Applications are started; any other program can do anything.
        "run" => match args.first() {
            None => Effect::Looks,
            Some(Some(p)) if reading.lookup.is_app(p) => Effect::Changes,
            Some(_) => Effect::Destroys,
        },
        // Folders and files open in their applications, but a program is
        // started: anything else may be one when the command runs.
        "open" => {
            let opened = |p: &String| reading.lookup.is_dir(p) || reading.lookup.opens_in_app(p);
            for w in words {
                match reading.places(w) {
                    Some(places) if !w.glob && places.iter().all(opened) => {}
                    _ => return Effect::Destroys,
                }
            }
            if words.is_empty() { Effect::Looks } else { Effect::Changes }
        }
        // `rm`, `rmdir`, `cp` and `mv` (which replace files), `kill`,
        // `exit`, and any command not known here.
        _ => Effect::Destroys,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use alloc::string::String;

    /// vsh's built-in commands, some of their aliases, two applications,
    /// and a few folders and files.
    struct Vsh;

    const FOLDERS: &[&str] = &[
        "/",
        "/dev",
        "/home",
        "/home/user",
        "/home/user/Documents",
        "/home/user/Downloads",
        "/home/user/Pictures",
        "/home/user/Projects",
        "/home/user/Projects/wc",
        "/system",
        "/system/bin",
        "/tmp",
    ];
    const FILES: &[&str] = &[
        "/dev/null",
        "/home/user/a.txt",
        "/home/user/list.txt",
        "/home/user/notes.txt",
        "/home/user/Downloads/tool",
        "/home/user/Pictures/cat.png",
        "/system/bin/systest",
        "/tmp/existing",
    ];
    const LINKS: &[&str] = &["/home/user/Projects/wc/latest"];

    impl Lookup for Vsh {
        fn builtin(&self, name: &str) -> Option<&'static str> {
            const NAMES: &[&str] = &[
                "ls", "cd", "pwd", "cat", "head", "tail", "wc", "grep", "find", "tree", "mkdir", "rmdir", "rm", "cp",
                "mv", "ln", "readlink", "chmod", "touch", "stat", "edit", "open", "sync", "df", "ps", "kill", "run",
                "apps", "wifi", "ifconfig", "ping", "nslookup", "netstat", "route", "firewall", "uptime", "free",
                "sysinfo", "date", "dmesg", "logger", "whoami", "hostname", "help", "echo", "clear", "sleep",
                "history", "env", "export", "unset", "which", "exit",
            ];
            match name {
                "del" => Some("rm"),
                "set" => Some("export"),
                "start" => Some("run"),
                n => NAMES.iter().find(|b| **b == n).copied(),
            }
        }

        fn is_app(&self, name: &str) -> bool {
            matches!(name, "editor" | "photos")
        }

        fn resolve(&self, cwd: &str, path: &str) -> String {
            let joined = if path.starts_with('/') { String::from(path) } else { format!("{cwd}/{path}") };
            let mut parts: Vec<&str> = Vec::new();
            for part in joined.split('/') {
                match part {
                    "" | "." => {}
                    ".." => {
                        parts.pop();
                    }
                    p => parts.push(p),
                }
            }
            format!("/{}", parts.join("/"))
        }

        fn exists(&self, path: &str) -> bool {
            FOLDERS.contains(&path) || FILES.contains(&path)
        }

        fn is_dir(&self, path: &str) -> bool {
            FOLDERS.contains(&path)
        }

        fn is_link(&self, path: &str) -> bool {
            LINKS.contains(&path)
        }

        fn opens_in_app(&self, path: &str) -> bool {
            [".txt", ".png", ".mkv"].iter().any(|ext| path.ends_with(ext))
        }

        fn system_program(&self, name: &str) -> bool {
            matches!(name, "git" | "curl" | "gcc")
        }

        fn is_program(&self, name: &str) -> bool {
            self.system_program(name) || name == "greet"
        }
    }

    fn vars(name: &str) -> Option<String> {
        match name {
            "X" => Some("rm".into()),
            "D" => Some("/tmp".into()),
            "?" => Some("0".into()),
            _ => None,
        }
    }

    fn effect(line: &str) -> Effect {
        classify(line, &Lexer { vars: Some(&vars), home: "/home/user", lenient: false }, "/home/user", &Vsh)
    }

    fn verdict(line: &str) -> (Effect, Reach) {
        let v = judge(line, &Lexer { vars: Some(&vars), home: "/home/user", lenient: false }, "/home/user", &Vsh);
        (v.effect, v.reach)
    }

    fn work(cwd: &str, line: &str) -> Vec<String> {
        judge(line, &Lexer { vars: Some(&vars), home: "/home/user", lenient: false }, cwd, &Vsh).work
    }

    #[test]
    fn a_line_names_the_command_that_is_not_there() {
        let missing = |line: &str| {
            let lx = Lexer { vars: Some(&vars), home: "/home/user", lenient: false };
            judge(line, &lx, "/home/user", &Vsh).missing
        };
        assert_eq!(missing("zip -q wc.zip wc").as_deref(), Some("zip"));
        assert_eq!(missing("cd Projects/wc && make; zip a b").as_deref(), Some("make"));
        // Built-in commands, applications, the system's programs and a
        // package's are there.
        for line in ["ls | grep a", "del a.txt", "editor a.txt", "gcc -o wc wc.c", "greet", ""] {
            assert_eq!(missing(line), None, "{line}");
        }
        // Not known before the line runs: a program given by its path,
        // which the line itself may build, a name that stands for
        // something else, and names after programs are looked for in
        // other places.
        for line in ["gcc -o new new.c && ./new", "$X a.txt", "wc* a.txt", "export PATH=~/bin; tool"] {
            assert_eq!(missing(line), None, "{line}");
        }
    }

    #[test]
    fn a_line_that_builds_and_runs_a_folders_programs_says_where() {
        let wc = "/home/user/Projects/wc";
        let (program, tests) = (format!("{wc}/wc"), format!("{wc}/wc-test"));
        assert_eq!(work(wc, "gcc -O2 -Wall -o wc wc.c"), [wc, program.as_str()]);
        assert_eq!(work(wc, "gcc -c wc.c count.c"), [wc]);
        assert_eq!(work(wc, "./wc-test"), [tests.as_str()]);
        assert_eq!(work(wc, "gcc -o wc wc.c && ./wc-test && ./wc notes.txt | head"), [wc, &program, &tests]);
        assert_eq!(work(wc, "ls; gcc -o wc src/*.c >> build.log; echo done"), [wc, program.as_str()]);
        // The folder a command runs in is followed.
        assert_eq!(work("/home/user", "cd Projects/wc && gcc -c wc.c"), [wc]);
        assert_eq!(work("/home/user", "Projects/wc/wc-test --quick"), [tests.as_str()]);
        // Wherever they are: who trusts which folder is not known here.
        assert_eq!(work(wc, "gcc -o ../out wc.c"), ["/home/user/Projects/out", wc]);
        assert_eq!(work(wc, "/home/user/Downloads/tool --all"), ["/home/user/Downloads/tool"]);
        // A line that destroys in another way, or not at all, has none.
        for line in [
            "ls",
            "git status",
            "mkdir build",
            "rm wc",
            "./wc-test; rm wc",
            "./wc-test > /tmp/existing",
            "gcc -o wc wc.c && cp wc /tmp/existing",
            "tool --all",
            "curl https://example.org",
            "git push --force",
        ] {
            assert!(work(wc, line).is_empty(), "{line}");
        }
        // A compiler's command line that is not read here, a pattern that
        // may stand for an option, words not known until the line runs,
        // programs that may no longer be found where they are.
        for line in [
            "gcc -wrapper /tmp/existing wc.c",
            "gcc -Wl,-Map=/home/user/notes.txt wc.c",
            "gcc @options",
            "gcc *.c",
            "gcc -o wc [a-z]*.c",
            "date; gcc $X.c",
            "date; ./$X",
            "./w*",
            "export PATH=/tmp; gcc wc.c",
            "cd -; gcc wc.c",
            // Links, there already or made by the line: its work may be
            // anywhere.
            "./latest",
            "./latest/wc-test",
            "gcc -o latest/wc wc.c",
            "gcc -o latest/../wc wc.c",
            "cd latest && gcc -c wc.c",
            "/home/user/Projects/wc/latest/wc-test",
            "ln -s ~/notes.txt wc.s; gcc -S wc.c",
            "ln ~/Downloads/tool wc-test; ./wc-test",
        ] {
            assert!(work(wc, line).is_empty(), "{line}");
            assert_eq!(effect(line), Effect::Destroys, "{line}");
        }
        // More places than are told of.
        let many: Vec<String> = (0..20).map(|i| format!("./t{i}")).collect();
        assert!(work(wc, &many.join("; ")).is_empty());
    }

    #[test]
    fn the_systems_own_programs_are_read_by_their_command_lines() {
        assert_eq!(verdict("git status"), (Effect::Looks, Reach::Here));
        assert_eq!(verdict("git tag v0.1.0"), (Effect::Changes, Reach::Here));
        assert_eq!(verdict("git push origin v0.1.0"), (Effect::Changes, Reach::Beyond));
        assert_eq!(verdict("cd Documents && git push origin v0.1.0"), (Effect::Changes, Reach::Beyond));
        assert_eq!(verdict("git push --force"), (Effect::Destroys, Reach::Beyond));
        assert_eq!(verdict("git log > /tmp/existing"), (Effect::Destroys, Reach::Here));
        // What it is given is not known beforehand.
        assert_eq!(verdict("git push origin *"), (Effect::Destroys, Reach::Beyond));
        assert_eq!(verdict("date; git $X"), (Effect::Destroys, Reach::Beyond));
        // A program whose command lines are not read here, and one that is
        // not the system's: anything.
        assert_eq!(verdict("curl https://example.org"), (Effect::Destroys, Reach::Here));
        assert_eq!(verdict("./git status"), (Effect::Destroys, Reach::Here));
        assert_eq!(verdict("Downloads/tool"), (Effect::Destroys, Reach::Here));
        // Once the line changed where programs are found, `git` may be
        // any program.
        assert_eq!(verdict("export PATH=/tmp; git status"), (Effect::Destroys, Reach::Here));
        assert_eq!(verdict("unset PATH && git status"), (Effect::Destroys, Reach::Here));
        // What only looks or asks the network reaches nowhere.
        assert_eq!(verdict("ping example.org"), (Effect::Looks, Reach::Here));
        assert_eq!(verdict("ls | wc -l"), (Effect::Looks, Reach::Here));
    }

    #[test]
    fn a_line_that_is_one_command() {
        let lx = Lexer { vars: Some(&vars), home: "/home/user", lenient: false };
        let words = |line: &str| single_command(line, &lx);
        assert_eq!(words("git push origin v0.1.0").unwrap(), ["git", "push", "origin", "v0.1.0"]);
        assert_eq!(words("git commit -m 'First release'").unwrap(), ["git", "commit", "-m", "First release"]);
        for line in ["git status; git push", "git log | wc -l", "git log > log.txt", "git add *", "", "'"] {
            assert_eq!(words(line), None, "{line}");
        }
    }

    #[test]
    fn looking() {
        for line in [
            "ls ~/Documents",
            "cat notes.txt | grep milk | wc -l",
            "df; free; uptime",
            "wifi",
            "wifi status",
            "wifi scan",
            "history",
            "ping -c 2 example.org",
            // The Terminal only reads the firewall: Settings changes it.
            "firewall",
            "firewall log",
            "ls > /dev/null 2>&1",
            "ls x 2>/dev/null",
            "ls x 2> ../../dev/null",
            "wc < notes.txt",
            "readlink latest; ls -l latest",
            "echo 'rm -r ~'",
            "open",
            // Runs nothing.
            "rm 'unfinished",
            "ls &",
            "rm -r ~; echo >",
        ] {
            assert_eq!(effect(line), Effect::Looks, "{line:?}");
        }
    }

    #[test]
    fn changing_without_losing_anything() {
        for line in [
            "cd /tmp",
            "mkdir -p ~/Projects/new",
            "touch a.txt",
            "edit notes.txt",
            "editor notes.txt",
            "run photos",
            "start editor",
            "open ~/Pictures/cat.png",
            "open Documents Pictures/cat.png",
            "wifi connect Home secret",
            "wifi off",
            "echo milk >> list.txt",
            "export A=1",
            // New files, wherever the command may run.
            "echo hi > new.txt",
            "ls 2> errors.txt",
            "echo hi > $D/new.txt",
            "cd $D; echo hi > notes.txt",
            "mkdir -p ~/agent && cd ~/agent && echo hello from the agent > note.txt && ls -w",
            "cd /tmp; echo hi > notes.txt",
            "cd Downloads; cd ..; echo hi > existing",
            "cd /tmp extra; echo hi > existing",
            "cd /dev && ls > null",
            "cd nowhere; cd /tmp && echo hi > notes.txt",
            "chmod +x script; chmod -x script",
            "ln -s ~/Documents docs",
            "ln notes.txt fresh.txt",
            "ln -s ~/notes.txt new; echo hi >> new; ls new 2> /dev/null",
        ] {
            assert_eq!(effect(line), Effect::Changes, "{line:?}");
        }
    }

    #[test]
    fn destroying() {
        for line in [
            "rm notes.txt",
            "del notes.txt",
            "ls; rm -r ~/Documents",
            "ls && rmdir old",
            "cp a.txt b.txt",
            "mv a.txt b.txt",
            "kill 12",
            "kill -f compositor",
            "history -c",
            "wifi forget Home",
            "wifi reset",
            "exit",
            // Redirections that empty a file.
            "echo hi > notes.txt",
            "echo hi > ~/notes.txt",
            "ls 2> list.txt",
            "ls &> a.txt",
            "echo hi > Documents",
            "echo hi > $D/existing",
            "cat a | sort > a",
            "cd Pictures && echo > cat.png",
            "cd /tmp && echo hi > existing",
            // ... wherever the command may run: `cd` fails if there is no
            // such folder, and the one before may hold the file.
            "cd nowhere; echo hi > notes.txt",
            "mkdir -p /tmp/new && cd /tmp/new && echo hi > notes.txt",
            // ... or where it runs is not known.
            "cd -; echo hi > new.txt",
            "export D=/home/user; cd $D; echo hi > new.txt",
            "cd D*; echo hi > new.txt",
            "cd a; cd b; cd c; cd d; echo hi > new.txt",
            "echo hi > $D/new.txt; echo hi > $D/new.txt",
            // ... or a link the line made may lead to one that is there.
            "ln -s ~/notes.txt new; echo hi > new",
            "ln -s ~ new; echo hi > /home/user/new/notes.txt",
            "ln -s /system/bin/systest new.txt; open new.txt",
            // Replacing what is there, or it may be.
            "ln -sf notes.txt a.txt",
            "ln -f notes.txt a.txt",
            "ln -s * Documents",
            "ls; echo hi > $?.txt",
            // Programs can do anything; unknown commands too. curl among
            // them, which writes files, sends them and reads its
            // configuration from the home folder.
            "curl example.org",
            "systest",
            "./script",
            "/system/bin/gcc a.c",
            "run systest",
            "open /system/bin/systest",
            "open Downloads/tool",
            "mkdir new && open new",
            "open *.png",
            // Where the folder or the variables may differ when it runs.
            "cd /system/bin; open systest",
            "$X notes.txt",
            "export X=photos; run $X",
            "l* notes",
        ] {
            assert_eq!(effect(line), Effect::Destroys, "{line:?}");
        }
    }
}
