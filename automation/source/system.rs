// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The system: what goes into the image (the programs, the generated
//! media, the toolchain's programs and tests, the driver VM's Linux), its
//! boot configuration, and the images it is written as (a disk, the live
//! system's ISO, a GUI script's overlay of a disk).
//!
//! The media generators (`implementation/generation/`) run when their
//! executable has changed since they last ran (it holds every library they
//! use, the fonts they set text in too): each writes into a directory of
//! its own and lists what it wrote in a manifest, and the image takes what
//! the manifests list. What tells whether a generator has run with its
//! executable (its stamp) is kept beside its directory, out of the image.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::architecture;
use crate::cli::Options;
use crate::components;
use crate::image;
use crate::leaks;
use crate::linux;
use crate::notices;
use crate::ports;
use crate::toolchain;
use crate::util::{self, Result};

/// The media generators (`implementation/generation/`), whose output goes
/// into the image at the same relative paths.
const GENERATORS: [&str; 3] = ["assetgen", "musicgen", "videogen"];

/// The lock over the generated media, which builds at once share.
fn media_lock() -> PathBuf {
    util::generated_dir().join(".lock")
}

/// Where a generator writes, and where it notes the executable that last
/// wrote it.
fn media_dir(generator: &str) -> PathBuf {
    util::generated_dir().join(generator)
}

fn stamp(generator: &str) -> PathBuf {
    util::generated_dir().join(format!("{generator}.stamp"))
}

/// Builds the generators and runs those whose executable is not the one
/// that wrote their media.
fn generate_media() -> Result {
    util::status("Building", "the media generators");
    let mut build = util::cargo();
    build.args(["build", "--quiet", "--release"]);
    for g in GENERATORS {
        build.args(["--package", g]);
    }
    util::run(&mut build)?;
    for g in GENERATORS {
        let exe = util::target_dir().join("release").join(g);
        let digest = util::sha256_file(&exe)?;
        let dir = media_dir(g);
        if std::fs::read_to_string(stamp(g)).is_ok_and(|s| s == digest) && gencommon::output::manifest(&dir)?.is_some()
        {
            continue;
        }
        util::status("Generating", format!("media with {g}"));
        util::remove_file(&stamp(g))?;
        util::run(std::process::Command::new(&exe).arg(&dir).current_dir(util::workspace_root()))?;
        util::write_atomically(&stamp(g), &digest)?;
    }
    Ok(())
}

/// The generated media for the image: each file's path in it, and where
/// it is (what the generators' manifests list).
fn media_files() -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    for g in GENERATORS {
        let dir = media_dir(g);
        match gencommon::output::manifest(&dir)? {
            Some(listed) => {
                for rel in listed {
                    if rel.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
                        return Err(format!("{}: {rel} is not a path in its directory", dir.display()));
                    }
                    files.push((rel.clone(), dir.join(rel)));
                }
            }
            None => util::status(
                "Note",
                format!("no media of {g}'s in the image (it has not run: build without --no-generate)"),
            ),
        }
    }
    files.sort();
    Ok(files)
}

/// The contents of the boot disk apart from its configuration file: the
/// loader, with the kernel in it, and the system image.
pub struct System {
    pub bootloader: Vec<u8>,
    pub initrd: Vec<u8>,
}

/// Builds all components and packs the initrd.
pub fn build(o: &Options) -> Result<System> {
    // The keys are read, and what speech needs is built and fetched, before
    // anything else: an image that is to have them and cannot says so at
    // once.
    let keys = o.keys.image_files()?;
    let speech = o.speech == Some(true);
    if speech {
        crate::speech::prepare()?;
    }
    let artifacts = components::build_all(o.profile, &o.skip)?;

    util::status("Packing", "initrd");
    let mut initrd = initrd::builder::Builder::new();
    // The Calculator's program, which the tests' packaged application runs.
    let mut calculator = None;
    for (program, path) in &artifacts.programs {
        // A program on the standard library is a POSIX program, which the C
        // library starts; one on `runtime` alone carries its note.
        let kind = if program.std { elf::Kind::Posix } else { elf::Kind::Veda };
        let file = shipped(path, Some(kind))?;
        if program.binary == "calculator" {
            calculator = Some(file.clone());
        }
        initrd.add(&format!("bin/{}", program.binary), file);
    }
    // The parts of others' whose licence texts the image has
    // (/system/licences/<part>), and the programs it has built with which
    // targets, whose crates it has the texts of too.
    let mut licensed = BTreeSet::new();
    let mut groups = vec![
        notices::Group::new(architecture::current().kernel_target, &["kernel"]),
        notices::Group::new(architecture::current().uefi_target, &["bootloader"]),
    ];
    let (on_std, native): (Vec<&components::Program>, Vec<_>) =
        artifacts.programs.iter().map(|(p, _)| p).partition(|p| p.std);
    let (soft_float, native): (Vec<&components::Program>, Vec<_>) = native.into_iter().partition(|p| p.soft_float);
    groups.push(notices::Group::new(
        architecture::current().user_target,
        &native.iter().map(|p| p.package).collect::<Vec<_>>(),
    ));
    groups.push(notices::Group::new(
        architecture::current().soft_float_target,
        &soft_float.iter().map(|p| p.package).collect::<Vec<_>>(),
    ));
    let mut std_programs =
        notices::Group::new(architecture::current().std_target, &on_std.iter().map(|p| p.package).collect::<Vec<_>>());
    std_programs.rustc = toolchain::rustc();
    groups.push(std_programs);
    // What the toolchain makes for the image: the C and Rust test programs,
    // the C toolchain itself (gcc, as, ld, the C library and its headers, as
    // /system has them), the media decoder and its libraries' tests.
    let toolchain = toolchain::image_files(!o.skip.iter().any(|s| s == "media-decoder"))?;
    // The system's repository, its configuration, and the tests'
    // repositories, whose packages' programs are the C test program
    // `hello` and the Calculator's.
    let hello = toolchain.iter().find(|(path, _)| path == "tests/c/hello").map(|(_, data)| data.as_slice());
    let packages = crate::packages::image_files(hello, calculator.as_deref())?;
    // Every C program and every program on the standard library has the C
    // library's POSIX layer; the media decoder, a Rust half.
    let mut bare = Vec::new();
    if !toolchain.is_empty() || !on_std.is_empty() {
        bare.push("posix");
    }
    if toolchain.iter().any(|(path, _)| path == "bin/media-decoder") {
        bare.push("media-decoder");
    }
    groups.push(notices::Group::new(architecture::current().bare_target, &bare));
    add_all(&mut initrd, &mut licensed, toolchain);
    add_all(&mut initrd, &mut licensed, packages);
    // What the web engine needs of the system (its fonts' configuration,
    // the certificate authorities, its licences), once it is built.
    add_all(&mut initrd, &mut licensed, crate::web::image_files()?);
    // The Linux programs that check Linux compatibility, built by Linux's
    // toolchains.
    add_all(&mut initrd, &mut licensed, crate::compatibility::image_files()?);
    // Python, its standard library and its checks, once it is built, and
    // its own tests if asked for.
    add_all(&mut initrd, &mut licensed, crate::python::image_files(o.python_tests)?);
    // The engines that run language models and speech, once they are built,
    // and the models of speech, where the image is to have them.
    add_all(&mut initrd, &mut licensed, crate::models::image_files()?);
    if speech {
        add_all(&mut initrd, &mut licensed, crate::speech::image_files()?);
    }
    // The certificate authorities that OpenSSL trusts, whose TLS is curl's,
    // the web engine's and Python's: from the downloads of a build that has
    // them (curl's are the toolchain's).
    let openssl = [
        (crate::curl::built(), toolchain::root()),
        (crate::web::built(), crate::web::root()),
        (crate::python::built(), crate::python::root()),
    ];
    if let Some((_, build)) = openssl.iter().find(|(built, _)| *built) {
        add_all(&mut initrd, &mut licensed, crate::certificates::image_files(&build.join("downloads"))?);
    }
    // Videos for the stand-in decoder, fakedec (the GUI scripts').
    let clips = util::workspace_root().join("validation/fakedec/clips");
    for path in util::files_under(&clips)? {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name != "README.md" {
            initrd.add(&format!("tests/videos/fake/{name}"), util::read(&path)?);
        }
    }
    // What stands for the models of speech where the image has them, for
    // the scripts that check speech which came with the system.
    initrd.add(&format!("tests/speech/{}", crate::modeltest::SPEECH_FILE), crate::modeltest::speech().to_vec());
    // The keys the agent asks language model services with, if the image is
    // to have any, and one that nobody made, for the tests.
    add_all(&mut initrd, &mut licensed, keys);
    o.keys.say();
    // The driver VM's Linux (`cargo automation linux`, or the first time
    // an image needs it) and its programs, unless its monitor is left out.
    let driver_vm = !o.skip.iter().any(|s| s == "driver-virtual-machine");
    if driver_vm {
        linux::build_once()?;
    }
    let guest = if driver_vm { linux::guest()? } else { None };
    match guest {
        Some(guest) => {
            initrd.add("linux/kernel", guest.kernel);
            initrd.add("linux/initramfs.cpio", guest.initramfs);
            // The GPU VM's, which the device manager starts on the same
            // kernel when the compute service asks for it.
            if let Some(gpu) = guest.gpu_initramfs {
                initrd.add("linux/gpu/initramfs.cpio", gpu);
            }
            add_all(&mut initrd, &mut licensed, guest.licences);
            let mut programs = notices::Group::new(architecture::current().guest_target, &guest.packages);
            programs.dir = Some(util::workspace_root().join("implementation").join("guests").join("linux"));
            groups.push(programs);
        }
        None => util::status(
            "Note",
            "no driver VM in the image: nothing but the disks and sound is driven \
             (`cargo automation linux` builds its Linux)",
        ),
    }
    // The texts of the crates of every program above (Veda's own aside),
    // then the list of what /system/licences has, which Settings shows,
    // with Veda's licence and the fonts'.
    let crates = notices::crates(&groups)?;
    add_all(&mut initrd, &mut licensed, notices::crate_files(&crates)?);
    // Every program of the image has Rust's core and alloc (the kernel's
    // too), every C program and every program on the standard library musl
    // and GCC's runtime, the driver VM's programs as well: their texts come
    // from the toolchain's build.
    let mut needed = vec!["rust"];
    if !on_std.is_empty() || groups.iter().any(|g| g.target == architecture::current().guest_target) {
        needed.extend(["musl", "gcc"]);
    }
    if let Some(missing) = needed.iter().find(|part| !licensed.contains(**part)) {
        return Err(format!(
            "the image has {missing} without its licence texts: `cargo automation toolchain` gathers them"
        ));
    }
    initrd.add("licences/README", notices::readme(&licensed, &crates, crate::web::built())?.into_bytes());
    initrd.add("etc/version", format!("Veda {}\n", env!("CARGO_PKG_VERSION")).into_bytes());
    // The licence, which Settings' About page refers to.
    initrd.add("LICENSE.txt", util::read(&util::workspace_root().join("LICENSE"))?);
    // The fonts, with their licence (implementation/ports/fonts/X ->
    // /system/fonts/X); README files are documentation.
    let fonts = ports::dir().join("fonts");
    for path in util::files_under(&fonts)? {
        if path.file_name().is_some_and(|n| n != "README.md") {
            let rel = path.strip_prefix(&fonts).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            initrd.add(&format!("fonts/{rel}"), util::read(&path)?);
        }
    }
    // The generated media, at their relative paths: made (where their
    // generators changed) and read while no other build makes them.
    {
        let _media = if o.generate {
            let lock = util::Lock::exclusive(&media_lock(), "the generated media")?;
            generate_media()?;
            lock
        } else {
            util::Lock::shared(&media_lock(), "the generated media")?
        };
        for (rel, path) in media_files()? {
            initrd.add(&rel, util::read(&path)?);
        }
    }
    // The applications' manifests, which the start menu lists
    // (implementation/applications/<name>/<name>.app ->
    // /system/apps/<name>.app).
    let applications = util::workspace_root().join("implementation").join("applications");
    let entries = std::fs::read_dir(&applications).map_err(|e| format!("reading {}: {e}", applications.display()))?;
    // Not one whose program the image has not (left out, or not built).
    let built: Vec<String> = artifacts.programs.iter().map(|(p, _)| format!("/system/bin/{}", p.binary)).collect();
    for app in entries.flatten() {
        let name = format!("{}.app", app.file_name().to_string_lossy());
        let manifest = app.path().join(&name);
        if !manifest.is_file() {
            continue;
        }
        let text = util::read_to_string(&manifest)?;
        let exe = text.lines().find_map(|l| l.strip_prefix("exe=")).map(str::trim);
        if exe.is_some_and(|e| e.starts_with("/system/bin/") && !built.iter().any(|b| b == e)) {
            continue;
        }
        initrd.add(&format!("apps/{name}"), text.into_bytes());
    }
    // The loader last, with the kernel in it: it starts the image that names
    // the same build, and no other. Only its own copy, below, is not in
    // that name.
    let kernel = shipped(&artifacts.kernel, None)?;
    let build = build_name(&kernel, &initrd);
    initrd.add("etc/build", build.clone().into_bytes());
    let bootloader = components::build_loader(o.profile, &kernel, &build)?;
    // What an installation knows a loader of Veda's by, where the firmware
    // looks for one by itself: a loader without it would not be replaced
    // by the next installation, and the installer refuses to install one.
    let mark = bootorder::MARK.as_bytes();
    if !bootloader.windows(mark.len()).any(|part| part == mark) {
        return Err("the loader does not say that it is Veda's (bootorder::MARK)".into());
    }
    // Nothing that is given to others says who built it, or where.
    leaks::check(initrd.files().chain([("the loader", bootloader.as_slice())]))?;
    // What the installer writes to a disk beside the image itself.
    if built.iter().any(|b| b == "/system/bin/installer") {
        initrd.add("installer/loader.efi", bootloader.clone());
    }
    Ok(System { bootloader, initrd: initrd.build() })
}

/// What names the build of `kernel` and of the files in `initrd`: a digest
/// of them all, the same for the same system whenever it is built.
fn build_name(kernel: &[u8], initrd: &initrd::builder::Builder) -> String {
    let mut hash = Sha256::new();
    for part in std::iter::once(kernel).chain(initrd.files().flat_map(|(path, data)| [path.as_bytes(), data])) {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    util::hex(&hash.finalize())
}

/// Adds `files` to `initrd`, noting in `licensed` the parts whose licence
/// texts are among them (`licences/<part>/...`).
fn add_all(initrd: &mut initrd::builder::Builder, licensed: &mut BTreeSet<String>, files: Vec<(String, Vec<u8>)>) {
    for (path, data) in files {
        if let Some((part, _)) = path.strip_prefix("licences/").and_then(|rest| rest.split_once('/')) {
            licensed.insert(part.to_string());
        }
        initrd.add(&path, data);
    }
}

/// The executable at `path` as the system ships it, checked: of `kind`, if
/// given (a Veda program has `runtime`'s note, a POSIX program none; a Veda
/// program is position-independent, as `build` links it, for its loader to
/// place at a random address), and without its symbols and section headers
/// (`elf::strip`), which the build's own copy keeps for debugging.
fn shipped(path: &Path, kind: Option<elf::Kind>) -> Result<Vec<u8>> {
    let mut file = util::read(path)?;
    let invalid = |e: elf::ElfError| format!("{}: {e}", path.display());
    let executable = elf::Elf::parse_for(&file, architecture::current().machine).map_err(invalid)?;
    let found = executable.kind();
    match kind {
        Some(elf::Kind::Veda) if found != elf::Kind::Veda => {
            return Err(format!("{}: not a Veda program (it lacks the note `runtime` gives one)", path.display()));
        }
        Some(elf::Kind::Veda) if !executable.is_position_independent() => {
            return Err(format!("{}: a Veda program at a fixed address (not position-independent)", path.display()));
        }
        Some(elf::Kind::Posix) if found != elf::Kind::Posix => {
            return Err(format!(
                "{}: a program on the standard library, but marked as a Veda program (by `runtime`'s note)",
                path.display()
            ));
        }
        _ => {}
    }
    let len = elf::strip(&mut file, architecture::current().machine).map_err(invalid)?;
    file.truncate(len);
    Ok(file)
}

/// The screen of the GUI scripts, of the shots and of the image `build`
/// writes: the scripts' clicks and the README's pictures are laid out for
/// it.
pub const SCRIPTED_SCREEN: (u32, u32) = (1280, 800);

/// The screen of `run`'s window, and of the live system, which takes a
/// PC's largest mode up to it.
pub const LARGE_SCREEN: (u32, u32) = (1920, 1080);

/// The screen resolution a boot asks for: `--resolution`, else the live
/// system's or the scripts' (`run` asks for [`LARGE_SCREEN`] itself).
/// QEMU's display has it for its own size (`qemu::VmConfig::screen`).
pub fn screen(o: &Options, live: bool) -> (u32, u32) {
    o.resolution.unwrap_or(if live { LARGE_SCREEN } else { SCRIPTED_SCREEN })
}

/// How long the live system's boot menu waits for a key (seconds) before
/// the system starts by itself.
const MENU_SECONDS: u32 = 10;

/// The boot configuration of `o` (screen resolution, boot menu and kernel
/// command line), for the disk image or for the live system, which alone
/// has a menu: a disk's system is installed. The loader takes a command
/// line of [`bootinfo::CMDLINE_MAX`] bytes at most: a longer one is an
/// error, not one cut short.
pub fn boot_config(o: &Options, live: bool) -> Result<String> {
    let tz = if live { None } else { util::host_utc_offset() };
    let cmdline = cmdline(&o.cmdline, live, tz.as_deref())?;
    let (w, h) = screen(o, live);
    let menu = if live { format!("menu={MENU_SECONDS}\n") } else { String::new() };
    Ok(format!("# Veda boot configuration (read by the UEFI loader)\nresolution={w}x{h}\n{menu}cmdline={cmdline}\n"))
}

/// The room the live system's command line leaves for what the loader
/// adds to it where the person chooses to install: `install`, and the
/// screen's resolution for the installed system.
const INSTALL_WORDS: usize = " install install.resolution=99999x99999".len();

/// The kernel command line of `given`: on the live system with `live`
/// first; elsewhere with the host's time zone `tz`, unless it gives one.
fn cmdline(given: &str, live: bool, tz: Option<&str>) -> Result<String> {
    let mut words: Vec<String> = given.split_whitespace().map(String::from).collect();
    if live {
        // The live system runs from memory and leaves the PC's disks alone.
        // A PC's clock keeps local time under Windows, so it shows no time
        // zone.
        words.insert(0, "live".into());
    } else if let Some(tz) = tz
        && !words.iter().any(|a| a.starts_with("tz="))
    {
        // The machine's clock keeps UTC; local time is the host's, unless the
        // command line says otherwise.
        words.push(format!("tz={tz}"));
    }
    let cmdline = words.join(" ");
    if cmdline.len() > bootinfo::CMDLINE_MAX {
        return Err(format!(
            "the kernel command line is {} bytes, more than the {} the loader takes (bootinfo::CMDLINE_MAX): {cmdline}",
            cmdline.len(),
            bootinfo::CMDLINE_MAX
        ));
    }
    if live && cmdline.len() > bootinfo::CMDLINE_MAX - INSTALL_WORDS {
        return Err(format!(
            "the live system's kernel command line is {} bytes, which leaves the loader no room for the {} \
             it adds to install Veda: {cmdline}",
            cmdline.len(),
            INSTALL_WORDS
        ));
    }
    Ok(cmdline)
}

/// The boot partition's files for `system` with `boot_cfg`.
fn esp_contents<'a>(system: &'a System, boot_cfg: &'a str) -> image::EspContents<'a> {
    image::EspContents { bootloader: &system.bootloader, initrd: &system.initrd, boot_cfg }
}

/// Writes the disk image of `system` with the boot configuration of `o`
/// to `path`; returns its size.
pub fn write_image(o: &Options, system: &System, path: &Path) -> Result<u64> {
    let _guard = o.keys.guard();
    let boot_cfg = boot_config(o, false)?;
    if let Some(dir) = path.parent() {
        util::create_dir_all(dir)?;
    }
    util::status("Imaging", path.display());
    image::write_disk_image(path, &esp_contents(system, &boot_cfg))
}

/// Writes the live system's ISO image of `system` to `path` (see
/// `image::iso9660`); returns its size.
pub fn write_iso(o: &Options, system: &System, path: &Path) -> Result<u64> {
    let _guard = o.keys.guard();
    let boot_cfg = boot_config(o, true)?;
    if let Some(dir) = path.parent() {
        util::create_dir_all(dir)?;
    }
    util::status("Imaging", path.display());
    image::write_iso_image(path, &esp_contents(system, &boot_cfg))
}

/// Where `build` writes the disk image.
pub fn disk_image() -> PathBuf {
    util::out_dir().join("veda.img")
}

/// Where `iso` writes the live system's ISO image unless told otherwise.
pub fn iso_image() -> PathBuf {
    util::out_dir().join("veda.iso")
}

/// The stick `run --live` and the scripts boot the live system from: an
/// image of their own, which `live writable` lets the guest write its logs
/// into, so that `iso`'s stays as it was written.
pub fn live_stick() -> PathBuf {
    util::out_dir().join("stick.iso")
}

/// Where `scripts` and `test` keep the system they built, for the scripts'
/// runs (`--prebuilt`): its parts, and a disk image the scripts' overlays
/// are of.
pub fn system_dir() -> PathBuf {
    util::out_dir().join("system")
}

/// The parts of a system, as `save` keeps them.
const SYSTEM_PARTS: [&str; 2] = ["bootloader.efi", "initrd.img"];

/// The disk image a saved system keeps beside its parts.
pub const SAVED_IMAGE: &str = "veda.img";

/// Keeps `system` in `dir`, for the scripts' runs: its parts, and its disk
/// image with the boot configuration of `o`.
pub fn save(o: &Options, system: &System, dir: &Path) -> Result {
    let _guard = o.keys.guard();
    util::create_dir_all(dir)?;
    for (name, data) in SYSTEM_PARTS.iter().zip([&system.bootloader, &system.initrd]) {
        util::write_atomically(&dir.join(name), data)?;
    }
    write_image(o, system, &dir.join(SAVED_IMAGE)).map(drop)
}

/// The system `save` kept in `dir`.
pub fn load(dir: &Path) -> Result<System> {
    let [bootloader, initrd] = SYSTEM_PARTS.map(|name| util::read(&dir.join(name)));
    Ok(System { bootloader: bootloader?, initrd: initrd? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_fits_the_loader() {
        assert_eq!(cmdline("run=settings", false, Some("+02:00")).unwrap(), "run=settings tz=+02:00");
        assert_eq!(cmdline("run=settings  tz=-05:00", false, Some("+02:00")).unwrap(), "run=settings tz=-05:00");
        assert_eq!(cmdline("run=settings", true, Some("+02:00")).unwrap(), "live run=settings");
        assert_eq!(cmdline("", false, None).unwrap(), "");
        // The loader takes 256 bytes: up to that, and no more.
        let at_most = format!("a={}", "x".repeat(bootinfo::CMDLINE_MAX - 2));
        assert_eq!(cmdline(&at_most, false, None).unwrap().len(), bootinfo::CMDLINE_MAX);
        let error = cmdline(&format!("{at_most} b"), false, None).unwrap_err();
        assert!(error.contains("258 bytes, more than the 256"), "{error}");
        // The time zone the build adds counts too.
        assert!(cmdline(&at_most, false, Some("+01:00")).is_err());
        // The live system's leaves room for what the loader adds to install.
        let room = bootinfo::CMDLINE_MAX - INSTALL_WORDS - "live ".len();
        assert_eq!(cmdline(&"x".repeat(room), true, None).unwrap().len(), bootinfo::CMDLINE_MAX - INSTALL_WORDS);
        let error = cmdline(&"x".repeat(room + 1), true, None).unwrap_err();
        assert!(error.contains("no room"), "{error}");
    }

    #[test]
    fn a_build_is_named_by_everything_in_it() {
        let name = |kernel: &[u8], files: &[(&str, &[u8])]| {
            let mut initrd = initrd::builder::Builder::new();
            for (path, data) in files {
                initrd.add(path, data.to_vec());
            }
            build_name(kernel, &initrd)
        };
        let this = name(b"kernel", &[("bin/init", b"init"), ("etc/version", b"1")]);
        assert_eq!(this, name(b"kernel", &[("etc/version", b"1"), ("bin/init", b"init")]));
        for other in [
            name(b"kernel2", &[("bin/init", b"init"), ("etc/version", b"1")]),
            name(b"kernel", &[("bin/init", b"init2"), ("etc/version", b"1")]),
            name(b"kernel", &[("bin/init2", b"init"), ("etc/version", b"1")]),
            name(b"kernel", &[("bin/init", b"init")]),
            name(b"kernelbin/init", &[("bin/init", b"init"), ("etc/version", b"1")]),
        ] {
            assert_ne!(this, other);
        }
    }

    #[test]
    fn only_the_live_system_has_a_boot_menu() {
        let o = crate::cli::parse_options(&[]).unwrap();
        assert!(boot_config(&o, true).unwrap().contains("\nmenu=10\n"));
        assert!(!boot_config(&o, false).unwrap().contains("menu="));
    }
}
