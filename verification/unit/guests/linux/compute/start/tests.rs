// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_compute::start`.

use super::*;

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
}

/// The locales the GPU VM's image has files for.
fn image() -> Vec<String> {
    vec!["C.utf8".to_string(), "en_US.utf8".to_string()]
}

/// What of `environment` says which locale and language a program has.
fn locale(environment: &[(String, String)]) -> Vec<(String, String)> {
    environment.iter().filter(|(name, _)| names_a_locale(name) || name == "LANGUAGE").cloned().collect()
}

#[test]
fn a_program_runs_as_a_person_in_their_home() {
    let ok = |user, directory: &str, home: &str| check(user, "a.out", &[], &[], directory, home).is_ok();
    assert!(ok(1000, "/home/ada", "/home/ada"));
    assert!(ok(1000, "/home/ada/work", "/home/ada/"));
    assert!(!ok(0, "/home/ada", "/home/ada"));
    assert!(!ok(999, "/home/ada", "/home/ada"));
    assert!(!ok(1000, "/home/adam", "/home/ada"));
    assert!(!ok(1000, "/home/ada/../bob", "/home/ada"));
    assert!(!ok(1000, "/", "/"));
    assert!(!ok(1000, "work", "/home/ada"));
}

#[test]
fn a_request_too_long_or_not_linux_s_is_refused() {
    let check = |file: &str, arguments: &[String], environment: &[(String, String)]| {
        check(1000, file, arguments, environment, "/home/ada", "/home/ada").is_ok()
    };
    assert!(check("a.out", &["a.out".into(), "-n".into()], &pairs(&[("A", "1")])));
    assert!(!check("", &[], &[]));
    assert!(!check("a\0b", &[], &[]));
    assert!(!check("a.out", &[], &pairs(&[("A=B", "1")])));
    assert!(!check("a.out", &[], &pairs(&[("", "1")])));
    assert!(!check("a.out", &["x".repeat(MAX_ARGUMENT_BYTES)], &[]));
    assert!(!check("a.out", &vec![String::new(); MAX_ARGUMENTS + 1], &[]));
}

#[test]
fn the_driver_s_libraries_come_first() {
    let environment = environment(
        &pairs(&[("LD_LIBRARY_PATH", "/home/ada/lib"), ("PATH", "/home/ada/bin"), ("A", "1")]),
        "/home/ada",
        &image(),
    );
    assert_eq!(
        environment,
        pairs(&[
            ("A", "1"),
            ("LD_LIBRARY_PATH", "/run/nvidia/lib:/home/ada/lib"),
            ("PATH", "/home/ada/bin:/run/nvidia/files/bin:/usr/local/bin:/usr/bin:/bin"),
            ("HOME", "/home/ada"),
            ("USER", "ada"),
            ("LOGNAME", "ada"),
            ("LANG", "C.UTF-8"),
        ])
    );
    let bare = super::environment(&[], "/home/ada", &image());
    assert_eq!(
        bare,
        pairs(&[
            ("LD_LIBRARY_PATH", LIBRARIES),
            ("PATH", PROGRAMS),
            ("HOME", "/home/ada"),
            ("USER", "ada"),
            ("LOGNAME", "ada"),
            ("LANG", "C.UTF-8"),
        ])
    );
}

#[test]
fn a_program_keeps_the_name_and_locale_it_was_given() {
    let asked = pairs(&[("USER", "grace"), ("LOGNAME", "grace"), ("LC_ALL", "C")]);
    let named = environment(&asked, "/home/ada", &image());
    assert!(named.contains(&("USER".to_string(), "grace".to_string())));
    assert!(!named.iter().any(|(name, value)| name == "LANG" || (name == "USER" && value == "ada")));
    let plain = environment(&pairs(&[("LANG", "C")]), "/home/ada", &image());
    assert_eq!(locale(&plain), pairs(&[("LANG", "C")]));
    // A locale the image has, however its character set is written.
    for asked in ["en_US.UTF-8", "en_US.utf8", "en_US.UTF8", "C.utf8"] {
        let kept = environment(&pairs(&[("LANG", asked), ("LC_TIME", "POSIX")]), "/home/ada", &image());
        assert_eq!(locale(&kept), pairs(&[("LANG", asked), ("LC_TIME", "POSIX")]), "{asked}");
    }
}

#[test]
fn a_locale_the_gpu_vm_has_not_is_not_passed_on() {
    let environment = |asked: &[(&str, &str)]| locale(&environment(&pairs(asked), "/home/ada", &image()));
    // Veda's own language, which the command's environment has.
    assert_eq!(
        environment(&[("LANG", "fa_IR.UTF-8"), ("LC_TIME", "en_GB.UTF-8"), ("LC_ALL", "")]),
        pairs(&[("LANG", "C.UTF-8")])
    );
    // A locale without its character set is another, which is not there.
    assert_eq!(environment(&[("LANG", "en_US")]), pairs(&[("LANG", "C.UTF-8")]));
    assert_eq!(environment(&[("LC_ALL", "en_US.ISO-8859-1")]), pairs(&[("LANG", "C.UTF-8")]));
    // What it has stays, and what says which messages are wanted.
    assert_eq!(
        environment(&[("LANG", "fa"), ("LC_NUMERIC", "C"), ("LANGUAGE", "fa:en")]),
        pairs(&[("LC_NUMERIC", "C"), ("LANGUAGE", "fa:en"), ("LANG", "C.UTF-8")])
    );
    // A program that brings its locales keeps the one it names.
    assert_eq!(
        environment(&[("LANG", "fa_IR.UTF-8"), ("LOCPATH", "/home/ada/locales")]),
        pairs(&[("LANG", "fa_IR.UTF-8")])
    );
    // An empty place for locales brings none.
    assert_eq!(environment(&[("LANG", "fa_IR.UTF-8"), ("LOCPATH", "")]), pairs(&[("LANG", "C.UTF-8")]));
    // An image without locales' files has C's alone.
    let bare = super::environment(&pairs(&[("LANG", "en_US.UTF-8"), ("LC_CTYPE", "POSIX")]), "/home/ada", &[]);
    assert_eq!(locale(&bare), pairs(&[("LC_CTYPE", "POSIX"), ("LANG", "C.UTF-8")]));
}

#[test]
fn a_locale_is_looked_up_as_glibc_names_it() {
    for (asked, name) in [
        ("C.UTF-8", "C.utf8"),
        ("en_US.utf8", "en_US.utf8"),
        ("de_DE.ISO-8859-15@euro", "de_DE.iso885915@euro"),
        ("sr_RS@latin", "sr_RS@latin"),
        ("C", "C"),
    ] {
        assert_eq!(locale_name(asked), name);
    }
}

#[test]
fn the_account_files_name_root_and_the_person() {
    assert_eq!(account("/home/ada"), "ada");
    assert_eq!(account("/home/ada/"), "ada");
    // Names the files cannot hold, and root's, become `user`.
    for home in ["/home/a b", "/home/-x", "/home/root", "/home/\u{645}", "/"] {
        assert_eq!(account(home), "user", "{home}");
    }
    let (passwd, group) = accounts("/home/ada", 1000);
    assert_eq!(passwd, "root:x:0:0:root:/:/bin/false\nada:x:1000:1000:ada:/home/ada:/bin/sh\n");
    assert_eq!(group, "root:x:0:\nada:x:1000:\n");
    // A home that would break a line is left out.
    let (passwd, group) = accounts("/home/a:b", 1000);
    assert_eq!((passwd.as_str(), group.as_str()), ("root:x:0:0:root:/:/bin/false\n", "root:x:0:\n"));
}

#[test]
fn a_name_is_looked_for_where_path_says() {
    let there = |path: &str| path == "/run/nvidia/files/bin/nvidia-smi" || path == "/home/ada/work/a.out";
    let environment = environment(&[], "/home/ada", &image());
    assert_eq!(
        resolve("nvidia-smi", "/home/ada", &environment, there).as_deref(),
        Some("/run/nvidia/files/bin/nvidia-smi")
    );
    assert_eq!(resolve("./a.out", "/home/ada/work", &environment, there).as_deref(), Some("/home/ada/work/a.out"));
    assert_eq!(resolve("work/a.out", "/home/ada/", &environment, there).as_deref(), Some("/home/ada/work/a.out"));
    assert_eq!(resolve("a.out", "/home/ada/work", &environment, there), None);
    assert_eq!(resolve("/bin/none", "/home/ada", &environment, there), None);
}
