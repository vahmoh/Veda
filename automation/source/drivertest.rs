// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A stand-in for NVIDIA's installer, for the scripts that check the
//! compute service on a machine with no card of NVIDIA's and without
//! NVIDIA's files (`verification/ui/gpu.vts`; documentation/NVIDIA.md).
//!
//! It is laid out as NVIDIA's is, so that the service reads it as it reads
//! the real one: makeself's script with its variables in its first lines
//! and the line its archive starts on, then a zstd stream that holds a tar
//! archive. The stream stores the archive as it is (zstd's raw blocks),
//! which any reader of zstd takes; the tar archive is plain `ustar`.
//!
//! What it carries stands for what the service keeps of the real one, and
//! for some of what it does not:
//!
//! - `firmware/gsp_ga10x.bin` and `ucodes_ga10x.bin`, a card's firmware by
//!   name only, and `gsp_tu10x.bin` for a family the test machine is not
//!   told it has;
//! - `libcuda.so.RELEASE` and `libnvidia-ml.so.RELEASE`: shared libraries
//!   with nothing in them but the names libraries have (`libcuda.so.1`),
//!   linked by the driver VM's C compiler, the second needing the first;
//! - `nvidia-smi`: the test program `gpujob` (`verification/linux`), which
//!   says what a program in the GPU VM finds;
//! - `LICENSE` and `nvidia.icd`, and a library, a directory and a link
//!   that are not kept.
//!
//! The host's web server serves it at [`PATH`]; a script's `{driver}`
//! is the compute service's options that name it ([`options`]): its
//! address, its size and its SHA-256, as the service is told of a file
//! that is not NVIDIA's own.

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use crate::compatibility;
use crate::ports::Port;
use crate::util::{self, Recipe, Result};

/// Where the host's web server has the stand-in.
pub const PATH: &str = "/nvidia/driver.run";

/// A tar block.
const BLOCK: usize = 512;

/// The stand-in: its bytes and their SHA-256, in hexadecimal.
pub struct StandIn {
    pub bytes: Vec<u8>,
    pub sha256: String,
}

/// The stand-in, made once; or why it cannot be made (the Linux test
/// programs are not built: `cargo automation linux` builds their
/// toolchain).
pub fn installer() -> &'static std::result::Result<StandIn, String> {
    static MADE: OnceLock<std::result::Result<StandIn, String>> = OnceLock::new();
    MADE.get_or_init(make)
}

/// The compute service's options that have it fetch the stand-in from the
/// host's web server at `address` (`host:port`) in NVIDIA's installer's
/// place.
pub fn options(address: &str) -> Result<String> {
    let stand_in = installer().as_ref().map_err(|e| format!("the stand-in for NVIDIA's installer: {e}"))?;
    Ok(format!(
        "compute.installer=http://{address}{PATH} compute.size={} compute.sha256={}",
        stand_in.bytes.len(),
        stand_in.sha256
    ))
}

/// A shared library with nothing in it but its name `soname`, which needs
/// the libraries `needs` (files in `out`), linked by `gcc` into `out`.
fn library(gcc: &Path, out: &Path, file: &str, soname: &str, needs: &[&str]) -> Result<Vec<u8>> {
    let source = out.join("nothing.c");
    if !source.exists() {
        util::write(&source, b"int veda_stand_in(void) { return 0; }\n")?;
    }
    let library = out.join(file);
    let mut cc = Command::new(gcc);
    cc.current_dir(out).args(["-shared", "-nostdlib", "-fPIC", "-s", "-o", file]);
    cc.arg(format!("-Wl,-soname,{soname}")).arg("nothing.c");
    cc.args(["-L", "."]).args(needs.iter().map(|needed| format!("-l:{needed}")));
    let recipe = Recipe::of(&library, &cc, &[&source, gcc]);
    if !recipe.fresh() {
        util::run(&mut cc)?;
        recipe.record()?;
    }
    util::read(&library)
}

/// Bytes that are no text and do not repeat soon: what stands for
/// firmware.
fn noise(length: usize, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2_654_435_761).max(1);
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as u8
        })
        .collect()
}

/// A `ustar` header: an entry's name, its kind (`0` a file, `5` a
/// directory, `2` a symbolic link), its mode, the size of what follows and
/// what a link points to.
fn header(name: &str, kind: u8, mode: u32, size: usize, target: &str) -> Result<[u8; BLOCK]> {
    let mut block = [0u8; BLOCK];
    let mut put = |at: usize, room: usize, bytes: &[u8]| {
        if bytes.len() > room {
            return Err(format!("{name}: too long for a tar header"));
        }
        block[at..at + bytes.len()].copy_from_slice(bytes);
        Ok(())
    };
    put(0, 100, name.as_bytes())?;
    put(100, 8, format!("{mode:07o}\0").as_bytes())?;
    put(108, 8, b"0000000\0")?;
    put(116, 8, b"0000000\0")?;
    put(124, 12, format!("{size:011o}\0").as_bytes())?;
    put(136, 12, b"00000000000\0")?;
    put(148, 8, b"        ")?;
    put(156, 1, &[kind])?;
    put(157, 100, target.as_bytes())?;
    put(257, 8, b"ustar\x0000")?;
    put(265, 32, b"root")?;
    put(297, 32, b"root")?;
    let sum: u32 = block.iter().map(|&byte| u32::from(byte)).sum();
    block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    Ok(block)
}

/// A tar archive of `entries` (name, kind, mode, bytes, link target), ended
/// as tar ends one.
fn tar(entries: &[(&str, u8, u32, &[u8], &str)]) -> Result<Vec<u8>> {
    let mut archive = Vec::new();
    for (name, kind, mode, bytes, target) in entries {
        archive.extend_from_slice(&header(name, *kind, *mode, bytes.len(), target)?);
        archive.extend_from_slice(bytes);
        archive.resize(archive.len().next_multiple_of(BLOCK), 0);
    }
    archive.resize(archive.len() + 2 * BLOCK, 0);
    archive.resize(archive.len().next_multiple_of(20 * BLOCK), 0);
    Ok(archive)
}

/// `data` as a zstd frame that stores it as it is (RFC 8878): the magic
/// number, a header that says no checksum, no dictionary and no content
/// size, with a window of 128 KiB, and raw blocks of the largest size a
/// block may have, the last one marked as the last.
fn frame(data: &[u8]) -> Vec<u8> {
    let mut frame = vec![0x28, 0xB5, 0x2F, 0xFD, 0x00, 0x38];
    let mut blocks = data.chunks(128 * 1024).peekable();
    if blocks.peek().is_none() {
        frame.extend_from_slice(&[1, 0, 0]);
    }
    while let Some(block) = blocks.next() {
        // Three bytes, little-endian: whether the block is the last, its
        // kind in two bits (0, raw) and its size in twenty-one.
        let block_header = ((block.len() as u32) << 3) | u32::from(blocks.peek().is_none());
        frame.extend_from_slice(&block_header.to_le_bytes()[..3]);
        frame.extend_from_slice(block);
    }
    frame
}

/// The script at the head of an installer of release `version` whose
/// archive follows it: makeself's first lines as NVIDIA's installer has
/// them, with the number of the line the archive starts on.
fn script(version: &str) -> Vec<u8> {
    let rest = format!(
        "skip_decompress=842\n\
         size_decompress=173\n\
         label=\"NVIDIA Accelerated Graphics Driver for Linux-x86_64 {version}\"\n\
         version_string={version}\n\
         pkg_version=1\n\
         script=./nvidia-installer\n\
         targetdir=NVIDIA-Linux-x86_64-{version}-no-compat32\n\
         scriptargs=\"\"\n\
         # A stand-in for NVIDIA's installer, for Veda's tests: nothing of it is NVIDIA's.\n\
         echo \"This is a stand-in for NVIDIA's installer, for Veda's tests.\"\n\
         exit 1\n"
    );
    // The script's first two lines, and those of `rest`, come before the
    // archive.
    let line = 3 + rest.bytes().filter(|&byte| byte == b'\n').count();
    format!("#! /bin/sh\nskip={line}\n{rest}").into_bytes()
}

fn make() -> std::result::Result<StandIn, String> {
    let Some(gcc) = compatibility::musl_compiler() else {
        return Err("the driver VM's toolchain is not built (`cargo automation linux`)".into());
    };
    let version = Port::named("nvidia-modules")?.version;
    let out = util::target_dir().join("driver-stand-in").join(crate::architecture::current().name);
    util::create_dir_all(&out)?;
    let cuda = format!("libcuda.so.{version}");
    let management = format!("libnvidia-ml.so.{version}");
    let libcuda = library(&gcc, &out, &cuda, "libcuda.so.1", &[])?;
    let libnvidia_ml = library(&gcc, &out, &management, "libnvidia-ml.so.1", &[&cuda])?;
    let libgl = library(&gcc, &out, &format!("libGLX_nvidia.so.{version}"), "libGLX_nvidia.so.0", &[])?;
    let job = compatibility::gpujob()?;
    let (firmware, small) = (noise(300 * 1024, 1), noise(40 * 1024, 2));
    let archive = tar(&[
        ("./", b'5', 0o755, b"", ""),
        (
            "./LICENSE",
            b'0',
            0o644,
            b"A stand-in for NVIDIA's licence, for Veda's tests: nothing here is NVIDIA's.\n",
            "",
        ),
        ("./firmware/", b'5', 0o755, b"", ""),
        ("./firmware/gsp_ga10x.bin", b'0', 0o644, &firmware, ""),
        ("./firmware/ucodes_ga10x.bin", b'0', 0o644, &small, ""),
        ("./firmware/gsp_tu10x.bin", b'0', 0o644, &small, ""),
        (&format!("./{cuda}"), b'0', 0o755, &libcuda, ""),
        (&format!("./{management}"), b'0', 0o755, &libnvidia_ml, ""),
        (&format!("./libGLX_nvidia.so.{version}"), b'0', 0o755, &libgl, ""),
        ("./libGLX_indirect.so.0", b'2', 0o777, b"", &format!("libGLX_nvidia.so.{version}")),
        ("./nvidia-smi", b'0', 0o755, &job, ""),
        ("./nvidia.icd", b'0', 0o644, b"libnvidia-opencl.so.1\n", ""),
        ("./kernel-open/", b'5', 0o755, b"", ""),
        ("./kernel-open/Makefile", b'0', 0o644, b"# Not kept.\n", ""),
    ])?;
    let bytes = [script(&version), frame(&archive)].concat();
    let sha256 = util::hex(&Sha256::digest(&bytes));
    Ok(StandIn { bytes, sha256 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the driver VM's toolchain is built, the stand-in is made and
    /// read as the compute service reads NVIDIA's installer.
    #[test]
    fn the_installer_s_reader_takes_the_stand_in() {
        let Ok(stand_in) = installer() else { return };
        let mut seen = Vec::new();
        let opened = nvidia::installer::Installer::open(stand_in.bytes.as_slice());
        let installer = opened.unwrap_or_else(|e| panic!("the stand-in does not open: {e}"));
        assert_eq!(installer.header().version, nvidia::release::RELEASE.version);
        let unpacked = installer.unpack(|mut entry| {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut bytes)?;
            seen.push((entry.path().to_string(), bytes));
            Ok(())
        });
        let summary = unpacked.unwrap_or_else(|e| panic!("the stand-in does not unpack: {e}"));
        assert_eq!((summary.files, summary.symbolic_links), (10, 1));
        let file = |path: &str| seen.iter().find(|(p, _)| p == path).map(|(_, bytes)| bytes.as_slice());
        assert_eq!(file("firmware/gsp_ga10x.bin").map(<[u8]>::len), Some(300 * 1024));
        assert_eq!(file("nvidia.icd"), Some(&b"libnvidia-opencl.so.1\n"[..]));
        let library = format!("libcuda.so.{}", nvidia::release::RELEASE.version);
        assert!(file(&library).is_some_and(|bytes| bytes.starts_with(b"\x7fELF")));
        assert!(file("nvidia-smi").is_some_and(|bytes| bytes.starts_with(b"\x7fELF")));
        assert_eq!(stand_in.sha256, util::hex(&Sha256::digest(&stand_in.bytes)));
    }

    #[test]
    fn the_script_names_the_line_the_archive_starts_on() {
        let script = script("1.2.3");
        let text = String::from_utf8_lossy(&script);
        let skip: usize = text.lines().nth(1).and_then(|l| l.strip_prefix("skip=")?.parse().ok()).unwrap_or(0);
        // The archive follows the script's last line feed: line `skip`.
        assert_eq!(skip, text.lines().count() + 1);
        assert!(text.contains("version_string=1.2.3\n") && script.ends_with(b"\n"));
    }

    #[test]
    fn a_frame_stores_its_data_in_raw_blocks() {
        assert_eq!(frame(b""), [0x28, 0xB5, 0x2F, 0xFD, 0x00, 0x38, 1, 0, 0]);
        assert_eq!(frame(b"ab"), [0x28, 0xB5, 0x2F, 0xFD, 0x00, 0x38, 0x11, 0, 0, b'a', b'b']);
        let large = frame(&vec![7; 128 * 1024 + 1]);
        // Two blocks: a full one that is not the last, and one byte.
        assert_eq!(large.len(), 6 + 3 + 128 * 1024 + 3 + 1);
        assert_eq!(large[6..9], [0x00, 0x00, 0x10]);
        assert_eq!(large[9 + 128 * 1024..12 + 128 * 1024], [0x09, 0, 0]);
    }

    #[test]
    fn a_tar_header_sums_to_what_it_says() {
        let block = header("./LICENSE", b'0', 0o644, 77, "").unwrap();
        let said = u32::from_str_radix(std::str::from_utf8(&block[148..154]).unwrap(), 8).unwrap();
        let mut blank = block;
        blank[148..156].fill(b' ');
        assert_eq!(said, blank.iter().map(|&b| u32::from(b)).sum::<u32>());
        assert_eq!(&block[124..135], b"00000000115");
        assert_eq!(&block[257..265], b"ustar\x0000");
        assert!(header(&"x".repeat(101), b'0', 0o644, 0, "").is_err());
        let archive = tar(&[("./a", b'0', 0o644, b"abc", "")]).unwrap();
        assert_eq!(archive.len(), 20 * BLOCK);
        assert_eq!(&archive[BLOCK..BLOCK + 3], b"abc");
    }
}
