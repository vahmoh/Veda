// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the models service decides without I/O, tested on the host
//! (documentation/MODELS.md; the service itself is `main.rs`):
//!
//! - [`catalogue`]: the models Veda offers, each pinned to the file it is
//!   published as.
//! - [`fit`]: which of them fit a computer, where each runs best on it,
//!   and which Veda suggests.
//! - [`store`]: the model disk's format, which keeps a few very large
//!   files safely and goes on with a fetch where it stopped.
//! - [`policy`]: who may fetch and remove models, and who may talk with
//!   one.
//! - [`wire`]: what the service and the engine say to each other, and
//!   what of a caller's conversation reaches the engine.
//! - [`options`]: what the kernel command line tells the service, for
//!   testing Veda.
//! - [`cuda`]: NVIDIA's CUDA libraries, which a person fetches from NVIDIA
//!   for the engine on a graphics card; [`archive`] reads the archives
//!   they come in.
//! - [`kept`]: the folder the engine on a graphics card keeps between two
//!   starts, where NVIDIA's driver finds what it compiled for the card.
//! - [`patience`]: how long the program a model runs in is heard.
//! - [`speech`]: the models of speech (a voice, a listener and a judge
//!   of a turn's end), what they take, and what their programs are told
//!   and say.
//! - [`aloud`]: a text as the voice is to read it.

pub mod aloud;
pub mod archive;
pub mod catalogue;
pub mod cuda;
pub mod fit;
pub mod kept;
pub mod options;
pub mod patience;
pub mod policy;
pub mod speech;
pub mod store;
pub mod wire;
