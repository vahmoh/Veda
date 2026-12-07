// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! NVIDIA's CUDA libraries, which the engine computes on a graphics card
//! with: what this release of Veda fetches, from where, and what it keeps.
//!
//! They are NVIDIA's, under NVIDIA's licence ([`LICENCE`]), and no part of
//! Veda: each person who wants models on their card fetches them from
//! NVIDIA, having agreed to that licence themselves, as with NVIDIA's
//! driver ([NVIDIA](../../../../documentation/NVIDIA.md)). NVIDIA publishes
//! them as archives ([`ARCHIVES`]) that hold much else (headers, static
//! libraries); of each, only the libraries a program loads are kept
//! ([`Library`]), where models are kept, each checked against the SHA-256
//! pinned here. An archive is read from its start and no further than the
//! last library wanted of it.
//!
//! The engine in the GPU VM is built against this release
//! (`implementation/ports/llama.cpp`): the two change together.

use crate::catalogue::sha256;

/// The CUDA release the libraries are of.
pub const RELEASE: &str = "13.2.2";
/// NVIDIA's licence for them.
pub const LICENCE: &str = "https://docs.nvidia.com/cuda/eula/";
/// Where NVIDIA publishes the archives.
pub const SOURCE: &str = "https://developer.download.nvidia.com/compute/cuda/redist/";

/// A library that is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Library {
    /// The name it is loaded by.
    pub name: &'static str,
    /// Its path in the archive, below the archive's one directory.
    pub member: &'static str,
    pub size: u64,
    pub sha256: [u8; 32],
}

/// An archive of NVIDIA's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Archive {
    /// Its path below [`SOURCE`], and its name.
    pub directory: &'static str,
    pub file: &'static str,
    /// Its size (bytes), and about how much of it is read before the last
    /// library wanted of it has arrived.
    pub size: u64,
    pub read: u64,
    /// The libraries kept of it, in the archive's order.
    pub libraries: &'static [Library],
}

pub const ARCHIVES: [Archive; 2] = [
    Archive {
        directory: "cuda_cudart/linux-x86_64/",
        file: "cuda_cudart-linux-x86_64-13.2.86-archive.tar.xz",
        size: 1_558_760,
        read: 560_000,
        libraries: &[Library {
            name: "libcudart.so.13",
            member: "lib/libcudart.so.13.2.86",
            size: 773_920,
            sha256: sha256("862020da24ec4db58470c8dfad08e8753b417c459c115326edf15e9f574c92e3"),
        }],
    },
    Archive {
        directory: "libcublas/linux-x86_64/",
        file: "libcublas-linux-x86_64-13.4.1.3-archive.tar.xz",
        size: 808_733_088,
        read: 406 << 20,
        libraries: &[
            Library {
                name: "libcublas.so.13",
                member: "lib/libcublas.so.13.4.1.3",
                size: 54_198_912,
                sha256: sha256("d089edf0a70ba75f0f422927da121f59018247f491741a3bf0b20637ed7c7b61"),
            },
            Library {
                name: "libcublasLt.so.13",
                member: "lib/libcublasLt.so.13.4.1.3",
                size: 508_260_928,
                sha256: sha256("8d702c94d90bd4bd0c032fd4207ae655b4a2d036bd31920c1fbf4ecaf3547c59"),
            },
        ],
    },
];

/// What the names of the libraries begin with where models are kept, so
/// that none is taken for a model.
pub const PREFIX: &str = "cuda-";

impl Library {
    /// Its name where models are kept.
    pub fn kept(&self) -> String {
        format!("{PREFIX}{}", self.name)
    }
}

impl Archive {
    /// Where it is fetched from: NVIDIA's address, or `source` in its
    /// place (a test's), which has the archives side by side.
    pub fn url(&self, source: Option<&str>) -> String {
        match source {
            Some(source) => format!("{source}{}", self.file),
            None => format!("{SOURCE}{}{}", self.directory, self.file),
        }
    }

    /// The library that the archive's member `path` is, if it is one.
    pub fn library(&self, path: &str) -> Option<&'static Library> {
        let (_top, rest) = path.split_once('/')?;
        self.libraries.iter().find(|library| library.member == rest)
    }
}

/// Every library kept.
pub fn libraries() -> impl Iterator<Item = &'static Library> {
    ARCHIVES.iter().flat_map(|archive| archive.libraries.iter())
}

/// The bytes that are kept, and about how many are fetched for them.
pub fn kept() -> u64 {
    libraries().map(|library| library.size).sum()
}

pub fn fetched() -> u64 {
    ARCHIVES.iter().map(|archive| archive.read).sum()
}

/// Whether every library is among `names`, the names of the whole files
/// where models are kept.
pub fn here<'a>(names: impl IntoIterator<Item = &'a str> + Clone) -> bool {
    libraries().all(|library| names.clone().into_iter().any(|name| name == library.kept()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_libraries_are_named_as_they_are_loaded_and_kept_apart_from_models() {
        assert_eq!(libraries().count(), 3);
        for library in libraries() {
            assert!(library.name.starts_with("lib") && library.name.ends_with(".so.13"), "{}", library.name);
            assert!(library.member.starts_with("lib/"), "{}", library.member);
            assert!(library.kept().starts_with(PREFIX));
            assert!(crate::catalogue::CATALOGUE.iter().all(|entry| !entry.file.starts_with(PREFIX)));
        }
        assert_eq!(kept(), 563_233_760);
        assert!(fetched() < ARCHIVES.iter().map(|a| a.size).sum());
    }

    #[test]
    fn an_archive_names_where_it_comes_from_and_which_members_are_wanted() {
        let cublas = &ARCHIVES[1];
        assert_eq!(
            cublas.url(None),
            "https://developer.download.nvidia.com/compute/cuda/redist/libcublas/linux-x86_64/\
             libcublas-linux-x86_64-13.4.1.3-archive.tar.xz"
        );
        assert_eq!(
            cublas.url(Some("http://10.0.2.2:8000/cuda/")),
            format!("http://10.0.2.2:8000/cuda/{}", cublas.file)
        );
        let top = "libcublas-linux-x86_64-13.4.1.3-archive";
        assert_eq!(
            cublas.library(&format!("{top}/lib/libcublasLt.so.13.4.1.3")).map(|l| l.name),
            Some("libcublasLt.so.13")
        );
        // Not the static libraries, the stubs, or a link.
        for other in ["lib/libcublasLt_static.a", "lib/stubs/libcublas.so", "lib/libcublas.so.13", "LICENSE"] {
            assert_eq!(cublas.library(&format!("{top}/{other}")), None, "{other}");
        }
        assert_eq!(cublas.library("lib/libcublas.so.13.4.1.3"), None);
    }

    #[test]
    fn the_libraries_are_here_when_each_is() {
        let all: Vec<String> = libraries().map(Library::kept).collect();
        assert!(here(all.iter().map(String::as_str)));
        assert!(!here(all.iter().skip(1).map(String::as_str)));
        assert!(!here(["qwen.gguf"]));
    }
}
