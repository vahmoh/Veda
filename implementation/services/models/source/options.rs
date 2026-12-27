// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the kernel command line tells the models service. One option is
//! an installed Veda's: `models.disk=<GUID>` names its model partition,
//! as its installation wrote it in the boot configuration
//! (documentation/INSTALLING.md). The others are for testing Veda, and a
//! computer in use has none of them: models are fetched from where they
//! are published, and run by the engine in the system's image.
//!
//! - `models.source=<url>` fetches every model from below `<url>` (its
//!   file's name after it) in place of where it is published: a server of
//!   the test's, on the machine that runs it. Each file is still checked
//!   against the size and SHA-256 the catalogue has.
//! - `models.entry=<id>:<file>:<size>:<sha256>` adds a model to the
//!   catalogue: a small file the test's server has. It can be given more
//!   than once.
//! - `models.engine=<path>` starts that program as the engine, which a
//!   test puts in the image: one that answers as an engine would,
//!   without a model's arithmetic. It is started as the listener too,
//!   and hears as one would.
//! - `models.idle=<seconds>` stops the engine when nothing has been asked
//!   of it for that long (ten minutes otherwise).
//! - `models.speech=<file>:<size>:<sha256>` has that one file stand for
//!   every model of speech: the voice and the listener are fetched as it
//!   (from `models.source`), and the programs a test put in place of the
//!   engine and the listener are started with it. `models.speech=stand-in`
//!   is the file the tests' own server has for it ([`STAND_IN`]), in fewer
//!   of the bytes a kernel command line has.
//! - `models.speech-in=<folder>` looks for the files of speech that came
//!   with the system in that folder of its image, in place of
//!   [`speech::FOLDER`]: a test's image has a stand-in in one of its own.
//! - `models.in-memory` keeps models in memory though the computer has a
//!   model disk.
//! - `models.from=<host:port>` is `models.source=http://<host:port>/models/`
//!   in fewer of the bytes a kernel command line has.
//! - `compute.without-card`, which has the compute service go on as if
//!   the computer had a graphics card, has this service run its engine in
//!   the GPU VM whether or not a model is planned for a card: on a
//!   computer without one (QEMU), on the GPU VM's processors, so that
//!   everything but the card itself is tested.
//!
//! NVIDIA's CUDA archives are fetched from below `models.source` too,
//! side by side with the models, where it is given.

use proto::models::Role;

use crate::catalogue::{self, Entry};
use crate::speech::{self, File, Part};

/// How long the engine stays when nothing is asked of it: its memory is
/// the model's size and more.
pub const IDLE_SECONDS: u64 = 600;

/// The most models a test adds.
const MAX_EXTRA: usize = 8;

/// The file `models.speech=stand-in` names: its name, its size and its
/// SHA-256. The tests' own server makes it (`automation`'s `modeltest`,
/// which checks that this is the file it makes).
pub const STAND_IN: (&str, u64, &str) =
    ("stand-in-speech.gguf", 2_097_229, "9d5cf5724e66869051befa8267537a0702f6679528b0af6f0a9807f9bc647018");

/// A file a test puts in the place of the models of speech.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stand {
    pub file: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

/// A model a test adds to the catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extra {
    pub id: String,
    pub file: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl Extra {
    /// The catalogue's entry for it: a model small in every way, so that
    /// any computer is judged to run it. It lives as long as the service.
    pub fn entry(&self) -> &'static Entry {
        let text = |s: &str| -> &'static str { Box::leak(s.to_string().into_boxed_str()) };
        Box::leak(Box::new(Entry {
            id: text(&self.id),
            family: "Test",
            name: text(&self.id),
            summary: "A model a test added.",
            parameters: 1,
            active: 1,
            quantisation: "none",
            file: text(&self.file),
            url: "",
            size: self.size,
            sha256: self.sha256,
            context: 32_768,
            layers: 1,
            kv: 1,
            rank: 0,
            licence: "none",
            source: "",
            tools: true,
            thinking: false,
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Where models are fetched from, in place of where each is
    /// published: an address that ends in `/`.
    pub source: Option<String>,
    pub extra: Vec<Extra>,
    /// The program a test starts in place of the system's engine, and
    /// of its listener.
    pub engine: Option<String>,
    /// The file a test has stand for every model of speech.
    pub speech: Option<Stand>,
    /// The folder of the system's image that has the files of speech.
    pub speech_in: String,
    pub idle_seconds: u64,
    pub in_memory: bool,
    /// The model partition of an installed Veda: the service its disk's
    /// driver serves it as (`proto::block::partition_service`).
    pub disk: Option<String>,
    /// The engine runs in the GPU VM whether or not it has a card to
    /// compute on: on a computer without one, on the GPU VM's processors.
    pub in_gpu_vm: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            source: None,
            extra: Vec::new(),
            engine: None,
            speech: None,
            speech_in: speech::FOLDER.into(),
            idle_seconds: IDLE_SECONDS,
            in_memory: false,
            disk: None,
            in_gpu_vm: false,
        }
    }
}

fn sha256(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.as_bytes();
    if hex.len() != 64 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = digit(hex[2 * i])? << 4 | digit(hex[2 * i + 1])?;
    }
    Some(out)
}

/// Whether `file` is a name a file is kept by.
fn named(file: &str) -> bool {
    !file.is_empty() && file.len() <= 64 && file.bytes().all(|b| b.is_ascii_graphic() && b != b'/')
}

fn extra(value: &str) -> Option<Extra> {
    let mut parts = value.split(':');
    let (id, file, size, digest) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !catalogue::is_id(id) || !named(file) {
        return None;
    }
    Some(Extra { id: id.into(), file: file.into(), size: size.parse().ok()?, sha256: sha256(digest)? })
}

fn stand(value: &str) -> Option<Stand> {
    if value == "stand-in" {
        let (file, size, digest) = STAND_IN;
        return Some(Stand { file: file.into(), size, sha256: sha256(digest)? });
    }
    let mut parts = value.split(':');
    let (file, size, digest) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !named(file) {
        return None;
    }
    Some(Stand { file: file.into(), size: size.parse().ok()?, sha256: sha256(digest)? })
}

impl Options {
    /// The options among the service's arguments (the kernel command
    /// line's words that begin with `models.`); `Err` in words for one
    /// that is not understood, when none is taken.
    pub fn read<'a>(arguments: impl IntoIterator<Item = &'a str>) -> Result<Options, String> {
        let mut options = Options::default();
        for argument in arguments {
            if argument == "models.in-memory" {
                options.in_memory = true;
                continue;
            }
            if argument == "compute.without-card" {
                options.in_gpu_vm = true;
                continue;
            }
            let Some(option) = argument.strip_prefix("models.") else { continue };
            let Some((name, value)) = option.split_once('=') else {
                return Err(format!("{argument} is not understood"));
            };
            let bad = || format!("models.{name}={value} is not understood");
            match name {
                "source" if value.starts_with("http://") || value.starts_with("https://") => {
                    let slash = if value.ends_with('/') { "" } else { "/" };
                    options.source = Some(format!("{value}{slash}"));
                }
                "entry" if options.extra.len() < MAX_EXTRA => options.extra.push(extra(value).ok_or_else(bad)?),
                "from" if !value.is_empty() && !value.contains('/') => {
                    options.source = Some(format!("http://{value}/models/"));
                }
                "engine" if value.starts_with('/') => options.engine = Some(value.into()),
                "speech" => options.speech = Some(stand(value).ok_or_else(bad)?),
                "speech-in" if value.starts_with("/system/") => options.speech_in = value.into(),
                "idle" => options.idle_seconds = value.parse().map_err(|_| bad())?,
                "disk" => options.disk = Some(proto::block::partition_service(value).ok_or_else(bad)?),
                _ => return Err(bad()),
            }
        }
        Ok(options)
    }

    /// The models of speech: Veda's choice, or the one file a test put
    /// in the place of each. They live as long as the service.
    pub fn parts(&self) -> Vec<Part> {
        let Some(stand) = &self.speech else { return speech::PARTS.to_vec() };
        let name: &'static str = Box::leak(stand.file.clone().into_boxed_str());
        let files: &'static [File] =
            Box::leak(Box::new([File { name, url: "", size: stand.size, sha256: stand.sha256 }]));
        [Role::Voice, Role::Ears, Role::Turn]
            .map(|role| Part { role, name: "A stand-in", licence: "none", source: "", files })
            .to_vec()
    }

    /// Where `file` of speech is fetched from.
    pub fn speech_url(&self, file: &File) -> String {
        match &self.source {
            Some(source) => format!("{source}{}", file.name),
            None => file.url.into(),
        }
    }

    /// Where `entry`'s file is fetched from.
    pub fn url(&self, entry: &Entry) -> String {
        match &self.source {
            Some(source) => format!("{source}{}", entry.file),
            None => entry.url.into(),
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/models/options/tests.rs"]
mod tests;
