// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `look_at_pictures`: pictures among the user's files, for a language
//! model that sees.
//!
//! The paths come from the language model: each is resolved by
//! [`agent::files`] first, as the file actions' are, so that nothing
//! reaches a private directory. A picture is read whole (a file of at
//! most [`sight::MAX_FILE`] bytes), made ready by [`agent::sight`] and
//! let go before the next is read: of each only its small JPEG is kept,
//! which the conversation holds with what the call said.

use agent::files as paths;
use agent::sight::{self, Shown};
use serde_json::{Value, json};

use super::{Ctx, show};

impl Ctx {
    /// `look_at_pictures` (see the module documentation): what the model
    /// is told, the pictures being kept for it ([`Ctx::shown`]).
    pub(super) fn look(&mut self, args: &Value) -> Result<Value, String> {
        let named: Vec<&str> =
            args["pictures"].as_str().unwrap_or("").lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        if named.is_empty() {
            return Err("which pictures? give their paths, one per line".into());
        }
        if named.len() > sight::MOST {
            return Err(format!("{} pictures at most at once: look at the others next", sight::MOST));
        }
        let side = sight::side(named.len());
        let mut listed = Vec::new();
        let mut pictures = Vec::new();
        for name in named {
            match self.look_at(name, side) {
                Ok(shown) => {
                    listed.push(json!({
                        "picture": shown.picture.name.as_str(),
                        "width": shown.width,
                        "height": shown.height,
                    }));
                    pictures.push(shown.picture);
                }
                Err(problem) => listed.push(json!({ "picture": name, "problem": problem })),
            }
        }
        if pictures.is_empty() {
            let problem = listed[0]["problem"].as_str().unwrap_or("it could not be shown");
            return Err(match listed.len() {
                1 => problem.to_string(),
                _ => format!("none of them could be shown; the first: {problem}"),
            });
        }
        println!("showing the model {} picture(s), {} pixels at most a side", pictures.len(), side);
        self.shown = pictures;
        Ok(json!({ "pictures": listed, "note": "The pictures follow, each after its name." }))
    }

    /// The picture at the path `name`, made ready to be shown.
    fn look_at(&self, name: &str, side: u32) -> Result<Shown, String> {
        let path = paths::resolve(name)?;
        let err = |e: files::Error| e.to_string();
        let st = self.fs.stat(&path).map_err(err)?;
        if st.is_dir {
            return Err("it is a folder: name the pictures in it".into());
        }
        if st.size > sight::MAX_FILE {
            return Err(format!("its file is too large to be shown ({})", files::format::human_size(st.size)));
        }
        let file = self.fs.read(&path).map_err(err)?;
        sight::show(&show(&path), &file, side)
    }
}
