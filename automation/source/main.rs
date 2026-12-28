// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo automation` — the Veda developer tool.
//!
//! Run `cargo automation help` for the list of commands. Its options
//! are `cli`'s; what goes into the system and its images is `system`'s;
//! running the tests and the automation scripts is `runner`'s, whose
//! language is `script`'s and whose interpreter is `automate`.

mod acpi;
mod architecture;
mod automate;
mod certificates;
mod checks;
mod cli;
mod compatibility;
mod components;
mod crates;
mod curl;
mod databases;
mod drivertest;
mod hostpci;
mod hostweb;
mod image;
mod keys;
mod leaks;
#[cfg(test)]
mod licence;
mod lint;
mod linux;
mod mic;
mod models;
mod modeltest;
mod notices;
mod nvidia;
mod ovmfvars;
mod packages;
mod ports;
mod python;
mod qemu;
mod qmp;
mod runner;
mod script;
mod speech;
mod system;
mod target;
mod thinktest;
mod toolchain;
mod util;
mod voice;
mod web;

use std::path::PathBuf;
use std::process::ExitCode;

use cli::{HELP, Options};
use util::Result;

/// `cargo automation iso`: the live system, for a USB stick.
fn iso(o: &Options) -> Result {
    let path = o.out.clone().unwrap_or_else(system::iso_image);
    // It speaks and hears from the start unless it is told not to: the live
    // system would have to fetch the models at every start, and keep them
    // in the same memory.
    let architecture = architecture::current();
    let speech = o.speech.unwrap_or(architecture.speech && !o.skip.iter().any(|s| s == "models"));
    if o.speech.is_none() && !architecture.speech {
        util::status("Note", format!("no speech in the image: its engines do not run on {}", architecture.name));
    }
    let o = &Options { speech: Some(speech), ..o.clone() };
    runner::build_iso(o, &path)?;
    println!(
        "\nWrite it to a USB stick with Rufus (partition scheme GPT, target system UEFI,\n\
         ISO mode), or as it is with any image writer. Start the PC from the stick\n\
         with UEFI, with Secure Boot off: Veda runs from memory and leaves the PC's\n\
         disks alone. To try it in QEMU first:\n\
         `cargo automation run --live{}{}`",
        if speech { " --speech" } else { "" },
        o.keys.options()
    );
    // Said again where whoever is about to hand the image on reads it.
    if let Some(named) = o.keys.named() {
        println!("It has your key for {named} in it: the image and the stick are for you alone.");
    }
    Ok(())
}

/// `cargo automation run`: builds, then boots Veda in a QEMU window.
fn run(o: &Options) -> Result {
    let install = qemu::QemuInstall::locate()?;
    // A window about as large as a laptop's screen, unless asked otherwise.
    let o = &Options { resolution: Some(o.resolution.unwrap_or(system::LARGE_SCREEN)), ..o.clone() };
    let mut vm = o.vm.clone();
    let (w, h) = system::screen(o, o.live);
    vm.screen = qemu::Screen::new(w, h)?;
    let disk = if o.live {
        // A stick with the ISO on it, and no home disk.
        let stick = system::live_stick();
        runner::build_iso(o, &stick)?;
        vm.usb_stick = true;
        stick
    } else {
        let disk = runner::build(o)?;
        // The home directory lives on its own disk, kept across builds and runs.
        let home = util::out_dir().join("home.img");
        qemu::prepare_home_disk(&home, o.fresh_home)?;
        vm.home_disk = Some(home);
        // The language models that are fetched live on a disk of their
        // own, kept across builds and runs too: a model is fetched once.
        let models = util::out_dir().join("models.img");
        qemu::prepare_model_disk(&models, qemu::MODEL_DISK_BYTES, false)?;
        vm.model_disk = Some(models);
        disk
    };
    let vars = qemu::vars_file(&install)?;
    let mut cmd = qemu::command(&install, &disk, &vars, &vm)?;
    util::status("Running", format!("{}", install.binary.display()));
    util::run(&mut cmd)
}

/// `cargo automation doctor`.
fn doctor() -> Result {
    let mut ok = true;
    let mut check = |name: &str, r: std::result::Result<String, String>| match r {
        Ok(v) => println!("  [ok]   {name}: {v}"),
        Err(e) => {
            ok = false;
            println!("  [FAIL] {name}: {e}")
        }
    };
    let arch = architecture::current();
    println!("Checking the Veda build environment for {}...", arch.name);
    check("rustc", tool_version(std::process::Command::new("rustc").arg("--version")));
    let targets = std::process::Command::new("rustup").args(["target", "list", "--installed"]).output();
    let targets = targets.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).map_err(|e| e.to_string());
    for (name, target) in
        [("uefi target", arch.uefi_target), ("kernel target", arch.kernel_target), ("user target", arch.user_target)]
    {
        check(
            name,
            targets.clone().and_then(|s| {
                if s.contains(target) {
                    Ok("installed".into())
                } else {
                    Err(format!("run `rustup target add {target}`"))
                }
            }),
        );
    }
    check("linker", rust_lld().map(|p| p.display().to_string()));
    check("rust toolchain", toolchain::rust_status());
    check("ported crates", crates::status());
    match qemu::QemuInstall::locate() {
        Ok(q) => {
            check("qemu", Ok(q.binary.display().to_string()));
            check("firmware", Ok(q.firmware_code.display().to_string()));
        }
        Err(e) => check("qemu", Err(e)),
    }
    // QEMU emulates the processor where it cannot use KVM, which works but
    // is several times slower.
    match qemu::kvm() {
        _ if !architecture::is_build_machine() => {
            println!("  [--]   kvm: not for {}, whose processor QEMU emulates here", architecture::current().name);
        }
        Ok(_) => println!("  [ok]   kvm: /dev/kvm"),
        Err(e) => println!(
            "  [--]   kvm: /dev/kvm: {e} (QEMU emulates the processor instead, several times slower; \
             members of the kvm group can use it)"
        ),
    }
    match toolchain::status() {
        Ok(v) => println!("  [ok]   c toolchain: {v}"),
        Err(e) => println!("  [--]   c toolchain: {e}"),
    }
    match toolchain::media_status() {
        Ok(v) => println!("  [ok]   media decoders: {v}"),
        Err(e) => println!("  [--]   media decoders: {e}"),
    }
    match linux::status() {
        Ok(v) => println!("  [ok]   driver vm: {v}"),
        Err(e) => println!("  [--]   driver vm: {e}"),
    }
    match web::status() {
        Ok(v) => println!("  [ok]   web engine: {v}"),
        Err(e) => println!("  [--]   web engine: {e}"),
    }
    match curl::status() {
        Ok(v) => println!("  [ok]   curl: {v}"),
        Err(e) => println!("  [--]   curl: {e}"),
    }
    match python::status() {
        Ok(v) => println!("  [ok]   python: {v}"),
        Err(e) => println!("  [--]   python: {e}"),
    }
    match models::status() {
        Ok(v) => println!("  [ok]   models: {v}"),
        Err(e) => println!("  [--]   models: {e}"),
    }
    match packages::key_status() {
        Ok(v) => println!("  [ok]   repository key: {v}"),
        Err(e) => println!("  [--]   repository key: {e}"),
    }
    if ok { Ok(()) } else { Err("some checks failed".into()) }
}

/// What a tool says of its version, if it runs and succeeds.
fn tool_version(cmd: &mut std::process::Command) -> std::result::Result<String, String> {
    let out = cmd.output().map_err(|e| format!("cannot run it: {e}"))?;
    let said = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    if out.status.success() {
        Ok(said(&out.stdout))
    } else {
        Err(format!("it fails ({}): {}", out.status, said(&out.stderr)))
    }
}

/// The linker of the kernel and of user-space programs
/// (`components::USER_LINKER`): LLVM's, which comes with Rust's toolchain,
/// beside the host's libraries.
fn rust_lld() -> Result<PathBuf> {
    let libdir = PathBuf::from(tool_version(std::process::Command::new("rustc").args(["--print", "target-libdir"]))?);
    let lld = libdir.parent().unwrap_or(&libdir).join("bin").join(components::USER_LINKER);
    if lld.is_file() {
        Ok(lld)
    } else {
        Err(format!("{} not found (it comes with Rust's toolchains from rustup)", lld.display()))
    }
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = architecture::choose(&mut args) {
        eprintln!("\x1b[1;31merror:\x1b[0m {e}");
        return ExitCode::FAILURE;
    }
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) => (c.as_str(), r),
        None => ("help", &[][..]),
    };
    // Before anything else, Cargo is made to build the crates in
    // implementation/ports/ as Veda patches them (see crates.rs), but for
    // the commands that build nothing; `doctor` reports on them.
    let prepared = match cmd {
        "help" | "--help" | "-h" | "clean" | "doctor" => Ok(()),
        _ => crates::prepare(),
    };
    let result = prepared.and_then(|()| match cmd {
        "build" => cli::parse_options(rest).and_then(|o| runner::build(&o).map(|_| ())),
        "iso" => cli::parse_options(rest).and_then(|o| iso(&o)),
        "run" => cli::parse_options(rest).and_then(|o| run(&o)),
        "shot" => cli::parse_options(rest).and_then(|o| runner::shot(&o)),
        "test" => cli::parse_options(rest).and_then(|o| runner::test(&o)),
        "scripts" => {
            let files: Vec<PathBuf> = rest.iter().filter(|a| a.ends_with(".vts")).map(PathBuf::from).collect();
            if files.is_empty() {
                Err("usage: cargo automation scripts FILE... [options]".into())
            } else {
                cli::parse_options(&rest.iter().filter(|a| !a.ends_with(".vts")).cloned().collect::<Vec<_>>())
                    .and_then(|o| runner::scripts(&o, &files))
            }
        }
        "script" => match rest.split_first() {
            Some((file, opts)) => cli::parse_options(opts).and_then(|o| runner::script(&o, file)),
            None => Err("usage: cargo automation script FILE [options]".into()),
        },
        "acpi" => acpi::command(rest),
        "nvidia" => nvidia::command(rest),
        "toolchain" => toolchain::command(rest),
        "clippy" => lint::command(rest),
        "linux" => linux::command(rest),
        "web" => web::command(rest),
        "python" => python::command(rest),
        "models" => models::command(rest),
        "clean" => util::run(util::cargo().arg("clean")),
        "doctor" => doctor(),
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(())
        }
        other => Err(format!("unknown command '{other}'\n\n{HELP}")),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("\x1b[1;31merror:\x1b[0m {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_that_fails_is_no_version() {
        assert!(tool_version(std::process::Command::new("sh").args(["-c", "echo 1.0"])).is_ok_and(|v| v == "1.0"));
        let failing = tool_version(std::process::Command::new("sh").args(["-c", "echo broken >&2; exit 3"]));
        assert!(failing.is_err_and(|e| e.contains("broken")));
        assert!(tool_version(&mut std::process::Command::new("/nonexistent/rustc")).is_err());
    }
}
