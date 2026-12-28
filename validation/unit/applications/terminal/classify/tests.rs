// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `terminal::classify`.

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
            "ls", "cd", "pwd", "cat", "head", "tail", "wc", "grep", "find", "tree", "mkdir", "rmdir", "rm", "cp", "mv",
            "ln", "readlink", "chmod", "touch", "stat", "edit", "open", "sync", "df", "ps", "kill", "run", "apps",
            "wifi", "ifconfig", "ping", "nslookup", "netstat", "route", "firewall", "uptime", "free", "sysinfo",
            "date", "dmesg", "logger", "whoami", "hostname", "help", "echo", "clear", "sleep", "history", "env",
            "export", "unset", "which", "exit",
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
