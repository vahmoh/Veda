// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `files::kind`.

use super::*;

#[test]
fn kinds_by_extension() {
    assert_eq!(file_kind("notes.TXT", false), FileKind::Text);
    assert_eq!(file_kind("/home/user/primes.rs", false), FileKind::Text);
    assert_eq!(file_kind("Photo.jpeg", false), FileKind::Image);
    assert_eq!(file_kind("song.qoa", false), FileKind::Audio);
    assert_eq!(file_kind("song.mp3", false), FileKind::Audio);
    assert_eq!(file_kind("Holiday.MKV", false), FileKind::Video);
    assert_eq!(file_kind("~/Videos/clip.webm", false), FileKind::Video);
    assert_eq!(file_kind("main.ts", false), FileKind::Other);
    assert_eq!(file_kind("Inter.otf", false), FileKind::Other);
    assert_eq!(file_kind("Makefile", false), FileKind::Other);
    assert_eq!(file_kind(".png", false), FileKind::Other);
    // Veda has no programs of Windows'.
    assert_eq!(file_kind("setup.exe", false), FileKind::Other);
}

#[test]
fn programs_by_their_contents() {
    assert_eq!(file_kind("/system/bin/init", true), FileKind::Program);
    assert_eq!(file_kind("a.out", true), FileKind::Program);
    assert_eq!(file_kind("/system/bin/init", false), FileKind::Other);
    // A script with an extension of its own is a document.
    assert_eq!(file_kind("build.sh", true), FileKind::Text);
    assert_eq!(kind_name("gcc", false, true), "Program");
    assert_eq!(kind_name("build.sh", false, true), "Shell script");
    assert_eq!(kind_name("gcc", false, false), "File");
    assert_eq!(kind_name("bin", true, true), "Folder");
}

#[test]
fn default_apps() {
    assert_eq!(default_app("a.md"), Some(EDITOR));
    assert_eq!(default_app("settings.app"), Some(EDITOR));
    assert_eq!(default_app("Lighthouse.JPG"), Some(PHOTOS));
    assert_eq!(default_app("x.jfif"), Some(PHOTOS));
    assert_eq!(default_app("Retro Sunset.bmp"), Some(PHOTOS));
    assert_eq!(default_app("Calibration.qoa"), Some(MUSIC));
    assert_eq!(default_app("take.wave"), Some(MUSIC));
    assert_eq!(default_app("Aurora Timelapse.mkv"), Some(VIDEOS));
    assert_eq!(default_app("phone.MOV"), Some(VIDEOS));
    assert_eq!(default_app("broadcast.m2ts"), Some(VIDEOS));
    // Music cannot play these, so nothing opens them by default.
    assert_eq!(default_app("song.mp3"), None);
    assert_eq!(default_app("tune.mid"), None);
    assert_eq!(default_app("/system/bin/init"), None);
    assert_eq!(default_app("archive.zip"), None);
    assert_eq!(default_app("README"), None);
    assert_eq!(PHOTOS.exe, "/system/bin/photos");
    assert!(is_image("a.qoi") && !is_image("a.mp3") && !is_image("png"));
    assert!(is_playable_audio("A.WAV") && !is_playable_audio("a.flac"));
    assert!(is_video("a.mp4") && is_video("a.mpeg") && !is_video("a.ogg") && !is_video("a.ts"));
    assert_eq!(VIDEOS.exe, "/system/bin/videos");
}

#[test]
fn descriptions() {
    assert_eq!(kind_name("anything", true, false), "Folder");
    assert_eq!(kind_name("a.png", false, false), "PNG image");
    assert_eq!(kind_name("a.JPG", false, false), "JPEG image");
    assert_eq!(kind_name("a.mkv", false, false), "Matroska video");
    assert_eq!(kind_name("a.zip", false, false), "ZIP file");
    assert_eq!(kind_name("LICENSE", false, false), "File");
}

#[test]
fn every_extension_appears_once() {
    for (i, t) in TYPES.iter().enumerate() {
        for e in t.extensions {
            assert_eq!(*e, e.to_ascii_lowercase(), "extensions are lower case");
            for u in &TYPES[i + 1..] {
                assert!(!u.extensions.contains(e), "'{e}' is listed twice");
            }
        }
    }
}
