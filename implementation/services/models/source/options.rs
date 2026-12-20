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
mod tests {
    use super::*;

    #[test]
    fn a_computer_in_use_fetches_models_where_they_are_published() {
        let options = Options::read(["live", "agent.endpoint=x", "compute.idle=20"]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(options, Options::default());
        // The compute service's test without a card is this service's too.
        let tested =
            Options::read(["compute.without-card", "models.from=10.0.2.2:8000"]).unwrap_or_else(|e| panic!("{e}"));
        assert!(tested.in_gpu_vm);
        assert_eq!(tested.source.as_deref(), Some("http://10.0.2.2:8000/models/"));
        assert!(Options::read(["models.from=http://x/"]).is_err());
        let entry = &catalogue::CATALOGUE[0];
        assert_eq!(options.url(entry), entry.url);
        assert_eq!(options.idle_seconds, IDLE_SECONDS);
        // Speech is Veda's choice of models, each from where it is published.
        assert_eq!(options.parts(), speech::PARTS);
        let voice = &speech::PARTS[0].files[0];
        assert_eq!(options.speech_url(voice), voice.url);
        assert_eq!(tested.speech_url(voice), "http://10.0.2.2:8000/models/Kokoro-82M-F32.gguf");
    }

    #[test]
    fn a_test_puts_one_file_in_the_place_of_speech() {
        let digest = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let speech = format!("models.speech=tiny.gguf:4096:{digest}");
        let options =
            Options::read([speech.as_str(), "models.engine=/system/bin/modelstand", "models.from=10.0.2.2:8000"])
                .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(options.engine.as_deref(), Some("/system/bin/modelstand"));
        // It is no model of the catalogue's.
        assert!(options.extra.is_empty());
        let parts = options.parts();
        assert_eq!(parts.iter().map(|part| part.role).collect::<Vec<_>>(), [Role::Voice, Role::Ears, Role::Turn]);
        let files = speech::files(&parts);
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].name, files[0].size, files[0].sha256[1]), ("tiny.gguf", 4096, 0x11));
        assert_eq!(options.speech_url(&files[0]), "http://10.0.2.2:8000/models/tiny.gguf");
        // The tests' own file is named in a word.
        let options = Options::read(["models.speech=stand-in"]).unwrap_or_else(|e| panic!("{e}"));
        let files = speech::files(&options.parts());
        assert_eq!((files.len(), files[0].name, files[0].size), (1, STAND_IN.0, STAND_IN.1));
        assert_eq!(Some(files[0].sha256), sha256(STAND_IN.2));
    }

    #[test]
    fn a_test_names_its_server_its_models_and_its_engine() {
        let digest = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let entry = format!("models.entry=tiny:tiny.gguf:4096:{digest}");
        let all = [
            "models.source=http://10.0.2.2:8080/m",
            &entry,
            "models.engine=/system/tests/models/engine",
            "models.idle=3",
            "models.in-memory",
        ];
        let options = Options::read(all).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(options.source.as_deref(), Some("http://10.0.2.2:8080/m/"));
        assert_eq!(options.engine.as_deref(), Some("/system/tests/models/engine"));
        assert_eq!((options.idle_seconds, options.in_memory), (3, true));
        let extra = &options.extra[0];
        assert_eq!((extra.id.as_str(), extra.file.as_str(), extra.size), ("tiny", "tiny.gguf", 4096));
        assert_eq!((extra.sha256[1], extra.sha256[31]), (0x11, 0xff));
        let entry = extra.entry();
        assert_eq!((entry.id, entry.file, entry.size), ("tiny", "tiny.gguf", 4096));
        assert_eq!(options.url(entry), "http://10.0.2.2:8080/m/tiny.gguf");
        assert_eq!(options.url(&catalogue::CATALOGUE[0]), "http://10.0.2.2:8080/m/Qwen3.5-0.8B-Q4_0.gguf");
    }

    #[test]
    fn an_installed_veda_names_its_model_partition() {
        let options = Options::read([
            "home=4606ea6e-27fc-401e-88d6-7cd5b30cce85",
            "models.disk=7CE58C75-2b09-4d19-bc29-9898e54b5137",
        ])
        .unwrap_or_else(|e| panic!("{e}"));
        // As the disk's driver serves it, whatever case it was written in.
        assert_eq!(options.disk.as_deref(), Some("block/gpt-7ce58c75-2b09-4d19-bc29-9898e54b5137"));
        assert_eq!(Options { disk: None, ..options }, Options::default());
    }

    #[test]
    fn what_is_not_understood_is_said() {
        let digest = "0".repeat(64);
        for bad in [
            "models.disk=veda-models".to_string(),
            "models.disk=".to_string(),
            "models.source=ftp://x/".to_string(),
            "models.engine=engine".to_string(),
            "models.speech=tiny.gguf".to_string(),
            format!("models.speech=a/b.gguf:1:{digest}"),
            format!("models.speech=tiny.gguf:big:{digest}"),
            "models.idle=soon".to_string(),
            "models.nothing".to_string(),
            "models.other=1".to_string(),
            "models.entry=tiny:tiny.gguf:4096".to_string(),
            format!("models.entry=Tiny:tiny.gguf:4096:{digest}"),
            format!("models.entry=tiny:a/b:4096:{digest}"),
            format!("models.entry=tiny:tiny.gguf:big:{digest}"),
            format!("models.entry=tiny:tiny.gguf:1:{}", "g".repeat(64)),
            format!("models.entry=tiny:tiny.gguf:1:{digest}:more"),
        ] {
            assert!(Options::read([bad.as_str()]).is_err(), "{bad}");
        }
    }
}
