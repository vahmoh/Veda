// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a person's program is started with.
//!
//! A program sees Linux's own files, the driver's (NVIDIA's libraries and
//! tools, below [`STORE`]) and the home it was started from, at the path
//! the home has in Veda. It is told where the driver's libraries are the
//! way Linux programs are told (`LD_LIBRARY_PATH`), before whatever places
//! its own environment names; and it runs as a Linux user of its own, not
//! as the administrator: the driver's device files are open to everyone,
//! and nothing else of the GPU VM is the program's business.

use proto::compute::{ComputeError, Failure, MAX_ARGUMENT_BYTES, MAX_ARGUMENTS};

/// Where the driver's files are, for programs.
pub const STORE: &str = "/run/nvidia";
/// The files as they were fetched, which are Veda's files (`firmware`,
/// `lib`, `bin`, NVIDIA's licence): what the compute service keeps,
/// mounted read-only.
pub const FILES: &str = "/run/nvidia/files";
/// The libraries under the names they are loaded by: links to the fetched
/// files, which the GPU VM makes ([`crate::links`]).
pub const LIBRARIES: &str = "/run/nvidia/lib";

/// The first Linux user programs run as; the administrator (0) and the
/// system's users below it are refused.
pub const FIRST_USER: u32 = 1000;

/// The places a program's name is looked for in, after those its own
/// environment names: NVIDIA's tools (`nvidia-smi`) first.
const PROGRAMS: &str = "/run/nvidia/files/bin:/usr/local/bin:/usr/bin:/bin";

/// Refuses a request nothing should be started for: too much of it, a
/// user that is not a person's, a home or a directory that is not a path
/// of a home.
pub fn check(
    user: u32,
    file: &str,
    arguments: &[String],
    environment: &[(String, String)],
    directory: &str,
    home: &str,
) -> Result<(), Failure> {
    let invalid = |why: &str| Err(Failure::new(ComputeError::Invalid, why));
    if user < FIRST_USER {
        return invalid("programs do not run as the system's own users");
    }
    if file.is_empty() || arguments.len() > MAX_ARGUMENTS || environment.len() > MAX_ARGUMENTS {
        return invalid("no program, or too many arguments");
    }
    let bytes = file.len()
        + arguments.iter().map(String::len).sum::<usize>()
        + environment.iter().map(|(name, value)| name.len() + value.len()).sum::<usize>();
    if bytes > MAX_ARGUMENT_BYTES {
        return invalid("the arguments and the environment are too long");
    }
    let nul = |text: &str| text.contains('\0');
    if nul(file)
        || arguments.iter().any(|a| nul(a))
        || environment.iter().any(|(name, value)| name.is_empty() || name.contains('=') || nul(name) || nul(value))
    {
        return invalid("an argument or a variable is not one Linux can take");
    }
    if !plain(home) || home == "/" {
        return invalid("the home is not a directory's path");
    }
    if !plain(directory) || !within(directory, home) {
        return invalid("the directory is not in the home");
    }
    Ok(())
}

/// Whether `path` is absolute and names no step back or in place.
fn plain(path: &str) -> bool {
    path.starts_with('/') && !path.contains('\0') && path.split('/').skip(1).all(|part| part != ".." && part != ".")
}

/// Whether `path` is `home` or below it.
fn within(path: &str, home: &str) -> bool {
    let home = home.trim_end_matches('/');
    path == home || path.strip_prefix(home).is_some_and(|rest| rest.starts_with('/'))
}

/// The locale programs have where they name none the GPU VM has: C's,
/// with UTF-8.
const LOCALE: &str = "C.UTF-8";

/// Where the GPU VM's C library has its locales: a directory for each,
/// named as [`locale_name`] names it.
pub const LOCALE_FILES: &str = "/usr/lib/locale";

/// Where a program says the locales it brings are: with it, the locale it
/// names is its own affair.
const LOCALE_PATH: &str = "LOCPATH";

/// Whether `name` is a variable that names a locale.
fn names_a_locale(name: &str) -> bool {
    name == "LANG" || name.starts_with("LC_")
}

/// The name the C library looks the locale `asked` for up by: its
/// character set in lower case, letters and digits alone (`C.UTF-8` is
/// `C.utf8`), as glibc writes it.
pub fn locale_name(asked: &str) -> String {
    let Some((language, rest)) = asked.split_once('.') else { return asked.to_string() };
    let (set, modifier) = match rest.split_once('@') {
        Some((set, modifier)) => (set, Some(modifier)),
        None => (rest, None),
    };
    let set: String = set.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
    match modifier {
        Some(modifier) => format!("{language}.{set}@{modifier}"),
        None => format!("{language}.{set}"),
    }
}

/// Whether the C library has the locale `asked`: C's own, which it needs
/// no files for, or one of `locales`, those it has files for.
fn has_locale(asked: &str, locales: &[String]) -> bool {
    asked == "C" || asked == "POSIX" || locales.iter().any(|have| locale_name(have) == locale_name(asked))
}

/// The name of the account whose home is `home`: the home's own name, as
/// Veda names homes after their accounts, or `user` where that is not a
/// name a Linux system's account files hold.
pub fn account(home: &str) -> &str {
    let name = home.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    let fits = !name.is_empty()
        && name.len() <= 32
        && !name.starts_with('-')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if fits && name != "root" { name } else { "user" }
}

/// The GPU VM's `/etc/passwd` and `/etc/group` while the programs of the
/// account at `home` run as `user`: root, and that account, by which a
/// program's C library says who it runs as and where their home is. A
/// home whose path those files cannot hold is left out.
pub fn accounts(home: &str, user: u32) -> (String, String) {
    let mut passwd = String::from("root:x:0:0:root:/:/bin/false\n");
    let mut group = String::from("root:x:0:\n");
    if !home.bytes().any(|b| b == b':' || b < 0x20 || b == 0x7F) {
        let name = account(home);
        passwd.push_str(&format!("{name}:x:{user}:{user}:{name}:{home}:/bin/sh\n"));
        group.push_str(&format!("{name}:x:{user}:\n"));
    }
    (passwd, group)
}

/// The environment a program starts with: its own, with the driver's
/// libraries and tools found before what it names itself, and `HOME`, the
/// account's name and a locale where it names none.
///
/// A locale the GPU VM does not have (`locales` are those it has files
/// for) is not passed on: Veda's own language comes with the command's
/// environment, and a C library that is told of a locale it has no files
/// for falls back to plain ASCII, which is worse for every program than
/// [`LOCALE`]. A program that brings locales ([`LOCALE_PATH`]) keeps what
/// it asks for.
pub fn environment(asked: &[(String, String)], home: &str, locales: &[String]) -> Vec<(String, String)> {
    let asked_for = |name: &str| asked.iter().rev().find(|(n, _)| n == name).map(|(_, value)| value.as_str());
    let before = |first: &str, name: &str| match asked_for(name) {
        Some(rest) if !rest.is_empty() => format!("{first}:{rest}"),
        _ => first.to_string(),
    };
    let brings_locales = asked_for(LOCALE_PATH).is_some_and(|path| !path.is_empty());
    let passed = |name: &str, value: &str| brings_locales || !names_a_locale(name) || has_locale(value, locales);
    let mut environment: Vec<(String, String)> = asked
        .iter()
        .filter(|(name, _)| name != "LD_LIBRARY_PATH" && name != "PATH" && name != "HOME")
        .filter(|(name, value)| passed(name, value))
        .cloned()
        .collect();
    environment.push(("LD_LIBRARY_PATH".into(), before(LIBRARIES, "LD_LIBRARY_PATH")));
    environment.push((
        "PATH".into(),
        asked_for("PATH").filter(|p| !p.is_empty()).map_or(PROGRAMS.into(), |p| format!("{p}:{PROGRAMS}")),
    ));
    environment.push(("HOME".into(), asked_for("HOME").unwrap_or(home).to_string()));
    for name in ["USER", "LOGNAME"] {
        if asked_for(name).is_none() {
            environment.push((name.into(), account(home).into()));
        }
    }
    if !environment.iter().any(|(name, _)| name == "LANG" || name == "LC_ALL") {
        environment.push(("LANG".into(), LOCALE.into()));
    }
    environment
}

/// The file a program's name stands for: itself if it is a path, else the
/// first of `PATH`'s places (in `environment`) that `exists` says has it.
pub fn resolve(
    file: &str,
    directory: &str,
    environment: &[(String, String)],
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    if file.contains('/') {
        let path = match file.strip_prefix('/') {
            Some(_) => file.to_string(),
            None => format!("{}/{}", directory.trim_end_matches('/'), file.trim_start_matches("./")),
        };
        return exists(&path).then_some(path);
    }
    let places =
        environment.iter().find(|(name, _)| name == "PATH").map(|(_, value)| value.as_str()).unwrap_or(PROGRAMS);
    places.split(':').filter(|place| !place.is_empty()).map(|place| format!("{place}/{file}")).find(|path| exists(path))
}

#[cfg(test)]
mod tests {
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
}
