// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::cuda`.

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
    assert_eq!(cublas.url(Some("http://10.0.2.2:8000/cuda/")), format!("http://10.0.2.2:8000/cuda/{}", cublas.file));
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
