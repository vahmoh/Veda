// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gencommon::output`.

use super::*;

#[test]
fn the_manifest_lists_what_was_written_and_nothing_else_stays() {
    let dir = std::env::temp_dir().join(format!("gencommon-output-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // What an earlier version wrote.
    std::fs::create_dir_all(dir.join("games/old")).unwrap();
    std::fs::write(dir.join("games/old/theme.qoa"), b"old").unwrap();
    std::fs::write(dir.join("preview.wav"), b"old").unwrap();
    assert_eq!(manifest(&dir), Ok(None));
    let mut out = Output::new(&dir).unwrap();
    out.write("samples/Music/Song.qoa", b"song").unwrap();
    out.write("sounds/startup.wav", b"sound").unwrap();
    out.write("samples/Music/Song.qoa", b"song again").unwrap();
    // Files appear whole: nothing but them beside them.
    let names: Vec<_> =
        std::fs::read_dir(dir.join("samples/Music")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(names, ["Song.qoa"]);
    assert!(out.write("../escape", b"x").is_err());
    assert!(out.write(MANIFEST, b"x").is_err());
    out.finish().unwrap();
    assert_eq!(manifest(&dir).unwrap().unwrap(), ["samples/Music/Song.qoa".to_string(), "sounds/startup.wav".into()]);
    assert_eq!(std::fs::read(dir.join("samples/Music/Song.qoa")).unwrap(), b"song again");
    let mut left: Vec<String> = files_under(&dir)
        .unwrap()
        .iter()
        .map(|f| f.strip_prefix(&dir).unwrap().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, [".manifest", "samples/Music/Song.qoa", "sounds/startup.wav"]);
    std::fs::remove_dir_all(&dir).unwrap();
}
