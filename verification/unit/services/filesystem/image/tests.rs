// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::image`.

use super::*;

#[test]
fn its_files_are_found_by_their_paths() {
    let image = Image::new([
        ("bin/init", &b"\x7fELF..."[..]),
        ("bin/sh", b"#!/bin/x"),
        ("licences/a/b", b"text"),
        // None of these can be.
        ("bin/sh", b"again"),
        ("bin/sh/x", b"in a file"),
        ("bin", b"a directory"),
        ("", b"the root"),
    ]);
    let find = |path| image.find(&paths::components(path).unwrap());
    let file = find("bin/init").unwrap();
    assert_eq!(image.contents(file), Ok(&b"\x7fELF..."[..]));
    assert_eq!(image.contents(find("bin/sh").unwrap()), Ok(&b"#!/bin/x"[..]));
    assert_eq!(find("/"), Ok(ROOT));
    assert_eq!((find("bin/none"), find("bin/sh/x")), (Err(FsError::NotFound), Err(FsError::NotDir)));
    assert_eq!(image.contents(ROOT), Err(FsError::IsDir));
    assert_eq!(image.bytes(), 7 + 8 + 4);
    let stat = image.stat(file).unwrap();
    assert_eq!((stat.size, stat.executable, stat.mode, stat.inode), (7, true, 0o555, file));
    let stat = image.stat(find("licences").unwrap()).unwrap();
    assert_eq!((stat.size, stat.is_dir, stat.mode, stat.read_only), (1, true, 0o555, true));
    assert!(!image.stat(find("licences/a/b").unwrap()).unwrap().executable);
}

#[test]
fn its_directories_are_listed_in_order() {
    let image = Image::new([("b", &b"1"[..]), ("c/d", b"2"), ("a", b"3")]);
    let names = |after| -> Vec<String> { image.entries_after(ROOT, after).unwrap().map(|entry| entry.name).collect() };
    assert_eq!(
        (names(""), names("a"), names("bb"), names("c")),
        (
            Vec::from(["a".into(), "b".into(), "c".into()]),
            Vec::from(["b".into(), "c".into()]),
            Vec::from(["c".into()]),
            Vec::new(),
        )
    );
    let file = image.find(&["a"]).unwrap();
    assert_eq!(image.entries_after(file, "").err(), Some(FsError::NotDir));
}
