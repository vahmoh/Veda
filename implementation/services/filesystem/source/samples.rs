// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The sample files of the system image (`samples/...`), which a new home
//! starts with. Which ones a home was given is kept in it ([`LIST`]), so
//! that one that someone deleted stays deleted, and one that a later
//! version brings still comes.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use proto::fs::FsError;

use crate::access::PRIVATE;
use crate::setup::Setup;
use crate::{HOME, USER, paths};

/// The list of the samples that a home was given, a path on each line.
const LIST: [&str; 4] = [HOME, PRIVATE, "vfs", "samples"];

/// The samples, by their paths in the system image.
pub struct Samples(BTreeMap<&'static str, &'static [u8]>);

impl Samples {
    /// The samples among the system image's files (path, contents).
    pub fn new(files: impl IntoIterator<Item = (&'static str, &'static [u8])>) -> Samples {
        Samples(files.into_iter().filter(|(path, _)| path.starts_with("samples/")).collect())
    }

    /// The contents of a sample.
    pub fn get(&self, path: &str) -> Option<&'static [u8]> {
        self.0.get(path).copied()
    }

    /// Gives the first account's home the samples that are not `known`,
    /// unless something has their names there, and adds them to these:
    /// whether there were any. `NoSpace` if there is no room for all.
    pub fn give(&self, to: &mut Setup, known: &mut BTreeSet<String>) -> Result<bool, FsError> {
        let mut has_new = false;
        for (path, contents) in &self.0 {
            if !known.insert(String::from(*path)) {
                continue;
            }
            has_new = true;
            let Ok(names) = paths::components(path) else { continue };
            // (The first is `samples`.)
            let place = [&[HOME, USER], &names[1..]].concat();
            if to.find(&place)?.is_none()
                && let Err(error) = to.write(&place, contents)
            {
                // A part of it is no sample.
                to.remove(&place)?;
                return Err(error);
            }
        }
        Ok(has_new)
    }

    /// Notes which samples a home was given.
    pub fn note(to: &mut Setup, given: &BTreeSet<String>) -> Result<(), FsError> {
        let lines: Vec<u8> = given.iter().flat_map(|path| [path.as_bytes(), b"\n"].concat()).collect();
        to.write(&LIST, &lines).map(|_| ())
    }

    /// The samples that a home was given; `None` if it does not say.
    pub fn known(to: &mut Setup) -> Option<BTreeSet<String>> {
        let text = String::from_utf8(to.read(&LIST).ok()?).ok()?;
        Some(text.lines().map(String::from).collect())
    }
}
