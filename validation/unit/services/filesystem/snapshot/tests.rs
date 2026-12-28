// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Old snapshots, written as versions up to 0.2 did, and read.

use alloc::string::ToString;
use std::format;

use super::*;

/// A record to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    Known(String),
    Directory(String, i64),
    File(String, i64, Vec<u8>),
    Sample(String, i64, String),
}

/// A snapshot of these records.
pub fn written(records: &[Record]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let string = |text: &str| [&(text.len() as u32).to_le_bytes()[..], text.as_bytes()].concat();
    for record in records {
        match record {
            Record::Known(sample) => bytes.extend([&[R_KNOWN_SAMPLE][..], &string(sample)].concat()),
            Record::Directory(path, time) => {
                bytes.extend([&[R_DIR][..], &string(path), &time.to_le_bytes()].concat());
            }
            Record::File(path, time, contents) => {
                let size = (contents.len() as u32).to_le_bytes();
                bytes.extend([&[R_FILE][..], &string(path), &time.to_le_bytes(), &size, contents].concat());
            }
            Record::Sample(path, time, sample) => {
                bytes.extend([&[R_SAMPLE_FILE][..], &string(path), &time.to_le_bytes(), &string(sample)].concat());
            }
        }
    }
    bytes
}

/// Puts records together again.
#[derive(Default)]
struct Together(Vec<Record>);

impl Records for Together {
    fn known_sample(&mut self, sample: &str) -> Result<(), FsError> {
        self.0.push(Record::Known(sample.into()));
        Ok(())
    }

    fn directory(&mut self, path: &[&str], modified: i64) -> Result<(), FsError> {
        self.0.push(Record::Directory(path.join("/"), modified));
        Ok(())
    }

    fn file(&mut self, path: &[&str], modified: i64, _: u64) -> Result<(), FsError> {
        self.0.push(Record::File(path.join("/"), modified, Vec::new()));
        Ok(())
    }

    fn contents(&mut self, bytes: &[u8]) -> Result<(), FsError> {
        let Some(Record::File(_, _, contents)) = self.0.last_mut() else { return Err(FsError::Io) };
        contents.extend_from_slice(bytes);
        if contents.starts_with(b"stop") { Err(FsError::NoSpace) } else { Ok(()) }
    }

    fn sample_file(&mut self, path: &[&str], modified: i64, sample: &str) -> Result<(), FsError> {
        self.0.push(Record::Sample(path.join("/"), modified, sample.into()));
        Ok(())
    }
}

fn records() -> Vec<Record> {
    Vec::from([
        Record::Known("samples/Music/song.qoa".into()),
        Record::Directory("home".into(), 1),
        Record::Directory("home/user".into(), 2),
        Record::File("home/user/empty".into(), -3, Vec::new()),
        Record::File("home/user/large".into(), 4, (0..PIECE as u32 / 2).flat_map(u32::to_le_bytes).collect()),
        Record::Sample("home/user/song".into(), 5, "samples/Music/song.qoa".into()),
        Record::File("home/user/note".into(), 6, b"hello".to_vec()),
    ])
}

fn read_all(bytes: &[u8], len: usize) -> Result<Vec<Record>, ReadError> {
    let mut together = Together::default();
    read(&mut &bytes[..], len as u64, &mut together).map(|()| together.0)
}

#[test]
fn records_come_as_they_were_written() {
    let bytes = written(&records());
    assert_eq!(read_all(&bytes, bytes.len()), Ok(records()));
    assert_eq!(read_all(&[], 0), Ok(Vec::new()));
}

#[test]
fn damaged_snapshots_are_refused() {
    let bytes = written(&records());
    // Cut short inside a record (the last is the five bytes of the note).
    for cut in [1, 5, 40, bytes.len() - 3, bytes.len() - 1] {
        assert_eq!(read_all(&bytes[..cut], cut), Err(ReadError::Truncated), "{cut}");
        assert_eq!(read_all(&bytes, cut), Err(ReadError::Truncated), "{cut}");
    }
    // Paths that are not in /home, or that leave it, and that are too long.
    let long = format!("home/{}", "x".repeat(MAX_NAME + 1));
    let longer = format!("home{}", "/xxxxxxx".repeat(MAX_PATH / 8));
    for path in ["", "tmp/x", "/home", "home/../tmp", "home//x", "home/.", "home/a\0b", &long, &longer] {
        let bytes = written(&[Record::Directory(path.into(), 0)]);
        assert_eq!(read_all(&bytes, bytes.len()), Err(ReadError::Malformed), "{path}");
    }
    let unknown = [&[9][..], &written(&[Record::Directory("home".into(), 0)])[1..]].concat();
    assert_eq!(read_all(&unknown, unknown.len()), Err(ReadError::Malformed));
    let not_a_text = [R_KNOWN_SAMPLE, 1, 0, 0, 0, 0xFF];
    assert_eq!(read_all(&not_a_text, 6), Err(ReadError::Malformed));
    // A length beyond the end is refused before anything is allocated.
    let mut huge = written(&[Record::File("home/user/x".into(), 0, Vec::new())]);
    let end = huge.len();
    huge[end - 4..].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(read_all(&huge, end), Err(ReadError::Truncated));
}

#[test]
fn who_reads_can_stop() {
    let bytes = written(&[Record::File("home/x".into(), 0, b"stop here".to_vec())]);
    let stopped = read_all(&bytes, bytes.len()).unwrap_err();
    assert_eq!(stopped, ReadError::Stopped(FsError::NoSpace));
    assert_eq!(stopped.to_string(), FsError::NoSpace.to_string());
}
