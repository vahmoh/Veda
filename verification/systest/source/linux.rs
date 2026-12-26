// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Linux programs, as Linux's toolchains built them for the architecture
//! (`/system/tests/linux`, `automation/source/compatibility.rs`), run on
//! Veda's Linux compatibility: the checks of `verification/linux`, on musl
//! and glibc, linked statically and dynamically (with their own Linux
//! root), and on Rust's standard library; `execve` in place; Linux roots
//! with symbolic links in them; and a socket whose network service ends.

use alloc::format;
use alloc::string::{String, ToString};

use files::fs::Fs;

use crate::posix::{follow, run_with, start_c};
use crate::{TestResult, check, vfs_client};

fn s<E: core::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// The programs, and the Linux root each needs (its dynamic linker's).
const PROGRAMS: [(&str, Option<&str>); 5] = [
    ("checks-musl", None),
    ("checks-musl-dynamic", Some("/system/tests/linux/musl")),
    ("checks-glibc-static", None),
    ("checks-glibc", Some("/system/tests/linux/glibc")),
    ("checks-rust", None),
];

pub fn test_linux_programs() -> TestResult {
    let fs = vfs_client()?;
    let mut ran = 0;
    for (name, root) in PROGRAMS {
        let path = format!("/system/tests/linux/{name}");
        if fs.stat(path.clone()).map_err(s)?.is_err() {
            runtime::println!("linux programs: no {name} in this image (its toolchain was not built)");
            continue;
        }
        ran += 1;
        let dir = format!("/tmp/{name}-test");
        let _ = fs.mkdir(dir.clone());
        let variable = root.map(|r| format!("VEDA_LINUX_ROOT={r}"));
        let env: alloc::vec::Vec<&str> = variable.iter().map(String::as_str).collect();
        let (code, out) = run_with(&path, &[], &dir, &env, 120)?;
        for line in out.lines().filter(|l| !l.starts_with("ok - ")) {
            runtime::println!("{name}: {line}");
        }
        check(code == 0 && out.contains("PASS: 0 failed"), &format!("{name} checks failed (exit code {code})"))?;
        // The C checks replace themselves, in the same process.
        if name.starts_with("checks-musl") || name.starts_with("checks-glibc") {
            let (code, out) = run_with(&path, &["exec"], &dir, &env, 60)?;
            for line in out.lines().filter(|l| !l.starts_with("ok - ")) {
                runtime::println!("{name} exec: {line}");
            }
            let replaced = code == 0 && out.contains("ok - execve keeps the process");
            check(replaced, &format!("{name} exec failed (exit code {code})"))?;
            let made = format!("/tmp/{name}-root");
            root_with_links(&Fs::connect(), root, &made).map_err(|e| format!("{made}: {e}"))?;
            let (code, out) = run_with(&path, &["root"], &dir, &[&format!("VEDA_LINUX_ROOT={made}")], 60)?;
            for line in out.lines().filter(|l| !l.starts_with("ok - ")) {
                runtime::println!("{name} root: {line}");
            }
            let passed = code == 0 && out.contains("PASS: 0 failed");
            check(passed, &format!("{name} root failed (exit code {code})"))?;
        }
    }
    runtime::println!("linux programs: {ran} ran");
    Ok(())
}

/// A program that waits for connections learns that the network service has
/// ended, which starts again, and waits no more for those that cannot come
/// (`checks network-ends`).
pub fn test_network_ends() -> TestResult {
    use proto::launcher;
    let fs = vfs_client()?;
    let there = |path: &String| fs.stat(path.clone()).is_ok_and(|found| found.is_ok());
    let programs = ["checks-musl", "checks-glibc-static"].map(|name| format!("/system/tests/linux/{name}"));
    let Some(path) = programs.into_iter().find(there) else {
        runtime::println!("the network's end: no Linux programs in this image");
        return Ok(());
    };
    let services = launcher::Client::new(proto::connect(launcher::NAME).map_err(|e| format!("{e:?}"))?);
    let end = || {
        let tasks = services.tasks().map_err(s)?;
        let network = tasks.iter().find(|t| t.name == "network").ok_or("there is no network service")?;
        services.kill(network.koid).map_err(s)?.map_err(|e| format!("ending the network service: {e:?}"))
    };
    let mut ended = false;
    let (code, out) = follow(&path, start_c(&path, &["network-ends"], "/tmp", &[])?, 30, |said| {
        if !ended && said.ends_with(b"listening\n") {
            ended = true;
            // The program waits by then.
            runtime::time::sleep(runtime::time::Duration::from_millis(100));
            end()?;
        }
        Ok(())
    })?;
    for line in out.lines().filter(|l| !l.starts_with("ok - ")) {
        runtime::println!("network-ends: {line}");
    }
    check(code == 0 && out.contains("PASS: 0 failed"), &format!("the program ended with {code} (see the log)"))
}

/// Makes `root`, a Linux root with symbolic links in it, as a distribution's
/// has them: what the root `from` has in `/lib` and `/lib64`, the dynamic
/// linker a program names among it, is in `/usr`, where links from there
/// lead. The rest is for the programs to look at.
fn root_with_links(fs: &Fs, from: Option<&str>, root: &str) -> Result<(), files::fs::Error> {
    if fs.has_item(root) {
        fs.remove_all(root)?;
    }
    for dir in ["usr/bin", "usr/share", "etc/alternatives"] {
        fs.mkdir_all(&format!("{root}/{dir}"))?;
    }
    for (dir, target) in [("lib", "/usr/lib"), ("lib64", "usr/lib64")] {
        let moved = format!("{root}/usr/{dir}");
        match from.map(|from| format!("{from}/{dir}")).filter(|there| fs.is_dir(there)) {
            Some(there) => fs.copy(&there, &moved)?,
            None => fs.mkdir(&moved)?,
        }
        fs.symlink(target, &format!("{root}/{dir}"))?;
    }
    fs.write(&format!("{root}/usr/share/name"), b"named")?;
    for (target, link) in [
        ("/usr/share/name", "etc/alternatives/name"),
        ("/etc/alternatives/name", "usr/bin/name"),
        ("../../../../usr/share/name", "usr/share/up"),
    ] {
        fs.symlink(target, &format!("{root}/{link}"))?;
    }
    Ok(())
}
