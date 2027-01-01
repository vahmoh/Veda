// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo automation clippy`: Clippy over every crate, each built as Veda
//! builds it, its warnings errors:
//!
//! * the crates with host unit tests, for the host, their tests too (of a
//!   program's package, and of the loader's and the kernel's, the library
//!   alone: the program, the loader and the kernel build for their targets,
//!   below);
//! * the loader, the kernel and the POSIX layer, for their freestanding
//!   targets;
//! * the programs on `runtime` alone, for the user target;
//! * the programs on the standard library, for Veda's own target, with the
//!   toolchain's Clippy, which knows it (the build machine's does not).
//!
//! The programs linked with the web engine (the browser) are left out
//! until it is built (`cargo automation web`), as the image leaves them
//! out: their build scripts, which Clippy runs too, need it.
//!
//! Clippy checks the workspace's crates a program builds with as well, as
//! they build for it: a library used both by programs on `runtime` and by
//! programs on the standard library is checked as each has it.

use crate::architecture;
use crate::components::{PROGRAMS, Program};
use crate::runner;
use crate::toolchain;
use crate::util::{self, Result};

/// What follows Cargo's arguments: Clippy's, warnings as errors.
const DENY_WARNINGS: [&str; 2] = ["--", "-Dwarnings"];

/// `cargo automation clippy`.
pub fn command(args: &[String]) -> Result {
    if let Some(arg) = args.first() {
        return Err(format!("clippy takes no arguments ({arg})"));
    }
    util::status("Checking", "the crates with host tests, and their tests");
    // A program's package among them (a service's or an application's, with
    // its library) has `runtime` on Veda's targets alone: its library and
    // tests are checked here, its program below. So are the loader's and the
    // kernel's: one Cargo run gives every crate in it the features any of
    // them asks for, and with `std` in a crate they use (the kernel's
    // `initrd`, for its tests) they would have two panic handlers, `std`'s
    // and their own.
    let program =
        |package: &str| ["bootloader", "kernel"].contains(&package) || PROGRAMS.iter().any(|p| p.package == package);
    // `acpi` has Clippy say which functions could be `const` too (its
    // manifest's `nursery`), and some of its tests' could: no error here. Its
    // library is still held to it with the programs that use it, below.
    util::run(
        runner::host_crates(&["clippy", "--quiet", "--all-targets"], |p| !program(p))
            .args(DENY_WARNINGS)
            .arg("-Aclippy::missing_const_for_fn"),
    )?;
    util::run(runner::host_crates(&["clippy", "--quiet", "--lib", "--tests"], program).args(DENY_WARNINGS))?;
    for package in runner::HOST_TESTED_ALONE {
        util::run(
            util::cargo().args(["clippy", "--quiet", "--all-targets", "--package", package]).args(DENY_WARNINGS),
        )?;
    }
    let arch = architecture::current();
    let (user_target, std_target) = (arch.user_target, arch.std_target);
    for (package, target, features) in
        [("bootloader", arch.uefi_target, ""), ("kernel", arch.kernel_target, ""), ("posix", arch.bare_target, "layer")]
    {
        util::status("Checking", format!("{package} ({target})"));
        util::run(
            util::cargo()
                .args(["clippy", "--quiet", "--package", package, "--target", target, "--features", features])
                .args(DENY_WARNINGS),
        )?;
    }
    let web = crate::web::built();
    if !web && PROGRAMS.iter().any(|p| p.web) {
        util::status(
            "Note",
            "the browser's program is not checked: its web engine is not built (`cargo automation web`)",
        );
    }
    let (on_std, native): (Vec<&Program>, Vec<&Program>) =
        PROGRAMS.iter().filter(|p| web || !p.web).partition(|p| p.std);
    util::status("Checking", format!("{} programs on Veda's runtime ({user_target})", native.len()));
    let mut cmd = util::cargo();
    cmd.args(["clippy", "--quiet", "--target", user_target]);
    for p in &native {
        cmd.args(["--package", p.package]);
    }
    util::run(cmd.args(DENY_WARNINGS))?;
    if !on_std.is_empty() {
        util::status("Checking", format!("{} programs on the standard library ({std_target})", on_std.len()));
        let (_lock, rust) = toolchain::std_rust_tools()?;
        let mut cmd = rust.cargo_clippy()?;
        // Where the web engine is, for the programs linked with it.
        cmd.env("VEDA_WEB", crate::web::root());
        cmd.args(["--quiet", "--target", std_target]);
        for p in &on_std {
            cmd.args(["--package", p.package]);
        }
        util::run(cmd.args(DENY_WARNINGS))?;
    }
    Ok(())
}
