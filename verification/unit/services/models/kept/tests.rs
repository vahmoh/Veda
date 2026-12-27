// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::kept`.

use super::*;

#[test]
fn a_path_is_a_few_plain_names() {
    assert_eq!(path(""), Some(String::new()));
    assert_eq!(path("index").as_deref(), Some("index"));
    assert_eq!(path("2/9/a8fe8ee42a7bd7").as_deref(), Some("2/9/a8fe8ee42a7bd7"));
    assert_eq!(path(".fuse_hidden0000001200000003").as_deref(), Some(".fuse_hidden0000001200000003"));
    for none in ["/index", "index/", "a//b", ".", "..", "a/../b", "a/./b", "a b", "a\0", "é", "a/b/c/d/e/f/g"] {
        assert_eq!(path(none), None, "{none:?}");
    }
    assert_eq!(path(&"n".repeat(MAX_PART)).map(|p| p.len()), Some(MAX_PART));
    assert_eq!(path(&"n".repeat(MAX_PART + 1)), None);
}

/// The folder as NVIDIA's driver leaves it: an index, and what it
/// compiled two folders down.
fn used() -> Folder {
    let mut folder = Folder::default();
    folder.create("index", 5).unwrap();
    folder.write("index", 0, b"index of two", 6).unwrap();
    folder.make_folder("2").unwrap();
    folder.make_folder("2/9").unwrap();
    folder.create("2/9/a8fe", 7).unwrap();
    folder.write("2/9/a8fe", 0, &[7u8; 5000], 8).unwrap();
    folder.make_folder("c").unwrap();
    folder.make_folder("c/f").unwrap();
    folder.create("c/f/3173", 9).unwrap();
    folder.write("c/f/3173", 0, b"kernels", 9).unwrap();
    folder
}

#[test]
fn files_are_written_read_and_listed() {
    let mut folder = used();
    assert!(folder.take_changed());
    assert!(!folder.take_changed());
    assert_eq!(folder.bytes(), 12 + 5000 + 7);
    assert_eq!(folder.read("index", 0, 100), Ok(&b"index of two"[..]));
    assert_eq!(folder.read("index", 6, 2), Ok(&b"of"[..]));
    assert_eq!(folder.read("index", 100, 2), Ok(&b""[..]));
    assert_eq!(folder.read("2", 0, 1), Err(Refused::IsFolder));
    assert_eq!(folder.read("", 0, 1), Err(Refused::IsFolder));
    assert_eq!(folder.read("absent", 0, 1), Err(Refused::NotFound));
    let names = |folder: &Folder, at: &str| -> Vec<String> {
        folder.list(at).unwrap().into_iter().map(|(name, _)| name).collect()
    };
    assert_eq!(names(&folder, ""), ["2", "c", "index"]);
    assert_eq!(names(&folder, "2"), ["9"]);
    assert_eq!(names(&folder, "2/9"), ["a8fe"]);
    assert_eq!(folder.list("index"), Err(Refused::NotFolder));
    assert_eq!(folder.list("absent"), Err(Refused::NotFound));
    let about = folder.about("2/9/a8fe").unwrap();
    assert_eq!((about.folder, about.size, about.modified), (false, 5000, 8));
    assert_eq!(folder.about("2").map(|a| (a.folder, a.size)), Some((true, 1)));
    assert_eq!(folder.about("").map(|a| (a.folder, a.size, a.number)), Some((true, 3, 1)));
    // Every file and folder has a number of its own.
    let mut numbers: Vec<u64> = ["", "index", "2", "2/9", "2/9/a8fe", "c", "c/f", "c/f/3173"]
        .iter()
        .map(|at| folder.about(at).unwrap().number)
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(numbers.len(), 8);

    // A write beyond the end leaves zeros between; a file is cut.
    folder.write("index", 14, b"!", 10).unwrap();
    assert_eq!(folder.read("index", 10, 10), Ok(&b"wo\0\0!"[..]));
    folder.resize("index", 5, 11).unwrap();
    assert_eq!(folder.read("index", 0, 10), Ok(&b"index"[..]));
    folder.resize("index", 7, 11).unwrap();
    assert_eq!(folder.read("index", 0, 10), Ok(&b"index\0\0"[..]));
    assert_eq!(folder.bytes(), 7 + 5000 + 7);
    assert!(folder.take_changed());
    // Creating what is there leaves it as it is.
    folder.create("index", 12).unwrap();
    assert_eq!(folder.about("index").map(|a| (a.size, a.modified)), Some((7, 11)));
    assert_eq!(folder.create("2", 12), Err(Refused::IsFolder));
    assert_eq!(folder.create("absent/file", 12), Err(Refused::NotFound));
    assert_eq!(folder.create("index/file", 12), Err(Refused::NotFolder));
    assert_eq!(folder.make_folder("2"), Err(Refused::Exists));
    assert!(!folder.take_changed());
}

#[test]
fn files_are_removed_and_renamed() {
    let mut folder = used();
    assert_eq!(folder.remove("2"), Err(Refused::NotEmpty));
    assert_eq!(folder.remove("absent"), Err(Refused::NotFound));
    assert_eq!(folder.remove(""), Err(Refused::Invalid));
    folder.remove("c/f/3173").unwrap();
    folder.remove("c/f").unwrap();
    folder.remove("c").unwrap();
    assert_eq!(folder.bytes(), 12 + 5000);
    assert_eq!(folder.about("c"), None);

    // A file takes another name, in another folder; what is in the
    // way stays unless it is to be replaced.
    folder.create("new", 1).unwrap();
    folder.write("new", 0, b"new index", 1).unwrap();
    assert_eq!(folder.rename("new", "index", false), Err(Refused::Exists));
    let number = folder.about("new").unwrap().number;
    folder.rename("new", "index", true).unwrap();
    assert_eq!(folder.read("index", 0, 100), Ok(&b"new index"[..]));
    assert_eq!(folder.about("index").unwrap().number, number);
    assert_eq!(folder.about("new"), None);
    assert_eq!(folder.bytes(), 9 + 5000);
    assert_eq!(folder.rename("index", "2", true), Err(Refused::IsFolder));
    assert_eq!(folder.rename("index", "absent/index", false), Err(Refused::NotFound));
    assert_eq!(folder.rename("absent", "there", false), Err(Refused::NotFound));
    folder.rename("index", "2/9/index", false).unwrap();
    assert_eq!(folder.read("2/9/index", 0, 3), Ok(&b"new"[..]));

    // A folder goes with what is in it, not into itself, and not
    // deeper than paths go.
    assert_eq!(folder.rename("2", "2/9/2", false), Err(Refused::Invalid));
    folder.rename("2", "two", false).unwrap();
    assert_eq!(folder.read("two/9/a8fe", 0, 1), Ok(&[7u8][..]));
    assert_eq!(folder.about("2"), None);
    folder.make_folder("a").unwrap();
    folder.make_folder("a/b").unwrap();
    folder.make_folder("a/b/c").unwrap();
    folder.make_folder("a/b/c/d").unwrap();
    assert_eq!(folder.rename("two", "a/b/c/d/two", false), Err(Refused::Invalid));
    // What it was to replace is still there.
    folder.make_folder("a/b/c/d/e").unwrap();
    assert_eq!(folder.rename("two", "a/b/c/d/e", true), Err(Refused::Invalid));
    folder.remove("a/b/c/d/e").unwrap();
    assert_eq!(folder.rename("two", "a/b", true), Err(Refused::NotEmpty));
    folder.rename("two", "a/b/c/d", true).unwrap();
    assert_eq!(folder.read("a/b/c/d/9/a8fe", 0, 1), Ok(&[7u8][..]));
    assert_eq!(folder.rename("a/b/c/d/9/a8fe", "a", true), Err(Refused::IsFolder));
}

#[test]
fn the_folder_does_not_grow_without_end() {
    let mut folder = Folder::default();
    folder.create("large", 1).unwrap();
    assert_eq!(folder.write("large", MAX_BYTES, b"1", 1), Err(Refused::Full));
    assert_eq!(folder.resize("large", MAX_BYTES + 1, 1), Err(Refused::Full));
    assert_eq!(folder.write("large", u64::MAX, b"1", 1), Err(Refused::Full));
    assert_eq!(folder.bytes(), 0);
    // Nor where the sum of its files' bytes would go round.
    folder.create("small", 1).unwrap();
    folder.write("small", 0, b"some", 1).unwrap();
    for all_but in 0..8 {
        assert_eq!(folder.resize("large", u64::MAX - all_but, 1), Err(Refused::Full));
        assert_eq!(folder.write("large", u64::MAX - 1 - all_but, b"1", 1), Err(Refused::Full));
    }
    assert_eq!((folder.bytes(), folder.about("large").map(|a| a.size)), (4, Some(0)));
    folder.remove("small").unwrap();
    folder.make_folder("many").unwrap();
    for i in 0..MAX_FILES - 2 {
        folder.create(&format!("many/{i}"), 1).unwrap();
    }
    assert_eq!(folder.create("one-more", 1), Err(Refused::Full));
    assert_eq!(folder.make_folder("one-more"), Err(Refused::Full));
    folder.remove("many/0").unwrap();
    folder.create("one-more", 1).unwrap();
}

#[test]
fn a_folder_is_packed_and_read_back() {
    let mut folder = used();
    folder.make_folder("empty").unwrap();
    let packed = folder.pack();
    let mut back = Folder::unpack(&packed).unwrap();
    assert!(!back.take_changed());
    assert_eq!(back.bytes(), folder.bytes());
    assert_eq!(back.read("2/9/a8fe", 0, 5000), folder.read("2/9/a8fe", 0, 5000));
    assert_eq!(back.about("index").map(|a| (a.size, a.modified)), Some((12, 6)));
    assert_eq!(back.about("c/f").map(|a| a.folder), Some(true));
    // A folder with nothing in it is not kept.
    assert_eq!(back.about("empty"), None);
    assert_eq!(back.pack(), packed);
    assert_eq!(Folder::unpack(&Folder::default().pack()), Some(Folder::default()));

    // What is not a packed folder, whole, is none.
    assert_eq!(Folder::unpack(b""), None);
    assert_eq!(Folder::unpack(b"VedaKept"), None);
    assert_eq!(Folder::unpack(&packed[..packed.len() - 1]), None);
    let mut longer = packed.clone();
    longer.push(0);
    assert_eq!(Folder::unpack(&longer), None);
    let mut other = packed.clone();
    other[8] = 2;
    assert_eq!(Folder::unpack(&other), None);
    // A path that is none of the folder's, a file twice, a file in a
    // file, a size beyond what is there.
    let one = |at: &str, size: u64, data: &[u8]| {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(at.len() as u16).to_le_bytes());
        bytes.extend_from_slice(at.as_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(data);
        bytes
    };
    let of = |files: &[Vec<u8>]| {
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&(files.len() as u32).to_le_bytes());
        bytes.extend(files.iter().flatten());
        bytes
    };
    assert!(Folder::unpack(&of(&[one("a/b", 1, b"1")])).is_some());
    assert_eq!(Folder::unpack(&of(&[one("../b", 1, b"1")])), None);
    assert_eq!(Folder::unpack(&of(&[one("", 1, b"1")])), None);
    assert_eq!(Folder::unpack(&of(&[one("a", 1, b"1"), one("a", 1, b"2")])), None);
    assert_eq!(Folder::unpack(&of(&[one("a", 1, b"1"), one("a/b", 1, b"2")])), None);
    assert_eq!(Folder::unpack(&of(&[one("a", 2, b"1")])), None);
    assert_eq!(Folder::unpack(&of(&[one("a", u64::MAX, b"1")])), None);
    let mut claims = of(&[one("a", 1, b"1")]);
    claims[12] = 9;
    assert_eq!(Folder::unpack(&claims), None);
}
