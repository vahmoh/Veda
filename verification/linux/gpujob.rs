// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! gpujob — a Linux program on Rust's standard library, built for Linux on
//! musl as Rust ships it (statically), that checks what a program started
//! with `gpu run` finds in the GPU VM: who it runs as, where, what it is
//! told of NVIDIA's libraries, what of the GPU VM is closed to it, and that
//! its files, its input, its output and its exit status are its person's
//! (documentation/NVIDIA.md). It needs no card: the scripts run it in a
//! GPU VM that has none (`verification/ui/gpu.vts`), where it also stands
//! in for `nvidia-smi` among the files a stand-in for NVIDIA's installer
//! carries.
//!
//! ```text
//! gpujob [check] [WORDS...]   checks, each "ok - NAME" or "not ok - NAME:
//!                             REASON", then "PASS: N failed"; exits with N
//! gpujob exit N               exits with status N
//! gpujob echo                 writes its input to its output, and how many
//!                             bytes that was to its error output
//! gpujob sleep                says "gpujob: sleeping" and sleeps until it
//!                             is ended
//! gpujob children             starts a copy of itself that sleeps, says so
//!                             and ends without waiting for it
//! ```
//!
//! Started as `nvidia-smi` it says so first, and checks the same.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

struct Checks {
    failed: i32,
}

impl Checks {
    fn check(&mut self, name: &str, ok: bool, why: impl FnOnce() -> String) {
        if ok {
            println!("ok - {name}");
        } else {
            self.failed += 1;
            println!("not ok - {name}: {}", why());
        }
    }
}

/// The value of `name` in `/proc/self/status` (`Uid:\t1000\t1000...`).
fn status(name: &str) -> Vec<String> {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    text.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
        .map(|rest| rest.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default()
}

/// Whether the file at `path` is an ELF file.
fn is_elf(path: &str) -> bool {
    let mut head = [0u8; 4];
    std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut head)).is_ok() && head == *b"\x7fELF"
}

fn check(words: &[String]) -> i32 {
    let mut c = Checks { failed: 0 };
    let home = std::env::var("HOME").unwrap_or_default();
    let here = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    println!("gpujob: words {words:?}");

    // A person's user, not the administrator, with one group and no other.
    let (uid, gid, groups) = (status("Uid"), status("Gid"), status("Groups"));
    println!("gpujob: user {} group {}", uid.first().map_or("?", |u| u), gid.first().map_or("?", |g| g));
    let person = |ids: &[String]| ids.len() == 4 && ids.iter().all(|id| id.parse::<u32>().is_ok_and(|n| n >= 1000));
    c.check("a person's user", person(&uid) && person(&gid), || format!("{uid:?} {gid:?}"));
    c.check("one user and group", uid == gid && uid.windows(2).all(|w| w[0] == w[1]), || format!("{uid:?} {gid:?}"));
    c.check("no other group", groups.is_empty(), || format!("{groups:?}"));
    c.check("no new rights", status("NoNewPrivs") == ["1"], || format!("{:?}", status("NoNewPrivs")));

    // A view of the processes of its own: the first process is the one
    // that waits for it, and it is the second.
    let pid = std::process::id();
    c.check("a view of the processes of its own", pid == 2, || format!("it is process {pid}"));
    let first = std::fs::read_to_string("/proc/1/comm").unwrap_or_default();
    c.check("the first process waits for it", first.trim() == "compute", || first.clone());

    // Its person's home, at the path it has in Veda, and theirs.
    c.check("a home", home.starts_with("/home/") && Path::new(&home).is_dir(), || home.clone());
    c.check("started in the home", here == home || here.starts_with(&format!("{home}/")), || here.clone());
    let note = format!("{here}/gpujob.txt");
    let wrote = std::fs::write(&note, format!("written by gpujob as user {}\n", uid.first().map_or("?", |u| u)));
    c.check("writes in the home", wrote.is_ok(), || format!("{wrote:?}"));
    let read = std::fs::read_to_string(&note).unwrap_or_default();
    c.check("reads what it wrote", read.starts_with("written by gpujob"), || read.clone());
    // What Veda's programs put there before it started.
    if let Some(word) = words.first() {
        let given = std::fs::read_to_string(format!("{here}/given.txt")).unwrap_or_default();
        c.check("reads what Veda wrote", given.trim() == word, || given.clone());
    }

    // NVIDIA's libraries, where it is told they are, by the names programs
    // load them by.
    let libraries = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
    c.check("told where the libraries are", libraries.split(':').next() == Some("/run/nvidia/lib"), || libraries.clone());
    for name in ["libcuda.so.1", "libcuda.so", "libnvidia-ml.so.1"] {
        let path = format!("/run/nvidia/lib/{name}");
        c.check(&format!("{name} is a library"), is_elf(&path), || path.clone());
    }
    let path = std::env::var("PATH").unwrap_or_default();
    c.check("told where NVIDIA's tools are", path.split(':').any(|p| p == "/run/nvidia/files/bin"), || path.clone());
    c.check("the tools are programs", is_elf("/run/nvidia/files/bin/nvidia-smi"), || "nvidia-smi".into());

    // Nothing of the driver's files is its to change, nor the system's.
    let changed = std::fs::write("/run/nvidia/files/lib/gpujob", "x");
    c.check("the driver's files are not its to change", changed.is_err(), || "it wrote one".into());
    let changed = std::fs::write("/run/nvidia/lib/gpujob", "x");
    c.check("nor the libraries' names", changed.is_err(), || "it wrote one".into());
    let changed = std::fs::write("/bin/gpujob", "x");
    c.check("nor the GPU VM's programs", changed.is_err(), || "it wrote one".into());

    // Veda is closed to it: the GPU VM's own program alone talks to Veda.
    let veda = std::fs::File::options().read(true).write(true).open("/dev/veda");
    c.check("Veda's device is closed to it", veda.is_err(), || "it opened".into());

    // Passing files of its own, which no other program sees.
    for place in ["/tmp", "/dev/shm"] {
        let file = format!("{place}/gpujob-{pid}");
        let kept = std::fs::write(&file, "x").and_then(|()| std::fs::read_to_string(&file));
        c.check(&format!("{place} is its to write"), kept.as_deref().ok() == Some("x"), || format!("{kept:?}"));
        let others = std::fs::read_dir(place).map(|d| d.flatten().count()).unwrap_or(0);
        c.check(&format!("{place} is its alone"), others == 1, || format!("{others} files"));
    }

    // The error output is carried apart from the output.
    eprintln!("gpujob: on the error output");
    println!("PASS: {} failed", c.failed);
    c.failed
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let name = arguments.first().map(|a| a.rsplit('/').next().unwrap_or(a).to_string()).unwrap_or_default();
    if name == "nvidia-smi" {
        println!("gpujob: standing in for nvidia-smi");
    }
    let words = arguments.get(2..).unwrap_or(&[]);
    let status = match arguments.get(1).map(String::as_str) {
        Some("exit") => words.first().and_then(|n| n.parse().ok()).unwrap_or(2),
        Some("echo") => {
            let mut input = Vec::new();
            let read = std::io::stdin().read_to_end(&mut input);
            let wrote = std::io::stdout().write_all(&input);
            eprintln!("gpujob: {} bytes", input.len());
            i32::from(read.is_err() || wrote.is_err())
        }
        Some("sleep") => {
            println!("gpujob: sleeping");
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
        Some("children") => {
            let child = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg("sleep").spawn());
            println!("gpujob: left a child behind ({})", child.is_ok());
            i32::from(child.is_err())
        }
        _ => check(words),
    };
    std::process::exit(status);
}
