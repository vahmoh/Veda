// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Cross-building the individual Veda components with cargo.
//!
//! * The UEFI loader is built for the architecture's UEFI target
//!   (`architecture::UEFI_TARGET`), whose programs are PE/COFF images, as
//!   the firmware starts them.
//! * The kernel is built for its freestanding target
//!   (`architecture::KERNEL_TARGET`): an ELF64 executable, which its build
//!   script (`implementation/kernel/source/link.rs`) links at the kernel's
//!   address.
//! * User-space programs are `no_std` position-independent ELF64
//!   executables built for its user target (`architecture::USER_TARGET`),
//!   linked by LLVM's linker, which Rust ships (`rust-lld`; Cargo's
//!   configuration names it). The build script they share, the `build`
//!   helper crate's (`implementation/libraries/build/source/program.rs`),
//!   supplies the Veda-specific linker options.
//! * Programs on Rust's standard library are built for Veda's own target
//!   (`architecture::STD_TARGET`) by the toolchain's Rust, and linked by
//!   its C toolchain's driver with the C library, whose POSIX layer is
//!   brought up to date first (`toolchain::std_rust`). They are POSIX
//!   programs: the C library starts them. They are linked statically, but
//!   for those that load libraries at run time, which are linked
//!   dynamically (`Program::dynamic`), with the shared objects of the C
//!   library and GCC's runtime, in a build of their own.
//!
//! Every build names the build machine's directories by fixed names in
//! what it compiles (`util::cargo_for`), so that none of them goes into the
//! image.

use std::path::PathBuf;

use crate::architecture;
use crate::toolchain;
use crate::util::{self, Result};

/// The linker of the kernel and of user-space programs (and of the loader,
/// in its Microsoft flavour).
pub const USER_LINKER: &str = "rust-lld";

/// A user-space program and where it is installed in the initrd.
#[derive(Debug, Clone, Copy)]
pub struct Program {
    /// Cargo package name.
    pub package: &'static str,
    /// Binary (executable) name produced by the package.
    pub binary: &'static str,
    /// Built on Rust's standard library, for Veda's own target; otherwise
    /// `no_std`, on `runtime`, for the user target.
    pub std: bool,
    /// Linked with the web engine (`cargo automation web`): left out of the
    /// image until it is built.
    pub web: bool,
    /// On the standard library, linked dynamically, with the shared objects
    /// of the C library and GCC's runtime (`-C target-feature=-crt-static`):
    /// a program that loads libraries at run time. Otherwise linked
    /// statically.
    pub dynamic: bool,
    /// On `runtime` alone, built for the soft-float target
    /// (`Architecture::soft_float_target`), so that it leaves the vector
    /// registers alone: Linux compatibility's, whose Linux program has
    /// them.
    pub soft_float: bool,
}

impl Program {
    /// A program on `runtime` alone (`no_std`).
    const fn native(package: &'static str) -> Program {
        Program { package, binary: package, std: false, web: false, dynamic: false, soft_float: false }
    }

    /// A program on `runtime` alone that leaves the vector registers alone.
    const fn soft_float(package: &'static str) -> Program {
        Program { soft_float: true, ..Program::native(package) }
    }

    /// A program on Rust's standard library.
    const fn std(package: &'static str) -> Program {
        Program { package, binary: package, std: true, web: false, dynamic: false, soft_float: false }
    }

    /// A program on Rust's standard library with the web engine.
    const fn web(package: &'static str) -> Program {
        Program { package, binary: package, std: true, web: true, dynamic: false, soft_float: false }
    }

    /// A program on Rust's standard library linked dynamically, which loads
    /// libraries at run time.
    const fn dynamic(package: &'static str) -> Program {
        Program { package, binary: package, std: true, web: false, dynamic: true, soft_float: false }
    }

    /// The program as the binary `binary`, of a package named otherwise
    /// (as when a library has the program's name).
    const fn named(self, binary: &'static str) -> Program {
        Program { binary, ..self }
    }
}

/// Every user-space program that ships in the initrd, installed as
/// `bin/<binary>`.
pub const PROGRAMS: &[Program] = &[
    Program::native("init"),
    Program::native("filesystem"),
    Program::std("accounts"),
    Program::native("systest"),
    Program::native("nettest"),
    Program::native("testmic"),
    Program::native("audiotest"),
    Program::native("gputest"),
    Program::native("fakedec"),
    Program::std("modelstand"),
    Program::std("stdcrates"),
    Program::dynamic("plugins"),
    Program::native("device-manager"),
    Program::native("driver-virtual-machine"),
    Program::native("nvme"),
    Program::soft_float("linux-compatibility"),
    Program::native("network"),
    Program::native("wlan"),
    Program::native("bluetoothd").named("bluetooth"),
    Program::native("compositor"),
    Program::std("interceptor"),
    Program::native("audiod").named("audio"),
    Program::std("agent"),
    Program::std("music"),
    Program::std("videos"),
    Program::std("photos"),
    Program::std("terminal"),
    Program::std("task-manager"),
    Program::std("filemgr").named("files"),
    Program::std("settings"),
    Program::std("editor"),
    Program::std("calculator"),
    Program::std("install"),
    Program::std("paint"),
    Program::std("shell"),
    Program::std("lock"),
    Program::std("screensaver"),
    Program::std("package-manager"),
    Program::std("installer"),
    Program::std("pkg"),
    Program::std("compute"),
    Program::std("gpu"),
    Program::std("models"),
    Program::std("model"),
    Program::web("browser"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Debug,
    Release,
}

impl Profile {
    fn cargo_flag(self) -> &'static [&'static str] {
        match self {
            Profile::Debug => &[],
            Profile::Release => &["--release"],
        }
    }

    pub fn dir(self) -> &'static str {
        match self {
            Profile::Debug => "debug",
            Profile::Release => "release",
        }
    }
}

/// Paths of everything produced by [`build_all`].
pub struct Artifacts {
    pub kernel: PathBuf,
    pub programs: Vec<(Program, PathBuf)>,
}

fn target_dir() -> PathBuf {
    util::target_dir()
}

/// Builds the kernel; returns the path of its executable.
fn build_kernel(profile: Profile) -> Result<PathBuf> {
    let target = architecture::current().kernel_target;
    util::status("Building", format!("kernel ({target})"));
    util::run(
        util::cargo_for(target).args(["build", "--package", "kernel", "--target", target]).args(profile.cargo_flag()),
    )?;
    Ok(target_dir().join(target).join(profile.dir()).join("kernel"))
}

/// Builds the loader with `kernel`, the kernel's executable, in it: one EFI
/// program, which starts the system image that names the same `build`, and
/// no other. Returns that program.
pub fn build_loader(profile: Profile, kernel: &[u8], build: &str) -> Result<Vec<u8>> {
    let target = architecture::current().uefi_target;
    let dir = target_dir().join(target).join(profile.dir());
    // Another command may build one here with a kernel and an image of its
    // own: each has the place to itself until it has read its loader.
    let _lock = util::Lock::exclusive(&dir.join(".loader.lock"), "the loader")?;
    let file = dir.join("kernel.elf");
    // Cargo builds the loader again when this file is written.
    if !std::fs::read(&file).is_ok_and(|there| there == kernel) {
        util::write_atomically(&file, kernel)?;
    }
    util::status("Building", format!("bootloader ({target})"));
    util::run(
        util::cargo_for(target)
            .args(["build", "--package", "bootloader", "--target", target])
            .args(profile.cargo_flag())
            .env("VEDA_KERNEL", &file)
            .env("VEDA_BUILD", build),
    )?;
    util::read(&dir.join("bootloader.efi"))
}

/// Builds every program except those named in `skip`.
fn build_programs(profile: Profile, skip: &[String]) -> Result<Vec<(Program, PathBuf)>> {
    let web = crate::web::built();
    if !web && PROGRAMS.iter().any(|p| p.web && !skip.iter().any(|s| s == p.binary)) {
        util::status("Note", "no browser in the image: its web engine is not built (`cargo automation web`)");
    }
    let programs: Vec<Program> =
        PROGRAMS.iter().copied().filter(|p| !skip.iter().any(|s| s == p.binary) && (web || !p.web)).collect();
    let (on_std, native): (Vec<Program>, Vec<Program>) = programs.into_iter().partition(|p| p.std);
    let (soft_float, native): (Vec<Program>, Vec<Program>) = native.into_iter().partition(|p| p.soft_float);
    let mut built = Vec::new();
    let arch = architecture::current();
    for (programs, target) in [(&native, arch.user_target), (&soft_float, arch.soft_float_target)] {
        if programs.is_empty() {
            continue;
        }
        util::status("Building", format!("{} user-space programs ({target})", programs.len()));
        let mut cmd = util::cargo_for(target);
        cmd.args(["build", "--target", target]).args(profile.cargo_flag());
        for p in programs {
            cmd.args(["--package", p.package]);
        }
        util::run(&mut cmd)?;
        let dir = target_dir().join(target).join(profile.dir());
        built.extend(programs.iter().map(|p| (*p, dir.join(p.binary))));
    }
    if !on_std.is_empty() {
        built.extend(build_std_programs(&on_std, profile)?);
    }
    Ok(built)
}

/// Builds programs on Rust's standard library, for Veda's own target, with
/// the toolchain's Rust (which `cargo automation toolchain` builds): those
/// linked statically, then those linked dynamically, in a target directory
/// of their own, as the standard library's `crt-static` changes how every
/// crate is compiled (and Cargo would build the others again for it).
fn build_std_programs(programs: &[Program], profile: Profile) -> Result<Vec<(Program, PathBuf)>> {
    let std_target = architecture::current().std_target;
    let (_lock, rust) = toolchain::std_rust()?;
    let (dynamic, programs): (Vec<Program>, Vec<Program>) = programs.iter().partition(|p| p.dynamic);
    let mut built = Vec::new();
    if !programs.is_empty() {
        let dir = toolchain::std_target_dir().join(std_target).join(profile.dir());
        // Linked again when the C library's POSIX layer has changed.
        toolchain::forget_old_links(&dir, &programs.iter().map(|p| (p.package, p.binary)).collect::<Vec<_>>())?;
        util::status("Building", format!("{} programs on the standard library ({std_target})", programs.len()));
        let mut cmd = rust.cargo_for_programs();
        // Where the web engine is, for the programs linked with it.
        cmd.env("VEDA_WEB", crate::web::root());
        cmd.args(["build", "--target", std_target]).args(profile.cargo_flag());
        for p in &programs {
            cmd.args(["--package", p.package]);
        }
        util::run(&mut cmd)?;
        built.extend(programs.iter().map(|p| (*p, dir.join(p.binary))));
    }
    if !dynamic.is_empty() {
        // The POSIX layer is the C library's shared object's: nothing of it
        // is in these programs to link again.
        let target_dir = toolchain::std_dynamic_target_dir();
        let dir = target_dir.join(std_target).join(profile.dir());
        util::status("Building", format!("{} dynamically linked programs ({std_target})", dynamic.len()));
        let mut cmd = rust.cargo_for_programs();
        cmd.env("CARGO_TARGET_DIR", &target_dir)
            .arg("--config")
            .arg(format!("target.{std_target}.rustflags=[\"-C\", \"target-feature=-crt-static\"]"));
        cmd.args(["build", "--target", std_target]).args(profile.cargo_flag());
        for p in &dynamic {
            cmd.args(["--package", p.package]);
        }
        util::run(&mut cmd)?;
        built.extend(dynamic.iter().map(|p| (*p, dir.join(p.binary))));
    }
    Ok(built)
}

/// Builds the kernel and the user-space programs (all but `skip`): all but
/// the loader, which goes by what the image holds ([`build_loader`]).
pub fn build_all(profile: Profile, skip: &[String]) -> Result<Artifacts> {
    let kernel = build_kernel(profile)?;
    let programs = build_programs(profile, skip)?;
    Ok(Artifacts { kernel, programs })
}
