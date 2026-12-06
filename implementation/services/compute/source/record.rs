// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The record of what the store holds: which release, from which
//! installer, and each file with its size. It is written last, once every
//! file is in place and the installer was verified, so a store with a
//! record is a store that was whole; the service checks at its start that
//! each file is still there with its size.
//!
//! ```text
//! release 620.73.04
//! installer 91f162952fa1d7a4fbdcc7a1a3a0266dfa079007be43d7235e5a6896bf29172a
//! file 73224960 firmware/gsp_ga10x.bin
//! file 28462016 lib/libcuda.so.620.73.04
//! ```

use core::fmt;

use nvidia::chip::Firmware;

use crate::keep;

/// The most files a record lists: what is kept is a few dozen.
pub const MAX_FILES: usize = 1024;

/// What the store holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Record {
    /// The driver's release.
    pub release: String,
    /// The SHA-256 of the installer the files came out of, in hexadecimal
    /// digits.
    pub installer: String,
    /// Each file's place in the store, and its size.
    pub files: Vec<(String, u64)>,
}

/// A SHA-256 in lower-case hexadecimal digits.
pub fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Record {
    /// Reads a record; `None` for text that is not one.
    pub fn parse(text: &str) -> Option<Record> {
        let mut record = Record::default();
        for line in text.lines() {
            let (what, rest) = line.split_once(' ')?;
            match what {
                "release" if record.release.is_empty() => record.release = rest.to_string(),
                "installer" if record.installer.is_empty() => record.installer = rest.to_string(),
                "file" if record.files.len() < MAX_FILES => {
                    let (size, place) = rest.split_once(' ')?;
                    // A place is a relative path with nothing to climb out
                    // of the store by.
                    if place.is_empty() || place.split('/').any(|part| matches!(part, "" | "." | "..")) {
                        return None;
                    }
                    record.files.push((place.to_string(), size.parse().ok()?));
                }
                _ => return None,
            }
        }
        (!record.release.is_empty() && !record.installer.is_empty() && !record.files.is_empty()).then_some(record)
    }

    /// The bytes of the files together.
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|(_, size)| size).sum()
    }

    /// What the store lacks for cards of `families` ([`keep::missing`]):
    /// a card of another family than the driver was fetched for needs the
    /// driver fetched again.
    pub fn missing(&self, families: &[Firmware]) -> Option<String> {
        keep::missing(self.files.iter().map(|(place, _)| place.as_str()), families)
    }
}

impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "release {}", self.release)?;
        writeln!(f, "installer {}", self.installer)?;
        self.files.iter().try_for_each(|(place, size)| writeln!(f, "file {size} {place}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Record {
        Record {
            release: "620.73.04".into(),
            installer: hex(&[0xAB; 32]),
            files: vec![
                ("firmware/gsp_ga10x.bin".into(), 73_224_960),
                ("firmware/ucodes_ga10x.bin".into(), 1_048_576),
                ("lib/libcuda.so.620.73.04".into(), 28_462_016),
                ("lib/libnvidia-ml.so.620.73.04".into(), 2_097_152),
                ("LICENSE".into(), 29_000),
            ],
        }
    }

    #[test]
    fn a_record_reads_back_as_it_was_written() {
        let record = record();
        let text = record.to_string();
        assert!(text.starts_with("release 620.73.04\ninstaller abab"));
        assert_eq!(Record::parse(&text), Some(record.clone()));
        assert_eq!(record.bytes(), 73_224_960 + 1_048_576 + 28_462_016 + 2_097_152 + 29_000);
        assert_eq!(record.missing(&[Firmware::Ga10x]), None);
        assert!(record.missing(&[Firmware::Tu10x]).is_some());
    }

    #[test]
    fn what_is_not_a_record_is_not_read_as_one() {
        let good = record().to_string();
        for bad in [
            String::new(),
            "release 620.73.04\n".into(),
            good.replace("file 29000 LICENSE", "file many LICENSE"),
            good.replace("file 29000 LICENSE", "file 29000 ../LICENSE"),
            good.replace("file 29000 LICENSE", "file 29000 /LICENSE"),
            good.replace("file 29000 LICENSE", "file 29000 lib//x"),
            good.replace("file 29000 LICENSE", "file 29000"),
            good.replace("installer", "installed"),
            format!("{good}release 1\n"),
            format!("{good}\n"),
        ] {
            assert_eq!(Record::parse(&bad), None, "{bad:?}");
        }
    }
}
