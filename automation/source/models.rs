// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The engines that run models: llama.cpp's server, for Veda and for the
//! GPU VM, which runs language models and the voice, and transcribe.cpp's
//! recogniser, for Veda, which hears (see `documentation/MODELS.md`).
//!
//! `cargo automation models` builds them from `implementation/ports/` with
//! `implementation/ports/llama.cpp/build.sh`, in `target/models`
//! (`$VEDA_MODELS` overrides it), once the toolchain is built (its cross
//! compiler builds Veda's engines): two static programs for Veda, each
//! built twice (for processors with AVX2 and for those with SSE4.2 alone),
//! and, where the GPU VM's toolchain is built (`cargo automation linux`),
//! the GPU VM's engine, a Linux program and its libraries.
//!
//! **CUDA.** The GPU VM's engine computes on NVIDIA's cards through a
//! backend that NVIDIA's compiler builds, from NVIDIA's CUDA toolkit. The
//! toolkit is NVIDIA's own and no part of Veda: nothing here fetches it.
//! Whoever has agreed to NVIDIA's licence for it and unpacked it names it
//! with `--cuda DIR` (or `$VEDA_CUDA`, or has it in
//! `target/models/cuda/toolkit`); without it the GPU VM's engine is built
//! without that backend. What is built with it holds none of NVIDIA's
//! libraries: it asks for them by name.
//!
//! Once the engines are built, every image has them in `/system/models`.
//! An image that is to have speech has them built first ([`build_once`];
//! `speech`), and any other says that it has none.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ports::{self, Port};
use crate::util::{self, Result};
use crate::{architecture, linux, toolchain};

/// The ports the engines are built from: pkgconf for this machine (which
/// the libraries' build files ask for), then llama.cpp and transcribe.cpp.
pub const PORTS: &[&str] = &["pkgconf", "llama.cpp", "transcribe.cpp"];

/// The ports whose programs and licence texts the image has.
pub const ENGINES: [&str; 2] = ["llama.cpp", "transcribe.cpp"];

/// What the build runs from this machine beyond a C compiler.
const BUILD_TOOLS: [&str; 7] = ["gcc", "make", "patch", "tar", "curl", "cmake", "ninja"];

/// Where the engine is built.
pub fn root() -> PathBuf {
    util::architecture_dir("VEDA_MODELS", "models")
}

/// The lock over the engines' build and what is downloaded for it.
pub fn lock() -> Result<util::Lock> {
    util::Lock::exclusive(&root().join(".lock"), "the engine's build")
}

/// The ports and what builds them, whose fingerprint `cargo automation
/// models` notes: Veda's engine is linked with the C library too.
fn ports_fingerprint() -> Result<String> {
    let mut extra = ports::library_build_files()?;
    extra.push(ports::settings());
    let names: Vec<&str> = PORTS.iter().copied().chain(["musl"]).collect();
    ports::fingerprint(&names, &extra)
}

fn ports_note() -> PathBuf {
    root().join("build").join("ports-fingerprint")
}

/// Whether the engine has been built.
pub fn built() -> bool {
    ports_note().is_file()
}

/// Whether the GPU VM's engine has been built, and with CUDA's backend.
fn gpu_built() -> (bool, bool) {
    let gpu = root().join("engine").join("gpu");
    (gpu.join("llama-server").is_file(), gpu.join("libggml-cuda.so").is_file())
}

fn tools() -> Result {
    let missing: Vec<&str> = BUILD_TOOLS.into_iter().filter(|t| util::find_on_path(t).is_none()).collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("{} missing: install them from the distribution's packages", missing.join(", ")))
    }
}

fn cross_toolchain() -> Result {
    if toolchain::built("cross toolchain") {
        Ok(())
    } else {
        Err("the toolchain is not built (`cargo automation toolchain`)".into())
    }
}

fn is_current() -> bool {
    match (std::fs::read_to_string(ports_note()), ports_fingerprint()) {
        (Ok(built), Ok(now)) => built == now,
        _ => false,
    }
}

/// For `cargo automation doctor`: whether the engine has been built
/// (`Ok`), and if not, whether it can be (`Err`).
pub fn status() -> std::result::Result<String, String> {
    if built() {
        let version = |name| Port::named(name).map(|p| p.version).unwrap_or_default();
        let (llama, transcribe) = (version("llama.cpp"), version("transcribe.cpp"));
        let gpu = match gpu_built() {
            (true, true) => "; the GPU VM's too, with CUDA",
            (true, false) => "; the GPU VM's too, without CUDA (`--cuda DIR` builds its backend)",
            (false, _) => "; not the GPU VM's (`cargo automation linux` builds its toolchain)",
        };
        let note = if is_current() {
            ""
        } else {
            ", from other ports than implementation/ports/ has now: `cargo automation models` builds it again"
        };
        return Ok(format!("llama.cpp {llama}, transcribe.cpp {transcribe} ({}){gpu}{note}", root().display()));
    }
    let how = match tools().and_then(|()| cross_toolchain()) {
        Ok(()) => "`cargo automation models` builds it (a few minutes), as `iso` does the first time".to_string(),
        Err(e) => format!("`cargo automation models` builds it, but {e}"),
    };
    Err(format!("not built (language models and speech on this computer); {how}"))
}

/// Builds the engines the first time an image needs them (afterwards
/// `cargo automation models` builds them again, once their ports change).
pub fn build_once() -> Result {
    if built() { Ok(()) } else { command(&[]) }
}

/// The files under `dir`, at their paths relative to it, after `prefix`.
fn tree(dir: &Path, prefix: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    for path in util::files_under(dir)? {
        let rel = path.strip_prefix(dir).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        files.push((format!("{prefix}{rel}"), util::read(&path)?));
    }
    Ok(files)
}

/// What the engines give the system image, at their paths in it, once
/// they are built: Veda's engines (`models/llama-server` and
/// `models/transcribe-stdio` for processors with AVX2, the same with
/// `-plain` after them for the others), the GPU VM's where it was built
/// (`models/gpu/`), and the licence texts of each port and of what its
/// release carries (`licences/models/llama.cpp`,
/// `licences/models/transcribe.cpp`), with where its source is.
pub fn image_files() -> Result<Vec<(String, Vec<u8>)>> {
    if !built() {
        util::status(
            "Note",
            "no engines that run models in the image: neither a language model nor speech runs on the computer \
             itself (`cargo automation models` builds them)",
        );
        return Ok(Vec::new());
    }
    if !is_current() {
        util::status(
            "Note",
            "the engine was built from other ports than implementation/ports/ has now: `cargo automation models` \
             builds it again",
        );
    }
    let engine = root().join("engine");
    let mut files = tree(&engine.join("veda"), "models/")?;
    for program in ["llama-server", "transcribe-stdio"] {
        if !files.iter().any(|(path, _)| path.strip_prefix("models/") == Some(program)) {
            return Err(format!("the engines' build has no {program}: `cargo automation models` makes it"));
        }
    }
    if gpu_built().0 {
        files.extend(tree(&engine.join("gpu"), "models/gpu/")?);
    }
    for name in ENGINES {
        let texts = tree(&root().join("licences").join(name), &format!("licences/models/{name}/"))?;
        if texts.is_empty() {
            return Err(format!("{name} has no licence texts: `cargo automation models` gathers them"));
        }
        files.extend(texts);
        files.push((format!("licences/models/{name}/SOURCE"), Port::named(name)?.source_note().into_bytes()));
    }
    Ok(files)
}

/// NVIDIA's CUDA toolkit, where whoever builds has it: `--cuda`, else
/// `$VEDA_CUDA`, else `target/models/cuda/toolkit`.
fn cuda(named: Option<PathBuf>) -> Result<Option<PathBuf>> {
    let given = named.or_else(|| std::env::var_os("VEDA_CUDA").filter(|v| !v.is_empty()).map(PathBuf::from));
    let dir = given.clone().unwrap_or_else(|| root().join("cuda").join("toolkit"));
    if dir.join("bin").join("nvcc").is_file() {
        return Ok(Some(dir));
    }
    match given {
        Some(dir) => Err(format!("{} is not NVIDIA's CUDA toolkit: it has no bin/nvcc", dir.display())),
        None => Ok(None),
    }
}

/// `cargo automation models [--jobs N] [--cuda DIR]`.
pub fn command(args: &[String]) -> Result {
    let mut jobs = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut named = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--jobs" | "-j" => jobs = util::jobs(it.next())?,
            "--cuda" => named = Some(PathBuf::from(it.next().ok_or("--cuda takes NVIDIA's CUDA toolkit's directory")?)),
            other => return Err(format!("unknown option '{other}' (models takes --jobs N and --cuda DIR)")),
        }
    }
    tools()?;
    cross_toolchain()?;
    let cuda = cuda(named)?;
    let started = std::time::Instant::now();
    let _machine = util::heavy_build_lock("the engine")?;
    let _lock = lock()?;
    // Veda's engine is linked with the C library as the POSIX layer has it
    // now.
    toolchain::refresh_c_library()?;
    let downloads = root().join("downloads");
    for name in PORTS {
        ports::fetch(&Port::named(name)?, &downloads)?;
    }
    let ports = ports::dir();
    let mut build = Command::new("bash");
    build
        .arg(ports.join("llama.cpp").join("build.sh"))
        .env("VEDA_PORTS", &ports)
        .env("VEDA_ARCH", architecture::current().name)
        .env("VEDA_MODELS", root())
        .env("VEDA_TOOLCHAIN", toolchain::root())
        .env("VEDA_GPU_TOOLCHAIN", linux::root().join("gpu-toolchain"))
        .env("JOBS", jobs.to_string());
    match &cuda {
        Some(dir) => {
            util::status("Using", format!("NVIDIA's CUDA toolkit in {}", dir.display()));
            build.env("VEDA_CUDA", dir);
        }
        None => {
            build.env_remove("VEDA_CUDA");
        }
    }
    util::run(&mut build)?;
    util::write(&ports_note(), ports_fingerprint()?)?;
    util::status("Finished", format!("the engines in {:.0} min", started.elapsed().as_secs_f32() / 60.0));
    Ok(())
}
