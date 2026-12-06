// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `init` — the first program of Linux in Veda's driver VM, and in its GPU
//! VM, where it starts `compute` in the drivers' place (the kernel's
//! command line says which machine it is: `veda.role=gpu`).
//!
//! It mounts the kernel's file systems, says on the console (which is
//! Veda's log) how Linux came up, starts `logkeeper` first where there is
//! a USB controller (the stick the live system started from keeps the
//! system's log), and Veda's drivers for Linux that the guest's devices
//! need (`input` for whatever input devices come, `alsa` for sound cards,
//! `net` for Ethernet cards, `wifi` for Wi-Fi radios, `bluetooth` for
//! Bluetooth controllers, `kms` for displays and `renderer` for their
//! GPUs), again if they end: a second after, and
//! after each end in a row that came soon after its start twice as long,
//! up to a minute (so that a driver that cannot work does not start every
//! second for ever, and one that crashed once is back at once). With
//! `veda.renderer=softpipe` the renderer renders on softpipe, for tests,
//! whatever the devices.
//! Then it runs the programs the kernel's command line names
//! (`veda.run=bridgetest,...`, from `/bin`, one after the other) and stays:
//! the first program may never end. With `veda.poweroff` it powers the
//! machine off once they are done instead, for the tests of the driver VM;
//! with `veda.crash=SECONDS` Linux crashes (a panic) that long after it
//! started, for the tests of its restart, and with `veda.kill=NAME:SECONDS`
//! driver `NAME` is ended that long after (by SIGKILL, as Linux's OOM
//! killer ends one), for the tests of a driver's; with
//! `veda.stop=NAME:SECONDS` it is ended for good, as one that cannot work,
//! for the tests of what goes on without it.

use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use guest_sys::retry::Backoff;
use rustix::mount::{MountFlags, mount};
use rustix::process::{Signal, kill_process};
use rustix::system::{RebootCommand, reboot};

/// Veda's drivers for Linux, and the PCI classes (their first bytes, as
/// sysfs gives them) of the functions each serves: multimedia devices,
/// Ethernet cards, other network cards (Wi-Fi's), Bluetooth controllers on
/// PCI, displays with their GPUs, and USB controllers, whose devices may be
/// network, Wi-Fi or Bluetooth adapters. (`input` takes input devices on
/// whatever they are.)
const DRIVERS: &[(&str, &[&str])] = &[
    ("alsa", &["0x04"]),
    ("net", &["0x0200", "0x0c03"]),
    ("wifi", &["0x0280", "0x0c03"]),
    ("bluetooth", &["0x0d11", "0x0c03"]),
    ("kms", &["0x03"]),
    ("renderer", &["0x03"]),
];

/// Whether the guest has a PCI function of one of `classes`.
fn has_class(classes: &[&str]) -> bool {
    std::fs::read_dir("/sys/bus/pci/devices")
        .map(|d| {
            d.flatten().any(|f| {
                std::fs::read_to_string(f.path().join("class")).is_ok_and(|c| classes.iter().any(|k| c.starts_with(k)))
            })
        })
        .unwrap_or(false)
}

/// The longest a driver waits to be started again.
const MOST_WAIT: Duration = Duration::from_secs(60);

/// The drivers ended for good (`veda.stop`), which are not started again.
static STOPPED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Runs driver `name` (from `/bin`, with `args`) on a thread of its own,
/// and again after it ends: a second after, twice as long after each end
/// in a row up to [`MOST_WAIT`]; a second after again once it ran that
/// long.
fn keep_running(name: &'static str, args: &'static [&'static str]) {
    std::thread::spawn(move || {
        let mut backoff = Backoff::new(Duration::from_secs(1), MOST_WAIT);
        loop {
            let started = Instant::now();
            let status = match Command::new(format!("/bin/{name}")).args(args).status() {
                Ok(status) => status,
                Err(e) => {
                    println!("veda: cannot run {name}: {e}");
                    return;
                }
            };
            if STOPPED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|n| n == name) {
                println!("veda: {name} ended ({status}); not starting it again, as asked");
                return;
            }
            if started.elapsed() >= MOST_WAIT {
                backoff.reset();
            }
            let wait = backoff.delay();
            println!("veda: {name} ended ({status}); starting it again in {} s", wait.as_secs());
            std::thread::sleep(wait);
        }
    });
}

/// Ends the processes called `name`, by SIGKILL.
fn kill_named(name: &str) {
    for pid in guest_sys::process::named(name) {
        let _ = kill_process(pid, Signal::KILL);
    }
}

fn main() {
    for (source, target, kind) in
        [("proc", "/proc", "proc"), ("sysfs", "/sys", "sysfs"), ("devtmpfs", "/dev", "devtmpfs")]
    {
        let _ = std::fs::create_dir_all(target);
        if let Err(e) = mount(source, target, kind, MountFlags::empty(), None) {
            println!("veda: cannot mount {target}: {e}");
        }
    }
    let cmdline = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    let cpus = std::fs::read_to_string("/sys/devices/system/cpu/online").unwrap_or_default();
    let memory = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|m| {
            m.lines()
                .find(|l| l.starts_with("MemTotal:"))
                .map(|l| l.split_whitespace().nth(1).unwrap_or("?").to_string())
        })
        .unwrap_or_default();
    println!("veda: Linux {} is up, processors {}, {} KiB of memory", release.trim(), cpus.trim(), memory);
    let options: Vec<&str> = cmdline.split_whitespace().collect();
    if options.contains(&"veda.role=gpu") {
        // The GPU VM: NVIDIA's driver and the programs on its cards are
        // `compute`'s, which has places of its own for what it mounts and
        // for programs' passing files.
        for (target, kind) in [("/run", "tmpfs"), ("/tmp", "tmpfs"), ("/dev/shm", "tmpfs"), ("/dev/pts", "devpts")] {
            let _ = std::fs::create_dir_all(target);
            if let Err(e) = mount(kind, target, kind, MountFlags::NOSUID | MountFlags::NODEV, None) {
                println!("veda: cannot mount {target}: {e}");
            }
        }
        keep_running("compute", &[]);
    } else {
        if has_class(&["0x0c03"]) {
            keep_running("logkeeper", &[]);
        }
        keep_running("input", &[]);
        let softpipe = options.contains(&"veda.renderer=softpipe");
        if softpipe {
            keep_running("renderer", &["softpipe"]);
        }
        for &(name, classes) in DRIVERS {
            if has_class(classes) && !(softpipe && name == "renderer") {
                keep_running(name, &[]);
            }
        }
    }
    if let Some(seconds) = options.iter().find_map(|o| o.strip_prefix("veda.crash=")?.parse().ok()) {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds));
            println!("veda: crashing, as asked");
            let _ = std::fs::write("/proc/sysrq-trigger", "c");
        });
    }
    // A driver ended (`veda.kill`, then started again as after any end), or
    // ended for good (`veda.stop`).
    for (option, for_good) in [("veda.kill=", false), ("veda.stop=", true)] {
        let end = options.iter().find_map(|o| {
            let (name, seconds) = o.strip_prefix(option)?.split_once(':')?;
            Some((name.to_string(), seconds.parse::<u64>().ok()?))
        });
        if let Some((name, seconds)) = end {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(seconds));
                if for_good {
                    println!("veda: ending {name} for good, as asked");
                    STOPPED.lock().unwrap_or_else(|e| e.into_inner()).push(name.clone());
                } else {
                    println!("veda: ending {name}, as asked");
                }
                kill_named(&name);
            });
        }
    }
    for name in options.iter().filter_map(|o| o.strip_prefix("veda.run=")).flat_map(|l| l.split(',')) {
        match Command::new(format!("/bin/{name}")).status() {
            Ok(status) => println!("veda: {name} ended ({status})"),
            Err(e) => println!("veda: cannot run {name}: {e}"),
        }
    }
    if options.contains(&"veda.poweroff") {
        println!("veda: powering off, as asked");
        if let Err(e) = reboot(RebootCommand::PowerOff) {
            println!("veda: cannot power off: {e}");
        }
    }
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}
