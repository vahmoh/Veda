// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo automation nvidia FILE`: what Veda makes of NVIDIA's installer,
//! worked out on the host. FILE is the installer as NVIDIA publishes it
//! (`nvidia::release::RELEASE` says where), fetched by a person who agreed
//! to NVIDIA's licence. Nothing of it is run and nothing is written: it is
//! read by the code the compute service reads it with as it arrives, and
//! what that code would do with it is printed:
//!
//! - whether its size and SHA-256 are those Veda fetches by;
//! - what its script says, and what its archive holds;
//! - which files are kept (`compute::keep`), for which cards, and how much
//!   room they take;
//! - the names each kept library is loaded by in the GPU VM, and what the
//!   kept libraries and programs need that neither NVIDIA's files nor the
//!   GPU VM's image has (`guest_compute::links`);
//! - the libraries the kept ones name in their text, which they load when
//!   a program asks for what those are for, and which are not kept
//!   ([`LEFT_OUT`] says why, one by one);
//! - what else is not kept.
//!
//! It is the check to run when Veda moves to a later release of the driver
//! (documentation/NVIDIA.md). The command fails where the service would
//! refuse the file or keep less of it than its list names, where a kept
//! file needs a library that is nowhere, and where a kept library names
//! one of the installer's that Veda neither keeps nor leaves out knowingly:
//! a new part of CUDA is found when the release is taken up, not by the
//! program that first needs it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use compute::{keep, sizing};
use guest_compute::links::{self, Dynamic};
use nvidia::chip::Firmware;
use nvidia::installer::{self, Installer};
use nvidia::release::RELEASE;
use sha2::{Digest, Sha256};

use crate::linux;
use crate::util::{self, Result};

const USAGE: &str = "usage: cargo automation nvidia FILE [--all]";

/// The most bytes of one kept file that are held to read what it says of
/// itself: more than any library of NVIDIA's has.
const LARGEST: u64 = 1 << 30;

/// Libraries of the installer that the kept ones name and that are not
/// kept, by their names up to `.so`, each with what it is for and why the
/// GPU VM does without. A kept library loads such a one only when a
/// program asks for what it serves, and goes on without it otherwise.
const LEFT_OUT: [(&str, &str); 9] = [
    ("libEGL", "sharing a picture with OpenGL: nothing draws in the GPU VM"),
    ("libEGL_nvidia", "sharing a picture with OpenGL: nothing draws in the GPU VM"),
    ("libGL", "sharing a picture with OpenGL: nothing draws in the GPU VM"),
    ("libGLX_nvidia", "sharing a picture with OpenGL: nothing draws in the GPU VM"),
    ("libnvidia-vksc-core", "Vulkan, which nothing in the GPU VM draws with"),
    ("libnvidia-cfg", "which screens a card drives: the GPU VM has none"),
    ("libnvidia-pkcs11", "the encryption of confidential computing, in data centres: it needs OpenSSL"),
    ("libnvidia-pkcs11-openssl3", "the encryption of confidential computing, in data centres: it needs OpenSSL"),
    ("libnvoptix", "ray tracing (OptiX), which draws pictures, with 180 MiB of its own"),
];

/// A file as it is read, with the SHA-256 and the count of what was read.
struct Hashed<R> {
    file: R,
    hash: Sha256,
    bytes: u64,
}

impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.file.read(buf)?;
        self.hash.update(buf.get(..count).unwrap_or_default());
        self.bytes += count as u64;
        Ok(count)
    }
}

/// A file of the installer that the service keeps.
struct Kept {
    /// Its path in the installer.
    path: String,
    /// Where in the store.
    place: String,
    size: u64,
    /// What it says of itself, if it is a program or a library.
    dynamic: Option<Dynamic>,
    /// The libraries it names in its text ([`named`]).
    names: BTreeSet<String>,
}

/// What was read out of an installer.
#[derive(Default)]
struct Contents {
    kept: Vec<Kept>,
    /// A place two files of the installer would be kept at.
    twice: Option<String>,
    /// The files not kept: at the installer's top by name, the others
    /// counted by the directory at the top they are under.
    top: Vec<(String, u64)>,
    under: BTreeMap<String, (u64, u64)>,
}

/// `bytes` as a person reads a size.
fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
    }
}

/// A library's name up to `.so` (`libcuda` for `libcuda.so.620.73.04`);
/// `None` for a name that is no library's.
fn stem(name: &str) -> Option<&str> {
    let stem = &name[..name.find(".so")?];
    (stem.len() > 3 && stem.starts_with("lib")).then_some(stem)
}

/// The libraries `bytes` names in its text, each by its name up to `.so`:
/// wherever `libNAME.so` is written and no letter follows. A library loads
/// another by such a name when a program asks it for what the other does,
/// so this is what it may load beside what it says it needs; a name in a
/// message or in a list of names it knows is found too.
fn named(bytes: &[u8]) -> BTreeSet<String> {
    let part = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'-');
    let mut names = BTreeSet::new();
    let mut at = 0;
    while let Some(found) = bytes.get(at..).and_then(|rest| rest.windows(3).position(|w| w == b".so")) {
        let end = at + found;
        at = end + 3;
        if bytes.get(at).is_some_and(|&next| part(next)) {
            continue;
        }
        let start = bytes[..end].iter().rposition(|&byte| !part(byte)).map_or(0, |before| before + 1);
        let Ok(name) = core::str::from_utf8(&bytes[start..end]) else { continue };
        if name.len() > 3 && name.starts_with("lib") {
            names.insert(name.to_string());
        }
    }
    names
}

/// `names` on lines of some ninety columns, each after `indent`.
fn wrapped(names: &[String], indent: &str) -> String {
    let mut lines = vec![String::new()];
    for name in names {
        let line = lines.last_mut().unwrap_or_else(|| unreachable!("there is always a line"));
        if !line.is_empty() && line.len() + name.len() + 2 > 90 {
            lines.push(name.clone());
        } else {
            if !line.is_empty() {
                line.push_str(", ");
            }
            line.push_str(name);
        }
    }
    lines.iter().map(|line| format!("{indent}{line}")).collect::<Vec<_>>().join("\n")
}

/// Reads the archive of `installer` as the service does, for a computer
/// with cards of every family.
fn read<R: Read>(installer: Installer<R>) -> std::result::Result<(installer::Summary, Contents), installer::Error> {
    let mut contents = Contents::default();
    let summary = installer.unpack(|mut entry| {
        let path = entry.path().to_string();
        let Some(place) = keep::place(&path, &Firmware::ALL) else {
            match path.split_once('/') {
                None => contents.top.push((path, entry.size())),
                Some((directory, _)) => {
                    let (files, bytes) = contents.under.entry(directory.to_string()).or_default();
                    *files += 1;
                    *bytes += entry.size();
                }
            }
            return Ok(());
        };
        if contents.kept.iter().any(|kept| kept.place == place) {
            contents.twice.get_or_insert(place.clone());
        }
        // A program or a library says what it is loaded by and what it
        // needs; firmware and text say nothing.
        let code = [keep::LIBRARY, keep::PROGRAM].iter().any(|kind| place.starts_with(&format!("{kind}/")));
        let (dynamic, names) = if code && entry.size() <= LARGEST {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            (links::dynamic(bytes.as_slice()), named(&bytes))
        } else {
            (None, BTreeSet::new())
        };
        contents.kept.push(Kept { path, place, size: entry.size(), dynamic, names });
        Ok(())
    })?;
    Ok((summary, contents))
}

/// The libraries the GPU VM's image has for its programs, by name, as the
/// Linux build left them; `None` where it has not been built.
fn image_libraries() -> Option<Vec<String>> {
    let directory = linux::root().join("gpu").join("lib64");
    let names: Vec<String> =
        std::fs::read_dir(directory).ok()?.flatten().filter_map(|entry| entry.file_name().into_string().ok()).collect();
    (!names.is_empty()).then_some(names)
}

pub fn command(args: &[String]) -> Result {
    let mut file = None;
    let mut all = false;
    for arg in args {
        match arg.as_str() {
            "--all" => all = true,
            arg if file.is_none() && !arg.starts_with('-') => file = Some(Path::new(arg)),
            _ => return Err(USAGE.into()),
        }
    }
    let file = file.ok_or(USAGE)?;
    let opened = File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut hashed = Hashed { file: opened, hash: Sha256::new(), bytes: 0 };

    // What is wrong with the file, as the service would find it.
    let mut wrong: Vec<String> = Vec::new();
    let unpacked = Installer::open(&mut hashed).and_then(|installer| {
        let header = installer.header().clone();
        read(installer).map(|(summary, contents)| (header, summary, contents))
    });
    // The archive ends before the file does: the rest is read, as the
    // service reads it, and all of it is hashed.
    io::copy(&mut hashed, &mut io::sink()).map_err(|e| format!("{}: {e}", file.display()))?;
    let (bytes, sha256) = (hashed.bytes, hashed.hash.finalize());

    println!("{}", file.display());
    let published = |same: bool| if same { "as published" } else { "NOT what Veda fetches" };
    println!("  size      {bytes} bytes ({})", published(bytes == RELEASE.size));
    println!("  SHA-256   {} ({})", util::hex(&sha256), published(sha256[..] == RELEASE.sha256));
    if bytes != RELEASE.size || sha256[..] != RELEASE.sha256 {
        wrong.push(format!(
            "the file is not the one release {} is fetched as ({} bytes, SHA-256 {})",
            RELEASE.version,
            RELEASE.size,
            util::hex(&RELEASE.sha256)
        ));
    }
    let (header, summary, contents) = match unpacked {
        Ok(read) => read,
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    println!("  script    release {}: {}", header.version, header.label);
    println!("            unpacks into {}; its archive starts on line {}", header.target_directory, header.skip);
    println!(
        "  archive   {} files ({}), {} directories, {} symbolic links, {} hard links, {} others",
        summary.files,
        size(summary.bytes),
        summary.directories,
        summary.symbolic_links,
        summary.hard_links,
        summary.others
    );
    if header.version != RELEASE.version {
        wrong.push(format!("it is release {}, not {}", header.version, RELEASE.version));
    }
    if let Some(place) = &contents.twice {
        wrong.push(format!("it has {place} twice"));
    }

    // What is kept.
    let mut kept: Vec<&Kept> = contents.kept.iter().collect();
    kept.sort_by(|a, b| a.place.cmp(&b.place));
    let total: u64 = kept.iter().map(|k| k.size).sum();
    println!("\nKept, for a computer with cards of every family: {} files, {}", kept.len(), size(total));
    let width = kept.iter().map(|k| k.place.len()).max().unwrap_or(0);
    for k in &kept {
        println!("  {:width$}  {:>10}", k.place, size(k.size));
    }
    for family in Firmware::ALL {
        let of_family = |k: &&&Kept| keep::place(&k.path, &[family]).is_some();
        let bytes: u64 = kept.iter().filter(of_family).map(|k| k.size).sum();
        println!("  with only cards that take {}: {}", family.files()[0], size(bytes));
    }
    // The store is in memory, and the service fetches only where the
    // computer has the memory it reckons the store takes.
    let room = sizing::store(bytes);
    println!("  the service reckons with {} at the most (twice the installer's size)", size(room));
    if total > room {
        wrong.push(format!(
            "what is kept ({}) is more than the service reckons with ({}): `compute::sizing::store`",
            size(total),
            size(room)
        ));
    }
    if let Some(what) = keep::missing(kept.iter().map(|k| k.place.as_str()), &Firmware::ALL) {
        wrong.push(format!("the installer lacks {what}"));
    }

    // What the list names that the installer has not.
    let name_of =
        |k: &Kept, kind: &str| k.place.strip_prefix(kind).and_then(|n| n.strip_prefix('/')).map(str::to_string);
    let libraries: Vec<(String, &Kept)> = kept.iter().filter_map(|k| Some((name_of(k, keep::LIBRARY)?, *k))).collect();
    let programs: Vec<(String, &Kept)> = kept.iter().filter_map(|k| Some((name_of(k, keep::PROGRAM)?, *k))).collect();
    for library in keep::LIBRARIES {
        if !libraries.iter().any(|(name, _)| name.strip_prefix(library).is_some_and(|rest| rest.starts_with(".so"))) {
            wrong.push(format!("Veda's list names the library {library}, which the installer has not"));
        }
    }
    for program in keep::PROGRAMS {
        if !programs.iter().any(|(name, _)| name == program) {
            wrong.push(format!("Veda's list names the program {program}, which the installer has not"));
        }
    }

    // The names the libraries are loaded by.
    println!("\nLibraries, by the names the GPU VM makes for them:");
    let mut said: Vec<(String, Dynamic)> = Vec::new();
    for (name, k) in &libraries {
        let Some(dynamic) = &k.dynamic else {
            // The GPU VM makes names only for what says it is a library.
            println!("  {name}: no library");
            wrong.push(format!("{name} is kept as a library and is none"));
            continue;
        };
        println!("  {}", links::names(name, dynamic.soname.as_deref()).join(", "));
        said.push((name.clone(), dynamic.clone()));
    }
    for (name, k) in &programs {
        if k.dynamic.is_none() {
            println!("  {name}: a program that names no library it needs (a script, or one linked whole)");
        }
    }

    // What the kept files need, which has to be kept too or be the GPU
    // VM's own: programs are looked at with the libraries.
    let with_programs: Vec<(String, Dynamic)> = said
        .iter()
        .cloned()
        .chain(programs.iter().filter_map(|(name, k)| Some((name.clone(), k.dynamic.clone()?))))
        .collect();
    match image_libraries() {
        None => {
            println!("\nThe GPU VM's own libraries are not built (`cargo automation linux`): what NVIDIA's");
            println!("files need of them is not checked.");
        }
        Some(system) => {
            println!("\nWhat the kept files need of the GPU VM's own libraries:");
            let mut needs: BTreeMap<&str, usize> = BTreeMap::new();
            for (_, dynamic) in &with_programs {
                for needed in dynamic.needed.iter().filter(|needed| system.contains(needed)) {
                    *needs.entry(needed).or_default() += 1;
                }
            }
            for (needed, by) in &needs {
                println!("  {needed} ({by} of them)");
            }
            let lacking = links::unresolved(&with_programs, &system);
            if lacking.is_empty() {
                println!("  Nothing kept needs a library that is neither kept nor the GPU VM's own.");
            }
            for (by, needed) in &lacking {
                println!("  {needed}, needed by {by}, is neither kept nor the GPU VM's own");
                wrong.push(format!("{by} needs {needed}, which is neither kept nor in the GPU VM's image"));
            }
        }
    }

    // What the kept libraries name beside that: the installer's own that
    // are not kept, each for a reason, and what is no part of it.
    let ours: BTreeSet<&str> = libraries.iter().filter_map(|(name, _)| stem(name)).collect();
    let installers: BTreeSet<&str> = contents.top.iter().filter_map(|(name, _)| stem(name)).collect();
    let mut left: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut elsewhere: BTreeSet<&str> = BTreeSet::new();
    for (name, k) in libraries.iter().chain(&programs) {
        for named in k.names.iter().map(String::as_str).filter(|named| !ours.contains(named)) {
            if installers.contains(named) {
                left.entry(named).or_default().push(name);
            } else {
                elsewhere.insert(named);
            }
        }
    }
    println!("\nLibraries of the installer that the kept files name, and that are not kept:");
    for (library, by) in &left {
        match LEFT_OUT.iter().find(|(known, _)| known == library) {
            Some((_, why)) => println!("  {library}: {why}"),
            None => {
                println!("  {library}: NOT KNOWN (named by {})", by.join(", "));
                wrong.push(format!(
                    "{} names {library}, which the installer has and Veda neither keeps nor leaves out knowingly",
                    by.join(", ")
                ));
            }
        }
    }
    if left.is_empty() {
        println!("  none");
    }
    if all {
        println!("\nOther libraries the kept files name (the GPU VM's own, and what is no part of the installer):");
        println!("{}", wrapped(&elsewhere.iter().map(|name| name.to_string()).collect::<Vec<_>>(), "  "));
    }

    // What is not kept.
    let (count, bytes) = contents.under.values().fold((0, 0), |(c, b), (files, size)| (c + files, b + size));
    let top_bytes: u64 = contents.top.iter().map(|(_, size)| size).sum();
    println!(
        "\nNot kept: {} files at the installer's top ({}), and {count} in its directories ({})",
        contents.top.len(),
        size(top_bytes),
        size(bytes)
    );
    for (directory, (files, bytes)) in &contents.under {
        println!("  {directory}/: {files} files, {}", size(*bytes));
    }
    let mut top = contents.top.clone();
    top.sort();
    if all {
        for (name, bytes) in &top {
            println!("  {name}  {}", size(*bytes));
        }
    } else {
        let names: Vec<String> = top.into_iter().map(|(name, _)| name).collect();
        println!("{}", wrapped(&names, "  "));
    }

    if wrong.is_empty() {
        println!("\nThe compute service would take this file, and keep what its list names.");
        return Ok(());
    }
    Err(format!("{}:\n  {}", file.display(), wrong.join("\n  ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_written_as_a_person_reads_one() {
        assert_eq!(size(0), "0 bytes");
        assert_eq!(size(1023), "1023 bytes");
        assert_eq!(size(1536), "1.5 KiB");
        assert_eq!(size(3 * 1_048_576 / 2), "1.5 MiB");
    }

    #[test]
    fn names_are_wrapped_at_whole_names() {
        let names: Vec<String> = (0..40).map(|i| format!("libexample{i}.so.1")).collect();
        let text = wrapped(&names, "  ");
        assert!(text.lines().count() > 1);
        assert!(text.lines().all(|line| line.starts_with("  lib") && line.len() <= 94));
        assert_eq!(text.replace('\n', ",").replace(' ', "").split(',').filter(|n| !n.is_empty()).count(), names.len());
        assert_eq!(wrapped(&[], "  "), "  ");
    }

    #[test]
    fn a_library_s_text_names_the_libraries_it_loads() {
        let text = b"\0libnvidia-tileiras.so.1\0Can't load libnvidia-nvvm.so (%s)\0/usr/lib/libGL.so.1\0\
            libstdc++.so.6\0lib.so\0.so\0libfoo.sock\0libcuda.so\0glib.so\0libgcc_s.so.1\xfflibm.so";
        let names: Vec<String> = named(text).into_iter().collect();
        assert_eq!(
            names,
            ["libGL", "libcuda", "libgcc_s", "libm", "libnvidia-nvvm", "libnvidia-tileiras", "libstdc++"]
        );
        assert!(named(b"").is_empty() && named(b".so").is_empty() && named(b"lib.so.so.so").is_empty());
        assert_eq!(stem("libcuda.so.620.73.04"), Some("libcuda"));
        assert_eq!(stem("libOpenCL.so"), Some("libOpenCL"));
        assert_eq!((stem("nvidia-smi"), stem("nvidia_drv.so"), stem("lib.so")), (None, None, None));
    }

    /// What is left out knowingly is not also kept, and is said once.
    #[test]
    fn what_is_left_out_is_not_kept() {
        for (i, (library, why)) in LEFT_OUT.iter().enumerate() {
            let file = format!("{library}.so.1");
            assert_eq!(keep::place(&file, &Firmware::ALL), None, "{library}");
            assert!(!why.is_empty() && !LEFT_OUT[..i].iter().any(|(other, _)| other == library), "{library}");
        }
    }

    /// Where the driver VM's toolchain is built, the stand-in the scripts
    /// fetch is read as the command reads NVIDIA's own.
    #[test]
    fn the_stand_in_is_read_as_the_installer_is() {
        let Ok(stand_in) = crate::drivertest::installer() else { return };
        let opened = Installer::open(stand_in.bytes.as_slice()).unwrap_or_else(|e| panic!("it does not open: {e}"));
        let (summary, contents) = read(opened).unwrap_or_else(|e| panic!("it does not unpack: {e}"));
        assert_eq!(summary.files, 10);
        let places: Vec<&str> = contents.kept.iter().map(|k| k.place.as_str()).collect();
        assert!(places.contains(&"firmware/gsp_tu10x.bin") && places.contains(&"bin/nvidia-smi"));
        assert!(contents.twice.is_none());
        let library = format!("lib/libcuda.so.{}", RELEASE.version);
        let cuda = contents.kept.iter().find(|k| k.place == library).unwrap_or_else(|| panic!("CUDA's library"));
        assert_eq!(cuda.dynamic.as_ref().and_then(|d| d.soname.as_deref()), Some("libcuda.so.1"));
        // What draws is not kept, and is told of.
        assert!(contents.top.iter().any(|(name, _)| name.starts_with("libGLX_nvidia.so")));
        assert_eq!(contents.under.get("kernel-open").map(|(files, _)| *files), Some(1));
    }
}
