// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `terminal::programs`.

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
    assert_eq!(says("push https://tok@example.org/p.git main", None).as_deref(), Some("Publish main to example.org/p"));
    assert_eq!(says("push origin main", None).as_deref(), Some("Publish main to origin"));
    assert_eq!(says("status", Some(config)), None);
    assert_eq!(remote_url(config, "nowhere"), None);
}
