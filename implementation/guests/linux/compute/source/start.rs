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
#[path = "../../../../../verification/unit/guests/linux/compute/start/tests.rs"]
mod tests;
